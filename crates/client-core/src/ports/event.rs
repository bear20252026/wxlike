//! 线上信封 → 规范事件类型的唯一映射。
//!
//! 原生侧用 `wxlike_core::Envelope`，浏览器侧用 `client-web::wire::Envelope`
//! 镜像；两边字段形状相同，但类型不同。把映射规则放在这里，避免一边加了
//! `typing`、另一边漏掉（浏览器曾经就是这样丢掉输入中状态）。

use wxlike_types::EventKind;

/// 映射只需要的最小信封视图。
pub trait EnvelopeShape {
    /// 是否携带 `Read` 回执。
    fn is_read_receipt(&self) -> bool;
    /// 是否是撤回消息。
    fn is_recall(&self) -> bool;
    /// `Custom` 消息的 kind；非 Custom 返回 `None`。
    fn custom_kind(&self) -> Option<&str>;
}

/// 事件类型映射：已读回执优先，其次撤回，再按 `Custom.kind` 分流。
#[must_use]
pub fn event_kind_for<E: EnvelopeShape + ?Sized>(env: &E) -> EventKind {
    if env.is_read_receipt() {
        return EventKind::ReadReceipt;
    }
    if env.is_recall() {
        return EventKind::MessageRecalled;
    }
    match env.custom_kind() {
        Some(kind) if kind.starts_with("call.") => EventKind::CallSignal,
        Some("typing") => EventKind::Typing,
        Some("presence") => EventKind::Presence,
        Some("member.changed") => EventKind::MemberChanged,
        _ => EventKind::MessageNew,
    }
}

/// 为原生/浏览器的 Envelope 镜像生成同一份 `EnvelopeShape` 实现。
///
/// 两侧类型不同（一个来自 `wxlike-core`，一个来自浏览器 wire 镜像），但字段
/// 形状相同；用宏生成实现，避免两份手写 match 再次漂移。
#[macro_export]
macro_rules! impl_envelope_shape {
    ($ty:ty, $receipt:ident, $body:ident) => {
        impl $crate::ports::EnvelopeShape for $ty {
            fn is_read_receipt(&self) -> bool {
                matches!(&self.receipt, Some($receipt::Read { .. }))
            }

            fn is_recall(&self) -> bool {
                matches!(&self.body, $body::Recall { .. })
            }

            fn custom_kind(&self) -> Option<&str> {
                match &self.body {
                    $body::Custom { kind, .. } => Some(kind.as_str()),
                    _ => None,
                }
            }
        }
    };
}
