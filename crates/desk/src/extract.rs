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
}

pub(crate) fn safe_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
        .any(|w| w.starts_with("sk-") && w.len() > 8)
    {
        return false;
    }
    ![
        "api_key",
        "api-key",
        "apikey",
        "bearer ",
        "password",
        "secret",
        "token=",
        "密钥",
        "密码",
        "口令",
        "验证码",
        "authorization:",
        "private key",
        "access_token",
        "-----begin",
        "<environment_context>",
        "<system",
        "<instructions",
        "<turn_",
        "<developer",
        "<user_",
        "\x60\x60\x60",
    ]
    .iter()
    .any(|token| lower.contains(token))
}

// These checks run before splitting a message so a second line of a pasted
// credential, diagnostic or tool response cannot become its own candidate.
fn ordinary_request(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || !safe_text(t) || t.starts_with(['<', '{', '[', '/', '#', '>']) {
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
函件 邀请函 教案 课件 建议书 申请书 日程表 计划";
const ACTIONS: &str = "
做 写 修复 开发 调试 实现 设计 更新 创建 部署 接入 重构 导出 制作 编写 添加 增加 优化
调整 改进 修改 处理 绘制 分析 整理 对比 总结 跟进 审查 检查 测试 梳理 提取 清理 安排
翻译 撰写 撰稿 起草 润色 校对 改写 拟定 拟写 编制 编排 排版 复核 审阅 归纳 归档 摘录
汇总 统计 盘点 调研 汇报 策划 规划 收集 搜集 出一份 准备 完善 补充 导入 转换 整合 拟一
核查 比对 对账 画一 美化 提炼 发布 拟个 草拟 修订 修正 汇编 核实 核对 研究 查询 调查
搜索 生成 安装 配置 解决 排查 合并 搭建 推进 查找 提供 继续写 继续整理";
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
做以下几件事 做以下任务 完成以下任务 处理以下事项 以下任务 继续处理";

fn begins(value: &str, words: &str) -> bool {
    words.split_ascii_whitespace().any(|w| value.starts_with(w))
}

fn action(value: &str) -> bool {
    begins(value, ACTIONS) || value.split_once(' ').is_some_and(|(first,_)|
        "draft research proofread summarize translate compile make build fix add generate create write review update implement design prepare refactor check plan"
            .split_ascii_whitespace().any(|w| w==first))
}

pub fn request_title(text: &str) -> Option<String> {
    if !ordinary_request(text) {
        return None;
    }
    let t = unnumbered(text);
    let first = t
        .split(['\n', '\r', '。', '！', '；', '!', ';'])
        .next()?
        .trim();
    let lower = first.to_ascii_lowercase();
    let direct = begins(&lower, "帮我 请帮 能否帮 能不能帮 可以帮 麻烦你 请你")
        || ["could you ", "can you ", "please "]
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
    if !request && !action(cmd) && !deliverable {
        return None;
    }
    let short = first
        .trim_start_matches("请你")
        .trim_start_matches("帮我")
        .trim_start_matches("请帮我")
        .trim();
    if short.chars().count() < if deliverable { 3 } else { 4 }
        || (!deliverable && first.chars().count() < 5)
        || FOLLOW_UP
            .split_ascii_whitespace()
            .any(|w| w == short || w == cmd)
        || begins(
            short,
            "看一下这 看一下那 给我看 帮忙看一下 重做一下 做得 写得",
        )
        || (!deliverable && begins(short, "改成 调整为 换成 稍微 继续 接着做 再改 再看看"))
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
            if let Some(value) = request_title(line) {
                parts = vec![value]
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

#[derive(Default)]
pub struct Cache(HashMap<String, (u64, Instant, Vec<Extracted>)>);

impl Cache {
    pub fn collect(
        &mut self,
        sessions: &[Session],
        demo: bool,
        mut found: Vec<Extracted>,
    ) -> Vec<Extracted> {
        if !demo {
            let scanners: [(&str, fn(&[Session]) -> Vec<Extracted>); 3] = [
                ("myagents", crate::myagents::tasks),
                ("dsh", crate::dsh::tasks),
                ("codex", crate::codex::tasks),
            ];
            for (agent, scan) in scanners {
                let group: Vec<_> = sessions
                    .iter()
                    .filter(|s| s.agent == agent)
                    .cloned()
                    .collect();
                let mut hash = std::hash::DefaultHasher::new();
                for s in &group {
                    (&s.id, &s.updated_at, &s.title, &s.state).hash(&mut hash)
                }
                let rev = hash.finish();
                if let Some((prev, at, items)) = self.0.get(agent) {
                    if *prev == rev && at.elapsed() < Duration::from_secs(60) {
                        found.extend(items.iter().cloned());
                        continue;
                    }
                }
                let rows = scan(&group);
                found.extend(rows.iter().cloned());
                self.0.insert(agent.into(), (rev, Instant::now(), rows));
            }
        }
        normalize(sessions, found)
    }
}

fn normalize(sessions: &[Session], mut found: Vec<Extracted>) -> Vec<Extracted> {
    let known: HashSet<_> = sessions.iter().map(|s| (&s.agent, &s.id)).collect();
    let mut ids = HashSet::new();
    let mut titles = HashSet::new();
    let mut candidates = HashSet::new();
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
            || !matches!(t.status.as_str(), "" | "todo" | "doing" | "review" | "done")
        {
            return false;
        }
        if t.status == "done" {
            t.blocked = false;
        }
        let key = (t.agent.clone(), t.session.clone(), t.key.clone());
        let normalized = t.title.to_lowercase().replace(char::is_whitespace, "");
        if !ids.insert(key) || !titles.insert((t.agent.clone(), t.session.clone(), normalized)) {
            return false;
        }
        let fresh = candidates.insert((t.agent.clone(), t.session.clone(), canonical(&t.title)));
        !t.status.is_empty() || fresh
    });
    let covered: HashSet<_> = found
        .iter()
        .map(|t| (t.agent.clone(), t.session.clone()))
        .collect();
    for s in sessions {
        if covered.contains(&(s.agent.clone(), s.id.clone()))
            || s.messages == Some(0)
            || s.detail.contains("自动维护记忆")
            || s.detail.contains("自动执行")
            || s.detail.contains("自动化会话")
            || s.detail.contains("子 Agent")
            || s.title.starts_with("子 Agent · ")
        {
            continue;
        }
        for (n, title) in request_titles(&s.title).into_iter().enumerate() {
            found.push(Extracted {
                agent: s.agent.clone(),
                session: s.id.clone(),
                key: if n == 0 {
                    "session-title".into()
                } else {
                    format!("session-title:{n}")
                },
                title,
                status: String::new(),
                blocked: false,
                source: "会话标题".into(),
                updated_at: s.updated_at.clone(),
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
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
        };
        let mut v = normalize(std::slice::from_ref(&s), vec![]);
        assert_eq!(v[0].status, "");
        let mut exact = v[0].clone();
        exact.status = "doing".into();
        exact.key = "structured".into();
        v.push(exact);
        let v = normalize(&[s], v);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].status, "doing");
    }
}
