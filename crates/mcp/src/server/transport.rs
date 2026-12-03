//! 一帧进一帧出的 rmcp transport：Server 与会话循环之间的内存通道。

use super::*;

/// 一帧进、一帧出的 transport：`Server` 把帧塞进来，rmcp 的会话循环把回包递出去。
///
/// 刻意**不用** rmcp 自带的 transport：stdio 的读写留在 `transport.rs`（那样
/// "有人把日志 println 到 stdout"仍然只有真进程能发现），而远程 transport
/// 需要 G15-02 的会话授权，feature 层面也一个都没开。
pub(super) struct FrameTransport {
    pub(super) incoming: mpsc::UnboundedReceiver<ClientJsonRpcMessage>,
    pub(super) outgoing: mpsc::UnboundedSender<ServerJsonRpcMessage>,
}

impl RmcpTransport<RoleServer> for FrameTransport {
    type Error = mpsc::error::SendError<ServerJsonRpcMessage>;

    fn send(
        &mut self,
        item: ServerJsonRpcMessage,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        let tx = self.outgoing.clone();
        async move { tx.send(item) }
    }

    async fn receive(&mut self) -> Option<ClientJsonRpcMessage> {
        self.incoming.recv().await
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.incoming.close();
        Ok(())
    }
}

