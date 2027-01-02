//! Workers own only read inputs. Only the coordinator may publish or commit.
use crate::{
    artifacts, capabilities, capture, cli,
    records::{field, rows},
    sources, App,
};
use anyhow::{ensure, Result};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use trellis_local::{
    radar::{self, Radar, Report},
    vault::Vault,
};

#[derive(Clone, Default)]
pub(crate) struct Control {
    pub cancel: Arc<AtomicBool>,
    pub state: Arc<Mutex<Progress>>,
}
#[derive(Default)]
pub(crate) struct Progress {
    pub percent: usize,
    pub label: String,
    pub scanning: bool,
}
impl Control {
    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.cancel.load(Ordering::Relaxed),
            "已取消，保留已完成的结果"
        );
        Ok(())
    }
    pub fn step(&self, percent: usize, label: impl Into<String>) {
        let mut s = self.state.lock().unwrap();
        s.percent = percent;
        s.label = label.into();
    }
    // Time out even if the OS never returns from an individual read. A late
    // result cannot touch the Vault. Cap outstanding blocked threads globally.
    pub fn read<T: Send + 'static>(
        &self,
        ms: u64,
        f: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        static ACTIVE: AtomicUsize = AtomicUsize::new(0);
        struct Permit;
        impl Drop for Permit {
            fn drop(&mut self) {
                ACTIVE.fetch_sub(1, Ordering::Relaxed);
            }
        }
        self.check()?;
        ensure!(
            ACTIVE
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < 12)
                    .then_some(n + 1))
                .is_ok(),
            "读取任务过多"
        );
        let permit = Permit;
        let (tx, rx) = mpsc::sync_channel(1);
        let end = Instant::now() + Duration::from_millis(ms);
        let cancel = self.cancel.clone();
        std::thread::Builder::new().spawn(move || {
            let _permit = permit;
            trellis_local::budget::install(end, cancel);
            let _ = tx.send(f());
        })?;
        loop {
            self.check()?;
            let left = end.saturating_duration_since(Instant::now());
            ensure!(!left.is_zero(), "超过 {ms} 毫秒读取预算，已跳过");
            match rx.recv_timeout(left.min(Duration::from_millis(40))) {
                Ok(result) => {
                    self.check()?;
                    ensure!(Instant::now() < end, "读取超时");
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => anyhow::bail!("读取线程异常"),
                Err(_) => (),
            }
        }
    }
    fn publish(&self, index: usize, name: &str, total: usize) {
        let mut s = self.state.lock().unwrap();
        s.percent = index * 5;
        s.label = format!("A · 扫描本机客户端 ({index}/10) · {name} · 已读取 {total} 个会话");
    }
}
fn client_snapshot(id: &str) -> Result<(cli::Snapshot, crate::deep::Data)> {
    let mut deep = crate::deep::Data::default();
    let mut snap = cli::Snapshot::default();
    let records = match id {
        "codex" => crate::codex::inventory(&mut deep),
        "antigravity" => crate::deep::antigravity(&crate::client_dirs::antigravity()?, &mut deep),
        "hermes" => crate::deep::hermes(&crate::client_dirs::hermes()?, &mut deep),
        "myagents" => crate::myagents::scan_at(&crate::client_dirs::myagents()?, &mut deep.gaps),
        "dsh" => crate::dsh::scan(),
        "claude-code" => crate::claude::scan(),
        _ => cli::READERS.iter().find(|(k, _)| *k == id).unwrap().1(),
    };
    match records {
        Ok(s) => snap.sessions = s,
        Err(e) if sources::not_installed(&e) => (),
        Err(e) => snap.errors.push(json!({"id":id,"error":e.to_string()})),
    }
    use crate::client_dirs as client_paths;
    let docs = &mut snap.docs;
    match id {
        "claude-code" => docs.extend(cli::memory(
            crate::client_dirs::claude_roots()?.projects_home.as_deref(),
            Path::new(""),
            Path::new(""),
            &mut snap.errors,
        )),
        "gemini-cli" | "opencode" => {
            let (home, file) = if id == "gemini-cli" {
                (client_paths::gemini()?, "GEMINI.md")
            } else {
                (client_paths::opencode_config()?, "AGENTS.md")
            };
            if let Some(doc) = cli::read_doc(id, &home.join(file), "全局指令") {
                docs.push(doc)
            }
        }
        "workbuddy" => docs.extend(crate::workbuddy::memory()),
        "doubao" => docs.extend(crate::doubao::memory()),
        _ => (),
    }
    crate::native_memory::collect_for(id, docs, &mut snap.errors);
    if let Err(e) = deep.collect(id, &snap.sessions) {
        for root in crate::client_discovery::active(id) {
            deep.warn(id, &root, &format!("正文读取中断 · {e}"));
        }
    }
    Ok((snap, deep))
}

