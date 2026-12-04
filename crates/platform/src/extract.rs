//! 请求体提取器——实现在 `wxlike-api`，这里只保留路径。
//!
//! 为什么保留这个模块而不是让调用方直接 `use wxlike_api::ApiJson`：
//! `admin` / `server` 有十几处 `use wxlike_platform::extract::ApiJson;`，
//! 为了搬一个类型去改十几行 import 是无谓的 churn。更重要的是——
//! **形状只有一个定义**（在 `wxlike-api`），这里没有第二份实现，
//! 所以不会出现"平台收 JSON、视频收纯文本"那种漂移。

pub use wxlike_api::{ApiJson, ApiResult};

use std::net::SocketAddr;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;

/// 可选的 TCP 对端地址提取器。
///
/// `axum::extract::ConnectInfo<T>` 在缺失时会直接 500，而测试里用
/// `Router::oneshot` 调用根本没有 connect info。这里自己包一层：有就取，
/// 没有就是 `None`（调用方退化为按账号名计数 / 留空 IP 维度）。
///
/// platform 的注册/登录与 admin 后台登录共用这一份实现，避免两个 crate
/// 各写一遍 `FromRequestParts` 而产生行为漂移。
pub struct PeerAddr(pub Option<SocketAddr>);

impl<S: Send + Sync> FromRequestParts<S> for PeerAddr {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> std::result::Result<Self, Self::Rejection> {
        Ok(Self(
            parts
                .extensions
                .get::<axum::extract::ConnectInfo<SocketAddr>>()
                .map(|c| c.0),
        ))
    }
}
