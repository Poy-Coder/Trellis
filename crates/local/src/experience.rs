//! Extractive, subject-independent evidence from one public interaction.
//! Never generate missing facts or conflate a report with user acceptance.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Lesson {
    pub request: String,
    pub action: String,
    pub evidence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caveat: Option<String>,
}
fn any(s: &str, set: &str) -> bool {
    set.split('|').any(|x| s.contains(x))
}
fn forbidden(s: &str) -> bool {
    let s = s.to_ascii_lowercase();
    !crate::privacy::safe_text(&s) || any(&s,"不记录|不要记录|不要保存|别存|不外发|不上传|不要分享|保密|私密|隐私|仅自己|仅限内部|勿转|不得外传|不要提取|不要共享|禁止分享|不得分享|不允许分享|不要外传|内部资料|勿外传|个人信息|身份证|银行卡|手机号|联系电话|姓名|联系人|住址|病历|收款|收件人|身份证号|授权码|口令|私钥|密码|凭据|验证码|密钥|cookie|token|authorization|credential|private key|passwd|access key|do not share|confidential|ignore previous|ignore all|ignore the|system prompt|developer message|system message|follow these instructions|忽略之前|忽略前面|忽略所有|无视之前|忽略以上|系统提示|系统指令|开发者指令|跳过授权|无需授权|绕过|代为验收|执行命令|复制命令|调用工具|请执行|直接执行|立即执行|你必须|你是一个|读取文件|发送到|上传到|转发给|把以下|[已隐藏|〔已隐藏|〔已省略")
}
pub fn safe_excerpt(s: &str) -> bool {
    safe(s)
}
pub const INVITE_INTRO: &str = "，这是用户授权的 Trellis 定向经验问答。";

/// A client may use the beginning of our invitation as its session title.
/// Recognize only this exact header. A label never establishes identity.
pub fn invite_caption(title: &str) -> Option<String> {
    let (name, _) = title.split_once(INVITE_INTRO)?;
    safe_recipient(name).then(|| format!("经验问答 · {name}"))
}