fn merge(report: &mut Report, part: Report) {
    report.gaps.extend(part.gaps);
    report.found.extend(part.found);
    report.batch.agents.extend(part.batch.agents);
    report.batch.memories.extend(part.batch.memories);
    report.batch.sessions.extend(part.batch.sessions);
    report.batch.capabilities.extend(part.batch.capabilities);
    report.configs.extend(part.configs);
    report.caches.extend(part.caches);
    report.warnings.extend(part.warnings);
}

impl App {
    pub(crate) fn inventory(
        &self,
        vault: &Vault,
        ctl: &Control,
    ) -> Result<(String, Report, Vec<PathBuf>)> {
        ensure!(!self.demo, "演示模式不读取本机数据");
        ctl.state.lock().unwrap().scanning = true;
        self.reset_scan();
        let mut codex = String::new();
        let mut report = Report::default();
        let began = Instant::now();
        let mut sessions = vec![];
        let mut memories = vec![];
        let mut timeline = vec![];
        for (i, id) in [
            "codex",
            "myagents",
            "dsh",
            "claude-code",
            "gemini-cli",
            "opencode",
            "workbuddy",
            "doubao",
            "antigravity",
            "hermes",
        ]
        .into_iter()
        .enumerate()
        {
            ctl.check()?;
            let name = trellis_local::clients::builtin(id).map_or(id, |c| c.name.as_str());
            ctl.step(
                i * 5,
                format!(
                    "A · 扫描本机客户端 ({}/10) · {name} · 已读取 {} 个会话",
                    i + 1,
                    sessions.len()
                ),
            );
            let (snap, deep) = match ctl.read(
                if matches!(id, "codex" | "dsh" | "myagents") {
                    120000
                } else {
                    15000
                },
                move || client_snapshot(id),
            ) {
                Ok(s) => s,
                Err(e) => {
                    for p in crate::client_discovery::active(id) {
                        crate::deep::gap(&mut report.gaps, id, &p, &e.to_string());
                    }
                    report.warnings.push(format!("{name} · {e}"));
                    (cli::Snapshot::default(), crate::deep::Data::default())
                }
            };
            report.gaps.extend(deep.gaps);
            timeline.extend(deep.events);
            for e in snap.errors {
                for p in crate::client_discovery::active(id) {
                    crate::deep::gap(&mut report.gaps, id, &p, field(&e, "error"));
                }
                report
                    .warnings
                    .push(format!("{name} · {}", field(&e, "error")))
            }
            if id == "codex" && snap.sessions.iter().any(|s| s.agent == "codex") {
                codex = crate::codex::coverage(&snap.sessions);
            }
            if sessions.is_empty() && !snap.sessions.is_empty() {
                crate::diagnostics::code(
                    "scan_first_sessions_ms",
                    Some(began.elapsed().as_millis() as i32),
                );
            }
            sessions.extend(snap.sessions);
            memories.extend(snap.docs);
            ctl.publish(i + 1, name, sessions.len());
        }
        crate::diagnostics::code("scan_clients_ms", Some(began.elapsed().as_millis() as i32));
        let path = self.dir.join("feeds");
        match ctl.read(1500, move || {
            let mut s = cli::Snapshot::default();
            sources::read_feeds(
                path,
                &mut s.sessions,
                &mut s.docs,
                &mut s.errors,
                &mut vec![],
            );
            Ok(s)
        }) {
            Ok(s) => {
                sessions.extend(s.sessions);
                memories.extend(s.docs);
                report
                    .warnings
                    .extend(s.errors.iter().map(|e| field(e, "error").to_owned()));
            }
            Err(e) => report.warnings.push(format!("外部记录 · {e}")),
        }
        ctl.check()?;
        if let Err(e) = capabilities::scan_with(self, false, ctl) {
            report.warnings.push(format!("工具清单 · {e}"))
        }
        ctl.check()?;
        let (kept, usage) = {
            let db = self.local.lock().unwrap();
            let mut q = db.prepare("SELECT reference FROM kept_files_v1")?;
            let kept = q
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            (kept, capabilities::read(&db, false, &Value::Null)?)
        };
        for s in rows(&usage["sources"]) {
            if !field(s, "error").is_empty() {
                report.warnings.push(format!(
                    "{} · {} · {}",
                    field(s, "agent"),
                    field(s, "kind"),
                    field(s, "error")
                ))
            }
        }
        let roots = sessions
            .iter()
            .map(|s| PathBuf::from(&s.workspace))
            .filter(|p| p.is_absolute() && p.parent().is_some())
            .collect::<BTreeSet<_>>();
        sessions.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        let native =
            Arc::new(json!({"sessions":sessions,"memories":memories,"local":{"kept_files":kept}}));
        ctl.step(55, "B · 提取产物引用与会话摘要");
        let (dir, input) = (self.dir.clone(), native.clone());
        let files = Arc::new(
            ctl.read(6500, move || Ok(artifacts::inventory(&dir, &input)))
                .unwrap_or_else(|e| {
                    report.warnings.push(format!("产物引用 · {e}"));
                    Value::Null
                }),
        );
        ctl.step(63, "B · 比对重复文档与文件指纹");
        let projected = files.clone();
        let duplicates = ctl
            .read(2500, move || {
                Ok(rows(&artifacts::similar_documents(&projected)["sets"]).len())
            })
            .unwrap_or_else(|e| {
                report.warnings.push(format!("重复比对 · {e}"));
                0
            });
        let rules = capture::rules(vault, &usage)?;
        let radar = Radar::local()?;
        let start = Instant::now();
        for (i, rule) in rules.iter().enumerate() {
            ctl.check()?;
            if start.elapsed() > Duration::from_secs(12) {
                report
                    .warnings
                    .push("雷达总预算已用完，已跳过剩余目录".into());
                break;
            }
            ctl.step(
                67 + i * 15 / rules.len(),
                format!(
                    "B · 检查客户端配置与缓存 · {} ({}/{})",
                    rule.name,
                    i + 1,
                    rules.len()
                ),
            );
            let (reader, r) = (radar.clone(), rule.clone());
            match ctl.read(3500, move || Ok(reader.discover(&[r]))) {
                Ok(part) => merge(&mut report, part),
                Err(e) => report.warnings.push(format!("{} · {e}", rule.name)),
            }
        }
        ctl.check()?;

        ctl.step(82, "B · 汇总文件指纹与来源");
        let (n, f, u) = (native.clone(), files.clone(), Arc::new(usage));
        let events = u.clone();
        let mut batch = ctl
            .read(5000, move || Ok(capture::project(&n, &f, &events, true)))
            .unwrap_or_else(|e| {
                report.warnings.push(format!("文件指纹 · {e}"));
                capture::project(&native, &files, &u, false)
            });

        batch.agents.extend(report.batch.agents.clone());
        batch.sessions.extend(report.batch.sessions.clone());
        batch.memories.extend(report.batch.memories.clone());
        batch.capabilities.retain(|c| {
            !report
                .batch
                .capabilities
                .iter()
                .any(|a| (&a.agent, &a.kind, &a.name) == (&c.agent, &c.kind, &c.name))
        });
        // Inventory-only rows also need invocation evidence, but they must
        // never supply cleanup targets. Only the radar verifies local roots.
        let verified = report.batch.capabilities.len();
        report.batch.capabilities.append(&mut batch.capabilities);
        radar::assess(&mut report, rows(&u["events"]));
        batch.capabilities.clone_from(&report.batch.capabilities);
        report.batch.capabilities.truncate(verified);
        batch.events = timeline;
        // Even when file discovery times out, a session must not degrade to a
        // title-only record if native messages have already been projected.
        let mut last = std::collections::BTreeMap::new();
        for e in &batch.events {
            let pair = last.entry((&e.agent, &e.session_id)).or_insert(("", ""));
            if e.role == "user" {
                *pair = (&e.digest, "");
            } else {
                pair.1 = &e.digest;
            }
        }
        for s in &mut batch.sessions {
            if let Some((q, a)) = last.get(&(&s.agent, &s.session_id)) {
                if s.digest.is_empty() || !s.digest.contains("结论 · ") {
                    s.digest = radar::digest(q, a);
                }
            }
        }
        crate::timeline::attribute(&mut batch, &mut report.gaps);
        crate::deep::detect(vault, &batch, &mut report)?;
        for g in &report.gaps {
            report
                .warnings
                .push(format!("{} · {} · {}", g.agent, g.path.display(), g.reason))
        }
        let before = batch.sessions.len();
        batch.sessions.retain(|s| {
            !s.title.trim().is_empty()
                && !s.session_id.trim().is_empty()
                && s.session_id.len() <= 512
                && (s.date.is_empty()
                    || chrono::NaiveDate::parse_from_str(
                        trellis_local::vault::date_of(&s.date),
                        "%Y-%m-%d",
                    )
                    .is_ok())
        });
        if before != batch.sessions.len() {
            report.warnings.push(format!(
                "跳过 {} 条格式无效的会话",
                before - batch.sessions.len()
            ))
        }
        ctl.check()?;
        for row in &batch.sessions {
            report.counts.entry(row.agent.clone()).or_default().sessions += 1
        }
        for row in &batch.memories {
            report.counts.entry(row.agent.clone()).or_default().memories += 1
        }
        for row in &batch.capabilities {
            report.counts.entry(row.agent.clone()).or_default().tools += 1
        }
        ctl.step(86, "B · 写入本机 Vault");
        vault.record_with(batch, |written, total| {
            ctl.check()?;
            ctl.step(
                86 + written * 3 / total.max(1),
                format!("B · 写入本机 Vault · 新增记忆 {written}/{total}"),
            );
            Ok(())
        })?;
        ctl.check()?;
        ctl.step(89, "B · 更新本机索引");
        vault.rebuild_with(|i, n| {
            ctl.check()?;
            ctl.step(
                89 + i * 2 / n.max(1),
                format!("B · 更新本机索引 ({}/{n})", (i + 1).min(n)),
            );
            Ok(())
        })?;
        let summary = format!("本轮比对 {duplicates} 组重复文档{codex}");
        Ok((summary, report, roots.into_iter().collect()))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_does_not_publish_uncommitted_batches() {
        let ctl = Control::default();
        ctl.publish(1, "Codex", 2);
        let s = ctl.state.lock().unwrap();
        assert_eq!(s.percent, 5);
        assert!(s.label.contains("2 个会话"));
        assert!(!s.scanning);
    }
    #[test]
    fn cancel_interrupts_reader() {
        let ctl = Control::default();
        let flag = ctl.cancel.clone();
        assert!(ctl
            .read(1000, move || {
                flag.store(true, Ordering::Relaxed);
                Ok(())
            })
            .is_err());
        assert!(ctl.read(1000, || Ok(())).is_err());
    }
    #[test]
    fn slow_denied_or_panicking_source_does_not_block_next() {
        let ctl = Control::default();
        assert!(ctl
            .read(15, || {
                std::thread::sleep(Duration::from_millis(200));
                Ok(())
            })
            .is_err());
        assert!(ctl.read::<()>(500, || anyhow::bail!("denied")).is_err());
        assert!(ctl.read::<()>(500, || panic!("broken")).is_err());
        assert_eq!(ctl.read(500, || Ok(42)).unwrap(), 42);
    }
}
