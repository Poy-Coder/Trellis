//! Model configuration checks shared by the desktop and its companion Hub.
use anyhow::{ensure, Context, Result};
use http::Uri;
use std::net::{Ipv4Addr, Ipv6Addr};

fn field(raw: &str, limit: usize, label: &str) -> Result<String> {
    let s = raw.trim();
    ensure!(
        !s.is_empty() && s.chars().count() <= limit && !s.chars().any(char::is_control),
        "{label}应为 1 至 {limit} 个字符的单行文本"
    );
    Ok(s.to_owned())
}

pub fn name(raw: &str) -> Result<String> {
    field(raw, 60, "配置名称")
}

pub fn model(raw: &str) -> Result<String> {
    field(raw, 200, "模型名称")
}

pub fn api_key(raw: &str) -> Result<&str> {
    let key = raw.trim();
    ensure!(
        key.len() <= 1280 && key.bytes().all(|b| b.is_ascii_graphic()),
        "API Key 只支持可见英文字符与符号，最多 1280 个字符"
    );
    Ok(key)
}

pub fn base_url(raw: &str) -> Result<String> {
    let url = raw.trim().trim_end_matches('/');
    ensure!(
        !url.is_empty()
            && url.len() <= 1024
            && url.bytes().all(|b| b.is_ascii_graphic())
            && !url.contains(['@', '?', '#', '\\']),
        "模型地址不能含账号、空格、查询参数或片段"
    );
    let uri: Uri = url.parse().context("请输入完整的模型服务地址")?;
    let authority = uri.authority().context("模型地址缺少主机名")?;
    let host = authority.host();
    let local = if host.starts_with('[') {
        let ip: Ipv6Addr = host
            .trim_matches(['[', ']'])
            .parse()
            .context("IPv6 地址无效")?;
        ip.is_loopback()
    } else {
        ensure!(
            !host.is_empty()
                && host
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_')),
            "模型地址的主机名无效"
        );
        host.eq_ignore_ascii_case("localhost")
            || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
    };
    if authority.as_str() != host {
        ensure!(
            authority.port_u16().is_some_and(|port| port > 0),
            "模型端口应为 1 至 65535"
        );
    }
    ensure!(
        uri.scheme_str() == Some("https") || (uri.scheme_str() == Some("http") && local),
        "请使用 HTTPS，本机回环地址可使用 HTTP"
    );
    Ok(url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_secure_base_urls_and_loopback_only() {
        assert_eq!(
            base_url(" https://models.example/v1/ ").unwrap(),
            "https://models.example/v1"
        );
        for url in [
            "http://127.0.0.1:18000",
            "http://localhost/v1",
            "http://[::1]:8080",
        ] {
            assert_eq!(base_url(url).unwrap(), url);
        }
        for url in [
            "http://localhost.example",
            "http://example.org",
            "http://127.0.0.1@host",
            "https://a:b@example.org",
            "https://host/?token=test",
            "https://host#x",
            "https://host:65536",
            "https://host:abc",
            "http://127.0.0.1\\@host",
            "/relative",
            "file:///etc",
            "https://",
        ] {
            assert!(base_url(url).is_err(), "{url}");
        }
        assert!(model("bad\nvalue").is_err());
        assert!(api_key("bad\nvalue").is_err());
        assert!(name(&"名".repeat(61)).is_err());
    }
}

pub fn loopback(url: &str) -> bool {
    base_url(url)
        .ok()
        .and_then(|v| v.parse::<Uri>().ok())
        .is_some_and(|u| {
            let h = u.host().unwrap_or_default();
            h.eq_ignore_ascii_case("localhost")
                || h.trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|i| i.is_loopback())
        })
}
