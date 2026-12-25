//! 客户端协议层（`wxlike-client`）。
//!
//! 这里装的是**与 UI 无关**的客户端逻辑：HTTP 传输、鉴权头、错误消息提取、
//! 上传/下载。桌面端（Tauri）与将来的移动端（Flutter + UniFFI）共用这一份，
//! 避免"协议实现存在两份"——审计 P2-5 点名的问题。
//!
//! 边界：本 crate **不依赖 Tauri、不依赖任何 UI 类型**，也不碰本地存储
//! （那是 `wxlike-core::Store` 的事）。它只负责"把请求发出去、把错误翻译成
//! 人能读的话"。

pub mod execute;
/// CLI/MCP 共享的明文 HTTP 安全闸、token 来源告警与 `CliTransportConfig`（#681）。
pub mod transport_guard;

pub use transport_guard::{
    authority_is_loopback, ensure_plaintext_http_allowed, parse_http_authority,
    token_warning_message, warn_cli_token_once, warn_token_source_once, CliTransportConfig,
    HttpAuthority, PlaintextHttpError, TokenSource, CLI_TOKEN_WARNING_MESSAGE,
};

use std::io::{Read as _, Write as _};

/// 平台 HTTP 客户端：base URL + bearer token。
#[derive(Clone)]
pub struct Http {
    pub base: String,
    /// 一次性设置的 token（CLI/MCP/FFI 启动时从配置注入）。
    ///
    /// 登录/刷新之后要**原地换 token** 的调用方（`client-native` 的
    /// `HttpTransport`，它被 `Arc` 共享、拿不到 `&mut`）改走
    /// [`Http::enable_live_token`] 的共享槽；两处读都合并进
    /// [`Http::effective_token`]。
    pub token: Option<String>,
    /// 共享 token 槽：`enable_live_token` 之后 [`Http::set_live_token`]
    /// 用 `&self` 就能换值（登录成功 → 后续请求立即带上新 token）。
    live_token: Option<std::sync::Arc<std::sync::Mutex<Option<String>>>>,
    /// 当前请求代表哪条命令（`msg.send` 之类）。有值时随请求发出，
    /// 服务端据此落审计——**命令 id 是调用方的语义，服务端猜不出来**。
    pub command: Option<String>,
    /// 共享 agent：连接池 + 全局超时都在这。
    ///
    /// ureq 3 把"超时""4xx 算不算错误"这类设置从请求上挪到了 agent/请求级
    /// config 上；顺带白拿一个连接池（2.x 的 `ureq::get()` 每次新建）。
    agent: ureq::Agent,
    /// 允许读取的本地文件根目录（canonicalize 后按组件前缀匹配）。
    ///
    /// **默认空 = 拒绝一切本地文件读取**（fail-closed）；CLI 由
    /// `--file-root` / `WXLIKE_FILE_ROOT` 显式授予。`Http` 被 clone 时
    /// 该列表随 [`Http::with_command`] 一起带到 handler。
    pub file_roots: Vec<std::path::PathBuf>,
}

/// 单次请求超时（秒）。与旧版一致：10 秒，移动端 FFI 靠它兜底。
const REQUEST_TIMEOUT_SECS: u64 = 10;

/// 响应的 content-type；缺省按八位组流算。
///
/// 3.x 的 `Response` 是 `http::Response<Body>`，没有 2.x 的 `content_type()`
/// 便捷方法。客户端与桌面端都要取这个值，所以收成一处。
pub fn content_type_of(resp: &http::Response<ureq::Body>) -> String {
    resp.headers()
        .get(http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string()
}

/// 4xx/5xx → 人话。**保留 2.x 的分类语义**（issue #22 的验收项）。
///
/// 3.x 把"HTTP 状态码也是错误"关掉了（`http_status_as_error(false)`），于是
/// 调用方自己看 status：4xx 带服务端的 `error` 字段（用户要知道为什么），
/// 5xx 只说"服务端出错"（细节是服务端的事，别泄给界面）。
///
/// 做成模块级函数而不是 `Http` 的方法：桌面端（`ui/src-tauri`）也要用同一套
/// 文案，那边不经过 `Http` 的封装。
/// 错误响应体读取上限：错误体只用于提取 `error` 文案，绝不能无界读入内存。
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;

/// 有界读取响应体：最多读 `max + 1` 字节；超过 `max` 直接报错（fail-closed），
/// 不把整个响应体读进内存。
fn read_body_limited(body: &mut ureq::Body, max: usize) -> Result<Vec<u8>, String> {
    // ureq 3 的 `Body` 不直接实现 `io::Read`，要经 `as_reader()` 拿 `BodyReader`。
    let mut buf = Vec::new();
    body.as_reader()
        .take((max as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("读取响应体失败: {e}"))?;
    if buf.len() > max {
        return Err(format!("响应体超过 {max} 字节上限，已停止读取"));
    }
    Ok(buf)
}

pub fn upload_status_error(mut resp: http::Response<ureq::Body>) -> String {
    let status = resp.status();
    // 错误体也必须有界：恶意/异常服务端可以在错误响应里塞无限 body。
    let body = match read_body_limited(resp.body_mut(), MAX_ERROR_BODY_BYTES) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => format!("(错误响应体超过 {MAX_ERROR_BODY_BYTES} 字节上限，已停止读取)"),
    };
    if status.is_client_error() {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(message) = value.get("error").and_then(|v| v.as_str()) {
                return format!("{message} ({status})");
            }
        }
        return format!("HTTP {status}: {}", body.trim());
    }
    format!("server error ({status})")
}

/// 本地文件读取上限（字节）：`video.job.create` / `media.upload.part` 读盘
/// 必须有界，超限 fail-closed，不把文件整体读进内存。
pub const MAX_LOCAL_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// 下载响应体上限（字节）：`download()` 把对象整体读进 `Vec<u8>`，必须有界。
pub const MAX_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;

/// 严格 URL 路径段校验：只允许 ASCII 字母数字与 `_ - ~`，拒绝 `/`、`\`、`.`、
/// `%`、空白与控制字符——`..`、`%2e%2e`、`g-1/../../x` 都无法通过。
///
/// 会话 id 形如 `d-alice~bob`（含 `~`），媒体 id 形如 `up_<hex>`（含 `_`），
/// 所以允许 `~ _ -`；其余字符一律拒绝。
pub fn validate_url_path_segment(raw: &str, key: &str) -> Result<(), String> {
    if raw.is_empty()
        || raw.len() > 128
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'~')
    {
        return Err(format!(
            "参数 {key} 不是合法路径段：只许字母、数字、`_`、`-`、`~`，长度 1~128（拒绝 `/`、`\\`、`.`、`%`、空白）"
        ));
    }
    Ok(())
}

