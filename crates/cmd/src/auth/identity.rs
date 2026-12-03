//! 身份声明与上下文：audience 常量、脱敏 [`Secret`]、令牌 [`Claims`] /
//! [`Delegation`] 与校验后的 [`ActorContext`]。
//!
//! 从原 `auth.rs` 按"身份与声明"职责原样搬来；audience 取值与脱敏行为不变。

use super::*;

/// 令牌受众：与 `contracts/domains/identity/contract.json`（identity-v1）的
/// `audience` 枚举一字不差——`user` / `admin`。
///
/// 这里**不**自造 `wxlike-mcp` 这种受众值：受众是签发方的枚举，
/// 消费方另立一个值，等于把"谁签的"这条线索切断。MCP 防透传靠的是
/// "audience 合法 + 会话绑定 + scope 收窄"三件套，不是靠改名。
pub const AUDIENCE_USER: &str = "user";
/// 管理员受众：签发方给后台会话的值。普通 agent 拿到它也不代表能调管理动作，
/// 还要看 `roles` 是否含 `admin`（见 [`ActorContext::is_admin`]）。
pub const AUDIENCE_ADMIN: &str = "admin";

/// 会打印但**不泄露内容**的字符串（令牌、密钥、口令）。
///
/// 只实现 `Debug`/`Display` 的脱敏形态；取值必须显式 [`Secret::expose`]，
/// 这样"顺手 `{:?}` 一下"不会把 token 写进日志或错误消息。
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    /// 显式取明文。调用点应当只有"构造 HTTP 头"这一处。
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// 指纹：前 6 位 + 长度。足够在日志里对齐"是不是同一把令牌"，不可反推。
    pub fn fingerprint(&self) -> String {
        let head: String = self.0.chars().take(6).collect();
        format!("{head}…({} chars)", self.0.chars().count())
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secret({})", self.fingerprint())
    }
}

impl std::fmt::Display for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.fingerprint())
    }
}
/// 令牌声明（由服务端签发；签名由宿主校验，本层只做语义校验）。
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Claims {
    pub sub: String,
    pub sid: String,
    pub aud: String,
    #[serde(default)]
    pub scope: String,
    pub exp: i64,
    #[serde(default)]
    pub nbf: i64,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub deleg: Option<Delegation>,
}

/// 代理声明：`actor` 是谁在代表用户，`scope` 是**它自己**被授予的范围。
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Delegation {
    pub actor: String,
    #[serde(default)]
    pub scope: String,
    pub exp: i64,
}

/// 校验通过后的身份上下文：后续每个请求都带着它做资源判定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActorContext {
    pub actor: String,
    pub session_id: String,
    pub scopes: ScopeSet,
    pub roles: Vec<String>,
    pub expires_at: i64,
    /// 代表谁在操作（代理链上的人）；直接登录时为 `None`。
    pub on_behalf_of: Option<String>,
}

impl ActorContext {
    pub fn is_admin(&self) -> bool {
        self.roles.iter().any(|r| r == "admin")
    }

    /// 给人看的一行摘要（**不含 token**）。
    pub fn summary(&self) -> String {
        format!(
            "actor={} session={} scopes=[{}] roles=[{}] exp={}{}",
            self.actor,
            self.session_id,
            self.scopes
                .entries()
                .iter()
                .map(Scope::as_token)
                .collect::<Vec<_>>()
                .join(" "),
            self.roles.join(","),
            self.expires_at,
            match &self.on_behalf_of {
                Some(u) => format!(" on_behalf_of={u}"),
                None => String::new(),
            }
        )
    }
}
