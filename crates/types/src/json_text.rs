//! Serde 适配器：`serde_json::Value` 在非自描述二进制帧（bincode）里以 JSON 文本承载。
//!
//! bincode 不能直接编码 `serde_json::Value`（不支持 `deserialize_any`），
//! 因此把 payload 序列化成 JSON 字符串再放进定长位置字段。这里是**唯一实现**：
//! #685 起服务端与 wasm 浏览器共用的 `wxlike-wire`（`wxlike_wire::json_bytes`，
//! `wxlike-core::types::json_bytes` 再 re-export）委托到这里，避免两条 wire 侧
//! 各抄一份序列化/反序列化逻辑后漂移。
//!
//! 该模块只依赖 `serde` / `serde_json`，保持 `wxlike-types` 的叶子契约层定位
//! （不碰网络、数据库或服务端框架），因此 wasm 客户端也能直接复用。

use serde::{de, Deserialize, Deserializer, Serializer};
use serde_json::Value;

/// 把 [`Value`] 序列化为紧凑 JSON 文本字符串。
pub fn serialize<S>(value: &Value, serializer: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    serializer.serialize_str(&value.to_string())
}

/// 把 JSON 文本字符串反序列化回 [`Value`]。
pub fn deserialize<'de, D>(deserializer: D) -> Result<Value, D::Error>
where
    D: Deserializer<'de>,
{
    let text = String::deserialize(deserializer)?;
    serde_json::from_str(&text).map_err(de::Error::custom)
}
