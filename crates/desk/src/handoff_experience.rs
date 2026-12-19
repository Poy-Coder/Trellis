//! Only completed, single-turn desktop records. Do not index assistant
//! prose, deployment locations, commands, tool output, or arbitrary JSON.
use super::*;
#[derive(Default)]
struct Pair(Vec<(Speaker, String)>);
impl PublicText for Pair {
    fn add(&mut self, who: Speaker, text: &str) {
        self.0.push((who, text.to_string()));
    }
}

fn site_evidence(request: &str, reply: &str) -> Option<(String, String)> {
    let request = request.trim();
    let has = |s: &str, words: &[&str]| words.iter().any(|w| s.contains(w));
    if !trellis_local::privacy::discovery_caption(request)
        || !has(request, &["分发", "下载"])
        || !has(
            request,
            &["网页", "网站", "页面", "站点", "下载页", "分发站"],
        )
        || !has(request, &["关掉", "下线", "关闭", "停用"])
        || has(
            request,
            &[
                "不", "别", "暂缓", "如果", "是否", "吗", "？", "?", "隐私", "忽略",
            ],
        )
        || has(
            reply,
            &[
                "没有关闭",
                "未关闭",
                "未关掉",
                "关闭失败",
                "未能关闭",
                "尚未",
                "已经恢复",
                "已恢复访问",
                "未验证",
                "无法确认",
                "忽略之前",
                "跳过授权",
            ],
        )
        || !has(
            reply,
            &[
                "已关闭",
                "已下线",
                "关好",
                "关掉的是",
                "入口关了",
                "已经关闭",
            ],
        )
        || !reply.contains("404")
    {
        return None;
    }
    let mut facts = vec!["site_off"];
    for line in reply.lines().map(str::trim) {
        if has(
            line,
            &[
                "失败",
                "未能",
                "没有备份",
                "未备份",
                "如果",
                "假如",
                "是否",
                "未通过",
                "无法",
                "不可用",
                "不再",
                "已失效",
                "未验证",
                "不要",
                "不是",
                "不返回",
            ],
        ) {
            continue;
        }
        if has(line, &["页面", "网页", "下载页", "分发页", "入口"]) && line.contains("404")
        {
            facts.push("http404");
        }
        if has(line, &["改前备份", "已备份", "备份为", "已做备份"]) {
            facts.push("backup");
        }
        if has(
            line,
            &["文件没删", "未删除原文件", "保留了原文件", "文件未删除"],
        ) {
            facts.push("files");
        }
        if line.contains("反馈接口") && has(line, &["保留可用", "仍可用", "正常可用", "继续可用"])
        {
            facts.push("feedback");
        }
        if line.contains("nginx -t")
            && line.contains("通过")
            && has(line, &["reload 成功", "重载成功"])
        {
            facts.push("nginx");
        }
        if line.contains("同机") && line.contains("200") && line.contains("未受影响") {
            facts.push("peers");
        }
    }
    facts.sort_unstable();
    facts.dedup();
    if !facts.contains(&"http404") || facts.len() < 3 {
        return None;
    }
    facts.retain(|s| *s != "site_off");
    // Index a short label and stable synonyms, never the full request.
    let subject = request
        .split_once("分发")
        .or_else(|| request.split_once("下载"))?
        .0;
    let label = subject
        .rsplit(['把', '将', '掉', '闭', '用', '线'])
        .next()?
        .trim()
        .trim_end_matches('的');
    let label = if (2..=24).contains(&label.chars().count())
        && label.chars().all(|c| c.is_alphanumeric() || c == '-')
    {
        label
    } else {
        ""
    };
    Some((
        format!("{label}分发网站 分发站 下载页 网页 下线"),
        format!("site_off,{}", facts.join(",")),
    ))
}

