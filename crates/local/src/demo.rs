//! Reproducible, editable fixtures for the native demo. No user directories or CLI discovery.
use crate::{
    files::*,
    radar::{Config, Radar, Report, Rule},
    vault::*,
};
use anyhow::Result;
use chrono::{Duration, Local};
use hub_core::{ExperienceStatus, SourceRef};
use serde_json::json;
use std::path::{Path, PathBuf};

fn seed_usage(s: &mut Session) {
    if !matches!(
        s.agent.as_str(),
        "claude-code" | "gemini-cli" | "codex" | "opencode"
    ) {
        return;
    }
    let n = s
        .session_id
        .bytes()
        .fold(7u64, |n, b| (n * 131 + u64::from(b)) % 50021);
    let input = 9500 + n;
    let output = 1200 + n % 6923;
    s.tokens = Some(TokenUsage {
        input,
        output,
        cache_read: input * (22 + n % 53) / 100,
        cache_write: if s.agent == "claude-code" {
            input / 9
        } else {
            0
        },
        total: input + output,
    });
}

pub fn open(data: &Path) -> Result<Vault> {
    let slot = data.join("demo-v2");
    let v = Vault::at(&slot, &slot.join("vault"))?;
    let marker = slot.join("seeded");
    if marker.exists() {
        if text(&marker)? == "2" {
            for device in [v.device.as_str(), "office"] {
                let file = v.slot(device)?.join("sessions.jsonl");
                let mut rows = lines::<Session>(&file)?;
                if rows.is_empty() {
                    continue;
                }
                let sessions = rows.iter_mut().filter(|s| {
                    s.tokens.is_none()
                        && (s.session_id.starts_with("field-")
                            || s.session_id.starts_with("archive-"))
                });
                sessions.for_each(seed_usage);
                jsonl(&file, &rows)?;
            }
            atomic(&marker, "3")?;
        }
        return Ok(v);
    }
    let home = v.device.clone();
    let work = "office".to_string();
    let project = data.join("demo-files/潮汐手册");
    let tools = data.join("demo-files/codex");
    let draft = project.join("潮汐手册-v1.md");
    atomic(&draft, "# 观测说明\n按 UTC 记录时间\n保留原始读数\n")?;
    atomic(
        &project.join("潮汐手册-v2.md"),
        "# 观测说明\n按北京时间记录时间\n保留原始读数\n附上站点编号\n",
    )?;
    atomic(&project.join("站点草稿.tmp"), "中间数据\n".repeat(3200))?;
    atomic(
        &project.join("node_modules/old/sample.txt"),
        "sample\n".repeat(32000),
    )?;
    for dir in ["tide-table", "tide-copy"] {
        atomic(
            &tools.join("skills").join(dir).join("SKILL.md"),
            format!(
                "---\nname: tide-table\ndescription: 整理观测表\n---\n{}",
                "检查观测日期\n".repeat(2200)
            ),
        )?;
    }
    atomic(
        &tools.join("mcp.json"),
        serde_json::to_vec(
            &json!({"mcpServers":{"old-tide":{"command":tools.join("missing.exe")}}}),
        )?,
    )?;
    atomic(&tools.join("cache/data.bin"), vec![1; 1024 * 1024])?;
    atomic(
        &data.join("demo-files/gemini-cli/cache/index.bin"),
        vec![2; 416 * 1024],
    )?;
    atomic(
        &data.join("demo-files/cursor/cache/preview.bin"),
        vec![3; 144 * 1024],
    )?;
    let start = Local::now() - Duration::minutes(15);
    let mut batches = [Batch::default(), Batch::default()];
    for (i, (name, agent, title, answer)) in [
        (
            "潮汐手册",
            "codex",
            "跨日的观测记录应该归到哪一天？",
            "统一按站点所在时区分组，已用跨午夜的样本核对。",
        ),
        (
            "山野地图",
            "claude-code",
            "如何让离线地图更快打开？",
            "按步道分区加载瓦片，首屏只读取当前位置附近的图层。",
        ),
        (
            "潮汐手册",
            "gemini-cli",
            "怎样识别重复上报的观测数据？",
            "用站点编号和采样时间去重，冲突读数留给人工复核。",
        ),
        (
            "周末通讯",
            "doubao",
            "导出的 PDF 为什么少了一行？",
            "改用嵌入字体，补做中文标题和英文数字混排检查。",
        ),
        (
            "山野地图",
            "codex",
            "轨迹断点要自动连起来吗？",
            "保留缺口，标明缺失时段，避免误导读者。",
        ),
        (
            "周末通讯",
            "claude-code",
            "两台电脑怎么共用一套排版规则？",
            "确认模板版本，导出前统一检查字体与页边距。",
        ),
        (
            "潮汐手册",
            "codex",
            "报告中怎样保留原始证据？",
            "为每张统计表附上来源与生成日期。",
        ),
        (
            "山野地图",
            "gemini-cli",
            "测试路线如何复用？",
            "保留脱敏坐标与预期距离，加入离线回归测试。",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let s = Session {
            session_id: format!("field-{:02}", i + 1),
            agent: agent.into(),
            title: title.into(),
            project: name.into(),
            date: (start - Duration::hours(i as i64 * 11)).to_rfc3339(),
            digest: crate::radar::digest(title, answer),
            ..Default::default()
        };
        batches[i % 2].sessions.push(s);
    }
    // Vary density throughout the year so the demo exercises every heatmap level.
    for days in 5..365i64 {
        let count = match (days * 73 + days * days * 17) % 113 {
            0..=47 => 0,
            48..=82 => 1,
            83..=102 => 2,
            103..=109 => 4,
            _ => 8,
        };
        for slot in 0..count {
            let batch = &mut batches[((days + slot) % 2) as usize];
            let sample = &batch.sessions[((days / 2 + slot) % 4) as usize];
            batch.sessions.push(Session {
                session_id: format!("archive-{days}-{slot}"),
                agent: if days % 7 == 0 {
                    "opencode".into()
                } else {
                    sample.agent.clone()
                },
                date: (start - Duration::days(days) - Duration::minutes(slot * 32)).to_rfc3339(),
                title: format!("{} · 第 {} 次核对", sample.title, slot + 1),
                ..sample.clone()
            });
        }
    }
    batches[0].artifacts.push(Artifact {
        agent: "codex".into(),
        session_id: "field-01".into(),
        project: "潮汐手册".into(),
        path: draft.display().to_string(),
        ..Default::default()
    });
    batches[0].memories.push(Memory {
        agent: "codex".into(),
        project: "潮汐手册".into(),
        text: "发布前检查时区。\n使用旧工具 tide-legacy 汇总每日数据。".into(),
        path: "rules/observations.md".into(),
        ..Default::default()
    });
    batches[1].memories.push(Memory {
        agent: "claude-code".into(),
        project: "山野地图".into(),
        text: "离线测试前先关闭网络并清空瓦片缓存。".into(),
        path: "CLAUDE.md".into(),
        ..Default::default()
    });
    batches[1].capabilities = vec![
        Capability {
            kind: "skill".into(),
            name: "tide-table".into(),
            agent: "claude-code".into(),
            path: "~/.claude/skills/tide-table".into(),
            fingerprint: hash("office edition"),
            last_used: (start - Duration::days(4)).to_rfc3339(),
            ..Default::default()
        },
        Capability {
            kind: "mcp".into(),
            name: "station-archive".into(),
            agent: "codex".into(),
            path: "~/.codex/config.toml".into(),
            fingerprint: hash("station-archive"),
            last_used: (start - Duration::days(6)).to_rfc3339(),
            ..Default::default()
        },
    ];
    for batch in &mut batches {
        batch.sessions.iter_mut().for_each(seed_usage);
    }
    let [a, b] = batches;
    v.record(a)?;
    let mut office = v.clone();
    office.device = work.clone();
    office.record(b)?;
    v.write_project(
        "潮汐手册",
        &Project {
            name: "潮汐手册".into(),
            summary: "沿海站点的观测记录与月报。".into(),
            host: "tide.example.org".into(),
            port: Some(8443),
            directory: "/srv/tide".into(),
            service: "tide-api".into(),
            credentials: vec![Location {
                name: "发布账号".into(),
                location: "钥匙串:tide-release".into(),
                agents: vec!["codex".into()],
                devices: vec!["office".into()],
            }],
            ..Default::default()
        },
    )?;
    for (i, (title, body, tag)) in [
        (
            "跨日统计先核对站点时区",
            "## 触发场景\n\n同一批观测数据在两台电脑上汇总时，午夜附近的记录被分到了不同的日期。\n\n## 共同验证有效的做法\n\n- 按站点当地日期汇总，保留原始时间戳。\n- 用午夜前后各一条记录验证分组，核对两台设备的统计结果。\n\n## 踩过的坑与边界\n\n站点时区缺失时先核对站点配置，避免直接套用电脑的本地时区。",
            "数据校验",
        ),
        (
            "离线地图按需加载瓦片",
            "首次打开只加载当前视口。断网后再走一遍测试路线，核对地图覆盖范围。",
            "性能",
        ),
        (
            "观测记录去重时保留冲突值",
            "同一站点、同一时刻出现不同读数时，标记冲突并保留两条原始记录。",
            "数据校验",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut c = v.propose(
            title,
            body,
            Some(
                if i == 1 {
                    "山野地图"
                } else {
                    "潮汐手册"
                }
                .into(),
            ),
            vec![tag.into()],
            vec![SourceRef {
                device: if i == 1 { work.clone() } else { home.clone() },
                agent: ["codex", "claude-code", "gemini-cli"][i].into(),
                session_id: format!("field-{:02}", i + 1),
                date: (start - Duration::hours(i as i64 * 11)).date_naive().to_string(),
            }],
        )?;
        if i > 0 {
            c.status = ExperienceStatus::Verified;
            v.edit_card(c)?
        }
    }
    v.update_ledger(|rows| {
        rows.push(Notice {
            id: "demo-old".into(),
            target: "tide-legacy".into(),
            kind: "skill".into(),
            at: now(),
            agents: vec!["codex".into(), "claude-code".into(), "doubao".into()],
            stale_memory_refs: vec![
                json!({"agent":"codex","path":"rules/observations.md","line":2}),
            ],
            acknowledgements: [("claude-code".into(), json!({"at":now()}))].into(),
            ..Default::default()
        });
        Ok(())
    })?;
    atomic(&marker, "3")?;
    Ok(v)
}
pub fn scan(data: &Path) -> Result<(Report, PathBuf)> {
    let home = data.join("demo-files");
    let mut rules = vec![];
    for (id, title) in [
        ("codex", "Codex"),
        ("gemini-cli", "Gemini CLI"),
        ("cursor", "Cursor"),
    ] {
        let root = home.join(id);
        dir(&root)?;
        rules.push(Rule {
            id: id.into(),
            name: title.into(),
            data_roots: vec![root.display().to_string()],
            skills_dirs: vec!["skills".into()],
            cache_dirs: vec!["cache".into()],
            mcp_configs: vec![Config {
                path: "mcp.json".into(),
                format: "json".into(),
                key: "mcpServers".into(),
            }],
            ..Default::default()
        });
    }
    let radar = Radar {
        home: home.clone(),
        search: vec![],
        vars: Default::default(),
    };
    Ok((
        radar.scan(
            &rules,
            &[json!({"agent":"codex","kind":"skill","name":"tide-table","action":"load"})],
        ),
        home.join("潮汐手册"),
    ))
}
