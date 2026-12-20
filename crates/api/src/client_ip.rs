//! 受信代理客户端 IP 提取（#680 PR-B）。
//!
//! 安全口径（与 `crates/platform` / `crates/admin` 既有布尔 `trust_proxy` 一致，
//! 但补上它们缺失的 **CIDR 白名单约束**）：
//!
//! * **默认不信任任何代理**：未显式 `trust_proxy=true` 时，`X-Forwarded-For`
//!   完全不读，来源 IP 一律取 TCP 对端（`ConnectInfo<SocketAddr>`）。
//! * 仅当显式开启 **且** TCP 对端命中受信代理 CIDR 时，才采信 XFF 的
//!   **最右侧非空段**——该段由紧邻的受信代理追加，客户端可伪造的最左段一律不看。
//! * 最右段解析失败 / 为空 / 无头时**回退 socket peer**，绝不向左再找一个
//!   可能被伪造的段；peer 缺失时返回 `None`（不伪造 `"local"` 之类的键）。
//!
//! 纯 std 实现（`std::net`），不引入新依赖；CIDR 同时支持 IPv4/IPv6。
//!
//! 接线：server 组合根把 [`TrustedProxyConfig`] 经 `axum::Extension` 注入全部路由，
//! 保留的公开登录/扫码 handler 用 [`TrustedClientIp`] 提取器消费。

use std::net::{IpAddr, SocketAddr};

use axum::extract::connect_info::ConnectInfo;
use axum::extract::FromRequestParts;
use axum::http::header::X_FORWARDED_FOR;
use axum::http::request::Parts;
use axum::http::HeaderMap;

/// 受信代理配置：`trust_proxy` 显式开关 + 受信代理 CIDR 白名单。
///
/// `Default` 即"关闭"：`trust_proxy=false`、CIDR 为空，此时 XFF 被忽略。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedProxyConfig {
    /// 是否显式开启代理信任。默认 `false`（fail-closed）。
    pub trust_proxy: bool,
    /// 受信代理 CIDR 列表（IPv4/IPv6）。仅当 socket peer 命中其中任一网段时，
    /// 才允许读取 XFF。
    pub trusted_cidrs: Vec<IpCidr>,
}

impl TrustedProxyConfig {
    /// 从逗号分隔的 CIDR 字符串列表构造配置；任一 CIDR 非法即返回错误，
    /// **不静默跳过**（静默放宽白名单等于把代理信任悄悄打开）。
    pub fn from_cidr_strings(
        trust_proxy: bool,
        raw_cidrs: &[String],
    ) -> Result<Self, ClientIpError> {
        let mut trusted_cidrs = Vec::with_capacity(raw_cidrs.len());
        for raw in raw_cidrs {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            trusted_cidrs.push(IpCidr::parse(trimmed).map_err(|source| {
                ClientIpError::InvalidCidr {
                    value: trimmed.to_string(),
                    reason: source.to_string(),
                }
            })?);
        }
        Ok(Self {
            trust_proxy,
            trusted_cidrs,
        })
    }

    /// peer 是否为受信代理：开关打开且命中任一 CIDR。
    pub fn is_trusted_peer(&self, peer: IpAddr) -> bool {
        self.trust_proxy && self.trusted_cidrs.iter().any(|cidr| cidr.contains(peer))
    }
}

/// 纯 std 的 IPv4/IPv6 CIDR（含裸 IP，按主机路由 /32、/128 处理）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IpCidr {
    network: IpAddr,
    prefix: u8,
}

