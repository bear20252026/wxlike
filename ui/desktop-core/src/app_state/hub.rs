//! 服务端切换：重建 HTTP 基址并清掉绑定旧服务器的持久化身份。
//!
//! 入站/出站/补发/重连全部由共享核心 `client_core::Session` 负责，本模块不再
//! 持有 QUIC 连接、桌面 outbox 泵或接收泵。

use super::*;

impl AppState {
    /// 切换服务端。**origin 变了就丢弃旧凭据**：token 是某个服务器签发的，
    /// 带到另一台服务器既无效、又可能被对方记录/重放。返回是否真的换过。
    pub fn set_server(&self, base_url: &str) -> bool {
        let next = base_url.trim_end_matches('/');
        let changed = {
            let http = self.http();
            http.base.trim_end_matches('/') != next
        };
        if !changed {
            return false;
        }
        *self.http() = Arc::new(wxlike_client_native::HttpTransport::new(next));
        // 旧 Session 的端口绑定旧传输；切服务器后丢弃会话句柄，让重连用新传输重开。
        *self
            .client_core
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.client_core_started.store(false, Ordering::SeqCst);
        *self
            .client_core_ready
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.clear_persisted_identity();
        true
    }
}
