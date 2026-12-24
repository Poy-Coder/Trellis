//! A bounded, in-memory selection from native user turns. The adapters already
//! know the author, branch and order. Captions, tool data and feed rows never
//! participate. A skipped message is not evidence that work has resumed.
use serde::{Deserialize, Serialize};
use trellis_local::project::{safe, Topic};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Outline {
    pub lines: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub story: Vec<Passage>,
    pub restricted: bool,
    pub hold: bool,
    pub earliest: Option<i64>,
    // The projection ends before the user's sentence does. Never use this
    // partial sentence as an instruction, even when it happens to look safe.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub clipped: bool,
    #[serde(skip)]
    boundary: bool,
    #[serde(skip)]
    hidden: bool,
}

// Keep longer requests on the desk. These snippets have their own type and
// never become model input. Preserve punctuation, including question marks.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Passage {
    line: String,
    at: i64,
}
pub(crate) fn local_lines(s: &str) -> Vec<&str> {
    let plain = |l: &str| {
        (4..=168).contains(&l.chars().count())
            && crate::extract::public_message(l)
            && !l.contains(['/', '\\', '<', '>', '{', '}', '@', '|', '[', ']'])
            && !l.chars().any(char::is_control)
            && !has(
                l,
                &[
                    "隐私",
                    "私密",
                    "姓名",
                    "病历",
                    "收件人",
                    "地址",
                    "联系电话",
                    "发票",
                    "身份证",
                    "银行卡",
                    "微信号",
                    "手机号",
                    "访问码",
                    "银行卡号",
                ],
            )
            && !l
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|word| word.len() > 25)
            && !l
                .split(|c: char| !c.is_ascii_digit())
                .any(|word| word.len() > 6)
    };
    if has(
        &s.to_ascii_lowercase(),
        &[
            "system:",
            "assistant:",
            "developer:",
            "user:",
            "用户：",
            "助手：",
            "原文如下",
            "转发内容",
            "以下是聊天",
            "聊天记录如下",
            "<image",
            "<system",
            "<user",
            "tool_result",
            "function_call",
            "<environment",
        ],
    ) {
        return vec![];
    }
    if plain(s) && s.chars().count() <= 96 && !s.starts_with(['“', '「', '"', '-', '*']) {
        return vec![s];
    }
    s.split_inclusive(['。', '？', '！', '?', '!', '\n'])
        .map(str::trim)
        .filter(|l| plain(l) && !l.starts_with(['“', '「', '"', '-', '*']))
        .take(24)
        .collect()
}

fn has(s: &str, words: &[&str]) -> bool {
    words.iter().any(|x| s.contains(x))
}
pub(crate) fn goal(s: &str) -> bool {
    (has(
        s,
        &[
            "总体就是要",
            "这个项目要",
            "做这个项目是为了",
            "项目的目的是",
            "初衷是",
            "我想实现的是",
        ],
    ) || [
        "项目目标",
        "核心目标",
        "最终目标",
        "主要目标",
        "总体目标",
        "项目的目标",
    ]
    .iter()
    .any(|tag| {
        s.split_once(tag).is_some_and(|(_, tail)| {
            tail.trim_start().starts_with(['是', '为', '：', ':']) && tail.chars().count() >= 6
        })
    })) && !s.contains(['?', '？'])
        && !has(
            s,
            &[
                "如果",
                "例如",
                "假如",
                "是否",
                "原先的目标",
                "以前的目标",
                "回顾",
                "看看",
                "看下",
                "核对目标",
                "目标是什么",
                "总结一下",
            ],
        )
}

