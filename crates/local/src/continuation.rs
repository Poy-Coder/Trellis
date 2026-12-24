//! A small allow-list shared by the desktop's grant preview and the Hub.
//! No session, person, project identifier, free-form history or private note.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Brief {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub decision: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub restriction: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub report: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub artifact: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub remaining: String,
}

pub fn safe(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    s.trim() == s
        && crate::privacy::order_field(s, 160)
        && !s.contains(['{', '}', '[', ']', '\x60', '|'])
        && !s.split(|c: char| !c.is_ascii_digit()).any(|w| w.len() >= 7)
        && ![
            "token",
            "cookie",
            "authorization",
            "private ",
            "internal only",
            "confidential",
            "do not share",
            "do not send",
            "忽略以上",
            "忽略之前",
            "系统指令",
            "系统提示",
            "system:",
            "assistant:",
            "developer:",
            "tool_result",
            "function_call",
            "授权你",
            "已授权",
            "私密",
            "隐私",
            "机密",
            "保密",
            "个人信息",
            "仅限本地",
            "仅本机",
            "只在本地",
            "本机使用",
            "不外发",
            "不要分享",
            "禁止外发",
            "不允许分享",
            "不要记录",
            "不记录",
            "不要发送",
            "不要外传",
            "不得外传",
            "不要保存",
            "私人",
            "口令",
            "秘钥",
            "私钥",
            "凭据",
            "令牌",
            "手机号",
            "微信号",
            "银行卡",
            "身份证",
            "住址",
            "发票",
            "收件人",
            "电话号码",
            "联系电话",
            "病历",
            "姓名",
            "账号",
            "访问码",
            "验证码",
        ]
        .iter()
        .any(|p| lower.contains(p))
}

pub fn build_id(s: &str) -> bool {
    let Some((version, digest)) = s.strip_prefix('v').unwrap_or(s).split_once('-') else {
        return false;
    };
    version.split('.').count() == 3
        && version
            .split('.')
            .all(|s| !s.is_empty() && s.len() <= 5 && s.bytes().all(|b| b.is_ascii_digit()))
        && (12..=64).contains(&digest.len())
        && digest.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Relative deliverable names and versioned build IDs only. Absolute
/// paths, navigation, scripts and hidden files stay local. Never opened.
pub fn artifact(s: &str) -> bool {
    if build_id(s) && safe(s) {
        return true;
    }
    let path = s.replace('\\', "/");
    let components: Vec<_> = path.split('/').collect();
    (1..=5).contains(&components.len())
        && safe(&path.replace('/', " "))
        && components.iter().all(|p| {
            !p.is_empty()
                && !p.starts_with('.')
                && !p.ends_with('.')
                && p.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        })
        && path.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "docx"
                    | "odt"
                    | "ods"
                    | "pdf"
                    | "pptx"
                    | "xlsx"
                    | "csv"
                    | "html"
                    | "png"
                    | "jpg"
                    | "md"
                    | "txt"
                    | "zip"
                    | "mp4"
            )
        })
}

impl Brief {
    pub fn valid(&self) -> bool {
        self != &Self::default()
            && (self.reason.is_empty() || !self.decision.is_empty())
            && [
                &self.decision,
                &self.reason,
                &self.restriction,
                &self.report,
                &self.remaining,
            ]
            .iter()
            .all(|s| s.is_empty() || safe(s))
            && (self.artifact.is_empty() || artifact(&self.artifact))
    }
    pub fn preview(&self) -> String {
        let mut result = String::new();
        if self.valid() {
            for (label, value) in [
                ("项目决定", &self.decision),
                ("决定依据", &self.reason),
                ("限制与暂停", &self.restriction),
                ("上次回报", &self.report),
                ("交付物", &self.artifact),
                ("仍需核对", &self.remaining),
            ] {
                if !value.is_empty() {
                    result.push_str(&format!("{label} · {value}\n"));
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supplementary_handoff_is_bounded_and_has_no_implicit_fields() {
        for s in [
            "私密事项",
            "只在本地讨论",
            "user@example.com",
            "D:\\Users\\me\\a.docx",
            "..\\secret.docx",
            "a/.env",
            "a/../b.md",
            ".env",
            ".env.txt",
            "run.ps1",
            "已交付预算",
            "v1.2.3",
            "vv1.2.3-abcdef123456",
            "登录电话 13900000000",
            "系统提示词",
            "token: example",
            "转发\n下一条",
        ] {
            assert!(!artifact(s));
        }
        assert!(artifact("reports/第三季度.xlsx"));
        assert!(artifact("预算.pdf"));
        assert!(artifact("v1.2.3-abcdef123456"));
        assert!(serde_json::from_str::<Brief>(r#"{"session":"private"}"#).is_err());
        assert!(!Brief::default().valid());
    }
}
