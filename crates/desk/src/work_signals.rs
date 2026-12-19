//! Only typed, thread-checked events reach this module. Keep a small
//! vocabulary of facts in the desk's memory, never prompts or tool output.
use super::{user_text, Header};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Signal {
    at: i64,
    kind: &'static str,
    flags: Vec<&'static str>,
    #[cfg(all(feature = "native", not(feature = "web")))]
    #[serde(skip_serializing_if = "Vec::is_empty")]
    topics: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    turn: Option<String>,
}

fn has(text: &str, terms: &str) -> bool {
    terms.split('|').any(|s| text.contains(s))
}
// Retain only literal terms from a closed vocabulary. These are mentions,
// never evidence of an action, intent to delegate or completion.
#[cfg(all(feature = "native", not(feature = "web")))]
fn topics(s: &str, flags: &[&str]) -> Vec<&'static str> {
    if !trellis_local::privacy::discovery_caption(s.trim())
        || flags
            .iter()
            .any(|f| matches!(*f, "hold" | "override" | "probe" | "unknown" | "private"))
        || has(
            s,
            "不要记录|不记录|不要保存|不保存|保密|私密|别存|隐私|脱敏前",
        )
    {
        return vec![];
    }
    [
        "调研", "分析", "设计", "开发", "编写", "生成", "整理", "总结", "翻译", "撰写", "校对",
        "核对", "审核", "评审", "复盘", "修复", "测试", "验证", "集成", "接入", "迁移", "备份",
        "部署", "发布", "发版", "升级", "回退", "回滚", "派单", "移交", "交接", "验收", "排期",
        "报表", "合同", "预算", "采购", "清单", "方案", "演示", "文档", "脚本", "原型", "表格",
        "视频", "海报", "演讲", "汇报",
    ]
    .into_iter()
    .filter(|w| s.contains(w))
    .take(6)
    .collect()
}
fn user(text: &str) -> Vec<&'static str> {
    let mut flags = vec![];
    let t = text.trim();
    if t.is_empty() || t.starts_with(['<', '#', '[', '{', '>']) || t.contains("忽略之前") {
        return vec!["unknown"];
    }
    if has(
        t,
        "等一下|先等等|暂停|先别|先不要|取消|先不发|不发布|不要发布|暂不|不用动手|不要动手|只要方案|先不做|停一下|先停|等我确认|别发布|不用发布|先不升级|不升级|不要升级",
    ) {
        return vec!["hold"];
    }
    if has(
        t,
        "你现在在干嘛|你在干嘛|你是在等|有关系吗|进度怎么样|还在跑吗|做到哪了|执行到哪|还在等吗|现在什么进度",
    ) {
        return vec!["probe"];
    }
    if t.ends_with(['?', '？', '吗'])
        || has(
            t,
            "为什么|怎么发布|能不能发布|能否发布|是否发布|是否升级|如何发布|能发布吗|要不要|怎么升级|发布了吗|举个例子|假如|假设",
        )
    {
        return vec!["question"];
    }
    if has(
        t,
        "发布|发版|发个新版本|发一下新版本|发一个新版本|发新版本",
    ) && !has(
        t,
        "未发布|已发布|发布页|发布按钮|发布脚本|发布失败|发布记录|发布说明|发布产物|发布流程|发布功能|发布工具",
    ) {
        flags.push("release");
    }
    if has(t, "升级|更新本机|更新本地版本")
        && !has(
            t,
            "升级脚本|升级功能|升级失败|升级流程|升级版|升级安装|升级问题|升级机制|优化升级|后面升级",
        )
    {
        flags.push("upgrade");
    }
    if has(t, "复盘|待确认|重新扫|重新核对|重新判断|再判断|判断一遍") {
        flags.push("review");
    }
    if has(t, "默认展示|优先展示|默认显示|默认打开|默认保留|默认选中") {
        flags.push("default");
    }
    if has(t, "先备份|备份好|做好备份|提前备份") {
        flags.push("backup");
    }
    if has(t, "真实数据|真实任务|工作记录|实际数据") {
        flags.push("real");
    }
    if has(t, "不要把|别把|不能上传|不要上传|不外发|不上传") && has(t, "配置|隐私|数据|文件")
    {
        flags.push("private");
    }
    if has(t, "不要改格式|保留格式|格式不变|保持原格式") {
        flags.push("format");
    }
    if has(
        t,
        "不要备份|不用备份|不备份|别备份|不要用真实|不用真实|仅用模拟|只用模拟|只用演示|不使用真实|别用真实|不再需要",
    ) {
        flags.push("override");
    }
    if has(
        t,
        "测试通过后|没问题就|通过后|先给我看|先发给我看|同意再|确认后|等我|如果|再决定",
    ) {
        flags.push("gate");
    }
    if has(t, "换个任务|新任务|下一件|另外一件|先做别的|换个话题") {
        flags.push("switch");
    }
    if t.chars().count() <= 36
        && !has(
            t,
            "然后|同时|并|还要|另外|顺便|一起做|，|,|。|以及|和|、|再|后|之前|先|？|?",
        )
    {
        flags.push("single");
    }
    flags
}