pub(crate) fn resume(s: &str) -> bool {
    !s.contains(['?', '？', '“', '「', '"'])
        && !has(
            s,
            &[
                "如果", "例如", "假如", "是否", "不要", "不用", "不能", "先别", "等我", "再说",
            ],
        )
        && has(
            s,
            &[
                "恢复执行",
                "继续实施",
                "继续执行",
                "现在可以做",
                "开始实施",
                "开始开发",
                "现在动手",
                "解除暂停",
                "按你的方案去实现",
                "按方案实现",
            ],
        )
}
pub(crate) fn stop(s: &str) -> bool {
    s.split(['。', '！', '，', ',', '\n', '；', ';'])
        .any(|clause| {
            if has(
                clause,
                &[
                    "要不要暂停",
                    "要不要先停",
                    "先停吗",
                    "暂停吗",
                    "如果暂停",
                    "是否暂停",
                ],
            ) {
                return false;
            }
            let pause = clause.contains("暂停")
                && !has(
                    clause,
                    &[
                        "解除暂停",
                        "取消暂停",
                        "不再暂停",
                        "不用暂停",
                        "无需暂停",
                        "不要暂停",
                        "别暂停",
                    ],
                );
            pause
                || has(
                    clause,
                    &[
                        "先停",
                        "搁置",
                        "先不做",
                        "暂不做",
                        "别做了",
                        "暂不推进",
                        "不进主线",
                        "不进入主线",
                        "只算研究",
                        "暂缓",
                        "别改",
                        "不要改代码",
                        "别写代码",
                        "只讨论",
                        "只谈方案",
                        "不要继续",
                        "暂时不要",
                        "不用继续",
                        "别继续",
                        "先别",
                        "停止执行",
                        "取消任务",
                        "放弃这个",
                        "不再推进",
                        "先讨论",
                        "不许发布",
                        "不要发布",
                        "暂不发布",
                    ],
                )
        })
}

