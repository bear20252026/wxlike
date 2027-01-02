//! 线上信封 → 规范事件类型的唯一映射。
//!
//! #685 起原生与浏览器共用 `wxlike_wire::Envelope`（`wxlike_core::Envelope`
//! 只是它的 re-export）。`EnvelopeShape` 是映射所需的最小视图；宿主 crate 因孤儿
//! 规则用本地只读适配器实现它（见 `client-native` 的 `NativeEnvelope` 与
//! `client-web` 的 `WebEnvelope`），映射规则仍只有 `event_kind_for` 一份。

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
        Some(kind) if kind.starts_with("call.") || kind == "rtc-signal" => EventKind::CallSignal,
        Some("typing") => EventKind::Typing,
        Some("presence") => EventKind::Presence,
        Some("member.changed") => EventKind::MemberChanged,
        _ => EventKind::MessageNew,
    }
}

/// 为字段形状相同的本地信封类型生成 `EnvelopeShape` 实现。
///
/// 宿主 crate 不能直接为外部 `wxlike_wire::Envelope` 实现本 trait（孤儿规则），
/// 通常先包一层本地 newtype 再用本宏转发字段；避免多份手写 match 漂移。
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Shape {
        receipt: bool,
        recall: bool,
        custom: Option<&'static str>,
    }

    impl EnvelopeShape for Shape {
        fn is_read_receipt(&self) -> bool {
            self.receipt
        }
        fn is_recall(&self) -> bool {
            self.recall
        }
        fn custom_kind(&self) -> Option<&str> {
            self.custom
        }
    }

    fn custom(kind: &'static str) -> Shape {
        Shape {
            receipt: false,
            recall: false,
            custom: Some(kind),
        }
    }

    #[test]
    fn rtc_signal_custom_kind_maps_to_call_signal() {
        assert_eq!(event_kind_for(&custom("rtc-signal")), EventKind::CallSignal);
        assert_eq!(
            event_kind_for(&custom("call.signal")),
            EventKind::CallSignal
        );
        assert_eq!(event_kind_for(&custom("typing")), EventKind::Typing);
        assert_eq!(event_kind_for(&custom("text")), EventKind::MessageNew);
    }
}
