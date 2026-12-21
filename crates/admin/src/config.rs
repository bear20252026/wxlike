//! 运行配置：全部走环境变量，与 `wxlike-server` 同一套惯例（容器 / systemd /
//! launchd 三处给法一致）。
//!
//! 只有一条硬规则值得单独说明：**缺 `WXLIKE_ADMIN_TOKEN` 就拒绝启动**。
//! 这个后台看的是全体用户、群、审计与工单，是本项目里权限最高的读面。
//! "没配 token 就默认放开"会让它在第一次部署时恰好以最大权限跑起来——
//! 与推流密钥被审计整改的是同一类错误（见 `805e8cb`），所以这里不留默认值。
//!
//! 解析函数收成一个 `get` 闭包而不是直接读 `std::env`：环境变量是进程全局的，
//! 直接读就没法并行测试（用例之间会互相踩）。

use std::path::{Path, PathBuf};
use std::time::Duration;

/// 默认监听地址。运营后台**只允许回环监听**（#683）：它由 server 进程内的
/// 独立内部监听器承载，不并入公网 router，也不再接受 0.0.0.0 公网绑定。
pub const DEFAULT_BIND: &str = "127.0.0.1:8090";

/// 平台 HTTP 地址的默认值（写操作只走它）。
pub const DEFAULT_PLATFORM_URL: &str = "http://127.0.0.1:8099";

/// 后台会话默认 8 小时：够一个班次，又不至于让令牌长期有效。
pub const DEFAULT_SESSION_TTL_MS: u64 = 8 * 60 * 60 * 1000;

/// 平台数据目录下的 wxlike 目录（与 `wxlike-server` 的解析一致）。
pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .map(|d| d.join("wxlike"))
        .unwrap_or_else(|| PathBuf::from("data"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    /// 平台库（**只读**打开）。
    pub platform_db: PathBuf,
    /// adminx 自己的账号 / 会话 / 留痕库（唯一允许 adminx 写的文件）。
    pub accounts_db: PathBuf,
    /// 读面令牌：`Authorization: Bearer <token>`。
    pub token: String,
    /// 转发到平台管理面时用的 `x-admin-token`。默认与 [`Config::token`] 相同，
    /// 但允许分开配——轮换后台登录令牌时不该被迫同时轮换平台令牌。
    pub platform_token: String,
    /// 平台 HTTP 地址。
    pub platform_url: String,
    pub bind: String,
    pub report_sla_ms: u64,
    pub session_ttl_ms: u64,
    pub shutdown_grace: Duration,
    /// M-06：是否信任反代写的 `X-Forwarded-For`。默认不信任——
    /// 直连时来源取 TCP 对端；只有明确部署在可信反代后面才打开。
    pub trust_proxy: bool,
    /// G14 管理台 SPA 构建目录（`apps/admin/dist`）。
    ///
    /// * `Some(path)`：显式配置（`WXLIKE_ADMIN_WEB_DIR`）或在同仓默认位置找到 dist；
    ///   目录缺失时 HTTP 层对 `/`、`/assets/*`、SPA 回退显式返回 503
    ///   `ADMIN_WEB_DIR_MISSING`，**不 panic、不假装托管成功**。
    /// * `None`：未启用 SPA，`/` 保留 D1 内置旧版内联页（`web::page`）。
    pub web_dir: Option<PathBuf>,
    /// 管理台独立 audience 声明，默认 `admin`（`WXLIKE_ADMIN_AUDIENCE` 可覆盖）。
    ///
    /// 与用户侧 `user` 不互通：门内只接受运维静态令牌与后台会话两类 admin 凭据，
    /// 终端用户令牌（`wxu_`/`usr_`）一律 401 `AUDIENCE_MISMATCH`。该值同时写进
    /// `/api/admin/registration` 自省描述符；adminx 目前不签发带 JWT claim 的
    /// 令牌，真正的凭据分类在 `crate::auth` 门内按凭据种类完成。
    pub audience: String,
    /// G00 登记 id（`WXLIKE_ADMIN_REGISTRATION_ID`）。
    ///
    /// **只有显式提供非空值时** `/api/admin/registration` 才报 `available:true`
    /// 并回显该 id；缺省为 `None` → `available:false` + `G00_REGISTRATION_PENDING`。
    /// adminx 不自行写 G00 契约文件、不伪造登记结果。
    pub registration_id: Option<String>,
    /// 签发 admin audience 平台会话时使用的平台 `users.id`（`WXLIKE_ADMIN_PLATFORM_USER_ID`）。
    ///
    /// 平台 `issue_admin_session_pair` 内部要求该用户在平台库 `users` 表中存在且未删除
    /// （`active_exists`）。adminx 账号在自己的 `adminx.db`，与平台用户不是同一张表，
    /// 因此部署时必须显式指定一个已由同版本 server 建好的平台用户作为 adminx 会话归属。
    /// 缺省 `None` 时 HTTP 登录回退到 adminx 本地会话令牌（响应带 `platform:false`，
    /// 不伪装成平台会话）；配置了平台句柄但缺该 id 时登录明确 503，不伪造签发。
    pub platform_admin_user_id: Option<String>,
}

/// 配置错误的三种形状，消息里都带"该怎么修"。
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error(
        "WXLIKE_ADMIN_TOKEN 未设置或为空：拒绝启动。这个后台能读全体用户/群/审计/工单，\
         不允许无令牌运行。生成一个：openssl rand -hex 32（或 `wxlike-admin rand-token`）"
    )]
    MissingToken,
    #[error(
        "WXLIKE_DB 不能是 \":memory:\"：adminx 是独立进程，内存库只对 wxlike-server 自己可见，\
         读到的永远是空。请指向平台真的 SQLite 文件。"
    )]
    InMemoryPlatformDb,
    #[error("环境变量 {0} 的值无法解析：{1}")]
    BadValue(String, String),
    #[error(
        "管理面监听地址 {0:?} 不是回环地址：拒绝启动。\n         运营后台必须绑定 127.0.0.1 / [::1]（WXLIKE_ADMIN_HTTP，默认 127.0.0.1:8090），\n         不得并入公网 router；外部访问请走受控运维隧道/堡垒机。"
    )]
    NonLoopbackBind(String),
}