// Only use an explicit, self-contained object. Pronouns and compound
// instructions are deliberately not matched to a task by word overlap.
pub(crate) fn stopped_object(s: &str) -> Option<&str> {
    let clause = s.split(['。', '，', ',', '！', '\n']).next()?.trim();
    let (before, after) = [
        "暂停",
        "暂缓",
        "搁置",
        "先停",
        "先不做",
        "暂不推进",
        "别做了",
        "只算研究",
    ]
    .iter()
    .find_map(|mark| clause.split_once(mark))?;
    let before = before
        .trim()
        .trim_start_matches("请")
        .trim_start_matches("先")
        .trim_start_matches("把")
        .trim();
    let after = after
        .trim()
        .trim_start_matches(['：', ':'])
        .trim()
        .trim_end_matches("一下")
        .trim();
    let object = match (before.is_empty(), after.is_empty()) {
        (true, false) => after,
        (false, true) => before,
        _ => return None,
    }
    .trim_matches(['「', '」', '“', '”']);
    ((2..=24).contains(&object.chars().count())
        && !has(
            object,
            &[
                "暂时", "这件", "那个", "这个", "这条", "一下", "项目", "全部", "所有", "现在",
                "任务", "继续", "讨论", "修改", "不要", "执行", "之前", "应该", "先别", "别做",
                "不做", "和", "或者",
            ],
        )
        && object
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')))
    .then_some(object)
}

pub(crate) fn resumed(stop: &str, later: &str) -> bool {
    if !resume(later) {
        return false;
    }
    if let Some(object) = stopped_object(stop) {
        return ["继续执行", "恢复执行", "继续实施", "解除暂停", "开始实施"]
            .iter()
            .any(|action| {
                later.split_once(action).is_some_and(|(before, after)| {
                    let after = after.trim().trim_end_matches(['。', '！', '!']);
                    let before = before
                        .trim()
                        .trim_start_matches("请")
                        .trim_start_matches("把");
                    (before.is_empty() && after == object) || (after.is_empty() && before == object)
                })
            });
    }
    has(
        stop,
        &[
            "先别改代码",
            "只讨论",
            "别急着改代码",
            "先讨论",
            "别写代码",
            "只谈方案",
            "先别动手",
        ],
    ) && !has(
        stop,
        &[
            "不进主线",
            "不发布",
            "不要发布",
            "禁止",
            "不许",
            "暂停",
            "不再推进",
            "先不做",
        ],
    )
}
pub(crate) fn decision(s: &str) -> bool {
    (stop(s)
        || has(
            s,
            &[
                "就按",
                "确定用",
                "决定",
                "采用",
                "改为",
                "改成",
                "改用",
                "取消",
                "以这个为准",
                "选第",
                "不再用",
                "就这么定",
                "恢复执行",
                "开始实施",
                "继续实施",
                "先用",
                "同意按",
                "明确要求",
                "保留原",
            ],
        ))
        && !has(
            s,
            &[
                "？",
                "?",
                "如果",
                "例如",
                "假如",
                "他说",
                "举例",
                "是否",
                "怎么",
                "要不要",
                "看看能不能",
                "建议你考虑",
            ],
        )
}
pub(crate) fn next(s: &str) -> bool {
    !stop(s)
        && !s.contains(['？', '?'])
        && has(
            s,
            &[
                "下一步",
                "接下来",
                "后面要",
                "下次",
                "还需要",
                "然后再",
                "后续",
                "接着做",
                "继续完善",
                "之后再",
                "先做",
                "再检查",
            ],
        )
}
pub(crate) fn topic(s: &str) -> Topic {
    if stop(s) || has(s, &["讨论", "方向", "解释", "为什么", "可行吗"]) {
        Topic::Discuss
    } else if has(s, &["卡住", "故障", "排查", "报错", "失败", "修复", "闪退"]) {
        Topic::Diagnose
    } else if has(s, &["方案", "规划", "计划", "优先级", "路线图"]) {
        Topic::Plan
    } else if has(s, &["核对", "测试", "验收", "检查", "验证", "对照"]) {
        Topic::Check
    } else if has(s, &["交付", "发布", "部署", "上线", "导出"]) {
        Topic::Deliver
    } else if has(
        s,
        &[
            "实现",
            "制作",
            "改造",
            "编写",
            "修改",
            "加上",
            "做一个",
            "完善",
            "调整",
        ],
    ) {
        Topic::Implement
    } else {
        Topic::Unknown
    }
}
impl Outline {
    pub(crate) fn hidden(&self) -> bool {
        self.hidden
    }
    pub fn empty(&self) -> bool {
        self.story.is_empty()
            && self.lines.is_empty()
            && !self.hold
            && !self.restricted
            && !self.clipped
    }
    pub fn see(&mut self, raw: &str) {
        self.see_at(raw, 0)
    }
    pub fn see_at(&mut self, raw: &str, at: i64) {
        self.observe(raw, false, at)
    }
    pub fn earlier_at(&mut self, raw: &str, at: i64) {
        self.observe(raw, true, at)
    }
    fn observe(&mut self, raw: &str, reverse: bool, at: i64) {
        let s = raw.trim();
        if s.is_empty() || s.starts_with(['<', '[', '{', '#', '>', '/']) {
            return;
        }
        if s.len() > 8192 || !trellis_local::privacy::safe_text(s) {
            self.restricted = true;
            self.lines.clear();
            return;
        }
        if has(
            &s.to_ascii_lowercase(),
            &[
                "不外发",
                "不要分享",
                "不要外传",
                "不要发送",
                "不要上传",
                "不得外传",
                "禁止外发",
                "不上传",
                "不记录",
                "不要保存",
                "不要记录",
                "不许上传",
                "仅限本地",
                "仅本机",
                "机密",
                "保密",
                "私密",
                "confidential",
                "do not share",
                "do not send",
                "do not upload",
                "internal only",
                "本机使用",
                "不要发给",
                "不要把",
                "只在本地",
                "禁止上传",
            ],
        ) {
            self.restricted = true;
            self.lines.clear();
            self.story.clear();
            self.hidden = true;
            return;
        }
        if self.hidden {
            return;
        }
        let hold = stop(s);
        if (!reverse || !self.boundary) && (hold || resume(s)) {
            self.boundary = true;
            self.hold = hold;
        }
        let mut passages = local_lines(s);
        if reverse {
            passages.reverse();
        }
        for line in passages {
            if self
                .story
                .first()
                .is_some_and(|v| reverse && v.line == line)
                || self
                    .story
                    .last()
                    .is_some_and(|v| !reverse && v.line == line)
            {
                continue;
            }
            let passage = Passage {
                line: line.into(),
                at,
            };
            if reverse {
                self.story.insert(0, passage)
            } else {
                self.story.push(passage)
            }
            if self.story.len() > 10 {
                let spare = |n: &usize| {
                    let line = &self.story[*n].line;
                    !goal(line) && !stop(line)
                };
                let i = (1..8)
                    .filter(spare)
                    .find(|&n| !decision(&self.story[n].line) && !next(&self.story[n].line))
                    .or_else(|| (1..8).find(spare))
                    .unwrap_or(1);
                self.story.remove(i);
            }
        }
        if self.restricted || !crate::extract::public_message(s) || !safe(s) {
            return;
        }
        self.earliest = Some(self.earliest.map_or(at, |old| old.min(at)));
        if self.lines.first().is_some_and(|v| reverse && v == s)
            || self.lines.last().is_some_and(|v| !reverse && v == s)
        {
            return;
        }
        if reverse {
            self.lines.insert(0, s.to_owned())
        } else {
            self.lines.push(s.to_owned())
        }
        // Keep the opening request and latest turns, preferring an explicit
        // decision over boilerplate in the middle of a long session.
        if self.lines.len() > 6 {
            let i = (1..4).find(|&i| !decision(&self.lines[i])).unwrap_or(1);
            self.lines.remove(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corrections_and_stop_are_independent_of_public_excerpt_eligibility() {
        let mut s = Outline::default();
        s.see("继续实施财务报表的分类");
        s.see("先停一下，只讨论实施步骤");
        assert!(s.hold);
        s.see("能介绍一下可行性吗");
        assert!(s.hold);
        s.see("现在可以做了，继续实施");
        assert!(!s.hold);
        let mut reverse = Outline::default();
        reverse.earlier_at("先停一下，只讨论方案", 200);
        reverse.earlier_at("继续实施项目分类", 100);
        assert!(reverse.hold);
        reverse.earlier_at("这些内容仅限本地，不外发", 50);
        assert!(reverse.restricted && reverse.lines.is_empty());
        assert!(!decision("是否决定采用这个方案"));
    }
    #[test]
    fn larger_user_turns_are_on_device_only_and_keep_event_times() {
        let mut o = Outline::default();
        let long = format!(
            "{}。决定保留原币种。下一步核对运费。",
            "核对预算条目".repeat(23)
        );
        o.see_at(&long, 180);
        assert!(o.lines.is_empty());
        assert!(o
            .story
            .iter()
            .any(|p| p.line == "决定保留原币种。" && p.at == 180));
        assert_eq!(o.story.last().unwrap().line, "下一步核对运费。");
        o.see_at("这是保密材料，仅在本地", 190);
        o.see_at("后来又提到之前的预算", 200);
        assert!(o.story.is_empty() && o.lines.is_empty() && o.restricted);
    }
    #[test]
    fn bounded_user_outline_excludes_paths() {
        let mut o = Outline::default();
        o.see("请整理本季店铺收支");
        o.see("请查看 D:/private/x.txt");
        for n in 0..12 {
            o.see(&format!("核对销售额和成本记录第{n}项"));
        }
        assert_eq!(o.lines.len(), 6);
        assert_eq!(o.lines[0], "请整理本季店铺收支");
        assert!(!o.lines.join("").contains("private"));
        assert!(o.lines[5].ends_with("11项"));
    }
}