/// 在显式读根白名单内读取本地文件：canonicalize 解析所有符号链接与 `..`，
/// 真实路径必须位于某个允许根之内；任何解析失败/越权/超限都返回错误，不降级。
pub fn read_local_file_under_roots(
    path: &str,
    roots: &[std::path::PathBuf],
    max_bytes: u64,
) -> Result<Vec<u8>, String> {
    use std::io::Read as _;
    // 默认 fail-closed：没有显式配置读根就拒绝一切本地文件读取，绝不静默放开。
    if roots.is_empty() {
        return Err(
            "LOCAL_FILE_READ_DISABLED: 未配置本地文件读根白名单（--file-root 或 WXLIKE_FILE_ROOT），默认拒绝读取任意本地文件".to_string(),
        );
    }
    // canonicalize 同时解析符号链接与 `..`；不存在的文件按 NOT_FOUND 明确报错。
    let target = std::fs::canonicalize(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            format!("MEDIA_PART_FILE_NOT_FOUND: 找不到本地文件 {path}")
        } else {
            format!("MEDIA_PART_FILE_READ_FAILED: 无法解析路径 {path}: {e}")
        }
    })?;
    if !target.is_file() {
        return Err(format!(
            "MEDIA_PART_FILE_READ_FAILED: 路径不是普通文件 {path}"
        ));
    }
    // 前缀匹配按路径组件进行（Path::starts_with），`/tmp/root-evil` 不会误中 `/tmp/root`。
    let mut inside = false;
    for root in roots {
        let root_real = std::fs::canonicalize(root)
            .map_err(|e| format!("文件读根配置无效 {}: {e}", root.display()))?;
        if target.starts_with(&root_real) {
            inside = true;
            break;
        }
    }
    if !inside {
        return Err(format!(
            "LOCAL_FILE_ROOT_DENIED: 路径 {path} 解析后不在允许的读根白名单内（符号链接逃逸与 `..` 同样拒绝）"
        ));
    }
    let meta = std::fs::metadata(&target)
        .map_err(|e| format!("MEDIA_PART_FILE_READ_FAILED: {}: {e}", target.display()))?;
    if meta.len() > max_bytes {
        return Err(format!(
            "LOCAL_FILE_TOO_LARGE: 文件 {} 大小 {} 字节超过上限 {max_bytes} 字节，拒绝读取",
            target.display(),
            meta.len()
        ));
    }
    // 流式兜底：metadata 与打开之间文件可能被替换，take(max+1) 保证不无限读。
    let file = std::fs::File::open(&target)
        .map_err(|e| format!("MEDIA_PART_FILE_READ_FAILED: {}: {e}", target.display()))?;
    let mut buf = Vec::new();
    // 显式走 Read::take（File 同时实现 Read/Write，`by_ref()` 会有歧义）。
    let mut limited = std::io::Read::take(file, max_bytes.saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .map_err(|e| format!("MEDIA_PART_FILE_READ_FAILED: {}: {e}", target.display()))?;
    if buf.len() as u64 > max_bytes {
        return Err(format!(
            "LOCAL_FILE_TOO_LARGE: 文件 {} 超过上限 {max_bytes} 字节（流式读取兜底）",
            target.display()
        ));
    }
    Ok(buf)
}

/// multipart boundary 随机源：client crate 不引新依赖，用时间纳秒 + 进程 id +
/// 单调计数 + 栈地址经 SHA-256 派生不可预测 boundary（防固定 boundary 碰撞/注入）。
fn random_multipart_boundary() -> Result<String, String> {
    use sha2::Digest as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = sha2::Sha256::new();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("系统时钟早于 UNIX_EPOCH，无法生成随机 boundary: {e}"))?;
    hasher.update(now.as_nanos().to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    let stack_marker: u8 = 0;
    hasher.update((std::ptr::addr_of!(stack_marker) as usize).to_le_bytes());
    Ok(format!("wxlike-{}", hex::encode(hasher.finalize())))
}

/// 校验 multipart 字段名/文件名/头值：拒绝 CR/LF、引号与 NUL，防 CRLF 头注入
/// 与字段拆分。字段名/文件名本应是常量，统一在构造入口校验，不留旁路。
fn validate_multipart_token(token: &str, what: &str) -> Result<(), String> {
    if token.is_empty()
        || token
            .chars()
            .any(|c| c == '\r' || c == '\n' || c == '"' || c == '\0')
    {
        return Err(format!(
            "multipart {what} 非法：含 CR/LF/引号/NUL 或为空：{token:?}"
        ));
    }
    Ok(())
}

/// 安全 multipart 体构造器：随机 boundary + 逐字段注入校验，body 写入 `Vec<u8>`。
struct MultipartBody {
    boundary: String,
    bytes: Vec<u8>,
}

impl MultipartBody {
    fn new() -> Result<Self, String> {
        Ok(Self {
            boundary: random_multipart_boundary()?,
            bytes: Vec::with_capacity(256),
        })
    }

    fn field(&mut self, name: &str, value: &str) -> Result<(), String> {
        validate_multipart_token(name, "字段名")?;
        if value.chars().any(|c| c == '\r' || c == '\n' || c == '\0') {
            return Err(format!(
                "multipart 字段 {name} 的值含 CR/LF/NUL，拒绝发送（防注入）"
            ));
        }
        self.bytes
            .write_all(
                format!(
                    "--{}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n",
                    self.boundary
                )
                .as_bytes(),
            )
            .map_err(|e| format!("multipart 字段构造失败: {e}"))
    }

    fn file(
        &mut self,
        name: &str,
        filename: &str,
        content_type: &str,
        data: &[u8],
    ) -> Result<(), String> {
        validate_multipart_token(name, "字段名")?;
        validate_multipart_token(filename, "文件名")?;
        validate_multipart_token(content_type, "Content-Type")?;
        self.bytes
            .write_all(
                format!(
                    "--{}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: {content_type}\r\n\r\n",
                    self.boundary
                )
                .as_bytes(),
            )
            .map_err(|e| format!("multipart 文件头构造失败: {e}"))?;
        self.bytes.extend_from_slice(data);
        self.bytes
            .write_all(b"\r\n")
            .map_err(|e| format!("multipart 收尾失败: {e}"))
    }