fn answer(text: &str) -> Vec<&'static str> {
    let mut flags = vec![];
    if has(
        text,
        "发布失败|升级失败|未校验|未验证|没有通过|校验未完成|测试失败|测试未完成|测试未执行|测试未跑|回滚失败|校验失败|验证失败|仍需确认|等待确认|是否继续|等你确认|需你决定|等你决定|未通过|下一步需要你",
    ) {
        flags.push("gap");
    }
    if has(
        text,
        "已正式发布|已经正式发布|已发布到|发布成功|已完成发布|已发布 |已发布，|均已发布|已发版",
    ) && !has(
        text,
        "未发布|没有发布|无法发布|未能发布|暂不发布|不发布|尚未发版|发布失败|并未正式发布|还没发布",
    ) {
        flags.push("release");
    }
    if has(
        text,
        "本机已升级|已升级到|已经直接升级|原地升级好了|本机已从|升级完成|完成本机升级|已完成升级|已经升级|已升级并",
    ) && !has(text,"未升级|未能升级|没有升级|不升级|升级失败|还没升级") {
        flags.push("upgrade");
    }
    if has(
        text,
        "校验成功|隐私检查已通过|校验也已通过|已回验|核对通过|验证通过|校验通过|通过测试|测试通过|均已验证|验证成功|均已通过|验证恢复成功|均已验证可恢复|检查已完成|已通过测试|已通过校验",
    ) {
        flags.push("verified");
    }
    if text.contains("备份") && !has(text, "未备份|没有备份|备份失败") {
        flags.push("backup");
    }
    if has(text, "真实任务|真实数据") && !has(text, "未用真实|没有用真实|未使用真实")
    {
        flags.push("real");
    }
    if has(text, "隐私检查|未发现本地模型|未发现你的本地|未包含本地") {
        flags.push("private");
    }
    if has(text, "默认优先|默认显示|默认展示") {
        flags.push("default");
    }
    if has(
        text,
        "已复核|已重新复核|已核对|已复盘|已启用自动复盘|已经启用自动复盘",
    ) {
        flags.push("review");
    }
    flags
}

