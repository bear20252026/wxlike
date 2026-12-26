mod part0;
mod part1;
mod part2;
mod part3;

pub(crate) use part0::*;
pub(crate) use part1::*;
pub(crate) use part2::*;
pub(crate) use part3::*;

// core_bridge/mod.rs 以 `pub use messaging::{...}` 对外暴露的公共 API，
// 需在本模块以 `pub` 再导出（part1 内定义为 `pub fn`/`pub enum`）。
pub use part1::{
    decide_http_idem_replay, messaging_effective_key, messaging_quic_fallback_msg_id,
    messaging_request_idempotency_key, messaging_send_rich_wire_body, messaging_send_wire_body,
    HttpIdemReplayDecision,
};