impl IpCidr {
    /// 解析 `10.0.0.0/8`、`2001:db8::/32` 或裸 `127.0.0.1`。
    pub fn parse(raw: &str) -> Result<Self, ClientIpError> {
        let (addr_part, prefix_part) = match raw.rsplit_once('/') {
            Some((addr, prefix)) => (addr, Some(prefix)),
            None => (raw, None),
        };
        let network: IpAddr = addr_part
            .parse()
            .map_err(|_| ClientIpError::InvalidCidrLiteral(addr_part.to_string()))?;
        let prefix = match prefix_part {
            Some(p) => p
                .parse::<u8>()
                .map_err(|_| ClientIpError::InvalidPrefix(p.to_string()))?,
            None => match network {
                IpAddr::V4(_) => 32,
                IpAddr::V6(_) => 128,
            },
        };
        let max_prefix = match network {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };
        if prefix > max_prefix {
            return Err(ClientIpError::InvalidPrefix(format!(
                "{prefix} > {max_prefix}"
            )));
        }
        Ok(Self { network, prefix })
    }

    /// `ip` 是否落在本网段内（同族比较；IPv4 与 IPv6 不互通）。
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, ip) {
            (IpAddr::V4(net), IpAddr::V4(addr)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - u32::from(self.prefix))
                };
                (u32::from(net) & mask) == (u32::from(addr) & mask)
            }
            (IpAddr::V6(net), IpAddr::V6(addr)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - u32::from(self.prefix))
                };
                (u128::from(net) & mask) == (u128::from(addr) & mask)
            }
            _ => false,
        }
    }
}

/// 配置构造错误：只描述配置问题，不涉及任何请求密钥。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientIpError {
    /// CIDR 字符串本身无法解析为 IP/前缀（`reason` 为内层解析错误的文本，
    /// 扁平存放以避免枚举按值递归导致无限大小）。
    InvalidCidr { value: String, reason: String },
    /// IP 字面量非法。
    InvalidCidrLiteral(String),
    /// 前缀长度非法或超出地址族范围。
    InvalidPrefix(String),
}

impl std::fmt::Display for ClientIpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientIpError::InvalidCidr { value, reason } => {
                write!(f, "非法 CIDR `{value}`: {reason}")
            }
            ClientIpError::InvalidCidrLiteral(value) => {
                write!(f, "CIDR 中的 IP 字面量非法: `{value}`")
            }
            ClientIpError::InvalidPrefix(prefix) => {
                write!(f, "CIDR 前缀长度非法: `{prefix}`")
            }
        }
    }
}

impl std::error::Error for ClientIpError {}

/// 从请求中解析出的真实客户端 IP 提取器。
///
/// 读取顺序：
/// 1. `parts.extensions` 中的 [`ConnectInfo<SocketAddr>`]（由
///    `into_make_service_with_connect_info` 注入，测试可手动 `.extension(...)`）；
/// 2. `parts.extensions` 中的 [`TrustedProxyConfig`]（由 `axum::Extension` 层注入；
///    缺失时按"未显式配置 = 不信任代理"处理）；
/// 3. 交给纯函数 [`resolve_client_ip`] 判定。
///
/// 该提取器**永不拒绝请求**（解析失败一律回退 peer 或 `None`），因此
/// `Rejection` 取 `Response` 仅为满足 trait 约束。
#[derive(Debug, Clone, Copy)]
pub struct TrustedClientIp(pub Option<IpAddr>);

impl<S> FromRequestParts<S> for TrustedClientIp
where
    S: Send + Sync,
{
    type Rejection = axum::response::Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|connect| connect.0);
        // axum 的 `Extension<T>` 层把内层 `T` 直接插入 extensions（不是包一层
        // `Extension<T>`），故这里按 `TrustedProxyConfig` 本体读取。
        let config = parts
            .extensions
            .get::<TrustedProxyConfig>()
            .cloned()
            .unwrap_or_default();
        Ok(TrustedClientIp(resolve_client_ip(
            peer,
            &parts.headers,
            &config,
        )))
    }
}