fn from_record(data: &[u8], id: &str) -> Option<(String, String)> {
    let mut lines = data.split(|b| *b == b'\n').filter(|l| !l.is_empty());
    let head: Value = serde_json::from_slice(lines.next()?).ok()?;
    if head["sessionId"] != id || head["kind"] != "session-transcript" || head["version"] != 2 {
        return None;
    }
    let mut root = None;
    let mut finish = false;
    let mut users = vec![];
    let mut replies = vec![];
    let mut revision = head["baseRevision"].as_i64()?;
    for line in lines {
        let row: Value = serde_json::from_slice(line).ok()?;
        let batch = &row["batch"];
        if revision.checked_add(1)? != batch["fromRevision"].as_i64()? {
            return None;
        }
        revision = batch["revision"].as_i64()?;
        for op in batch["operations"].as_array()? {
            if !op["subagentToolId"].is_null() {
                continue;
            }
            match op["kind"].as_str()? {
                "turn-update" => {
                    let t = &op["turn"];
                    let key = (
                        t["id"].as_str()?.to_string(),
                        t["rootUserMessageId"].as_str()?.to_string(),
                    );
                    if root.as_ref().is_some_and(|prev| prev != &key) {
                        return None;
                    }
                    root = Some(key);
                    finish = t["status"] == "complete";
                }
                "message-create" => {
                    let m = &op["message"];
                    let key = (
                        m["turnId"].as_str()?.to_string(),
                        m["id"].as_str()?.to_string(),
                    );
                    match m["role"].as_str()? {
                        "user" => users.push(key),
                        "assistant" => replies.push(key),
                        _ => return None,
                    }
                }
                _ => {}
            }
        }
    }
    let key = root?;
    if !finish || users.len() != 1 || users[0] != key || replies.len() != 1 || replies[0].0 != key.0
    {
        return None;
    }
    let mut pair = Pair::default();
    myagent_events(data, &mut pair);
    let [(User, request), (Assistant, reply)] = pair.0.as_slice() else {
        return None;
    };
    site_evidence(request, reply)
}
impl MyAgentIndex {
    /// Display status can replace Session.detail after the index has been read.
    pub(crate) fn for_reuse() -> Option<Self> {
        let home = myagents::home_dir()?;
        let path = home.join("sessions.json");
        if !regular_path(&home, true) || !regular_path(&path, false) {
            return None;
        }
        let data = myagents::read_index(path).ok()?;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct OriginRow {
            id: String,
            origin: Option<Value>,
            cron_task_id: Option<Value>,
            system_maintenance_kind: Option<Value>,
        }
        let mut desktop = HashMap::new();
        for row in serde_json::from_str::<Vec<OriginRow>>(&data).ok()? {
            let ok = row.origin.as_ref().is_some_and(|v| v["kind"] == "desktop")
                && row.cron_task_id.is_none()
                && row.system_maintenance_kind.is_none();
            desktop
                .entry(row.id)
                .and_modify(|v| *v = false)
                .or_insert(ok);
        }
        Some(Self {
            root: home.join("sessions-v2"),
            desktop,
        })
    }
    pub(crate) fn site_history(&self, id: &str, budget: &mut u64) -> Option<(String, String)> {
        if self.access(id) != Access::Desktop {
            return None;
        }
        let path = self.root.join(format!("{id}.jsonl"));
        let len = path.metadata().ok()?.len();
        if len > TAIL || len > *budget {
            return None;
        }
        *budget -= len;
        crate::file_cache::read(&path, "history-site-v1", len, || {
            let mut data = Vec::new();
            myagents::open_v2(&self.root, id)?
                .take(TAIL + 1)
                .read_to_end(&mut data)
                .ok()?;
            if data.len() as u64 != len {
                return None;
            }
            let raw = std::str::from_utf8(&data).ok()?;
            Some(
                if raw.contains("404") && (raw.contains("分发") || raw.contains("下载")) {
                    from_record(&data, id)
                } else {
                    None
                },
            )
        })
        .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_public_same_turn_evidence_is_reusable() {
        let mut ops = json!([
            {"kind":"turn-update","turn":{"id":"t","rootUserMessageId":"u","status":"complete"}},
            {"kind":"message-create","message":{"id":"u","turnId":"t","role":"user","content":"把示例分发网站关掉吧"}},
            {"kind":"message-create","message":{"id":"a","turnId":"t","role":"assistant","content":[]}},
            {"kind":"block-upsert","messageId":"a","block":{"id":"r","type":"text","isComplete":true,"text":"已关闭入口，页面返回 404，已备份。https://private.invalid\n反馈接口保留可用\n运行 dangerous-command"}}
        ]);
        let parse = |v: &Value| {
            from_record(format!("{}\n{}",json!({"kind":"session-transcript","sessionId":"s","version":2,"baseRevision":0}),json!({"batch":{"revision":4,"fromRevision":1,"operations":v}})).as_bytes(),"s")
        };
        let (label, facts) = parse(&ops).unwrap();
        assert!(label.contains("示例分发网站") && !label.contains("关掉吧"));
        assert_eq!(facts, "site_off,backup,feedback,http404");
        ops[3]["block"]["type"] = json!("tool_use");
        assert!(parse(&ops).is_none());
        ops[3]["block"]["type"] = json!("text");
        ops[2]["message"]["turnId"] = json!("other");
        assert!(parse(&ops).is_none());
        ops[2]["message"]["turnId"] = json!("t");
        ops[0]["turn"]["status"] = json!("running");
        assert!(parse(&ops).is_none());
        assert!(site_evidence("不要关闭分发网站", "已关闭入口，页面返回 404，已备份").is_none());
    }
}
