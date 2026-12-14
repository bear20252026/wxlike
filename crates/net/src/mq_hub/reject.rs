//! 入站帧被**显式拒绝**的类型化原因（与「静默丢弃 / 真正 no-op」区分）。
//!
//! 风控节流、内容审核拒绝、关系/群策略拒绝、非群成员都是可向发送方解释的
//! 失败，不能再折叠成 `Ok(None)` 让 HTTP 回 `200 accepted:true` 却不落库。
//! 拒绝经 [`InboundRejected`] 以 `anyhow::Error` 传播到 `HubHandle::submit`，
//! HTTP 控制面用 `downcast_ref` 取回 [`RejectKind`] 映射状态码；`detail` 只用于
//! 日志/响应消息，分支判定只看本枚举，不许用字符串旁路。

/// 一帧在 hub 入站路径被明确拒绝的类别（类型化，供 HTTP 控制面映射状态码）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectKind {
    /// 发送节流（Send 窗口超限）：可退避重试，HTTP 429。
    RateLimited { retry_after_ms: u64 },
    /// 内容审核 / 风控硬拒绝：HTTP 403。
    Moderation,
    /// 关系或群策略拒绝（禁言、拉黑、陌生人门）：HTTP 403。
    PolicyDenied,
    /// 非群成员：HTTP 403（HTTP 入口已先鉴权，这里是纵深防御）。
    NotMember,
}

/// 一帧在 hub 入站路径被明确拒绝；经 `anyhow::Error` 传播到
/// `HubHandle::submit`，HTTP 层用 `downcast_ref` 取回类别。
#[derive(Debug, Clone)]
pub struct InboundRejected {
    pub kind: RejectKind,
    pub detail: String,
}

impl InboundRejected {
    /// 仅 mq_hub 模块树内构造（guards 闸门）；外部经 `downcast_ref` 只读。
    pub(super) fn new(kind: RejectKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for InboundRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            RejectKind::RateLimited { retry_after_ms } => {
                write!(f, "send rate limited, retry after {retry_after_ms}ms")
            }
            RejectKind::Moderation => write!(f, "send rejected: {}", self.detail),
            RejectKind::PolicyDenied => write!(f, "send policy denied: {}", self.detail),
            RejectKind::NotMember => write!(f, "not a group member: {}", self.detail),
        }
    }
}

impl std::error::Error for InboundRejected {}
