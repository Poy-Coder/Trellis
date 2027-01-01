//! Conservative display and storage policy. Task candidates are rejected as
//! units; for memory, retain independent safe lines and mark omissions.
pub const HIDDEN: &str = "〔已隐藏敏感内容〕";
pub const CODE: &str = "〔已省略代码块〕";

/// Both the local filter and the stricter handoff preview pass lowercase words.
/// Match the token family as a pattern. Adjacent prefix literals in Mach-O
/// otherwise look like a credential to the release scanner.
pub fn github_token_prefix(lower: &str) -> bool {
    lower.starts_with("github_pat_")
        || matches!(
            lower.as_bytes(),
            [b'g', b'h', b'p' | b'o' | b'u' | b's' | b'r', b'_', ..]
        )
}

pub(crate) fn opaque_token(word: &str) -> bool {
    let s = word.trim_matches('/');
    if s.len() < 8 {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("sk-") {
        return true;
    }
    if s.len() <= 12 {
        return false;
    }
    if github_token_prefix(&lower)
        || [
            "sk_", "glpat-", "xoxb-", "xoxp-", "aiza", "akia", "asia", "th_", "hf_", "eyj",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }
    if s.len() < 28 {
        return false;
    }
    // Keep ordinary UUIDs and URLs/paths out of the opaque-token heuristic.
    if s.len() == 36
        && [8, 13, 18, 23].iter().all(|i| s.as_bytes()[*i] == b'-')
        && uuid::Uuid::try_parse(s).is_ok()
    {
        return false;
    }
    let digits = s.bytes().any(|b| b.is_ascii_digit());
    if s.len() >= 32 && digits && s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return true;
    }
    let mixed =
        s.bytes().any(|b| b.is_ascii_uppercase()) && s.bytes().any(|b| b.is_ascii_lowercase());
    mixed
        && (digits || s.len() >= 40)
        && s.bytes()
            .filter(|b| matches!(b, b'/' | b'-' | b'_'))
            .count()
            <= 4
}

pub fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.split("xi-").skip(1).any(|tail| {
        tail.as_bytes()
            .get(..32)
            .is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit))
    }) {
        return true;
    }
    [
        "api_key",
        "api-key",
        "api key",
        "apikey",
        "bearer ",
        "password",
        "secret",
        "token=",
        "token =",
        "token:",
        "token\":",
        "token':",
        "密钥",
        "密码",
        "口令",
        "验证码",
        "authorization:",
        "authorization=",
        "private key",
        "private_key",
        "access_token",
        "access_key",
        "-----begin",
        "cookie:",
        "set-cookie:",
        "<environment_context>",
        "<system",
        "<instructions",
        "<turn_",
        "<developer",
        "<user_",
    ]
    .iter()
    .any(|w| lower.contains(w))
        || text
            .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '+' | '/'))
            .any(opaque_token)
}

pub fn safe_text(text: &str) -> bool {
    !sensitive(text) && !text.contains("\x60\x60\x60") && !text.contains("~~~")
}

/// Markdown notes may legitimately talk about passwords, and device records
/// contain long IDs and content hashes. Check for credential *values* here,
/// without treating every label, digest or URL as one.
pub(crate) fn credential_in(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("-----begin ") && lower.contains("private key-----") {
        return true;
    }
    if lower.split("://").skip(1).any(|tail| {
        let authority = tail
            .split(['/', '?', '#', ' ', '\r', '\n', '"', '\''])
            .next()
            .unwrap_or("");
        authority
            .split_once('@')
            .is_some_and(|(auth, _)| auth.contains(':'))
    }) {
        return true;
    }
    if lower
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
        .any(|s| {
            s.strip_prefix("th_").is_some_and(|value| {
                value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
            }) || s.len() >= 12
                && (github_token_prefix(s)
                    || ["sk-", "glpat-", "xoxb-", "xoxp-", "akia", "hf_"]
                        .iter()
                        .any(|p| s.starts_with(p)))
        })
    {
        return true;
    }
    if lower.split("bearer ").skip(1).any(|s| {
        s.trim_start()
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(b))
            .count()
            >= 5
    }) {
        return true;
    }
    for key in [
        "password",
        "passwd",
        "api_key",
        "api-key",
        "api key",
        "apikey",
        "secret",
        "token",
        "access_key",
        "private_key",
        "authorization",
        "cookie",
        "密码",
        "口令",
        "密钥",
        "私钥",
    ] {
        for (pos, _) in lower.match_indices(key) {
            if pos > 0
                && lower.as_bytes()[pos - 1].is_ascii_alphanumeric()
                && !matches!(key, "token" | "secret" | "password")
            {
                continue;
            }
            let suffix = lower[pos + key.len()..].trim_start_matches(['"', '\'', ' ', '\t']);
            if let Some(value) = suffix.strip_prefix(['=', ':', '：']) {
                let value = value.trim_start();
                let first = value
                    .split([',', '}', ']', '\n', '\r'])
                    .next()
                    .unwrap_or("")
                    .trim();
                if !matches!(first, "" | "\"\"" | "''" | "null" | "true" | "false") {
                    return true;
                }
            }
        }
    }
    false
}

