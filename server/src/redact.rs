//! Q-27 / IR-090：服务端日志脱敏模块。
//!
//! 脱敏规则的**唯一实现点**已收敛到 `wxlike_core::redact::redact_value`，
//! 桌面壳 `ui/src-tauri/src/core_bridge/redact.rs` 共用同一份权威实现，避免两端
//! 各抄一份谓词/掩码器。本模块仅保留 `crate::redact::redact_value` 这一服务端
//! 调用路径的再导出，现有 `tracing` 调用点无需改动。
//!
//! 脱敏只作用于日志输出，不改变任何业务数据；禁止在各调用点手写 `replace`。

pub(crate) use wxlike_core::redact::redact_value;

#[cfg(test)]
mod tests {
    use super::*;

    /// 接线冒烟：服务端 `crate::redact::redact_value` 确实指向 core 权威实现。
    #[test]
    fn reexport_masks_phone() {
        assert_eq!(redact_value("13812345678"), "138****5678");
        assert_eq!(redact_value("alice@example.com"), "a***@e***.com");
    }
}