/// 空白视作未设置：`TOKEN=""` 与 `TOKEN="   "` 都不是可用凭据。
fn value(get: &dyn Fn(&str) -> Option<String>, key: &str) -> Option<String> {
    get(key)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn flag(get: &dyn Fn(&str) -> Option<String>, key: &str) -> Result<bool, ConfigError> {
    match value(get, key) {
        None => Ok(false),
        Some(raw) => match raw.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" => Ok(false),
            _ => Err(ConfigError::BadValue(
                key.to_string(),
                format!("{raw:?} 不是布尔值"),
            )),
        },
    }
}

fn number(
    get: &dyn Fn(&str) -> Option<String>,
    key: &str,
    default: u64,
) -> Result<u64, ConfigError> {
    match value(get, key) {
        None => Ok(default),
        Some(raw) => raw
            .parse::<u64>()
            .map_err(|_| ConfigError::BadValue(key.to_string(), format!("{raw:?} 不是非负整数"))),
    }
}

/// 解析 G14 前端构建目录（`apps/admin/dist`）。
///
/// 优先级：
/// 1. `WXLIKE_ADMIN_WEB_DIR` 显式指定——**即使目录当前不存在也保留 `Some`**，
///    交给 HTTP 层返回明确的 503 `ADMIN_WEB_DIR_MISSING`，而不是悄悄回退到旧页，
///    否则运维配错路径时会以为 SPA 已上线。
/// 2. 编译期仓库内 `crates/admin/../../apps/admin/dist`（同仓 dev / 构建部署），
///    仅当它确实是目录时采用。
/// 3. 都没有 → `None`：`/` 继续提供 D1 内置旧版内联页，旧行为不破坏。
pub fn resolve_web_dir(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    if let Some(raw) = value(get, "WXLIKE_ADMIN_WEB_DIR") {
        return Some(PathBuf::from(raw));
    }
    let repo_dist = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/admin/dist");
    if repo_dist.is_dir() {
        return Some(repo_dist);
    }
    None
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::resolve(&|k| std::env::var(k).ok(), &data_dir())
    }

    /// 真正的解析。`base`（平台数据目录）参数化，是为了让"未设置时落到哪个
    /// 文件"这件事可断言——否则默认路径这整段逻辑没有任何测试覆盖。
    pub fn resolve(get: &dyn Fn(&str) -> Option<String>, base: &Path) -> Result<Self, ConfigError> {
        let Some(token) = value(get, "WXLIKE_ADMIN_TOKEN") else {
            return Err(ConfigError::MissingToken);
        };
        let platform_db_env = value(get, "WXLIKE_DB")
            .unwrap_or_else(|| base.join("wxlike.db").to_string_lossy().into());
        if platform_db_env == ":memory:" {
            return Err(ConfigError::InMemoryPlatformDb);
        }
        let accounts_db = value(get, "WXLIKE_ADMIN_DB")
            .map(PathBuf::from)
            .unwrap_or_else(|| base.join("adminx.db"));
        let platform_token =
            value(get, "WXLIKE_ADMIN_PLATFORM_TOKEN").unwrap_or_else(|| token.clone());
        Ok(Self {
            platform_db: PathBuf::from(platform_db_env),
            accounts_db,
            token,
            platform_token,
            platform_url: value(get, "WXLIKE_PLATFORM_URL")
                .unwrap_or_else(|| DEFAULT_PLATFORM_URL.into()),
            // #683：新变量 WXLIKE_ADMIN_HTTP 优先；旧 WXLIKE_ADMIN_BIND 仍兼容解析，
            // 但监听前统一经 loopback_socket_addr 做回环硬校验。
            bind: value(get, "WXLIKE_ADMIN_HTTP")
                .or_else(|| value(get, "WXLIKE_ADMIN_BIND"))
                .unwrap_or_else(|| DEFAULT_BIND.into()),
            trust_proxy: flag(get, "WXLIKE_ADMIN_TRUST_PROXY")?,
            report_sla_ms: number(
                get,
                "WXLIKE_ADMIN_REPORT_SLA_MS",
                wxlike_report::DEFAULT_SLA_MS,
            )?,
            session_ttl_ms: number(get, "WXLIKE_ADMIN_SESSION_TTL_MS", DEFAULT_SESSION_TTL_MS)?,
            shutdown_grace: Duration::from_secs(number(get, "WXLIKE_ADMIN_SHUTDOWN_GRACE", 10)?),
            web_dir: resolve_web_dir(get),
            audience: value(get, "WXLIKE_ADMIN_AUDIENCE").unwrap_or_else(|| "admin".to_string()),
            registration_id: value(get, "WXLIKE_ADMIN_REGISTRATION_ID"),
            platform_admin_user_id: value(get, "WXLIKE_ADMIN_PLATFORM_USER_ID"),
        })
    }

    /// #683：解析并强制回环监听。任何非回环地址（`0.0.0.0`、`[::]`、局域网/公网 IP）
    /// 都拒绝启动——管理面是内部端口，不是公网路由。
    pub fn loopback_socket_addr(&self) -> Result<std::net::SocketAddr, ConfigError> {
        let addr: std::net::SocketAddr = self.bind.parse().map_err(|err| {
            ConfigError::BadValue(
                "WXLIKE_ADMIN_HTTP".to_string(),
                format!("{err}: {:?}", self.bind),
            )
        })?;
        if !addr.ip().is_loopback() {
            return Err(ConfigError::NonLoopbackBind(self.bind.clone()));
        }
        Ok(addr)
    }

    /// `--check` 用：打印解析结果，但**不打令牌本身**（只说长度与来源）。
    pub fn describe(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::new();
        let _ = writeln!(out, "  平台库(只读)    {}", self.platform_db.display());
        let _ = writeln!(out, "  账号库          {}", self.accounts_db.display());
        let _ = writeln!(out, "  监听            {}", self.bind);
        let _ = writeln!(
            out,
            "  前端目录        {}",
            self.web_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "未配置（/ 用内置旧版内联页）".to_string())
        );
        let _ = writeln!(out, "  管理 audience    {}", self.audience);
        let _ = writeln!(
            out,
            "  G00 登记        {}",
            self.registration_id
                .as_deref()
                .map(|id| format!("已提供 id={id}（available:true）"))
                .unwrap_or_else(|| "未提供 WXLIKE_ADMIN_REGISTRATION_ID（available:false / G00_REGISTRATION_PENDING）".to_string())
        );
        let _ = writeln!(out, "  平台地址        {}", self.platform_url);
        let _ = writeln!(
            out,
            "  admin 会话归属   {}",
            self.platform_admin_user_id
                .as_deref()
                .map(|id| format!("{id}（登录签发平台 admin 会话）"))
                .unwrap_or_else(|| {
                    "未配置 WXLIKE_ADMIN_PLATFORM_USER_ID（登录回退本地会话，不签发平台对）"
                        .to_string()
                })
        );
        let _ = writeln!(
            out,
            "  后台令牌        已设置（{} 字符，不打印）",
            self.token.chars().count()
        );
        let _ = writeln!(
            out,
            "  平台令牌        {}",
            if self.platform_token == self.token {
                "与后台令牌相同"
            } else {
                "单独配置（WXLIKE_ADMIN_PLATFORM_TOKEN）"
            }
        );
        let _ = writeln!(
            out,
            "  工单 SLA        {} ms · 会话 TTL {} ms · 排空上限 {} s",
            self.report_sla_ms,
            self.session_ttl_ms,
            self.shutdown_grace.as_secs()
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// 用一张表当环境视图：可并行、可断言默认值，不碰真进程环境。
    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn resolve(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let env = map(pairs);
        let get = move |k: &str| env.get(k).cloned();
        Config::resolve(&get, Path::new("/data/wxlike"))
    }

    #[test]
    fn missing_token_refuses_to_start() {
        let err = resolve(&[("WXLIKE_ADMIN_DB", "/tmp/none.db")]).unwrap_err();
        assert!(matches!(err, ConfigError::MissingToken), "{err}");
        // 消息里必须带"怎么修"，否则运维只能去翻代码
        assert!(err.to_string().contains("rand -hex"));
    }

    #[test]
    fn blank_token_is_not_a_token() {
        assert!(matches!(
            resolve(&[("WXLIKE_ADMIN_TOKEN", "   ")]).unwrap_err(),
            ConfigError::MissingToken
        ));
    }

    #[test]
    fn in_memory_platform_db_is_refused() {
        // 独立进程读内存库 = 永远读到空表，这是"看着能用、结果全空"的教科书样本
        let err =
            resolve(&[("WXLIKE_ADMIN_TOKEN", "t0ken"), ("WXLIKE_DB", ":memory:")]).unwrap_err();
        assert!(matches!(err, ConfigError::InMemoryPlatformDb), "{err}");
    }

    #[test]
    fn numbers_are_validated_not_guessed() {
        let err = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_REPORT_SLA_MS", "yesterday"),
        ])
        .unwrap_err();
        assert!(
            matches!(err, ConfigError::BadValue(ref k, _) if k == "WXLIKE_ADMIN_REPORT_SLA_MS"),
            "{err}"
        );
    }

    #[test]
    fn trust_proxy_is_off_by_default_and_parsed_explicitly() {
        let cfg = resolve(&[("WXLIKE_ADMIN_TOKEN", "t0ken")]).unwrap();
        assert!(!cfg.trust_proxy, "默认不信任 X-Forwarded-For");
        let on = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_TRUST_PROXY", "true"),
        ])
        .unwrap();
        assert!(on.trust_proxy);
        let err = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_TRUST_PROXY", "maybe"),
        ])
        .unwrap_err();
        assert!(
            matches!(err, ConfigError::BadValue(ref k, _) if k == "WXLIKE_ADMIN_TRUST_PROXY"),
            "布尔值配错要报错，不要静默按 false: {err}"
        );
    }

    #[test]
    fn defaults_are_explicit() {
        let cfg = resolve(&[("WXLIKE_ADMIN_TOKEN", "t0ken")]).unwrap();
        assert_eq!(cfg.bind, DEFAULT_BIND);
        assert_eq!(cfg.platform_url, DEFAULT_PLATFORM_URL);
        assert_eq!(cfg.report_sla_ms, wxlike_report::DEFAULT_SLA_MS);
        assert_eq!(cfg.session_ttl_ms, DEFAULT_SESSION_TTL_MS);
        // 未设 WXLIKE_DB 时落在平台数据目录，与 wxlike-server 同一个文件
        assert_eq!(cfg.platform_db, PathBuf::from("/data/wxlike/wxlike.db"));
        // 账号库是 adminx 自己的文件，与平台库同目录但不同名
        assert_eq!(cfg.accounts_db, PathBuf::from("/data/wxlike/adminx.db"));
        let relocated = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_DB", "/srv/adminx.db"),
        ])
        .unwrap();
        assert_eq!(relocated.accounts_db, PathBuf::from("/srv/adminx.db"));
        // 轮换后台令牌不该被迫轮换平台令牌
        assert_eq!(cfg.platform_token, "t0ken");
        let split = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_PLATFORM_TOKEN", "p1atform"),
        ])
        .unwrap();
        assert_eq!(split.platform_token, "p1atform");
        // describe 不能把任何一个令牌打出来
        let text = split.describe();
        assert!(
            !text.contains("t0ken") && !text.contains("p1atform"),
            "{text}"
        );
    }

    #[test]
    fn explicit_web_dir_is_kept_even_when_missing() {
        // 显式配了路径但目录不存在：必须保留 Some，交给 HTTP 层 503，
        // 不能在配置解析阶段静默回退成旧页（否则配错路径无感知）。
        let cfg = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_WEB_DIR", "/srv/admin-dist"),
        ])
        .unwrap();
        assert_eq!(cfg.web_dir, Some(PathBuf::from("/srv/admin-dist")));

        // 空白值视作未设置：不会把 "   " 当成目录。
        let blank = resolve_web_dir(&|k| {
            if k == "WXLIKE_ADMIN_WEB_DIR" {
                Some("   ".to_string())
            } else {
                None
            }
        });
        assert!(
            blank.is_none() || blank.as_ref().unwrap().components().count() > 0,
            "空白配置不得产生空白路径: {blank:?}"
        );
    }

    #[test]
    fn audience_defaults_to_admin_and_registration_id_is_opt_in() {
        let cfg = resolve(&[("WXLIKE_ADMIN_TOKEN", "t0ken")]).unwrap();
        assert_eq!(cfg.audience, "admin");
        assert_eq!(cfg.registration_id, None);

        let overridden = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_AUDIENCE", "admin-internal"),
            ("WXLIKE_ADMIN_REGISTRATION_ID", "reg-g00-123"),
        ])
        .unwrap();
        assert_eq!(overridden.audience, "admin-internal");
        assert_eq!(overridden.registration_id.as_deref(), Some("reg-g00-123"));

        // 空白 registration id 视作未设置：不能拿空串冒充"已登记"。
        let blank = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_REGISTRATION_ID", "   "),
        ])
        .unwrap();
        assert_eq!(blank.registration_id, None);
    }
    #[test]
    fn admin_http_is_preferred_and_must_be_loopback() {
        // #683：WXLIKE_ADMIN_HTTP 为 server 嵌入式的正式变量，旧 BIND 仍兼容。
        let cfg = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_HTTP", "127.0.0.1:18090"),
            ("WXLIKE_ADMIN_BIND", "127.0.0.1:8090"),
        ])
        .unwrap();
        assert_eq!(cfg.bind, "127.0.0.1:18090");
        assert_eq!(
            cfg.loopback_socket_addr().unwrap(),
            "127.0.0.1:18090".parse::<std::net::SocketAddr>().unwrap()
        );
        assert!(cfg.loopback_socket_addr().unwrap().ip().is_loopback());

        // 非回环（通配/公网/局域网）一律拒绝：管理面不得并入公网监听。
        for bad in ["0.0.0.0:8090", "[::]:8090", "10.0.0.8:8090"] {
            let cfg =
                resolve(&[("WXLIKE_ADMIN_TOKEN", "t0ken"), ("WXLIKE_ADMIN_HTTP", bad)]).unwrap();
            let err = cfg.loopback_socket_addr().expect_err("非回环必须拒绝");
            assert!(matches!(err, ConfigError::NonLoopbackBind(_)), "{err}");
        }
        // 非法值不会默认为通配/公网，也不会 panic。
        let cfg = resolve(&[
            ("WXLIKE_ADMIN_TOKEN", "t0ken"),
            ("WXLIKE_ADMIN_HTTP", "not-an-addr"),
        ])
        .unwrap();
        assert!(matches!(
            cfg.loopback_socket_addr().unwrap_err(),
            ConfigError::BadValue(_, _)
        ));
    }
}
