//! WebSocket 客户端载重：一条二进制 WS 消息 = 一个 bincode `WireFrame`。
//!
//! 与 hub 的 WS 网关（`server/src/routes/ws.rs`）和浏览器侧约定一致：
//! 只收发 Binary 帧；文本帧视为协议错误。

use anyhow::Context as _;
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use wxlike_wire::WireFrame;

/// 原生 WebSocket 流（`ws://` 明文；TLS 由部署层反向代理终结）。
pub type WsStream = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// 把 HTTP(S) 服务基址转成 WebSocket URL。
///
/// `http://host:port` → `ws://host:port/ws`；`https://` → `wss://`；
/// 已是 `ws://` / `wss://` 的基址原样保留再拼路径。
pub fn ws_url(base_url: &str, path: &str) -> anyhow::Result<String> {
    let trimmed = base_url.trim_end_matches('/');
    let origin = if let Some(rest) = trimmed.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        trimmed.to_string()
    } else {
        anyhow::bail!("unsupported base url scheme: {base_url}");
    };
    let path = path.trim_start_matches('/');
    if path.is_empty() {
        Ok(origin)
    } else {
        Ok(format!("{origin}/{path}"))
    }
}

/// 原生 WebSocket 客户端：一次连接上的帧收发。
pub struct WsClient {
    stream: WsStream,
}

impl WsClient {
    /// 建立 WebSocket 连接。
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        let (stream, _resp) = connect_async(url)
            .await
            .with_context(|| format!("ws connect {url}"))?;
        Ok(Self { stream })
    }

    /// 发送一个协议帧（Binary）。
    pub async fn send_frame(&mut self, frame: &WireFrame) -> anyhow::Result<()> {
        let bytes = frame.to_bytes()?;
        self.stream
            .send(Message::Binary(bytes.into()))
            .await
            .context("ws send")
    }

    /// 读取下一个协议帧（Binary）。跳过 WS 层 Ping/Pong；对 Ping 自动回 Pong。
    pub async fn read_frame(&mut self) -> anyhow::Result<WireFrame> {
        loop {
            let Some(msg) = self.stream.next().await else {
                anyhow::bail!("ws closed");
            };
            match msg.context("ws recv")? {
                Message::Binary(bytes) => return Ok(WireFrame::from_bytes(&bytes)?),
                Message::Text(text) => anyhow::bail!("unexpected text frame: {text:?}"),
                Message::Ping(payload) => {
                    self.stream
                        .send(Message::Pong(payload))
                        .await
                        .context("ws pong")?;
                }
                Message::Close(_) => anyhow::bail!("ws closed"),
                _ => continue,
            }
        }
    }

    /// 主动关闭连接（尽力而为）。
    pub async fn close(&mut self) {
        let _ = self.stream.close(None).await;
    }
}