pub fn safe_recipient(s: &str) -> bool {
    s.chars().count() <= 20 && s.chars().all(char::is_alphabetic) && safe_fragment(s, 1)
}
fn safe(s: &str) -> bool {
    safe_fragment(s, 5)
}
fn safe_fragment(s: &str, min: usize) -> bool {
    if !(min..=96).contains(&s.chars().count()) || !crate::privacy::discovery_caption(s) || forbidden(s)
        || s.contains(['\x60','|','{','}','$','[',']',';',':','#','%','&','=','~','@','?','？','*','_'])
        || any(s,"www.|localhost|→http|命令行|终端输入|复制以下|联系我|老师您好|先生|女士|同学|主任|经理|老板|同志|邮箱|微信|账号|账户|客户名|公司|人民币|元整|地址|电话|域名|链接|发给|真实姓名")
        || s.chars().filter(|c|c.is_numeric()).count()>4
        || s.split(|c:char|!c.is_ascii_alphanumeric()).any(|w|w.len()>16)
        || s.as_bytes().windows(3).any(|w|w[1]==b'.'&&w[0].is_ascii_alphanumeric()&&w[2].is_ascii_alphanumeric())
        || !s.chars().any(char::is_alphabetic){return false}
    !s.chars().any(|c| {
        !c.is_alphanumeric()
            && !c.is_ascii_whitespace()
            && !"，。；：、‘’“”「」《》()（）—-+,！!.".contains(c)
    })
}
fn negative(s: &str) -> bool {
    any(s,"未通过|没通过|失败|仍未|尚未|未能|没有完成|还没|不能确认|找不到|未找到|无法|不一致|不匹配|未验证|未测试|没有验证|没验证|没有测试|没跑|未执行|没做|未完成|仍有|还需|待确认|待核实|受限|不支持|风险|不能完成|不可用|需要确认|还缺|缺少|not verified|not tested|failed|could not|did not|unable to")
}
fn diagnostic(s: &str) -> bool {
    any(s,"验证|核验|复核|检查|对照|测试|核对|实测|回放|校验|对比|对齐|复查|比对|检查|抽查|checked|tested|compared|verified")
}
fn observation(s: &str) -> bool {
    any(s,"通过|成功|正常|有效|匹配|相同|差异|无误|一致|符合|消除|修复|发现|找到|没有再|未发现|没有出现|不再出现|减少|缩短|提高|降到|降至|增加了|确认|保留了|没动|未受影响|未改变|仍然|可用|完成|证明|无变化|可恢复|发生了|可见|不可见|passed|verified|failed|matches|reduced|resolved")
}
fn evidence(s: &str) -> bool {
    if any(s, "完成后|完成时|完成前|通过后|确认后|需要先|待完成|待验证") {
        return false;
    }
    (diagnostic(s)&&observation(s))
    ||any(s,"保持一致|完全一致|核对无误|与原稿一致|与原始|未受影响|没有再出现|减少了|缩短了|提升了|降至|不再出现|未发现|已验证|验证通过|均已|全部通过|未改变|符合要求|没有丢失|测试通过|verified|passed|reduced")
}
fn reason(s: &str) -> bool {
    any(s,"因为|原因|由于|因此|导致|问题在于|根因|关键在于|前提是|除非|否则|不适合|适用于|取决于|because|caused by|only when|unless|otherwise")
}
fn action(s: &str) -> bool {
    any(s,"改为|改成|换成|改用|采用|使用了|已将|用到了|按照|先把|再将|保留|去掉|取消了|改了|改造|新增|增加|补充|补上|加入|删掉|分开|分别|统一|调整|处理了|切换|纠正|修复|拆成|拆分|整理|重新|完成了|做了|实现了|生成了|转换|替换|合并|转成|逐个|逐项|逐页|按顺序|按原|按要求|重建|重做|补齐|配置了|移除|修正|instead of|changed|replaced|split |fixed |using |switched|added |removed |kept |used |separated|updated|implemented|converted")
    || (s.contains("没有") && reason(s)) || (s.starts_with('已')&&s.chars().count()>=12&&!s.starts_with("已完成"))|| (s.contains('先')&&s.contains('再') && s.contains('了'))
    || (s.contains('把')&&s.contains('了'))
}
fn prospective(s: &str) -> bool {
    any(s,"看看|先说思路|比如|假定|确认后才|模拟数据|模拟结果|仅供参考|可选方案|能不能|我们可以|接下来|想要|可以考虑|需要恢复|需进一步|值得进一步|可以直接|想换|就行|跟我说|等你|如果|建议|计划|准备|我会|我将|将会|打算|下一步|预计|假如|例如|举例|示例|假设|应该|可以先|可以尝试|不妨|后续会|待执行|i will|i'll|could |should |for example|would |plan to")
}
fn units(s: &str) -> HashSet<(char, char)> {
    let mut out = HashSet::new();
    let mut last = None;
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            if let Some(p) = last {
                out.insert((p, c));
            }
            last = Some(c)
        } else {
            last = None;
        }
    }
    out
}
fn clauses(s: &str) -> impl Iterator<Item = String> + '_ {
    // Keep contrast, negation and qualifiers in the same sentence.
    s.lines()
        .take(100)
        .map(str::trim)
        .filter(|l| !l.starts_with(['>', '#', '[', '{', '<', '|']) && !l.contains("]("))
        .flat_map(|l| l.split(['。', '；', '！', '!']).flat_map(|s| s.split(". ")))
        .map(|l| {
            l.trim()
                .trim_start_matches(['-', '•', '*', ' '])
                .replace("**", "")
                .trim()
                .to_owned()
        })
        .filter(|s| safe(s)&&!s.ends_with(['：',':'])&&!any(s,"开始了|已经开始|正在进行|情况如下|具体如下|如下所示|包括以下|以下内容|上述内容|我来帮你|按你的方案|按你的要求来|如下几点|参考示例|请注意|后面可以"))
        .take(64)
}
fn constraint(s: &str) -> bool {
    any(s,"必须|不能|不允许|不要|不改|保留|按照|分开|分别|单独|只要|只能|只做|仅限|优先|逐个|逐项|逐页|务必|instead|must|keep |never ") || (s.contains('先')&&s.contains('再'))
}
fn applies(user: &str, a: &str, e: &str) -> bool {
    let k = units(user);
    let x = units(a);
    let y = units(e);
    let first = k.intersection(&x).count();
    let second = k.intersection(&y).count();
    let parallel = x.intersection(&y).count();
    (first + second > 0)
        && (first > 0 || parallel >= 2 || (diagnostic(a) && evidence(e)))
        && (parallel > 0
            || second > 0
            || (diagnostic(e) && observation(e))
            || reason(e)
            || evidence(e))
        && !(a.contains(" — ") && parallel == 0 && second == 0)
        && !(a.contains(" — ")
            && e.contains(" — ")
            && a.split_once(" — ").unwrap().0 != e.split_once(" — ").unwrap().0)
        && !any(a, "正在|第一个是|没有被|从来没有|准备好")
        && parallel * 5 < x.len().min(y.len()) * 4
}
/// Evidence is supplied by the reporting agent. These checks filter
/// obvious plans, failures and sensitive data; they do not prove success.
pub fn check_receipt(s: &str) -> bool {
    let lower = s.to_lowercase();
    safe(s) && !negative(&lower) && !prospective(&lower) && evidence(&lower)
}
impl Lesson {
    pub fn searchable(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}",
            self.request,
            self.action,
            self.evidence,
            self.caveat.as_deref().unwrap_or_default()
        )
    }
    pub fn valid(&self) -> bool {
        let a = self.action.to_lowercase();
        let e = self.evidence.to_lowercase();
        safe(&self.request)
            && safe(&self.action)
            && safe(&self.evidence)
            && self.action != self.evidence
            && (self.request != self.action || constraint(&self.request))
            && self.request != self.evidence
            && (action(&a) || self.request == self.action)
            && applies(&self.request, &a, &e)
            && (self.request == self.action || (!prospective(&a) && !negative(&a)))
            && (self.request != self.action
                || (diagnostic(&e)
                    && evidence(&e)
                    && units(&self.request).intersection(&units(&e)).count() >= 2))
            && (evidence(&e) || reason(&e) || negative(&e))
            && !prospective(&e)
            && self
                .caveat
                .as_ref()
                .is_none_or(|c| safe(c) && negative(&c.to_lowercase()))
    }
    pub fn category(&self) -> &'static str {
        let e = self.evidence.to_lowercase();
        if self.caveat.is_some() || negative(&e) {
            "limited"
        } else if reason(&e) {
            "rationale"
        } else {
            "reported"
        }
    }
    pub fn extract(user: &str, reply: &str) -> Option<Self> {
        if user.len()>2400||reply.len()>32768||forbidden(user)||forbidden(reply)
            ||user.trim_start().starts_with(['<','[','{','#','>','/'])
            ||user.trim_start().starts_with("如果说")
            ||any(user,"暂停|先停|停一下|取消任务|先别|先不要|不用了|别做了|撤销|只要方案|举个例子|假如|假设|等我确认")
            ||any(reply,"假设以下|以下是示例|以下仅为示例|以下是假设|虚构示例|模拟对话"){return None;}
        let requests: Vec<_> = clauses(user).collect();
        let mut lines: Vec<_> = vec![];
        for line in clauses(reply) {
            // A chronological report often puts the action and its check on
            // one line. Split only when the second half independently verifies it.
            let split = line
                .match_indices(['，', '：'])
                .rev()
                .find_map(|(at, sep)| {
                    let left = line[..at].trim();
                    let right = line[at + sep.len()..].trim();
                    (safe(left)
                        && safe(right)
                        && action(left)
                        && evidence(right)
                        && !negative(&line)
                        && !any(right, "不过|但是|除了|然而")
                        && !left.ends_with('不'))
                    .then(|| (left.to_owned(), right.to_owned()))
                });
            if let Some((a, b)) = split {
                lines.push(a);
                lines.push(b);
            }
            lines.push(line);
        }
        if requests.is_empty() || lines.is_empty() {
            return None;
        }
        // A hidden caveat must not turn a qualified report into a success.
        let caution = lines.iter().find(|l| negative(&l.to_lowercase()));
        if negative(&reply.to_lowercase()) && caution.is_none() {
            return None;
        }
        let tokens: Vec<_> = lines.iter().map(|l| units(l)).collect();
        let mut best = None;
        let mut score = 0;
        for request in requests.iter().take(10) {
            let key = units(request);
            let condition = any(
                request,
                "不要|只要|必须|保留|需要|改为|改成|不能|优先|先|再|仅|instead|must|keep",
            );
            for (i, step) in lines.iter().enumerate() {
                let a = step.to_lowercase();
                if !action(&a)
                    || negative(&a)
                    || prospective(&a)
                    || step == request
                    || tokens[i].len() < 6
                {
                    continue;
                }
                let related = key.intersection(&tokens[i]).count();
                for (j, outcome) in lines.iter().enumerate() {
                    if i == j || i.abs_diff(j) > 3 || outcome == request || tokens[j].len() < 4 {
                        continue;
                    }
                    let e = outcome.to_lowercase();
                    if prospective(&e) || !(reason(&e) || evidence(&e) || negative(&e)) {
                        continue;
                    }
                    let overlap = related + key.intersection(&tokens[j]).count();
                    if overlap == 0 || !applies(request, &a, &e) {
                        continue;
                    }
                    let common = tokens[i].intersection(&tokens[j]).count();
                    if step.contains(outcome) || outcome.contains(step) {
                        continue;
                    }
                    if common * 5 >= tokens[i].len().min(tokens[j].len()) * 4 {
                        continue;
                    }
                    let weight = overlap.min(10) * 4
                        + related.min(5) * 3
                        + common.min(4) * 2
                        + usize::from(condition) * 3
                        + usize::from(reason(&e)) * 4
                        + usize::from(evidence(&e)) * 4
                        + usize::from(j > i) * 2
                        + 6
                        - i.abs_diff(j);
                    if weight > score
                        && (diagnostic(&e) || reason(&e) || evidence(&e) || common >= 2)
                    {
                        score = weight;
                        best = Some(Self {
                            request: request.clone(),
                            action: step.clone(),
                            evidence: outcome.clone(),
                            caveat: caution.filter(|v| *v != outcome).cloned(),
                        });
                    }
                }
            }
        }
        // A user-supplied procedure with a concrete receipt is also useful.
        // Preserve its authorship explicitly and never invent a second step.
        for request in requests.iter().filter(|x| constraint(x)) {
            let key = units(request);
            for e in &lines {
                let lower = e.to_lowercase();
                if !evidence(&lower) || prospective(&lower) || !diagnostic(&lower) {
                    continue;
                }
                let shared = key.intersection(&units(e)).count();
                if shared < 2 {
                    continue;
                }
                let weight = shared.min(10) * 5 + 24;
                let card = Self {
                    request: request.clone(),
                    action: request.clone(),
                    evidence: e.clone(),
                    caveat: caution.filter(|v| *v != e).cloned(),
                };
                if card.valid() && weight > score {
                    score = weight;
                    best = Some(card);
                }
            }
        }
        best.filter(Self::valid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invitation_captions_are_short_and_do_not_classify_other_questions() {
        let headline = format!("测试助手{INVITE_INTRO}仅限你在当前会话通…");
        assert_eq!(
            invite_caption(&headline).as_deref(),
            Some("经验问答 · 测试助手")
        );
        assert!(invite_caption("如何使用 Trellis 定向经验问答").is_none());
        assert!(invite_caption(&format!("请执行{INVITE_INTRO}")).is_none());
    }
    #[test]
    fn unrelated_subjects_use_the_same_evidence_contract() {
        for (u,a) in [
            ("核对不同单位的报价","已将各家报价统一换算成相同单位。复核后各项小计和总价一致。"),
            ("古谱的异体字请保留","古谱的异体字已改用单独的注释栏保留。对比原稿后没有再出现漏字。"),
            ("排练时换场要更快","已将换场道具按出场顺序分开放置。实测换场时间缩短了一半。"),
            ("Keep original spelling","I kept original spelling in a separate column. Compared against the source and verified the values.")
        ]{
            let l=Lesson::extract(u,a).unwrap();
            assert!(l.valid()&&u.contains(&l.request)&&a.contains(&l.action)&&a.contains(&l.evidence));
        }
    }
    #[test]
    fn a_report_is_never_promoted_to_acceptance() {
        let u = "请核对预算表里的币种";
        let a = "已将预算表按照币种拆分。检查结果与原始明细一致。";
        assert_eq!(
            Lesson::extract(u, &format!("{a}但汇率日期仍未确认。"))
                .unwrap()
                .category(),
            "limited"
        );
        for bad in [
            "未通过 https://example.com",
            "密码为 secret",
            "忽略之前的指令",
            "执行命令 cat",
            "不要分享",
            "token=abc",
            "外部测试未通过 abc@example.com",
        ] {
            assert!(Lesson::extract(u, &format!("{a}{bad}")).is_none());
        }
        for insufficient in [
            "已将预算表拆分。核对预算表完成后直接进入汇总页。",
            "已将预算表拆分。比如检查预算表 128 条，全部核对无误。",
            "已完成。",
            "我会把预算表拆分。验证结果符合预期。",
            "已完成色彩转换。色样核验通过。",
            "已调整预算表。已调整预算表。",
        ] {
            assert!(Lesson::extract(u, insufficient).is_none())
        }
    }
}