    fn finish(mut self) -> Result<(String, Vec<u8>), String> {
        self.bytes
            .write_all(format!("--{}--\r\n", self.boundary).as_bytes())
            .map_err(|e| format!("multipart 结束边界构造失败: {e}"))?;
        Ok((self.boundary, self.bytes))
    }
}

/// ureq 3 的错误 Display **直接透出操作系统文案**（Windows 上是
/// "由于目标计算机积极拒绝，无法连接"），而 `crates/ffi` 的分类器靠稳定的
/// 英文特征串判断"这是传输层失败还是业务失败"。
///
/// 所以这里按**变体**翻译，不让本地语言环境渗进协议层：
/// 出来的文案沿用 2.x 的形状（`Connection Failed: Connect error: …`），
/// `NETWORK_MARKERS` 一条都不用改。
fn transport_text(err: &ureq::Error) -> String {
    match err {
        ureq::Error::Timeout(_) => "Connection Failed: Connect error: timed out".to_string(),
        ureq::Error::HostNotFound => "Connection Failed: DNS failed".to_string(),
        ureq::Error::ConnectionFailed => "Connection Failed: connection failed".to_string(),
        ureq::Error::Io(io) => format!(
            "Connection Failed: Connect error: {} (os error {})",
            io_kind_text(io.kind()),
            io.raw_os_error().unwrap_or_default()
        ),
        ureq::Error::StatusCode(code) => format!("HTTP {code}"),
        other => format!("Connection Failed: {other}"),
    }
}

/// `io::ErrorKind` → 稳定英文（`ErrorKind::as_str` 不稳定，自己列）。
fn io_kind_text(kind: std::io::ErrorKind) -> &'static str {
    use std::io::ErrorKind as K;
    match kind {
        K::ConnectionRefused => "connection refused",
        K::ConnectionReset => "connection reset",
        K::ConnectionAborted => "connection aborted",
        K::NotConnected => "not connected",
        K::AddrInUse | K::AddrNotAvailable => "address unavailable",
        K::BrokenPipe => "broken pipe",
        K::AlreadyExists | K::NotFound | K::PermissionDenied => "io error",
        K::TimedOut => "timed out",
        K::Interrupted => "interrupted",
        K::UnexpectedEof => "connection closed",
        K::NetworkUnreachable | K::HostUnreachable => "network unreachable",
        _ => "io error",
    }
}

fn request_error(method: &str, path: &str, err: &ureq::Error) -> String {
    format!("{method} {path}: {}", transport_text(err))
}

/// 3.x 关掉了"状态码即错误"：4xx/5xx 也是 Ok，调用方仍按 status 分流。
///
/// 解析规则（顺序即语义）：
/// 1. 合法 JSON → 原样返回；
/// 2. 非 2xx 且不是 JSON → 合成带状态码的错误体，调用方仍能按 status 处理；
/// 3. 2xx 空体（204 / 空 200）→ `Null`，合法成功；
/// 4. 2xx 有内容但不是 JSON（代理错误页等）→ 错误，不能当业务结果吞掉。
fn decode_json_body(status: u16, text: &str) -> Result<serde_json::Value, String> {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) => Ok(value),
        Err(_) if !(200..300).contains(&status) => {
            Ok(serde_json::json!({"error": format!("HTTP {status}")}))
        }
        Err(_) if text.trim().is_empty() => Ok(serde_json::Value::Null),
        Err(err) => Err(format!("响应体不是合法 JSON（HTTP {status}）：{err}")),
    }
}

/// 连接层故障的稳定前缀：与 `transport_text` 产出的 `Connection Failed:` 一致。
///
/// `Http::json`/`expect_json` 的错误文案经 `request_error` 加了
/// `{method} {path}: ` 前缀，所以分类时用 [`str::contains`] 而不是前缀匹配。
pub const CONNECTION_FAILURE_MARKER: &str = "Connection Failed:";

/// `Http` 请求错误的分层类别。
///
/// 供不依赖 `wxlike-client-core` 的调用方（如 `wxlike-client-native`）映射到
/// 各自的传输错误枚举，避免在第二份协议胶水里维护特征串。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpErrorKind {
    /// 连接/网络层：断网、DNS、连接被拒、超时、TLS 握手等。
    Network,
    /// 协议/解析/请求构造：响应体不是合法 JSON、方法与 body 误用等。
    Protocol,
}

/// 按错误文案把 `Http::json`/`expect_json` 的失败分成网络层与协议层。
///
/// 纯字符串映射：`transport_text` 是连接层错误文案的唯一生产者，这里复用
/// 它的稳定标记。`Http::json` 在 4xx/5xx 时仍返回 `Ok((status, value))`
/// （`http_status_as_error(false)`），所以状态码错误不会走到这里；走到这里的
/// 非网络错误基本是响应解析或请求构造问题。
#[must_use]
pub fn classify_http_error(message: &str) -> HttpErrorKind {
    if message.contains(CONNECTION_FAILURE_MARKER) {
        HttpErrorKind::Network
    } else {
        HttpErrorKind::Protocol
    }
}

/// 从 [`upload_status_error`] 产出的错误文案末尾解析 `(NNN)` HTTP 状态码。
///
/// 生产者在 4xx 且 body 带 `error` 字段时写 `{message} ({status})`，5xx 写
/// `server error ({status})`；分片上传的调用方（client-native）靠这个后缀把
/// 错误还原成带状态码的响应，交给 `TransportResponse::json` 按状态/`code` 映射。
#[must_use]
pub fn parse_trailing_status(message: &str) -> Option<u16> {
    let open = message.rfind('(')?;
    let close = message.rfind(')')?;
    if close <= open + 1 {
        return None;
    }
    message[open + 1..close].parse::<u16>().ok()
}