/// 纯函数：按受信代理配置解析客户端 IP。
///
/// * `trust_proxy == false`（默认）：直接返回 socket peer 的 IP，**忽略 XFF**；
/// * `trust_proxy == true` 但 peer 缺失：返回 `None`；
/// * `trust_proxy == true` 且 peer 不在受信 CIDR：返回 peer IP，**忽略 XFF**；
/// * 命中受信 CIDR：取 `x-forwarded-for` **最右侧非空段**解析为 IP；
///   无头 / 无有效段 / 该段解析失败时回退 peer IP（不向左继续找）。
pub fn resolve_client_ip(
    peer: Option<SocketAddr>,
    headers: &HeaderMap,
    config: &TrustedProxyConfig,
) -> Option<IpAddr> {
    let peer_ip = peer.map(|addr| addr.ip());

    // 未显式开启代理信任：XFF 一律不读。
    if !config.trust_proxy {
        return peer_ip;
    }

    let Some(peer_addr) = peer else {
        return None;
    };

    // 开启了但紧邻对端不在白名单：XFF 不可信，仍取 socket peer。
    if !config.is_trusted_peer(peer_addr.ip()) {
        return Some(peer_addr.ip());
    }

    // 命中受信代理：只锚定最右非空段（受信代理追加的真实客户端）。
    if let Some(xff) = headers
        .get(X_FORWARDED_FOR)
        .and_then(|value| value.to_str().ok())
    {
        if let Some(last) = xff
            .split(',')
            .map(str::trim)
            .rfind(|segment| !segment.is_empty())
        {
            if let Ok(ip) = last.parse::<IpAddr>() {
                return Some(ip);
            }
        }
    }

    // 无头 / 空白链 / 最右段非法：回退 peer，绝不向左找可伪造段。
    Some(peer_addr.ip())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::FromRequestParts;
    use axum::http::Request;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (k, v) in pairs {
            map.insert(
                axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                axum::http::HeaderValue::from_str(v).unwrap(),
            );
        }
        map
    }

    fn peer(ip: &str) -> Option<SocketAddr> {
        Some(format!("{ip}:54321").parse().unwrap())
    }

    fn config(trust: bool, cidrs: &[&str]) -> TrustedProxyConfig {
        let raw: Vec<String> = cidrs.iter().map(|s| (*s).to_string()).collect();
        TrustedProxyConfig::from_cidr_strings(trust, &raw).unwrap()
    }

    #[test]
    fn trust_off_ignores_forged_xff() {
        let cfg = TrustedProxyConfig::default();
        let h = headers(&[("x-forwarded-for", "203.0.113.9")]);
        assert_eq!(
            resolve_client_ip(peer("10.0.0.1"), &h, &cfg),
            Some("10.0.0.1".parse().unwrap())
        );
    }

    #[test]
    fn trust_on_but_peer_outside_cidr_ignores_forged_xff() {
        let cfg = config(true, &["10.0.0.0/8"]);
        let h = headers(&[("x-forwarded-for", "203.0.113.9")]);
        // 192.168.1.1 不在 10/8：伪造 XFF 被忽略，回退 peer。
        assert_eq!(
            resolve_client_ip(peer("192.168.1.1"), &h, &cfg),
            Some("192.168.1.1".parse().unwrap())
        );
    }

    #[test]
    fn trusted_peer_takes_rightmost_nonempty_segment() {
        let cfg = config(true, &["10.0.0.0/8"]);
        let h = headers(&[("x-forwarded-for", "1.1.1.1, 2.2.2.2, 3.3.3.3")]);
        assert_eq!(
            resolve_client_ip(peer("10.1.2.3"), &h, &cfg),
            Some("3.3.3.3".parse().unwrap())
        );
    }

    #[test]
    fn rightmost_invalid_segment_falls_back_to_peer() {
        let cfg = config(true, &["10.0.0.0/8"]);
        let h = headers(&[("x-forwarded-for", "1.1.1.1, not-an-ip")]);
        assert_eq!(
            resolve_client_ip(peer("10.1.2.3"), &h, &cfg),
            Some("10.1.2.3".parse().unwrap())
        );
    }

    #[test]
    fn rightmost_ipv6_segment_is_parsed() {
        let cfg = config(true, &["10.0.0.0/8"]);
        let h = headers(&[("x-forwarded-for", "2001:db8::1")]);
        assert_eq!(
            resolve_client_ip(peer("10.1.2.3"), &h, &cfg),
            Some("2001:db8::1".parse().unwrap())
        );
    }

    #[test]
    fn blank_xff_chain_falls_back_to_peer() {
        let cfg = config(true, &["10.0.0.0/8"]);
        let h = headers(&[("x-forwarded-for", "  ,  ")]);
        assert_eq!(
            resolve_client_ip(peer("10.1.2.3"), &h, &cfg),
            Some("10.1.2.3".parse().unwrap())
        );
    }

    #[test]
    fn missing_xff_falls_back_to_peer() {
        let cfg = config(true, &["10.0.0.0/8"]);
        let h = HeaderMap::new();
        assert_eq!(
            resolve_client_ip(peer("10.1.2.3"), &h, &cfg),
            Some("10.1.2.3".parse().unwrap())
        );
    }

    #[test]
    fn no_peer_returns_none_even_when_trusted() {
        let cfg = config(true, &["0.0.0.0/0", "::/0"]);
        let h = headers(&[("x-forwarded-for", "203.0.113.9")]);
        assert_eq!(resolve_client_ip(None, &h, &cfg), None);
    }

    #[test]
    fn trust_on_with_empty_cidrs_never_matches() {
        let cfg = config(true, &[]);
        let h = headers(&[("x-forwarded-for", "203.0.113.9")]);
        assert_eq!(
            resolve_client_ip(peer("10.1.2.3"), &h, &cfg),
            Some("10.1.2.3".parse().unwrap())
        );
    }

    #[test]
    fn cidr_parses_v4_v6_and_bare_ip() {
        assert!(IpCidr::parse("10.0.0.0/8").is_ok());
        assert!(IpCidr::parse("2001:db8::/32").is_ok());
        assert!(IpCidr::parse("127.0.0.1").is_ok());
        assert!(IpCidr::parse("10.0.0.0/33").is_err());
        assert!(IpCidr::parse("not-a-cidr").is_err());
        assert!(IpCidr::parse("10.0.0.0/8")
            .unwrap()
            .contains("10.255.255.255".parse().unwrap()));
        assert!(!IpCidr::parse("10.0.0.0/8")
            .unwrap()
            .contains("11.0.0.1".parse().unwrap()));
        assert!(IpCidr::parse("2001:db8::/32")
            .unwrap()
            .contains("2001:db8::1".parse().unwrap()));
        // IPv4 与 IPv6 不互通。
        assert!(!IpCidr::parse("10.0.0.0/8")
            .unwrap()
            .contains("2001:db8::1".parse().unwrap()));
    }

    #[tokio::test]
    async fn extractor_reads_connect_info_and_extension_config() {
        // 命中受信代理 + 合法 XFF：提取器给出最右段。
        let cfg = config(true, &["10.0.0.0/8"]);
        let req = Request::builder()
            .extension(ConnectInfo(SocketAddr::from(([10, 1, 2, 3], 54321))))
            .extension(cfg)
            .header("x-forwarded-for", "1.1.1.1, 9.9.9.9")
            .body(())
            .unwrap();
        let (mut parts, _) = req.into_parts();
        let extracted = TrustedClientIp::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(extracted.0, Some("9.9.9.9".parse().unwrap()));

        // 无 Extension 配置 = 默认关闭：即使带 XFF 也只取 peer。
        let req = Request::builder()
            .extension(ConnectInfo(SocketAddr::from(([10, 1, 2, 3], 54321))))
            .header("x-forwarded-for", "9.9.9.9")
            .body(())
            .unwrap();
        let (mut parts, _) = req.into_parts();
        let extracted = TrustedClientIp::from_request_parts(&mut parts, &())
            .await
            .unwrap();
        assert_eq!(extracted.0, Some("10.1.2.3".parse().unwrap()));
    }
}
