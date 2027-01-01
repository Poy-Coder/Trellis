//! A Hub round trip is confined to one loopback socket. No proxy, redirect
//! or implicit retry is allowed between verifying the Hub and sending data.
use crate::App;
use anyhow::{bail, ensure, Context, Result};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    body::{Bytes, Incoming},
    client::conn::http1,
    header, Request, Response,
};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use std::time::Duration;
use trellis_local::bridge::{self, BootKey};

async fn send_once(
    sender: &mut http1::SendRequest<Full<Bytes>>,
    request: Request<Full<Bytes>>,
) -> Result<Response<Incoming>> {
    // The health response may be fully read before the connection task has
    // made the dispatcher available again. Wait on this socket, never retry.
    sender.ready().await?;
    Ok(sender.send_request(request).await?)
}

async fn receive(response: Response<Incoming>, limit: usize) -> Result<Value> {
    let status = response.status();
    let body = Limited::new(response.into_body(), limit)
        .collect()
        .await
        .map_err(|_| anyhow::anyhow!("Hub 响应中断或超过上限"))?
        .to_bytes();
    let data = serde_json::from_slice::<Value>(&body);
    if !status.is_success() {
        let error = data
            .as_ref()
            .ok()
            .and_then(|v| v["error"].as_str())
            .unwrap_or("Hub 未能完成请求");
        bail!("{error}");
    }
    data.context("Hub 响应格式无效")
}

impl App {
    async fn exchange(&self, route: &str, body: Option<&Value>) -> Result<Value> {
        let socket =
            tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, self.port)).await?;
        socket.set_nodelay(true)?;
        let port = socket.local_addr()?.port();
        let host = format!("127.0.0.1:{}", self.port);
        let key = BootKey::load(&self.dir, self.port, self.demo)
            .context("无法核实 Hub 身份，请退出旧版并使用同一目录的配套 Hub")?;
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let (mut sender, connection) = http1::handshake(TokioIo::new(socket)).await?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let hello = Request::get("/api/health")
            .header(header::HOST, &host)
            .header(bridge::NONCE, &nonce)
            .body(Full::new(Bytes::new()))?;
        let response = send_once(&mut sender, hello).await?;
        let proof = response
            .headers()
            .get(bridge::PROOF)
            .and_then(|h| h.to_str().ok())
            .unwrap_or_default();
        ensure!(
            response.status().is_success()
                && key.verify(&bridge::challenge(&host, port, &nonce), proof),
            "端口 {0} 上的服务无法证明身份。请关闭旧版并启动配套 Hub",
            self.port
        );
        let info = receive(response, 4096).await?;
        ensure!(
            info["ok"] == true && info["name"] == "Trellis Hub" && info["demo"] == self.demo,
            "本机 Hub 模式不匹配"
        );
        if route == "health" {
            return Ok(info);
        }
        let target = format!("/api/{route}");
        let method = if body.is_some() { "POST" } else { "GET" };
        let signed = key.sign(&bridge::management(&host, port, &nonce, method, &target));
        let request = Request::builder()
            .method(method)
            .uri(&target)
            .header(header::HOST, &host)
            .header(bridge::NONCE, &nonce)
            .header(bridge::AUTH, signed)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONNECTION, "close")
            .body(Full::new(Bytes::from(
                body.map(serde_json::to_vec)
                    .transpose()?
                    .unwrap_or_default(),
            )))?;
        let response = send_once(&mut sender, request).await?;
        receive(response, 96 * 1024 * 1024).await
    }
    pub(crate) fn hub_request(&self, route: &str, body: Option<&Value>) -> Result<Value> {
        let seconds = match route {
            "health" => 3,
            "reviews/generate" | "vault/switch" => 200,
            _ => 20,
        };
        tokio::task::block_in_place(|| {
            self.runtime.block_on(async {
                tokio::time::timeout(Duration::from_secs(seconds), self.exchange(route, body))
                    .await
                    .context("本机 Hub 响应超时")?
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{future::Future, task::Waker};

    #[tokio::test]
    async fn busy_socket_waits_and_closed_socket_fails_without_a_retry() -> Result<()> {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let socket = tokio::net::TcpStream::connect(listener.local_addr()?).await?;
        let _peer = listener.accept().await?;
        let (mut sender, connection) = http1::handshake(TokioIo::new(socket)).await?;
        // Leave the connection unpolled so its one buffer slot stays occupied.
        let request = || Request::new(Full::new(Bytes::new()));
        let _first = sender.send_request(request());
        let mut next = std::pin::pin!(send_once(&mut sender, request()));
        let mut cx = std::task::Context::from_waker(Waker::noop());
        assert!(next.as_mut().poll(&mut cx).is_pending());
        drop(connection);
        assert!(tokio::time::timeout(Duration::from_secs(2), next)
            .await?
            .is_err());
        Ok(())
    }
}