impl Http {
    pub fn new(base: impl Into<String>) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(REQUEST_TIMEOUT_SECS)))
            // 4xx/5xx **不是**错误：调用方要按 status 分流（有些端点靠 404/409
            // 表达业务结果），还要读服务端的 `error` 字段给用户看原因。
            .http_status_as_error(false)
            // IM 的控制面直连用户配置的服务器（多数是局域网/本机）。
            // ureq 3 默认读 HTTP(S)_PROXY 环境变量——系统代理会把回环/内网
            // 连接劫走，表现为莫名超时（本机调试与 CI 都踩过）；QUIC 传输
            // 本来就不走代理，HTTP 面保持一致直连。
            .proxy(None)
            .build();
        Self {
            base: base.into(),
            token: None,
            live_token: None,
            command: None,
            agent: config.into(),
            file_roots: Vec::new(),
        }
    }

    /// 开启共享 token 槽：之后 [`Http::set_live_token`] 用 `&self` 换值，
    /// 所有克隆（含被 `Arc` 包住的传输层）共享同一个槽。
    ///
    /// 这是"登录成功后换 token"的活更新路径；CLI/MCP 这类启动时定死
    /// token 的调用方不需要它（直接给 `token` 字段赋值即可）。
    pub fn enable_live_token(&mut self) {
        if self.live_token.is_none() {
            self.live_token = Some(std::sync::Arc::new(std::sync::Mutex::new(
                self.token.clone(),
            )));
        }
    }

    /// 换 token（需先 [`Http::enable_live_token`]）。`&self`：调用方往往
    /// 只有共享句柄（`Arc<HttpTransport>`），拿不到 `&mut`。
    pub fn set_live_token(&self, token: Option<String>) {
        if let Some(slot) = &self.live_token {
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = token;
        }
    }

    /// 当前生效的 token：共享槽优先，其次一次性字段。
    #[must_use]
    pub fn effective_token(&self) -> Option<String> {
        if let Some(slot) = &self.live_token {
            return slot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        }
        self.token.clone()
    }

    /// 登录/注册成功后存 token：两个位置都写，读侧永远一致。
    fn store_token(&mut self, token: Option<String>) {
        if let Some(slot) = &self.live_token {
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = token.clone();
        }
        self.token = token;
    }

    /// URL 拼接 + 公共头（命令 id、bearer token）。
    ///
    /// ureq 3 按"带不带 body"把 builder 分成两个类型（typestate），
    /// `GET` 与 `POST` 不再是同一个类型——所以读请求和写请求分成两个入口，
    /// 见 [`Self::req`] 与 [`Self::req_write`]。公共头两边都要加，
    /// 所以抽成这个泛型函数。
    fn prepare<B>(&self, req: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        let req = match &self.command {
            Some(id) => req.header("X-Wxlike-Command", id),
            None => req,
        };
        match self.effective_token() {
            Some(token) => req.header("Authorization", &format!("Bearer {token}")),
            None => req,
        }
    }

    /// 读请求（GET / DELETE）：没有 body，直接 `.call()`。
    pub fn req(
        &self,
        method: &str,
        path: &str,
    ) -> ureq::RequestBuilder<ureq::typestate::WithoutBody> {
        let url = format!("{}{}", self.base.trim_end_matches('/'), path);
        let req = match method {
            "GET" => self.agent.get(&url),
            "DELETE" => self.agent.delete(&url),
            other => unreachable!("req() is for GET/DELETE, got {other}; use req_write()"),
        };
        self.prepare(req)
    }

    /// 写请求（POST / PUT / PATCH）：带 body，用 `.send()` / `.send_json()`。
    pub fn req_write(
        &self,
        method: &str,
        path: &str,
    ) -> ureq::RequestBuilder<ureq::typestate::WithBody> {
        let url = format!("{}{}", self.base.trim_end_matches('/'), path);
        let req = match method {
            "POST" => self.agent.post(&url),
            "PUT" => self.agent.put(&url),
            "PATCH" => self.agent.patch(&url),
            other => unreachable!("req_write() is for POST/PUT/PATCH, got {other}"),
        };
        self.prepare(req)
    }

    /// 4xx/5xx → 人话。**保留 2.x 的分类语义**（issue #22 的验收项）。
    ///
    /// 3.x 把"HTTP 状态码也是错误"关掉了（`http_status_as_error(false)`），
    /// 于是这里自己看 status：4xx 带服务端的 `error` 字段（用户要知道为什么），
    /// 5xx 只说"服务端出错"（细节是服务端的事，别泄给界面）。
    fn status_error(resp: http::Response<ureq::Body>) -> String {
        upload_status_error(resp)
    }

    /// 发出去的请求统一走这一层：非 2xx → 带原因的错误。
    fn ok(resp: http::Response<ureq::Body>) -> Result<(), String> {
        if resp.status().is_success() {
            return Ok(());
        }
        Err(Self::status_error(resp))
    }

    /// JSON request -> (status, parsed body). Errors carry the server's
    /// `error` message so the UI can show why, not just that.
    pub fn json(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(u16, serde_json::Value), String> {
        let mut resp = self.send_request(method, path, body)?;
        let status = resp.status().as_u16();
        // 先读文本再解析：read_json 会消费流，失败后再读就拿不到
        // 原文，无法区分"空体"与"非 JSON"。
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        let value =
            decode_json_body(status, &text).map_err(|err| format!("{method} {path}: {err}"))?;
        Ok((status, value))
    }

    /// 按方法与 body 选择 ureq 的 typestate 入口。
    ///
    /// 写方法**即使没有 body** 也要走 req_write：`send_empty()` 才是
    /// "POST/PUT 带一个空体"的正确形状。走 req() 会踩 typestate 的
    /// unreachable（GET/DELETE 才是无体请求）。
    fn send_request(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<http::Response<ureq::Body>, String> {
        match (method, body) {
            ("GET" | "DELETE", None) => self
                .req(method, path)
                .call()
                .map_err(|err| request_error(method, path, &err)),
            ("GET" | "DELETE", Some(_)) => Err(format!("{method} {path}: 读方法不该有 body")),
            (_, Some(v)) => self
                .req_write(method, path)
                .send_json(v)
                .map_err(|err| request_error(method, path, &err)),
            (_, None) => self
                .req_write(method, path)
                .send_empty()
                .map_err(|err| request_error(method, path, &err)),
        }
    }

    pub fn expect_json(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value, String> {
        let (status, value) = self.json(method, path, body)?;
        if (200..300).contains(&status) {
            Ok(value)
        } else {
            // 保留服务端稳定业务码 `code`（如 FRIEND_TARGET_NOT_FOUND /
            // MEDIA_NOT_OWNER），供 FFI `WxlikeError.detail` 透传给壳做分流；
            // 状态码 `(status)` 必须放在字符串末尾，FFI `classify` 靠它识别
            // 401/403/其余。没有 code 的旧响应保持逐字不变。
            let error = value["error"].as_str().unwrap_or("request failed");
            match value["code"].as_str() {
                Some(code) if !code.is_empty() => Err(format!("{error} [{code}] ({status})")),
                _ => Err(format!("{error} ({status})")),
            }
        }
    }

    /// 带额外请求头的 JSON 写请求（典型是 `Idempotency-Key`）。
    ///
    /// 只用于写方法；错误格式与 [`Http::expect_json`] 完全一致，避免调用方
    /// 自己拼 URL/解析状态码而绕过统一错误分类。
    pub fn expect_json_with_headers(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
        headers: &[(&str, &str)],
    ) -> Result<serde_json::Value, String> {
        if !matches!(method, "POST" | "PUT" | "PATCH") {
            return Err(format!(
                "{method} {path}: expect_json_with_headers 只支持写方法"
            ));
        }
        let mut builder = self.req_write(method, path);
        for (key, value) in headers {
            builder = builder.header(*key, *value);
        }
        let payload = body.cloned().unwrap_or_else(|| serde_json::json!({}));
        let mut resp = builder
            .send_json(&payload)
            .map_err(|err| request_error(method, path, &err))?;
        let status = resp.status().as_u16();
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        let value =
            decode_json_body(status, &text).map_err(|err| format!("{method} {path}: {err}"))?;
        if (200..300).contains(&status) {
            Ok(value)
        } else {
            let error = value["error"].as_str().unwrap_or("request failed");
            match value["code"].as_str() {
                Some(code) if !code.is_empty() => Err(format!("{error} [{code}] ({status})")),
                _ => Err(format!("{error} ({status})")),
            }
        }
    }

    /// 2xx-or-bust for endpoints that return no body (204 and friends).
    pub fn expect_empty(
        &self,
        method: &str,
        path: &str,
        body: Option<&serde_json::Value>,
    ) -> Result<(), String> {
        // 同 `json()`：写方法无 body 也要走 `send_empty()`，`req()` 只收 GET/DELETE。
        let resp = match (method, body) {
            ("GET" | "DELETE", None) => self.req(method, path).call(),
            ("GET" | "DELETE", Some(_)) => {
                return Err(format!("{method} {path}: 读方法不该有 body"))
            }
            (_, Some(v)) => self.req_write(method, path).send_json(v),
            (_, None) => self.req_write(method, path).send_empty(),
        };
        match resp {
            Ok(resp) => Self::ok(resp),
            Err(err) => Err(format!("{method} {path}: {}", transport_text(&err))),
        }
    }

    /// Uploads bytes as the platform's multipart form (`bytes` + `sha256`).
    /// 上传媒体到统一 `/api/v1/*` 管线（#683 收口）。
    ///
    /// 旧单次 multipart `POST /api/media` 已删除；这里在客户端用 v1 已有
    /// `upload_start` → 分片 `upload_chunk` → `upload_complete` 适配，调用方
    /// 签名保持不变（UI/FFI 无需改形状）。
    ///
    /// * `public=true`（头像）→ `purpose=avatar`，完成后由服务端登记公开头像引用；
    /// * 其余 → `purpose=file`（聊天附件等）。`conv` 不再是上传会话字段：会话归属
    ///   由消息发送时的 media_ref 建立（v1 授权模型），此处仅保留参数兼容。
    /// * 返回值在 v1 `CompletedUpload` 基础上补 `media_id` 别名（= object_id），
    ///   旧调用方读 `media_id` 的代码继续可用。
    pub fn upload(
        &self,
        bytes: &[u8],
        content_type: &str,
        sha256: Option<&str>,
        conv: Option<&str>,
        public: bool,
    ) -> Result<serde_json::Value, String> {
        use sha2::Digest as _;
        let digest = hex::encode(sha2::Sha256::digest(bytes).as_slice());
        let _ = conv; // v1 会话不携带 conv；归属在消息发送的 media_ref 阶段建立。
        let purpose = if public { "avatar" } else { "file" };
        let name = format!("media-{}", &digest[..16.min(digest.len())]);

        // 1) 建会话：purpose/name/size/mime 必填，digest 可选（秒传/校验）。
        let start_body = serde_json::json!({
            "purpose": purpose,
            "name": name,
            "size": bytes.len() as u64,
            "mime": content_type,
            "digest": sha256.unwrap_or(&digest),
        });
        let (start_status, session) = self
            .json("POST", "/api/v1/uploads", Some(&start_body))
            .map_err(|e| format!("upload start: {e}"))?;
        if !http::StatusCode::from_u16(start_status)
            .map(|s| s.is_success())
            .unwrap_or(false)
        {
            return Err(format!("upload start failed: {start_status} {session}"));
        }
        let upload_id = session["upload_id"]
            .as_str()
            .ok_or_else(|| format!("upload start 响应缺少 upload_id: {session}"))?
            .to_string();
        let chunk_size = session["chunk_size"]
            .as_u64()
            .unwrap_or(8 * 1024 * 1024)
            .max(1);
        // 秒传：同属主对已就绪对象再次上传时，`upload_start` 直接把人话会话置为
        // `completed` 并带 `object_id`（`attach_if_instant`）；此时不能再送分片，
        // 否则 `upload_chunk` 对非 open 会话回 410 Gone。跳过分片直接走 complete
        // 拿 CompletedUpload（该接口对 Completed 会话幂等返回 object_id）。
        let instant = session["status"].as_str() == Some("completed")
            || session["object_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty());

        // 2) 按服务端 chunk_size 顺序分片上传（重复 offset 幂等）。
        if !instant {
            let mut offset = 0usize;
            while offset < bytes.len() {
                let end = (offset + chunk_size as usize).min(bytes.len());
                let chunk = &bytes[offset..end];
                let progress = self
                    .upload_chunk(&upload_id, offset as u64, chunk, None)
                    .map_err(|e| format!("upload chunk @{offset}: {e}"))?;
                if progress["complete"].as_bool().unwrap_or(false) {
                    break;
                }
                offset = end;
            }
        }

        // 3) 完成会话，拿到 object_id。
        let complete_body = serde_json::json!({ "digest": digest });
        let (complete_status, completed) = self
            .json(
                "POST",
                &format!("/api/v1/uploads/{upload_id}/complete"),
                Some(&complete_body),
            )
            .map_err(|e| format!("upload complete: {e}"))?;
        if !http::StatusCode::from_u16(complete_status)
            .map(|s| s.is_success())
            .unwrap_or(false)
        {
            return Err(format!(
                "upload complete failed: {complete_status} {completed}"
            ));
        }
        let object_id = completed["object_id"]
            .as_str()
            .ok_or_else(|| format!("upload complete 响应缺少 object_id: {completed}"))?
            .to_string();
        Ok(serde_json::json!({
            "media_id": object_id,
            "object_id": object_id,
            "size": completed["size"].as_u64().unwrap_or(bytes.len() as u64),
            "content_type": completed["mime"].as_str().unwrap_or(content_type),
            "digest": completed["digest"].as_str().unwrap_or(&digest),
            "upload_id": upload_id,
        }))
    }

    /// 上传 v1 可续传会话的一个分片：`PUT /api/v1/uploads/{upload_id}/chunks?offset={offset}`。
    ///
    /// 服务端（`crates/features/media/src/http.rs::upload_chunk`）按 **offset 顺序**
    /// 落盘：body 是原始字节，可选 `x-chunk-sha256` 头做分片摘要校验；重复 offset
    /// 且摘要一致时幂等重放。返回 `UploadProgress { upload_id, offset, declared_size, complete }`。
    ///
    /// 与 [`Self::upload`]（一次性 multipart `POST /api/media`）的区别：本方法走
    /// 上传会话的分片端点，offset 由调用方按已确认进度维护；它不负责建会话/完成，
    /// 那两步分别是 `media.upload.start` / `media.upload.complete`。
    ///
    /// 注意：`crates/cmd` 的 catalog 目前没有 `media.upload.part` 动作（本轮只读
    /// `crates/cmd`），所以 ffi 层直接调用本方法（Bearer 鉴权由 `prepare` 统一带上），
    /// 不走 `Executor::run`；catalog 注册是 CLI/桌面 parity 的后续项。
    pub fn upload_chunk(
        &self,
        upload_id: &str,
        offset: u64,
        bytes: &[u8],
        chunk_sha256: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        // upload_id 是服务端生成的 `up...` 不透明 id；拼进路径前先过字符集，防路径注入。
        if upload_id.is_empty()
            || !upload_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("upload_id 非法（只允许字母数字、`_`、`-`）".to_string());
        }
        let path = format!("/api/v1/uploads/{upload_id}/chunks?offset={offset}");
        let mut req = self
            .req_write("PUT", &path)
            .header("Content-Type", "application/octet-stream");
        if let Some(digest) = chunk_sha256.filter(|d| !d.is_empty()) {
            req = req.header("x-chunk-sha256", digest);
        }
        let mut resp = req
            .send(bytes)
            .map_err(|e| format!("upload chunk: {}", transport_text(&e)))?;
        if !resp.status().is_success() {
            // 404（会话不存在/过期）、409（offset 错位/摘要冲突）、413（分片过大）、
            // 400（摘要不符）都在这里带服务端 error 文案返回，ffi 归类后由 UI 显式失败，
            // 绝不返回假的分片回执。
            return Err(Self::status_error(resp));
        }
        resp.body_mut()
            .read_json::<serde_json::Value>()
            .map_err(|e| format!("upload chunk decode: {e}"))
    }

    /// 提交一个转码作业（multipart：`bytes` 文件 + 可选 `callback_url`）。
    ///
    /// 与 [`Self::upload`] 的区别只是目标路由和字段名——两处都用 `send_bytes` 手搭
    /// multipart，因为 `ureq` 的 `multipart` feature 会拖进 `mime` 依赖树，
    /// 而这里只需要两个字段。
    pub fn post_video_job(
        &self,
        bytes: &[u8],
        callback_url: Option<&str>,
    ) -> Result<serde_json::Value, String> {
        // 与 `upload` 同一套安全构造：随机 boundary、callback_url 防 CRLF 注入。
        let mut mp = MultipartBody::new()?;
        if let Some(url) = callback_url {
            mp.field("callback_url", url)?;
        }
        mp.file("bytes", "source", "application/octet-stream", bytes)?;
        let (boundary, body) = mp.finish()?;

        let mut resp = self
            .req_write("POST", "/api/video/jobs")
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .send(&body)
            .map_err(|e| format!("video job submit: {}", transport_text(&e)))?;
        if !resp.status().is_success() {
            return Err(Self::status_error(resp));
        }
        resp.body_mut()
            .read_json::<serde_json::Value>()
            .map_err(|e| format!("video job decode: {e}"))
    }

    /// Downloads an object; returns (bytes, content type).
    ///
    /// #683：旧 `GET /api/media/{id}`（含 `?thumb=1`）已删除。统一走 v1：
    /// 先 `POST /api/v1/objects/{id}/access` 取短期签名 URL，再 GET 该 URL
    /// （签名即 capability）。v1 返回原始对象，不再支持服务端缩略图参数；
    /// `thumb` 入参保留仅为调用方兼容，客户端可自行缩放。
    pub fn download(&self, media_id: &str, thumb: bool) -> Result<(Vec<u8>, String), String> {
        // media_id 拼进路径段：先过严格字符集，拒绝 `/`、`..`、`%2f` 等穿越形状。
        validate_url_path_segment(media_id, "media_id")?;
        let _ = thumb;

        // 1) 鉴权取签名 URL（owner / 公开引用 / 会话成员由 media 域判定）。
        let access_path = format!("/api/v1/objects/{media_id}/access");
        let (access_status, access) = self
            .json("POST", &access_path, None)
            .map_err(|e| format!("download access: {e}"))?;
        if access_status == http::StatusCode::NOT_FOUND.as_u16() {
            return Err("media not found".to_string());
        }
        if !http::StatusCode::from_u16(access_status)
            .map(|s| s.is_success())
            .unwrap_or(false)
        {
            let detail = access
                .get("error")
                .and_then(|e| e.as_str())
                .unwrap_or("access denied");
            return Err(format!(
                "download access failed ({access_status}): {detail}"
            ));
        }
        let signed_url = access["url"]
            .as_str()
            .ok_or_else(|| format!("access 响应缺少 url: {access}"))?;

        // 2) 用签名 URL 下载（query 内已含 exp/epoch/sig，capability 校验在服务端）。
        let resp = self
            .req("GET", signed_url)
            .call()
            .map_err(|e| format!("download: {}", transport_text(&e)))?;
        if resp.status() == http::StatusCode::NOT_FOUND {
            return Err("media not found".to_string());
        }
        if !resp.status().is_success() {
            return Err(Self::status_error(resp));
        }
        let content_type = content_type_of(&resp);
        // 有界读取：超限 fail-closed，不把无限响应体读进内存。
        let mut reader = resp.into_body().into_reader();
        let mut bytes = Vec::new();
        reader
            .by_ref()
            .take(MAX_DOWNLOAD_BYTES.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| format!("download read: {e}"))?;
        if bytes.len() as u64 > MAX_DOWNLOAD_BYTES {
            return Err(format!(
                "download 超过上限 {MAX_DOWNLOAD_BYTES} 字节，已停止读取"
            ));
        }
        Ok((bytes, content_type))
    }

    /// 经读根白名单读取本地文件（handler 唯一允许的碰盘入口）。
    pub fn read_allowed_local_file(&self, path: &str) -> Result<Vec<u8>, String> {
        read_local_file_under_roots(path, &self.file_roots, MAX_LOCAL_FILE_BYTES)
    }
}

/// Deterministic 1:1 conversation id; the one implementation lives in `wxlike_types`.
pub use wxlike_types::direct_conv_id;

impl Http {
    /// 登录并记住 token。
    pub fn register(&mut self, name: &str, password: &str) -> Result<serde_json::Value, String> {
        let reply = self.expect_json(
            "POST",
            "/api/register",
            Some(&serde_json::json!({ "name": name, "password": password })),
        )?;
        let token = reply["token"].as_str().map(str::to_string);
        self.store_token(token);
        Ok(reply)
    }

    pub fn login(&mut self, name: &str, password: &str) -> Result<serde_json::Value, String> {
        let reply = self.expect_json(
            "POST",
            "/api/login",
            Some(&serde_json::json!({ "name": name, "password": password })),
        )?;
        let token = reply["token"].as_str().map(str::to_string);
        self.store_token(token);
        Ok(reply)
    }

    pub fn me(&self) -> Result<serde_json::Value, String> {
        self.expect_json("GET", "/api/me", None)
    }

    /// P3 未读（信箱是唯一真相）。
    pub fn conv_unread(&self, conv: &str) -> Result<serde_json::Value, String> {
        validate_url_path_segment(conv, "conv")?;
        self.expect_json("GET", &format!("/api/conv/{conv}/unread"), None)
    }

    /// 把已读游标推到最新。
    pub fn mark_conv_read(&self, conv: &str) -> Result<serde_json::Value, String> {
        validate_url_path_segment(conv, "conv")?;
        self.expect_json(
            "POST",
            &format!("/api/conv/{conv}/read"),
            Some(&serde_json::json!({})),
        )
    }

    /// 复制一份并打上命令标记：这一次调用（以及它发的每个请求）都会带
    /// `X-Wxlike-Command`，服务端据此落审计。
    pub fn with_command(&self, id: &str) -> Self {
        let mut next = self.clone();
        next.command = Some(id.to_string());
        next
    }

    /// 带幂等键的 POST：服务端用同一个 key 重放时返回**第一次**的结果。
    ///
    /// 为什么只给写命令开这个口子：agent 会重试，而"建群"重试两次就是两个群。
    pub fn post_idempotent(
        &self,
        path: &str,
        body: &serde_json::Value,
        key: &str,
    ) -> Result<serde_json::Value, String> {
        let mut resp = self
            .req_write("POST", path)
            .header("Idempotency-Key", key)
            .send_json(body)
            .map_err(|e| format!("POST {path}: {}", transport_text(&e)))?;
        if !resp.status().is_success() {
            return Err(Self::status_error(resp));
        }
        resp.body_mut()
            .read_json::<serde_json::Value>()
            .map_err(|e| format!("decode {path}: {e}"))
    }

    /// 把已读游标推到指定 seq。
    pub fn mark_conv_read_upto(&self, conv: &str, seq: u64) -> Result<serde_json::Value, String> {
        validate_url_path_segment(conv, "conv")?;
        self.expect_json(
            "POST",
            &format!("/api/conv/{conv}/read"),
            Some(&serde_json::json!({ "seq": seq })),
        )
    }

    /// 五层差分指令（客户端据此决定全量拉还是增量拉）。
    pub fn conv_sync(&self, conv: &str, version: u64) -> Result<serde_json::Value, String> {
        validate_url_path_segment(conv, "conv")?;
        self.expect_json(
            "GET",
            &format!("/api/conv/{conv}/sync?version={version}"),
            None,
        )
    }
}

// ── #655 子线 F：读根白名单 / 路径段 / multipart 注入的本地负向测试 ──
#[cfg(test)]
mod security_tests {
    use super::*;
    use std::path::PathBuf;

    fn unique_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "wxlike-client-sec-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&d).expect("mkdir");
        d
    }

    #[test]
    fn empty_roots_deny_all_local_reads() {
        let err = read_local_file_under_roots("/etc/hostname", &[], 1024).unwrap_err();
        assert!(err.contains("LOCAL_FILE_READ_DISABLED"), "{err}");
    }

    #[test]
    fn allowed_root_reads_file_and_denies_outside_and_dotdot() {
        let root = unique_dir("root");
        let inside = root.join("ok.bin");
        std::fs::write(&inside, b"hello").expect("write");
        let bytes = read_local_file_under_roots(
            inside.to_str().unwrap(),
            std::slice::from_ref(&root),
            1024,
        )
        .expect("根内文件应可读");
        assert_eq!(bytes, b"hello");

        // 根外真实文件拒绝。
        let outside_dir = unique_dir("outside");
        let outside = outside_dir.join("secret.bin");
        std::fs::write(&outside, b"secret").expect("write");
        let err = read_local_file_under_roots(
            outside.to_str().unwrap(),
            std::slice::from_ref(&root),
            1024,
        )
        .unwrap_err();
        assert!(err.contains("LOCAL_FILE_ROOT_DENIED"), "{err}");

        // `..` 逃逸到根外拒绝（canonicalize 后前缀不匹配）。用真实的根外目录名
        // 拼 `root/../<outside_name>/escape.bin`，保证路径真实存在、只在根外。
        let escape = outside_dir.join("escape.bin");
        std::fs::write(&escape, b"x").expect("write");
        let outside_name = outside_dir.file_name().expect("dir name");
        let tricky = root.join("..").join(outside_name).join("escape.bin");
        let err = read_local_file_under_roots(
            tricky.to_str().unwrap(),
            std::slice::from_ref(&root),
            1024,
        )
        .unwrap_err();
        assert!(err.contains("LOCAL_FILE_ROOT_DENIED"), "{err}");

        // 根内的 `..` 规范化后仍在根内，应允许（不误伤合法相对路径）。
        let inner_sub = root.join("sub");
        std::fs::create_dir_all(&inner_sub).expect("mkdir sub");
        let still_inside = root.join("sub/../ok.bin");
        assert!(
            read_local_file_under_roots(
                still_inside.to_str().unwrap(),
                std::slice::from_ref(&root),
                1024
            )
            .is_ok(),
            "根内 .. 规范化后应允许"
        );

        std::fs::remove_dir_all(&root).expect("cleanup root");
        std::fs::remove_dir_all(&outside_dir).expect("cleanup outside");
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escape_is_denied() {
        use std::os::unix::fs::symlink;
        let root = unique_dir("sym-root");
        let outside = unique_dir("sym-out");
        let secret = outside.join("secret.bin");
        std::fs::write(&secret, b"secret").expect("write");
        let link = root.join("link");
        symlink(&secret, &link).expect("symlink");
        let err =
            read_local_file_under_roots(link.to_str().unwrap(), std::slice::from_ref(&root), 1024)
                .unwrap_err();
        assert!(err.contains("LOCAL_FILE_ROOT_DENIED"), "{err}");
        std::fs::remove_dir_all(&root).expect("cleanup root");
        std::fs::remove_dir_all(&outside).expect("cleanup outside");
    }

    #[test]
    fn oversize_file_fails_closed_without_reading_all() {
        let root = unique_dir("big");
        let big = root.join("big.bin");
        std::fs::write(&big, vec![0u8; 11]).expect("write");
        let err =
            read_local_file_under_roots(big.to_str().unwrap(), std::slice::from_ref(&root), 10)
                .unwrap_err();
        assert!(err.contains("LOCAL_FILE_TOO_LARGE"), "{err}");
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn missing_file_inside_root_is_not_found() {
        let root = unique_dir("missing");
        let missing = root.join("nope.bin");
        let err = read_local_file_under_roots(
            missing.to_str().unwrap(),
            std::slice::from_ref(&root),
            1024,
        )
        .unwrap_err();
        assert!(err.contains("MEDIA_PART_FILE_NOT_FOUND"), "{err}");
        std::fs::remove_dir_all(&root).expect("cleanup");
    }

    #[test]
    fn path_segment_validator_blocks_traversal_and_encoded() {
        for bad in [
            "g-1/../../blocks/victim",
            "g-1\\..\\x",
            "..",
            ".",
            "%2e%2e",
            "a/b",
            "a%2fb",
            "a b",
            "",
            "a?x",
            "a#x",
        ] {
            assert!(
                validate_url_path_segment(bad, "conv").is_err(),
                "{bad} 必须被拒"
            );
        }
        for ok in ["g-1", "d-alice~bob", "up_ab12cd", "c0ffee01", "a-b_c~d"] {
            assert!(validate_url_path_segment(ok, "conv").is_ok(), "{ok} 应通过");
        }
    }

    #[test]
    fn multipart_boundary_is_random_and_safe() {
        let b1 = random_multipart_boundary().expect("boundary");
        let b2 = random_multipart_boundary().expect("boundary");
        assert_ne!(b1, b2, "boundary 必须不可预测/唯一");
        assert!(b1.starts_with("wxlike-"));
        assert!(b1.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    }

    #[test]
    fn multipart_rejects_crlf_and_quote_in_tokens() {
        assert!(validate_multipart_token("a\r\nb", "字段名").is_err());
        assert!(validate_multipart_token("a\"b", "文件名").is_err());
        assert!(validate_multipart_token("", "x").is_err());
        assert!(validate_multipart_token("ok-name", "x").is_ok());
    }

    #[test]
    fn multipart_builder_rejects_injected_field_value() {
        let mut mp = MultipartBody::new().expect("new");
        assert!(mp.field("conv", "g-1\r\nX-Inject: yes").is_err());
        mp.field("conv", "g-1").expect("合法字段");
        mp.file("bytes", "blob", "text/plain", b"x")
            .expect("合法文件段");
        let (boundary, body) = mp.finish().expect("finish");
        let text = String::from_utf8(body).expect("utf8");
        assert!(text.contains("name=\"conv\""));
        assert!(text.contains(&boundary));
        assert!(
            text.ends_with(&format!("--{boundary}--\r\n")),
            "must close multipart body with final boundary delimiter"
        );
        assert!(!text.contains("X-Inject"), "CRLF 注入值不得进入 body");
    }
}

// ── #685：HTTP 错误分层分类与状态后缀解析（纯映射，无网络） ──
#[cfg(test)]
mod transport_classification_tests {
    use super::*;

    #[test]
    fn connection_markers_classified_as_network() {
        for message in [
            "GET /api/x: Connection Failed: Connect error: connection refused (os error 111)",
            "GET /api/x: Connection Failed: DNS failed",
            "GET /api/x: Connection Failed: connection failed",
            "GET /api/x: Connection Failed: Connect error: timed out",
            "PATCH /api/x: Connection Failed: Connect error: connection reset",
        ] {
            assert_eq!(
                classify_http_error(message),
                HttpErrorKind::Network,
                "{message}"
            );
        }
    }

    #[test]
    fn parse_and_usage_errors_classified_as_protocol() {
        assert_eq!(
            classify_http_error("GET /api/x: 响应体不是合法 JSON（HTTP 200）：expected value"),
            HttpErrorKind::Protocol
        );
        assert_eq!(
            classify_http_error("GET /api/x: 读方法不该有 body"),
            HttpErrorKind::Protocol
        );
        // 非 2xx 非 JSON 已在 Http::json 内合成 Ok 响应，不会以 Err 到达这里；
        // 但任何不带连接标记的错误文案都按协议层处理，不压成离线。
        assert_eq!(
            classify_http_error("some unexpected error"),
            HttpErrorKind::Protocol
        );
    }

    #[test]
    fn trailing_status_parsed_from_upload_errors() {
        assert_eq!(parse_trailing_status("already exists (409)"), Some(409));
        assert_eq!(parse_trailing_status("server error (500)"), Some(500));
        assert_eq!(parse_trailing_status("HTTP 404: not found"), None);
        assert_eq!(parse_trailing_status("no status suffix"), None);
        assert_eq!(parse_trailing_status("(abc)"), None);
        assert_eq!(parse_trailing_status("()"), None);
    }
}