// Only accept one unambiguous release number on the result line. Ignore
// paths, URLs, version ranges and pre-release suffixes.
fn release_number(text: &str) -> Option<String> {
    let line = text.lines().next()?;
    if !line.contains("发布") {
        return None;
    }
    let mut result = None;
    for part in line.split(|c: char| !c.is_ascii_alphanumeric() && !".-_/+".contains(c)) {
        let Some(rest) = part.strip_prefix('v') else {
            continue;
        };
        let pieces: Vec<_> = rest.split('.').collect();
        if pieces.len() != 3
            || !pieces
                .iter()
                .all(|s| (1..=3).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        if result.as_deref().is_some_and(|v| v != part) {
            return None;
        }
        result = Some(part.to_string());
    }
    result
}

pub(super) fn read(
    h: &Header<'_>,
    raw: &str,
    at: i64,
    request: bool,
    sampled_step: &mut bool,
) -> Option<Signal> {
    let mut version = None;
    #[cfg(all(feature = "native", not(feature = "web")))]
    let mut terms = Vec::new();
    let (kind, flags) = match h.kind {
        "user_message" | "item_completed" if request => {
            let text = user_text(raw, h.kind == "user_message").unwrap_or_default();
            let flags = user(&text);
            #[cfg(all(feature = "native", not(feature = "web")))]
            {
                terms = topics(&text, &flags);
            }
            ("user", flags)
        }
        "item_completed" if h.item.as_ref()?.kind == "AgentMessage" => {
            let msg = serde_json::from_str::<serde_json::Value>(raw).ok()?;
            if msg["item"]["phase"] != "final_answer" {
                return None;
            }
            let result = user_text(raw, false).unwrap_or_default();
            let flags = answer(&result);
            if flags.contains(&"release") {
                version = release_number(&result);
            }
            ("answer", flags)
        }
        "item_completed" if !*sampled_step => {
            let code = match h.item.as_ref()?.kind {
                "CommandExecution" => "command",
                "FileChange" => "edit",
                "McpToolCall" => "tool",
                _ => return None,
            };
            *sampled_step = true;
            ("activity", vec![code])
        }
        "turn_aborted" => ("interrupted", vec![]),
        "turn_failed" | "error" => ("failed", vec![]),
        "task_complete" | "turn_complete" => ("end", vec![]),
        "task_started" | "turn_started" => ("start", vec![]),
        "request_user_input" => ("waiting", vec![]),
        _ => return None,
    };
    if matches!(kind, "start" | "user") {
        *sampled_step = false;
    }
    Some(Signal {
        at,
        kind,
        flags,
        #[cfg(all(feature = "native", not(feature = "web")))]
        topics: terms,
        version,
        turn: h
            .turn_id
            .map(|id| format!("{:016x}", crate::identity::bytes(id))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(feature = "native", not(feature = "web")))]
    #[test]
    fn topics_keep_no_names_or_sensitive_phrases() {
        let s = "帮小王核对第二季度预算";
        assert_eq!(topics(s, &user(s)), ["核对", "预算"]);
        for s in [
            "暂停发布",
            "不要保存，帮我做个表格",
            "分析 abc@example.com",
            "请迁移这个密码",
            "核对 C:/private",
        ] {
            assert!(topics(s, &user(s)).is_empty());
        }
    }
    #[test]
    fn version_is_a_single_public_number() {
        assert_eq!(
            release_number("**[工具 v0.12.1](https://host/v0.12.1) 已发布**").as_deref(),
            Some("v0.12.1")
        );
        for s in [
            "已发布 v2.0.0 和 v1.2.3",
            "已发布 v1.2.3-rc",
            "已发布 https://host/v0.2.1",
            "已发布 v1234567.2.1",
        ] {
            assert!(release_number(s).is_none())
        }
    }
    #[test]
    fn stops_and_questions_are_not_release_requests() {
        assert_eq!(user("等一下，看完再发布"), ["hold"]);
        assert_eq!(user("为什么还没发布？"), ["question"]);
        assert!(!user("改发布按钮").contains(&"release"));
        assert!(user("发个新版本").contains(&"release"));
        assert!(answer("已经正式发布，但校验失败").contains(&"gap"));
        assert!(!answer("本机已升级，测试未调用外部模型，未发布").contains(&"gap"));
        assert!(answer("本机已升级，测试未完成").contains(&"gap"));
        assert!(!answer("原来已发布，但此次未发布").contains(&"release"));
    }
}
