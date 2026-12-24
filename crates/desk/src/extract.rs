use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Extracted {
    #[serde(default)]
    pub agent: String,
    pub session: String,
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub blocked: bool,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub updated_at: String,
    /// Chronology of a distinct user request within this session. Zero means
    /// no evidence. Tool refreshes and edits to local status do not advance it.
    #[serde(default)]
    pub topic_order: u64,
}

pub(crate) use trellis_local::privacy::safe_text;

/// Only explicit checklist values use this mapping. Session outcomes, goals,
/// deletions and blockers have their own meaning in each adapter.
pub(crate) fn checklist_status(value: &str) -> Option<&'static str> {
    match value {
        "pending" => Some("todo"),
        "in_progress" | "inProgress" | "in-progress" => Some("doing"),
        "completed" => Some("done"),
        other => crate::lifecycle::explicit_state(other),
    }
}

pub(crate) fn request_label(text: &str) -> Option<String> {
    ordinary_request(text).then(|| {
        text.trim()
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect()
    })
}

// An assigned request already has a dedicated, agent-scoped Hub order.
// Splitting its instructions into ordinary tasks would duplicate the work.
pub(crate) fn maintenance_order(text: &str) -> bool {
    text.trim_start()
        .strip_prefix("Trellis 工单 ")
        .and_then(|s| s.strip_prefix("cap-").or_else(|| s.strip_prefix("job-")))
        .and_then(|s| s.split_once(" · "))
        .is_some_and(|(id, _)| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

// These checks run before splitting a message so a second line of a pasted
// credential, diagnostic or tool response cannot become its own candidate.
pub(crate) fn ordinary_request(text: &str) -> bool {
    public_message(text) && crate::lifecycle::directive(text).is_none()
}

// A named stop or resumption is a valid public message, but should not
// generate a second task named after the command itself.
pub(crate) fn public_message(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty()
        || maintenance_order(t)
        || !safe_text(t)
        || t.starts_with(['<', '{', '[', '/', '#', '>'])
    {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    !["://", ":\\", "\\\\", "/users/", "/home/", "/mnt/", "@", "api key",
        "authorization", "cookie", "token:", "token =", "private_key", "tool_result",
        "function_call", "stdout:", "stderr:", "system:", "developer:", "message type:",
        "ignore previous", "忽略之前", "忽略以上", "开发者指令", "系统提示词",
        "凭据", "令牌", "银行卡", "身份证", "手机号码", "住址", "私钥"]
        .iter().any(|p| lower.contains(p))
        && !t.split(|c:char|!c.is_ascii_digit()).any(|v|v.len()>=10)
        && !t.chars().any(|ch| matches!(ch, '\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

fn unnumbered(line: &str) -> &str {
    let t = line.trim().trim_start_matches([
        '-', '*', '•', ' ', '①', '②', '③', '④', '⑤', '⑥', '⑦', '⑧', '⑨', '⑩',
    ]);
    let digits = t
        .trim_start_matches(['(', '（'])
        .trim_start_matches(|ch: char| ch.is_ascii_digit() || "一二三四五六七八九十".contains(ch));
    if digits.len() != t.len() {
        if let Some(task) = digits.strip_prefix(['.', '、', ')', '）']) {
            return task.trim();
        }
    }
    t.trim()
}

// A noun phrase is common in a conversation heading ("本周汇报 PPT").
// Questions and brief edits need a stronger signal than a deliverable name.
const OUTPUTS: &str = "
文章 论文 稿件 文稿 初稿 宣传稿 新闻稿 发言稿 讲话稿 演讲稿 脚本 文案 提纲 总结 纪要 专栏 推文 公众号稿
报表 报告 汇报 简报 周报 月报 年报 材料 汇总表 清单 表格 数据表 台账 演示文稿 幻灯片
ppt pptx excel word 调研 设计 海报 插图 封面 方案 计划书 策划案 邮件 合同 公文 通知
函件 邀请函 教案 课件 建议书 申请书 日程表 计划 攻略 主持词 活动日程 行程单";
const ACTIONS: &str = "
做 写 修复 开发 调试 实现 设计 更新 创建 部署 接入 重构 导出 制作 编写 添加 增加 优化
调整 改进 修改 处理 绘制 分析 整理 对比 总结 跟进 审查 检查 测试 梳理 提取 清理 安排
翻译 撰写 撰稿 起草 润色 校对 改写 拟定 拟写 编制 编排 排版 复核 审阅 归纳 归档 摘录
汇总 统计 盘点 调研 汇报 策划 规划 收集 搜集 出一份 准备 完善 补充 导入 转换 整合 拟一
核查 比对 对账 画一 美化 提炼 发布 拟个 草拟 修订 修正 汇编 核实 核对 研究 查询 调查
搜索 生成 安装 配置 解决 排查 合并 搭建 推进 查找 提供 继续写 继续整理
重做 维护 重启 迁移 备份 恢复 上线 适配 上传 推送 打包 下载 升级 制定 比较 搜一下 核算 计算
预订 预约 申请 购买 订购 预定 选购 提醒我";
const CHAT: &str = "
请问 请教 你能理解 你觉得 你知道 你会 怎么 如何 为什么 什么是 我想问 我想知道 我想了解
我觉得 我喜欢 我看过 我已经 我刚刚 昨天写了 做得 写得 写的不错 谢谢 收到 没问题 不用
不要 先别 好的 随便 算了 停一下 继续刚才 继续上面 上次的 之前的 这个 那个 这些 那些
还要多久 做完了 写完了 已经 刚才 不是 你是 要不要 给我讲个笑话 讲个笑话 告诉我 解释一下
分析一下为什么 我想看看 写好了 做好了 有没有 我手头有 这是 这里是";
const FOLLOW_UP: &str = "
看一下 看下 查一下 检查一下 再看一下 看一下这个 看下这个 分析一下 再试一下 帮忙看下
处理一下 调整一下 重新做一下 改一下 继续 继续吧 请继续 继续做 继续执行 继续上面的任务
请继续上面的任务 继续之前的任务 请继续之前的任务 继续刚才的任务 重新生成 再来一次
重写一遍 给我看看 怎么回事 查一下进度 看看进度 做到哪了 还有多久 继续完成 往下做
做以下几件事 做以下任务 完成以下任务 处理以下事项 以下任务 继续处理 看下进度 确认一下进度
看看怎么样了 再试一次 重试一下 继续优化 继续修改 继续完善 继续上一个任务 继续下一步 继续这个任务
重新检查一下 再确认一下 再优化一下 优化一下 再调整一下 进度怎么样 现在进度如何
再写一版 重写一版 重新写一遍 再试试 继续做吧 看看进展 查看进度 继续往下做";

fn begins(value: &str, words: &str) -> bool {
    words.split_ascii_whitespace().any(|w| value.starts_with(w))
}

fn action(value: &str) -> bool {
    begins(value, ACTIONS) || value.split_once(' ').is_some_and(|(first,_)|
        "draft research proofread summarize translate compile make build fix add generate create write review update implement design prepare refactor check plan deploy audit investigate migrate restart export compare"
            .split_ascii_whitespace().any(|w| w==first))
}

// Remove a topic switch only at the start of a request, never in quoted
// material or within the task itself. An explicit label may introduce a noun.
fn topic_body(mut s: &str) -> (&str, bool) {
    let mut explicit = false;
    for _ in 0..3 {
        let lower = s.to_ascii_lowercase();
        let Some(prefix) = [
            "接下来另一个任务",
            "另一个任务",
            "下一项任务",
            "下一个任务",
            "新增任务",
            "换一个任务",
            "换个任务",
            "新任务",
            "另外一件事",
            "另一件事",
            "换个话题",
            "new task:",
            "next task:",
            "different task:",
            "接下来",
            "现在",
            "再帮我",
            "另外请",
            "now ",
            "next,",
        ]
        .into_iter()
        .find(|v| lower.starts_with(v)) else {
            break;
        };
        let rest = s[prefix.len()..].trim_start_matches([' ', '，', ',', '：', ':', '、', '　']);
        if rest.is_empty() {
            return ("", false);
        }
        explicit |= prefix.contains("任务") || prefix.ends_with("task:");
        // Keep direct-request wording for verbs outside the dictionary.
        if matches!(prefix, "再帮我" | "另外请") {
            s = &s[if prefix == "再帮我" {
                "再".len()
            } else {
                "另外".len()
            }..];
            break;
        }
        s = rest;
    }
    (s, explicit)
}

pub fn request_title(text: &str) -> Option<String> {
    if !ordinary_request(text) {
        return None;
    }
    let (t, explicit) = topic_body(unnumbered(text));
    // A specific named continuation may be the only surviving request.
    // A bare "继续" or pronoun-based follow-up remains non-actionable.
    let t = t.strip_prefix("继续")
        .filter(|rest| begins(rest, "核对 核查 复核") && rest.chars().count() >= 6)
        .unwrap_or(t);
    let first = t
        .split(['\n', '\r', '。', '！', '；', '!', ';'])
        .next()?
        .trim();
    let lower = first.to_ascii_lowercase();
    let direct = begins(
        &lower,
        "帮我 请帮 能否帮 能不能帮 可以帮 麻烦你 请你 能帮我",
    ) || ["could you ", "can you ", "please "]
        .iter()
        .any(|p| lower.starts_with(p));
    if !direct && first.ends_with(['?', '？', '吗', '么', '呢']) {
        return None;
    }
    let first = first
        .trim_end_matches(['?', '？', '吗', '呢', '，', ',', '：', ':'])
        .trim();
    let lower = first.to_ascii_lowercase();
    if begins(&lower, CHAT)
        || [
            "怎么样",
            "怎么做",
            "是什么",
            "几件事",
            "以下事项",
            "以下任务",
            "以下工作",
            "以下内容",
            "项工作",
            "个任务",
            "怎么办",
            "好了吗",
            "怎么写",
            "怎么用",
        ]
        .iter()
        .any(|v| lower.ends_with(v))
    {
        return None;
    }

    let deliverable = OUTPUTS
        .split_ascii_whitespace()
        .any(|v| lower.ends_with(v) && lower.len() > v.len());
    let request = direct
        || begins(
            &lower,
            "麻烦 需要你 给我 希望你 请把 请将 查一下 看一下 帮忙 加一个",
        )
        || ["帮我", "帮忙", "请帮", "需要你", "希望你"]
            .iter()
            .any(|v| lower.contains(v));
    let cmd = [
        "请",
        "我想",
        "我要",
        "我需要",
        "想要",
        "先",
        "再",
        "另外",
        "另",
        "顺便",
        "接着",
        "能否",
        "为我",
        "需要",
        "然后",
    ]
    .iter()
    .find_map(|p| lower.strip_prefix(p))
    .unwrap_or(&lower)
    .trim();
    // A specific subject followed by a failure report can introduce work
    // without an imperative. A bare “还是打不开” is usually a follow-up.
    let issue = !begins(cmd, "我 你 有人 如果 是否 还是 仍然 依旧 刚才")
        && [
            "没有显示",
            "不能正常",
            "一直报错",
            "无法",
            "没法",
            "没办法",
            "识别不到",
            "打不开",
            "没有更新",
        ]
        .iter()
        .any(|v| {
            cmd.split_once(v)
                .is_some_and(|(subject, _)| subject.trim().chars().count() >= 2)
        });
    if !explicit && !request && !action(cmd) && !deliverable && !issue {
        return None;
    }
    let short = first
        .trim_start_matches("请你")
        .trim_start_matches("帮我")
        .trim_start_matches("请帮我")
        .trim();
    if short.chars().count() < if deliverable || explicit { 3 } else { 4 }
        || (!deliverable && !explicit && first.chars().count() < 5)
        || FOLLOW_UP
            .split_ascii_whitespace()
            .any(|w| w == short || w == cmd)
        || begins(
            short,
            "看一下这 看一下那 给我看 帮忙看一下 重做一下 做得 写得",
        )
        || begins(
            short,
            "继续上面 继续之前 继续刚才 继续这个 再做一版 继续改 继续优化 继续修改 继续完善",
        )
        || [
            "这份",
            "这一版",
            "上面的",
            "刚才的",
            "前面的",
            "这个",
            "上一个",
        ]
        .iter()
        .any(|v| short.contains(v))
            && [
                "改成",
                "改为",
                "换成",
                "继续",
                "再改",
                "再优化",
                "再调整",
                "改一下",
                "进度",
            ]
            .iter()
            .any(|v| short.contains(v))
        || (!deliverable
            && !issue
            && begins(short, "改成 调整为 换成 稍微 继续 接着做 再改 再看看"))
    {
        return None;
    }
    Some(short.chars().take(84).collect())
}

// Recognize inline numbered lists without splitting dates or decimal values.
fn split_markers(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut after_space = false;
    while let Some(ch) = chars.next() {
        let numbered = chars.peek().is_some_and(|c| matches!(c, '、' | ')' | '）'))
            || chars.peek() == Some(&'.')
                && !chars.clone().nth(1).is_some_and(|c| c.is_ascii_digit());
        if (after_space && (ch.is_ascii_digit() || "一二三四五六七八九十".contains(ch)) && numbered)
            || "①②③④⑤⑥⑦⑧⑨⑩".contains(ch)
        {
            out.push('\n');
        }
        after_space = ch.is_whitespace() || matches!(ch, '：' | ':');
        out.push(ch);
    }
    out
}

/// Split separate requests, preserving a single title when commas only add
/// requirements. An unverified request always has an empty status.
pub(crate) fn request_titles(text: &str) -> Vec<String> {
    if !ordinary_request(text) {
        return vec![];
    }
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    let text = split_markers(text);
    for line in text.split_inclusive(['\n', '\r', '。', '！', '；', '!', ';', '?', '？']) {
        let line = line
            .trim_end_matches(['\n', '\r', '。', '！', '；', '!', ';'])
            .trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = Vec::new();
        // Separate two explicit deliverables, keeping a shared subject like
        // "整理财务和销售报表" together.
        let mut separate = String::new();
        let mut start = 0;
        for (at, ch) in line.char_indices().take(1024) {
            if at <= start || !matches!(ch, '和' | '并' | '同' | '再' | '然' | '以' | '、' | ' ')
            {
                continue;
            }
            let Some(separator) = ["并且", "同时", "然后", "以及", "并", "再", "和", "、", " "]
                .iter()
                .find(|sep| line[at..].starts_with(**sep))
            else {
                continue;
            };
            let next = at + separator.len();
            let after = line[next..].trim_start();
            if !action(after) {
                continue;
            }
            let before = line[start..at].trim();
            let lower = before.to_ascii_lowercase();
            if OUTPUTS.split_ascii_whitespace().any(|k| lower.ends_with(k))
                && request_title(before).is_some()
                && request_title(after).is_some()
            {
                separate.push_str(before);
                separate.push('，');
                start = next;
            }
        }
        separate.push_str(&line[start..]);
        for raw in separate.split(['，', ',']) {
            let part = raw
                .trim()
                .trim_start_matches("另外")
                .trim_start_matches("然后")
                .trim_start_matches("还要")
                .trim_start_matches("同时")
                .trim_start_matches("顺便");
            if let Some(value) = request_title(part) {
                parts.push(value)
            }
        }
        if parts.len() <= 1 {
            // A preamble such as “上一个已完成，接下来…” describes the
            // switch. It should not leak into the new task title.
            let switch_after_comma = line.split_once(['，', ',']).is_some_and(|(left, right)| {
                let next = right.trim();
                topic_body(next).0 != next
                    || [
                        "已完成",
                        "结束了",
                        "先放下",
                        "先放一放",
                        "先暂停",
                        "先这样",
                        "好了",
                    ]
                    .iter()
                    .any(|p| left.trim().ends_with(p))
            });
            if !switch_after_comma || parts.is_empty() {
                if let Some(value) = request_title(line) {
                    parts = vec![value]
                }
            }
        }
        for title in parts {
            if seen.insert(canonical(&title)) {
                result.push(title)
            }
            if result.len() == 10 {
                return result;
            }
        }
    }
    result
}

fn canonical(title: &str) -> String {
    let lower = title.to_lowercase().replace(char::is_whitespace, "");
    let base = lower
        .trim_start_matches("请")
        .trim_start_matches("帮我")
        .trim_start_matches("麻烦")
        .trim_start_matches("再")
        .trim_start_matches("先")
        .trim_end_matches(['。', '？', '！', '?', '!', '，', ',']);
    for (action, synonym) in [
        ("写", "写"),
        ("撰写", "写"),
        ("编写", "写"),
        ("起草", "写"),
        ("做", "制作"),
        ("制作", "制作"),
        ("生成", "制作"),
        ("整理", "整理"),
        ("设计", "设计"),
    ] {
        if let Some(rest) = base.strip_prefix(action) {
            let subject = rest
                .trim_start_matches("一篇")
                .trim_start_matches("一份")
                .trim_start_matches("一个");
            return format!("{synonym}{subject}");
        }
    }
    base.into()
}

use crate::Session;
use std::{
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
    time::{Duration, Instant},
};

pub(crate) type Scopes =
    HashMap<String, (crate::project_scope::Scope, crate::project_outline::Outline)>;

#[derive(Default)]
struct Board {
    revision: u64,
    at: Option<Instant>,
    items: Vec<Extracted>,
    scopes: Scopes,
}

fn revision(group: &[Session]) -> u64 {
    let mut hash = std::hash::DefaultHasher::new();
    for s in group {
        (
            &s.id,
            &s.updated_at,
            s.hints.child,
            &s.hints.routine,
            s.hints.forwarded,
            &s.state,
            &s.detail,
            s.messages,
        )
            .hash(&mut hash)
    }
    hash.finish()
}

#[derive(Default)]
pub struct Cache {
    pub(crate) work_signals: crate::codex::WorkSignals,
    boards: HashMap<String, Board>,
    pub(crate) cli: crate::cli::Cache,
    pub(crate) checks: crate::memory_checks::Cache,
}

impl Cache {
    pub fn collect(
        &mut self,
        sessions: &mut [Session],
        demo: bool,
        mut found: Vec<Extracted>,
    ) -> Vec<Extracted> {
        if !demo {
            for agent in ["myagents", "codex"] {
                let group: Vec<_> = sessions
                    .iter()
                    .filter(|s| s.agent == agent)
                    .cloned()
                    .collect();
                let rev = revision(&group);
                let board = self.boards.entry(agent.into()).or_default();
                if board.revision != rev
                    || board
                        .at
                        .is_none_or(|at| at.elapsed() >= Duration::from_secs(60))
                {
                    board.scopes.clear();
                    board.items = if agent == "codex" {
                        self.work_signals.clear();
                        crate::codex::tasks(&group, &mut self.work_signals, &mut board.scopes)
                    } else {
                        crate::myagents::tasks(&group, &mut board.scopes)
                    };
                    board.revision = rev;
                    board.at = Some(Instant::now());
                }
                // A fresh index scan can reuse tasks and their directory evidence.
                for s in sessions.iter_mut().filter(|s| s.agent == agent) {
                    (s.hints.scope, s.hints.outline) =
                        board.scopes.get(&s.id).cloned().unwrap_or_default();
                }
                found.extend(board.items.iter().cloned());
            }
        }
        normalize(sessions, found)
    }
}

fn normalize(sessions: &[Session], mut found: Vec<Extracted>) -> Vec<Extracted> {
    let known: HashSet<_> = sessions.iter().map(|s| (&s.agent, &s.id)).collect();
    let mut ids = HashSet::new();
    let mut titles = HashSet::new();
    let mut topics = HashMap::<_, u64>::new();
    // Prefer structured state over an equivalent suggestion from a heading.
    found.sort_by_key(|t| t.status.is_empty());
    found.retain_mut(|t| {
        if !known.contains(&(&t.agent, &t.session))
            || t.key.is_empty()
            || t.key.len() > 640
            || !safe_text(&t.title)
            || !safe_text(&t.key)
        {
            return false;
        }
        t.title = t
            .title
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(160)
            .collect();
        if t.title.is_empty()
            || (!t.status.is_empty() && hub_core::TaskStatus::canonical(&t.status).is_none())
        {
            return false;
        }
        if hub_core::TaskStatus::canonical(&t.status).is_some_and(|s| !s.is_open()) {
            t.blocked = false;
        }
        let key = (t.agent.clone(), t.session.clone(), t.key.clone());
        let topic = (t.agent.clone(), t.session.clone(), canonical(&t.title));
        let fresh = !topics.contains_key(&topic);
        topics
            .entry(topic)
            .and_modify(|v| *v = (*v).max(t.topic_order))
            .or_insert(t.topic_order);
        let normalized = t.title.to_lowercase().replace(char::is_whitespace, "");
        if !ids.insert(key) || !titles.insert((t.agent.clone(), t.session.clone(), normalized)) {
            return false;
        }
        !t.status.is_empty() || fresh
    });
    // Preserve the original key and structured status, but carry a subsequent
    // mention of the same task forward even if its wording changed slightly.
    for t in &mut found {
        let topic = (t.agent.clone(), t.session.clone(), canonical(&t.title));
        if let Some(order) = topics.remove(&topic) {
            t.topic_order = order;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_directory_evidence_is_reapplied_per_client() {
        use crate::project_scope::Scope;
        let mut sessions = ["myagents", "codex"].map(|agent| Session {
            agent: agent.into(),
            id: "shared-id".into(),
            title: "项目目录：D:/Clients/Orchid".into(),
            workspace: String::new(),
            state: "done".into(),
            updated_at: "t".into(),
            detail: String::new(),
            messages: None,
            hints: Default::default(),
        });
        let mut cache = Cache::default();
        for s in &sessions {
            let board = cache.boards.entry(s.agent.clone()).or_default();
            board.at = Some(Instant::now());
            board.revision = revision(std::slice::from_ref(s));
            if s.agent == "codex" {
                board
                    .scopes
                    .entry(s.id.clone())
                    .or_default()
                    .0
                    .observe("项目目录：D:/Clients/Lily");
            }
        }
        assert!(cache.collect(&mut sessions, false, vec![]).is_empty());
        assert!(sessions[0].hints.scope.is_empty());
        assert!(matches!(sessions[1].hints.scope, Scope::Directory(_)));
    }

    #[test]
    fn distinguish_topic_switches_from_edits_and_acknowledgements() {
        for (input, title) in [
            ("上一个已完成，接下来帮我部署公司主页", "部署公司主页"),
            ("新任务：编制九月销售报表", "编制九月销售报表"),
            ("另一个任务：重启网站服务", "重启网站服务"),
            ("接下来，请帮我整理访谈纪要", "整理访谈纪要"),
            ("再帮我检查生产服务器", "检查生产服务器"),
            ("下一项任务：订机票", "订机票"),
            ("继续工作中没有显示新的任务", "继续工作中没有显示新的任务"),
            ("现在首页无法打开", "首页无法打开"),
            (
                "Next task: Prepare a travel itinerary",
                "Prepare a travel itinerary",
            ),
        ] {
            assert_eq!(request_titles(input), [title], "{input}");
        }
        for input in [
            "帮我把上面的标题改成蓝色",
            "帮我看下进度",
            "按刚才的要求继续",
            "短一点",
            "谢谢",
            "继续",
            "继续上一个任务",
            "请帮我继续优化",
            "另一个任务：",
            "现在还要多久？",
            "还是打不开",
            "请帮我重新写一遍",
            "新任务：请核对密码",
        ] {
            assert!(request_titles(input).is_empty(), "{input}");
        }
    }

    #[test]
    fn repeat_mention_moves_only_the_matching_session_forward() {
        let session = Session {
            agent: "writer".into(),
            id: "one".into(),
            title: "起草春季文章".into(),
            workspace: String::new(),
            state: "active".into(),
            updated_at: "t".into(),
            detail: String::new(),
            messages: None,
            hints: Default::default(),
        };
        let other = Session {
            agent: "other".into(),
            ..session.clone()
        };
        let sessions = [session, other];
        let mut rows: Vec<_> = sessions
            .iter()
            .map(|s| Extracted {
                agent: s.agent.clone(),
                session: s.id.clone(),
                title: "起草春季文章".into(),
                key: "request".into(),
                source: "用户请求".into(),
                status: String::new(),
                updated_at: s.updated_at.clone(),
                blocked: false,
                topic_order: 0,
            })
            .collect();
        rows[0].key = "stable".into();
        rows[0].status = "done".into();
        rows[0].topic_order = 1;
        let mut repeated = rows[0].clone();
        repeated.key = "later".into();
        repeated.title = "写一篇春季文章".into();
        repeated.status.clear();
        repeated.topic_order = 5;
        rows.push(repeated);
        let rows = normalize(&sessions, rows);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (
                rows[0].key.as_str(),
                rows[0].status.as_str(),
                rows[0].topic_order
            ),
            ("stable", "done", 5)
        );
        assert_eq!(rows[1].topic_order, 0);
    }

    #[test]
    fn both_order_types_stay_out_of_task_inference() {
        for kind in ["job", "cap"] {
            let s = format!(
                "Trellis 工单 {kind}-{} · codex。请生成月度报表",
                "a".repeat(32)
            );
            assert!(maintenance_order(&s));
            assert!(request_titles(&s).is_empty());
        }
    }

    #[test]
    fn office_deliverables_and_lists_are_distinct_requests() {
        for input in [
            "撰写一篇行业文章",
            "第四季度财务报表",
            "季度经营汇报 PPT",
            "年度工作计划",
            "调研海外零售市场",
            "帮我设计招聘海报",
            "请起草交流会发言稿",
            "整理培训课件",
            "请你汇总库存差异",
            "校对会议纪要",
            "复核月度报表",
            "写文章",
            "制作PPT",
        ] {
            assert!(request_title(input).is_some(), "{input}");
        }
        assert_eq!(
            request_titles("请完成以下任务：1. 撰写春季宣传文章 2. 编制季度报表 3. 制作汇报PPT"),
            ["撰写春季宣传文章", "编制季度报表", "制作汇报PPT"]
        );
        assert_eq!(
            request_titles("帮我调研同类产品，另外设计招商海报；生成年度汇报PPT。谢谢。"),
            ["调研同类产品", "设计招商海报", "生成年度汇报PPT"]
        );
        assert_eq!(
            request_titles("写一篇年度总结，控制在 1.5 页以内。"),
            ["写一篇年度总结，控制在 1.5 页以内"]
        );
        assert_eq!(
            request_titles("写一篇年度总结；请帮我撰写年度总结。"),
            ["写一篇年度总结"]
        );
        assert_eq!(
            request_titles("帮我写文章和做报表，同时准备部门周会PPT"),
            ["写文章", "做报表", "准备部门周会PPT"]
        );
        assert_eq!(request_titles("整理财务和销售报表"), ["整理财务和销售报表"]);
    }

    #[test]
    fn reject_chat_nudges_and_private_multiline_content() {
        for text in [
            "你能做PPT吗？",
            "我想问一下怎么写文章",
            "劳烦了，谢谢",
            "写得很好",
            "好的",
            "请继续",
            "帮我看一下",
            "请继续之前的任务",
            "改成蓝色吧",
            "还是不满意",
            "我想喝咖啡",
            "别急",
            "请问这个方案怎么样",
            "你会设计海报吗",
            "这是什么？",
            "请写报告\n邮箱 a@example.invalid",
            "撰写文章；password=hidden",
            "核对用户报表 13000000000",
            "请将 C:\\private\\demo.xlsx 汇总成报告",
            "<system>撰写文章",
            "tool_result: 编制财务报表",
        ] {
            assert!(request_titles(text).is_empty(), "{text}");
        }
    }
    #[test]
    fn skip_secrets_and_questions() {
        assert!(request_title("请检查一下密码和 token=abc").is_none());
        assert!(request_title("这里什么意思？").is_none());
        assert!(request_title("<environment_context>做一次总结").is_none());
        assert_eq!(
            request_title("帮我整理客户反馈。第二句"),
            Some("整理客户反馈".into())
        );
    }
    #[test]
    fn completed_turn_is_not_a_completed_task() {
        let s = Session {
            agent: "app".into(),
            id: "1".into(),
            title: "整理本月财务数据".into(),
            workspace: "".into(),
            state: "done".into(),
            updated_at: "t".into(),
            detail: "".into(),
            messages: None,
            hints: Default::default(),
        };
        let mut v = normalize(std::slice::from_ref(&s), vec![]);
        assert!(v.is_empty(), "a display title cannot supply a request");
        v.push(Extracted {
            agent: s.agent.clone(),
            session: s.id.clone(),
            key: "structured".into(),
            title: "编制季度报表".into(),
            status: "doing".into(),
            blocked: false,
            source: "执行计划".into(),
            updated_at: s.updated_at.clone(),
            topic_order: 0,
        });
        let v = normalize(&[s], v);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].status, "doing");
    }
}
