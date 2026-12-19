//! Browser requests are not a Hub transport. Health reveals no workspace
//! information. MCP has a separate per-agent credential. All other handlers
//! require a proof from the same installation, mode, launch and connection.
use axum::{
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::{net::SocketAddr, sync::Arc};
use trellis_local::bridge::{self, BootKey};

pub struct Gate {
    pub host: String,
    pub key: BootKey,
}
fn header_once<'a>(h: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut values = h.get_all(key).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}
fn native(h: &HeaderMap, host: &str) -> bool {
    header_once(h, "host") == Some(host)
        && ![
            "origin",
            "referer",
            "sec-fetch-site",
            "sec-fetch-mode",
            "access-control-request-method",
        ]
        .iter()
        .any(|name| h.contains_key(*name))
}
/// Issued only for a management request verified on this connection.
#[derive(Clone, Copy)]
pub(crate) struct DesktopRequest(i64);

impl DesktopRequest {
    fn verified() -> Self {
        Self(chrono::Utc::now().timestamp() + 30)
    }
    pub(crate) fn valid_until(self) -> i64 {
        self.0
    }
    #[cfg(test)]
    pub(crate) fn fixture() -> Self {
        Self::verified()
    }
}

pub async fn guard(
    State(gate): State<Arc<Gate>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut req: Request,
    next: Next,
) -> Response {
    let headers = req.headers();
    if !peer.ip().is_loopback() || !native(headers, &gate.host) || req.uri().authority().is_some() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let target = req.uri().path_and_query().map_or("", |uri| uri.as_str());
    let nonce = header_once(headers, bridge::NONCE)
        .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    let mut proof = None;
    match req.uri().path() {
        "/api/health" => {
            if let Some(nonce) = nonce {
                proof = Some(
                    gate.key
                        .sign(&bridge::challenge(&gate.host, peer.port(), nonce)),
                );
            }
        }
        "/mcp" => {
            if headers.get_all(header::AUTHORIZATION).iter().count() > 1 {
                return StatusCode::UNAUTHORIZED.into_response();
            }
        }
        _ => {
            let signed = nonce
                .zip(header_once(headers, bridge::AUTH))
                .is_some_and(|(n, tag)| {
                    gate.key.verify(
                        &bridge::management(
                            &gate.host,
                            peer.port(),
                            n,
                            req.method().as_str(),
                            target,
                        ),
                        tag,
                    )
                });
            if !signed {
                return StatusCode::UNAUTHORIZED.into_response();
            }
            req.extensions_mut().insert(DesktopRequest::verified());
        }
    }
    let mut response = next.run(req).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(value) = proof {
        response.headers_mut().insert(
            bridge::PROOF,
            HeaderValue::from_str(&value).expect("hex signature"),
        );
    }
    response
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_host_and_native_transport_only() {
        let mut headers = HeaderMap::new();
        let host = "127.0.0.1:17873";
        assert!(!native(&headers, host));
        headers.insert("host", HeaderValue::from_static(host));
        assert!(native(&headers, host));
        assert!(!native(&headers, "127.0.0.1:17874"));
        for name in [
            "origin",
            "referer",
            "sec-fetch-site",
            "sec-fetch-mode",
            "access-control-request-method",
        ] {
            let mut browser = headers.clone();
            browser.insert(name, HeaderValue::from_static("null"));
            assert!(!native(&browser, host));
        }
        headers.append("host", HeaderValue::from_static(host));
        assert!(!native(&headers, host));
    }
}
