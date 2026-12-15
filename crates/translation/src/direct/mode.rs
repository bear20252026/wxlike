//! 客户端翻译模式（`local_direct` / `server_proxy` / `off`）。

use serde::{Deserialize, Serialize};

/// 客户端翻译模式。默认 [`TranslationMode::LocalDirect`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslationMode {
    /// 客户端进程内直连混元（默认链路）。
    LocalDirect,
    /// 经 WxLike 服务端代理（可选回退/企业模式）。
    ServerProxy,
    /// 关闭翻译。
    Off,
}

impl TranslationMode {
    /// 显式默认值：`local_direct`。
    pub const DEFAULT: Self = Self::LocalDirect;

    /// 解析模式字符串（大小写/常见别名不敏感）。未知值返回 `None`，由调用方决定默认。
    pub fn parse(input: &str) -> Option<Self> {
        let normalized = input.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "local_direct" | "local-direct" | "localdirect" | "local" | "direct" | "client" => {
                Some(Self::LocalDirect)
            }
            "server_proxy" | "server-proxy" | "serverproxy" | "server" | "proxy" | "cloud" => {
                Some(Self::ServerProxy)
            }
            "off" | "disabled" | "disable" | "none" | "0" | "false" | "no" => Some(Self::Off),
            _ => None,
        }
    }

    /// 稳定的线协议字符串（设置页/FFI/日志统一用它）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LocalDirect => "local_direct",
            Self::ServerProxy => "server_proxy",
            Self::Off => "off",
        }
    }

    /// 从环境变量 `WXLIKE_TRANSLATION_MODE` 读取；未设置或无法识别时回到默认 `local_direct`。
    ///
    /// 注意：服务端 `server/src/ai_mount.rs` 另用 `WXLIKE_TRANSLATION_PROVIDER=off` 控制
    /// **服务端装配**，与本客户端模式开关是两个层面；客户端默认直连不依赖服务端开关。
    pub fn from_env() -> Self {
        match std::env::var("WXLIKE_TRANSLATION_MODE") {
            Ok(raw) => Self::parse(&raw).unwrap_or(Self::DEFAULT),
            Err(_) => Self::DEFAULT,
        }
    }

    /// 是否启用翻译（`off` 为 false）。
    pub fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

impl Default for TranslationMode {
    fn default() -> Self {
        Self::DEFAULT
    }
}