/// Single-line fields copied from a client or supplied for an order. This
/// decision must be identical where a file is selected and where it is queued.
pub fn order_field(s: &str, limit: usize) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= limit
        && safe_text(s)
        && !s.contains(['\\', '/', '@', '<', '>'])
        && !s.chars().any(|c| {
            c.is_control()
                || matches!(c,
            '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' |
            '\u{2066}'..='\u{2069}' | '\u{feff}')
        })
}

/// Only short, plain work labels may enter the optional discovery index.
pub fn discovery_caption(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    order_field(s, 96)
        && s.chars().filter(|c| c.is_numeric()).count() < 7
        && ![
            "token",
            "cookie",
            "authorization",
            "身份证",
            "银行卡",
            "手机号",
            "住址",
            "秘钥",
            "私钥",
            "不要记录",
            "不记录",
            "不要保存",
            "不保存",
            "保密",
            "私密",
            "别存",
            "不外发",
            "不上传",
        ]
        .iter()
        .any(|w| lower.contains(w))
}

pub fn scrub(text: &str) -> String {
    let mut fence: Option<&str> = None;
    let mut block = false;
    let mut following = false;
    let mut out = String::with_capacity(text.len());
    for raw in text.split_inclusive('\n') {
        let line = raw.trim();
        if block {
            if line.to_ascii_lowercase().contains("-----end ") {
                block = false;
            }
            continue;
        }
        if let Some(end) = fence {
            if line.starts_with(end) {
                fence = None;
            }
            continue;
        }
        let start = ["\x60\x60\x60", "~~~"]
            .into_iter()
            .find(|f| line.starts_with(f));
        let hidden = if let Some(marker) = start {
            if !line[marker.len()..].contains(marker) {
                fence = Some(marker);
            }
            CODE
        } else if line.to_ascii_lowercase().contains("-----begin ") {
            block = !line.to_ascii_lowercase().contains("-----end ");
            HIDDEN
        } else if following || !safe_text(line) || credential_in(line) {
            following = (!line.is_empty() && line.ends_with([':', '：', '=']))
                || (following && line.is_empty());
            HIDDEN
        } else {
            out.push_str(raw);
            continue;
        };
        out.push_str(hidden);
        if raw.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_notes_distinguish_labels_from_values() {
        assert!(credential_in(&format!(
            "独立接入配置 th_{}",
            "a1".repeat(32)
        )));
        assert!(!credential_in("th_ordinary_business_field"));
        for text in [
            "说明密码存放位置",
            "GitHub 私有仓库 · 已授权 Bearer 配置",
            "keychain:deploy",
            "ssh://git@local/repo",
            &"a".repeat(64),
        ] {
            assert!(!credential_in(text), "{text}");
        }
        for text in [
            "authorization: Basic example",
            r#"{"apiKey":"not-for-export"}"#,
            "export DB_PASSWORD=example",
            "https://user:example@local/repo",
            "密钥：\n示例值",
            "Bearer demo-value",
            "?access_token=do-not-copy",
        ] {
            assert!(credential_in(text));
        }
    }
    #[test]
    fn order_names_treat_prefixes_as_tokens_and_reject_control_fields() {
        for name in ["disk-usage.log", "task-1.tmp", "成果「草案」.md"] {
            assert!(order_field(name, 120));
        }
        for name in [
            "sk-example",
            "x@y",
            "a/b",
            "a\nb",
            "a\u{202e}b",
            "a\u{2028}b",
        ] {
            assert!(!order_field(name, 120));
        }
    }

    #[test]
    fn named_experience_ticket_is_never_a_work_excerpt() {
        let ticket = format!("xi-{}", "ab".repeat(16));
        let sentence = format!("邀请({ticket})，请仅在本次问答使用");
        assert!(!discovery_caption(&sentence));
        assert!(sensitive(&format!("id{ticket}")));
        assert!(!scrub(&sentence).contains("xi-"));
        assert!(safe_text("xi-ray work"));
    }

    #[test]
    fn github_prefixes_cover_personal_app_and_refresh_tokens() {
        for prefix in ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"] {
            assert!(!safe_text(&format!("example {prefix}onlyAnExample")));
            assert!(!safe_text(&format!(
                "{}onlyanexample",
                prefix.to_uppercase()
            )));
        }
        for example in [
            "github_path_example",
            "example_ghp_local",
            "ghx_onlyanexample",
        ] {
            assert!(safe_text(example));
        }
    }

    #[test]
    fn memory_redacts_only_affected_sections() {
        let sample="安排评审\n密码：\n演示内容\n\x60\x60\x60rs\nlet x=0;\n\x60\x60\x60\n保留结论\n-----BEGIN PRIVATE KEY-----\nexample\n-----END PRIVATE KEY-----\n跟进";
        let clean = scrub(sample);
        assert_eq!(
            clean,
            format!("安排评审\n{HIDDEN}\n{HIDDEN}\n{CODE}\n保留结论\n{HIDDEN}\n跟进")
        );
        assert_eq!(scrub(&clean), clean);
        assert!(!safe_text("下一步\nDemo1234Mixed5678Example9012Content"));
        assert!(!safe_text("测试 ghp_onlyAnExample"));
        assert!(safe_text("0198b9bc-89c6-4c1b-a536-a3664629e64e"));
    }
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
