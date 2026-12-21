//! Feature-gated E2EE / 秘密聊天**纯策略内核**（issue #685 切片）。
//!
//! 本模块把三端共用、且必须在 wasm32 上可编译的安全策略收敛到 `wxlike-client-core`：
//!
//! 1. **对端身份钉扎**（[`PeerIdentityPin`]）：首次 pin、后续严格相等，空/畸形
//!    身份或不一致一律 fail-closed 拒绝且不覆盖旧钉扎；可序列化/恢复。
//! 2. **Megolm 群重放水位**（[`GroupReplayGuard`]）：`(group,sender,session)`
//!    精确去重、乱序窗口准入、超跨度拒绝、LRU 有界与快照恢复 fail-closed。
//! 3. **秘密会话状态与 TTL 策略**（[`parse_secret_state`] /
//!    [`configure_decision`] / [`is_message_expired`] / [`select_purge_ttls`]）：
//!    严格解析服务端 JSON（畸形即 `Err`，绝不回退默认值），configure 决策
//!    输出 cache/purge，TTL 过期只做纯判定，副作用由调用方执行。
//!
//! 边界：本模块**不**依赖 vodozemac / rusqlite / tokio / `std::time`，时间一律
//! 由调用方注入；Ol m/Megolm 加解密与本地库副作用仍分别留在 `wxlike-core` 与
//! 桌面宿主。默认特性（不启用 `e2ee`）不编译本模块，也不引入任何新原生依赖。
//!
//! 启用方式：`wxlike-client-core = { features = ["e2ee"] }`。

mod identity;
mod replay;
mod secret_state;

pub use identity::{
    validate_peer_identity, IdentityPinError, PeerIdentityPin, PEER_IDENTITY_MAX_LEN,
};
pub use replay::{
    GroupMessageKey, GroupRecentWindow, GroupReplayGuard, GroupWatermark, ReplayRestoreError,
    GROUP_REPLAY_SPAN, GROUP_REPLAY_WINDOW, GROUP_SEEN_CAP,
};
pub use secret_state::{
    configure_decision, is_message_expired, parse_secret_state, select_purge_ttls,
    SecretConfigureDecision, SecretState, SecretStateError,
};
