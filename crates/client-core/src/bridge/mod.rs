//! 壳桥契约层：请求/响应信封、桥内错误模型与参数校验纯函数。
//!
//! 该模块不持有任何平台状态或 HTTP 客户端，桌面/Web/移动壳共用同一份形状与错误码映射。

pub mod envelope;
pub mod error;
pub mod message;
pub mod params;

pub use envelope::{CoreError, CoreReply, CoreRequest};
pub use error::{BridgeError, BRIDGE_ERROR_CODE_META};
pub use message::{
    burn_key, conv_flags_key, conv_kind, conversation_matches_query, iso_ms, local_delete_key,
    messaging_effective_key, messaging_request_idempotency_key, messaging_send_rich_wire_body,
    messaging_send_wire_body, peer_of, recipients_of, retention_key, unread_mark_key, url_encode,
    CHAT_DELETE_RECOVER_WINDOW_MS, CHAT_SECRET_DEFAULT_TTL_MS, CHAT_SECRET_MAX_TTL_MS,
};
pub use params::{
    action_surface_params, field_i64, field_str, malformed, missing_param, need_array, need_bool,
    need_i64, need_opt_i64, need_str, opt_bool_param, opt_str, param_amount, param_i64,
    param_path_id, param_str, param_str_or_empty, string_array_param, PATH_ID_MAX,
};
