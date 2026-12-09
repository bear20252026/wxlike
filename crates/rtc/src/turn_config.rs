//! G09-03 TURN 配置注入接口（fail-closed，无凭据不假装有 TURN）。
//!
//! [`crate::turn_auth`] 已实现 coturn REST 短凭据的 HMAC 签发与校验；本模块补
//! "服务器地址与共享 secret 从哪注入"的配置端口：
//!
//! * [`TurnConfigSource`]：配置来源（环境变量/宿主配置/远程下发）；
//! * [`EnvTurnConfigSource`]：从 `WXLIKE_TURN_URL` / `WXLIKE_TURN_SECRET` 读取，
//!   缺失即 [`TurnConfigError::NotConfigured`]，**不**生成空 urls 的假配置；
//! * [`TurnRelayPort`] / [`TurnRelay`]：按用户/设备签发短期 ICE 凭据；未配置时
//!   所有签发都返回 `NotConfigured`，ICE 层不得在没有 TURN 时声称具备中继能力。
//!
//! 注意：TURN 凭据（本模块）与媒体令牌（[`crate::token`]）是两套东西，前者约束
//! 中继网络资源，后者约束房间发布/订阅。

use serde::{Deserialize, Serialize};

use crate::turn_auth::{
    issue, TurnAuthError, TurnCredentials, DEFAULT_TTL_SECS, MIN_TURN_SECRET_LEN,
};

/// 注入的 TURN 配置。`configured=false` 时不应被用于签发。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnConfig {
    /// 一个或多个 TURN/STUN URL（`turn:host:3478?transport=udp` 等）。
    pub urls: Vec<String>,
    /// coturn `use-auth-secret` 共享密钥（仅用于服务端签发，不进前端）。
    pub shared_secret: String,
    pub ttl_secs: u64,
    pub configured: bool,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TurnConfigError {
    #[error("TURN 未配置：{0}")]
    NotConfigured(String),
    #[error("TURN 配置无效：{0}")]
    Invalid(String),
    #[error("TURN 凭据签发失败：{0}")]
    Auth(#[from] TurnAuthError),
}

/// TURN 配置来源端口。
pub trait TurnConfigSource: Send + Sync {
    fn load(&self) -> Result<TurnConfig, TurnConfigError>;
}

/// 环境变量配置来源。
#[derive(Debug, Default)]
pub struct EnvTurnConfigSource;

impl EnvTurnConfigSource {
    pub const URL_ENV: &'static str = "WXLIKE_TURN_URL";
    pub const SECRET_ENV: &'static str = "WXLIKE_TURN_SECRET";
    pub const TTL_ENV: &'static str = "WXLIKE_TURN_TTL_SECS";
}

impl TurnConfigSource for EnvTurnConfigSource {
    fn load(&self) -> Result<TurnConfig, TurnConfigError> {
        let urls: Vec<String> = std::env::var(Self::URL_ENV)
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let secret = std::env::var(Self::SECRET_ENV).unwrap_or_default();
        if urls.is_empty() || secret.trim().is_empty() {
            return Err(TurnConfigError::NotConfigured(format!(
                "未设置 {}/{}（或为空）；TURN 凭据注入前，ICE 不得声称具备 TURN 中继",
                Self::URL_ENV,
                Self::SECRET_ENV
            )));
        }
        if secret.len() < MIN_TURN_SECRET_LEN {
            return Err(TurnConfigError::Invalid(format!(
                "{} 长度不足（至少 {MIN_TURN_SECRET_LEN} 字节）",
                Self::SECRET_ENV
            )));
        }
        let ttl_secs = match std::env::var(Self::TTL_ENV) {
            Ok(raw) => raw
                .parse::<u64>()
                .map_err(|_| TurnConfigError::Invalid(format!("{} 不是正整数", Self::TTL_ENV)))?,
            Err(_) => DEFAULT_TTL_SECS,
        };
        Ok(TurnConfig {
            urls,
            shared_secret: secret,
            ttl_secs,
            configured: true,
        })
    }
}

/// 下发给 ICE 层的单个 TURN 服务器描述（含短期凭据）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnIceServer {
    pub urls: Vec<String>,
    pub username: String,
    pub credential: String,
}

/// TURN 中继端口：按用户/设备签发短期凭据。
pub trait TurnRelayPort: Send + Sync {
    /// 返回可直接喂给 ICE 的服务器列表；未配置/签发失败都返回 Err，不返回空列表冒充可用。
    fn ice_servers(
        &self,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<Vec<TurnIceServer>, TurnConfigError>;

    /// 仅签发凭据（不含 urls），供需要自行组装 ICE 配置的调用方。
    fn credentials(
        &self,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<TurnCredentials, TurnConfigError>;

    /// 当前是否已配置可用 TURN。
    fn is_configured(&self) -> bool;
}

/// 基于 [`TurnConfig`] 的中继实现；`None` 配置时 fail-closed。
#[derive(Debug, Default)]
pub struct TurnRelay {
    config: Option<TurnConfig>,
}

impl TurnRelay {
    pub fn new(config: TurnConfig) -> Self {
        Self {
            config: Some(config),
        }
    }

    /// 从环境变量加载；未配置时返回一个"未配置中继"（调用方仍可调用，得到明确错误）。
    pub fn from_env() -> Self {
        match EnvTurnConfigSource.load() {
            Ok(cfg) => Self::new(cfg),
            Err(_) => Self::unconfigured(),
        }
    }

    pub fn unconfigured() -> Self {
        Self { config: None }
    }

    fn require_config(&self) -> Result<&TurnConfig, TurnConfigError> {
        self.config.as_ref().ok_or_else(|| {
            TurnConfigError::NotConfigured(
                "TURN 服务器/共享密钥未注入（WXLIKE_TURN_URL/WXLIKE_TURN_SECRET 缺失）；\
                 跨网络通话在 TURN 就绪前不得宣称可中继"
                    .to_string(),
            )
        })
    }
}

impl TurnRelayPort for TurnRelay {
    fn ice_servers(
        &self,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<Vec<TurnIceServer>, TurnConfigError> {
        let cfg = self.require_config()?;
        let creds = issue(
            cfg.shared_secret.as_bytes(),
            user,
            device,
            now_ms,
            cfg.ttl_secs,
        )?;
        Ok(vec![TurnIceServer {
            urls: cfg.urls.clone(),
            username: creds.username,
            credential: creds.password,
        }])
    }

    fn credentials(
        &self,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<TurnCredentials, TurnConfigError> {
        let cfg = self.require_config()?;
        Ok(issue(
            cfg.shared_secret.as_bytes(),
            user,
            device,
            now_ms,
            cfg.ttl_secs,
        )?)
    }

    fn is_configured(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|c| c.configured && !c.urls.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconfigured_relay_fails_closed() {
        let relay = TurnRelay::unconfigured();
        assert!(!relay.is_configured());
        assert!(matches!(
            relay.ice_servers("u", "d", 0),
            Err(TurnConfigError::NotConfigured(_))
        ));
        assert!(matches!(
            relay.credentials("u", "d", 0),
            Err(TurnConfigError::NotConfigured(_))
        ));
    }

    #[test]
    fn configured_relay_issues_credentials() {
        let cfg = TurnConfig {
            urls: vec!["turn:127.0.0.1:3478".into()],
            shared_secret: "0123456789abcdef".into(),
            ttl_secs: 3600,
            configured: true,
        };
        let relay = TurnRelay::new(cfg);
        assert!(relay.is_configured());
        let servers = relay
            .ice_servers("alice", "dev1", 1_700_000_000_000)
            .unwrap();
        assert_eq!(servers[0].urls, vec!["turn:127.0.0.1:3478"]);
        assert!(servers[0].username.contains("alice"));
        assert!(!servers[0].credential.is_empty());
    }
}
