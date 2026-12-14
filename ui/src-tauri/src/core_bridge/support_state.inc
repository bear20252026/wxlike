// support 碎片 1/6：桥状态与能力目录（CoreState/BridgeError/CoreReply、
// 常量、IMPLEMENTED_ACTIONS/STUBBED_ACTIONS）。由 support.inc 按序 include。

use std::sync::atomic::AtomicBool;

impl BridgeError {
    fn code(&self) -> &'static str {
        // @@gen:bridge-error-code BEGIN
        match self {
            BridgeError::Unauth(_) => "UNAUTHENTICATED",
            BridgeError::Forbidden(_) => "FORBIDDEN",
            BridgeError::Permission(_) => "FORBIDDEN",
            BridgeError::Validation(_) => "VALIDATION",
            BridgeError::Conflict(_) => "CONFLICT",
            BridgeError::Confirmation(_) => "REQUIRES_CONFIRMATION",
            BridgeError::RateLimited(_) => "RATE_LIMITED",
            BridgeError::Dependency(_) => "DEPENDENCY_UNAVAILABLE",
            BridgeError::NotImpl(_) => "NOT_IMPLEMENTED",
            BridgeError::Offline(_) => "OFFLINE",
            BridgeError::NotFound(_) => "NOT_FOUND",
            BridgeError::Io(_) => "IO_ERROR",
            BridgeError::Cancelled(_) => "CANCELLED",
            BridgeError::NotReady(_) => "NOT_READY",
            BridgeError::Other(_) => "INTERNAL",
            BridgeError::Domain { code, .. } => code,
        }
// @@gen:bridge-error-code END
    }
    fn message(&self) -> &str {
        match self {
            BridgeError::Unauth(m)
            | BridgeError::Forbidden(m)
            | BridgeError::Permission(m)
            | BridgeError::Validation(m)
            | BridgeError::Conflict(m)
            | BridgeError::Confirmation(m)
            | BridgeError::RateLimited(m)
            | BridgeError::NotImpl(m)
            | BridgeError::Dependency(m)
            | BridgeError::Offline(m)
            | BridgeError::NotFound(m)
            | BridgeError::Io(m)
            | BridgeError::Cancelled(m)
            | BridgeError::NotReady(m)
            | BridgeError::Other(m)
            | BridgeError::Domain { message: m, .. } => m,
        }
    }
    fn retryable(&self) -> bool {
        match self {
            BridgeError::Offline(_) | BridgeError::RateLimited(_) => true,
            // 域错误的可重试性由适配层按内核错误分类显式给出。
            BridgeError::Domain { retryable, .. } => *retryable,
            _ => false,
        }
    }
}

/// 未类型化上游 `String` 错误（如 `state.me()?`、`raw_json(...)?`）的**确定性兜底**：
/// 一律映射为 [`BridgeError::Other`]（线协议码 `INTERNAL`），原文保留在 message 中。
///
/// 这里**不做子串启发式分类**：旧实现按 `"401"/"403"/"connect"/"timeout"` 等小写子串
/// 猜成 UNAUTHENTICATED/OFFLINE/VALIDATION，脆弱且会误判；统一错误模型要求需要精确
/// 错误码/可重试性的调用方**显式构造对应变体**（如 `BridgeError::Unauth(..)`、
/// `BridgeError::Validation(..)`），线协议码单一源为 `contracts/error-codes.json`。
/// 保留本 impl 仅为让既有 `?` 站点（含 Wave 2 并行维护的 messaging.inc）编译，
/// 新代码应优先显式构造，不要再依赖隐式转换。
impl From<String> for BridgeError {
    fn from(message: String) -> Self {
        BridgeError::Other(message)
    }
}

// @@gen:error-code-meta BEGIN
// 由 scripts/gen-contract.py 从单一源生成，勿手改；改单一源后重跑本脚本。
/// 错误码元数据（retriable/http_status），单一源 contracts/error-codes.json。
pub const BRIDGE_ERROR_CODE_META: &[(&str, bool, u16)] = &[
    ("UNAUTHENTICATED", false, 401),
    ("FORBIDDEN", false, 403),
    ("VALIDATION", false, 400),
    ("CONFLICT", false, 409),
    ("REQUIRES_CONFIRMATION", false, 409),
    ("RATE_LIMITED", true, 429),
    ("DEPENDENCY_UNAVAILABLE", true, 503),
    ("NOT_IMPLEMENTED", false, 501),
    ("OFFLINE", true, 503),
    ("NOT_FOUND", false, 404),
    ("IO_ERROR", false, 500),
    ("CANCELLED", false, 499),
    ("NOT_READY", false, 503),
    ("INTERNAL", false, 500),
    ("TRANSLATION_CONSENT_REQUIRED", false, 403),
    ("TRANSLATION_RATE_LIMITED", true, 429),
    ("TRANSLATION_INVALID_ARGUMENT", false, 400),
    ("TRANSLATION_TIMEOUT", true, 504),
    ("TRANSLATION_CANCELLED", false, 499),
    ("TRANSLATION_NO_NETWORK", true, 503),
    ("TRANSLATION_UPSTREAM_RATE_LIMITED", true, 429),
    ("TRANSLATION_UPSTREAM_UNAVAILABLE", true, 503),
    ("TRANSLATION_UNAUTHORIZED", false, 401),
    ("TRANSLATION_BAD_RESPONSE", false, 502),
    ("TRANSLATION_DISABLED", false, 503),
    ("TRANSLATION_SERVER_PROXY_UNCONFIGURED", false, 503),
    ("TRANSLATION_INTERNAL", false, 500),
];
// @@gen:error-code-meta END

// 错误分类不再使用 `impl From<String>` 的子串启发式（401/403/timeout 猜变体）：
// 调用方必须显式构造 BridgeError 变体；线协议码表由 contracts/error-codes.json
// 经 scripts/gen-contract.py 生成（见上方 @@gen:bridge-error-code 与 @@gen:error-code-meta）。

/// Q-26：桥层读取 Tauri 托管状态的**唯一入口**（trait 扩展方法）。
///
/// 所有 `app.state::<T>()` 都收口到 `app.bridge_state::<T>()`：Tauri v2 的
/// `AppHandle::state` 在状态缺失时会 **panic**（早期启动路径/装配遗漏时直接中断
/// 进程）；本方法改用 `try_state`，缺失时返回 [`BridgeError::NotReady`]（线协议
/// `NOT_READY`），由调用方转成错误信封或让后台线程退出，绝不 abort。
///
/// 运行时 `R` 由接收者 `AppHandle<R>` 固定，方法只显式暴露状态类型 `T`，与 Tauri
/// 自带的 `state::<T>()` 调用形态一致，避免自由函数双泛型的 turbofish 歧义。
///
/// 注册（`.manage(...)`）只允许出现在组合根 `lib.rs::run`；本访问器**不做**
/// 惰性 `manage` 兜底——那会把装配遗漏伪装成"已就绪"，属 admin bypass。
pub(crate) trait BridgeStateExt {
    fn bridge_state<'a, T>(&'a self) -> Result<tauri::State<'a, T>, BridgeError>
    where
        T: Send + Sync + 'static;
}

impl<R: tauri::Runtime> BridgeStateExt for tauri::AppHandle<R> {
    fn bridge_state<'a, T>(&'a self) -> Result<tauri::State<'a, T>, BridgeError>
    where
        T: Send + Sync + 'static,
    {
        self.try_state::<T>().ok_or_else(|| {
            BridgeError::NotReady(format!(
                "核心状态尚未就绪（{} 未注册），请稍后重试",
                std::any::type_name::<T>()
            ))
        })
    }
}

impl CoreReply {
    pub(crate) fn ok(data: Value) -> Self {
        CoreReply::Ok { ok: true, data }
    }

    /// 构造统一错误信封（与 `core_dispatch` 同一 [`CoreReply`]/[`CoreError`] 形状）。
    /// `code` 必须是契约错误码（`FORBIDDEN`/`VALIDATION`/`INTERNAL` 等）；
    /// 第二命令面（如 `win_control`）的拒绝/失败必须走这里，不再返回裸 `Err(String)`。
    pub(crate) fn error(code: &'static str, message: String, request_id: &str) -> Self {
        CoreReply::Err {
            ok: false,
            error: CoreError {
                code,
                message,
                retryable: false,
                retry_after_ms: None,
                request_id: request_id.to_string(),
            },
        }
    }

    /// 把桥内 [`BridgeError`] 转成统一错误信封（供 `core_subscribe` 等非
    /// `core_dispatch` 命令面复用，保证 NOT_READY 等新码形状一致）。
    pub(crate) fn from_bridge_error(err: &BridgeError, request_id: &str) -> Self {
        Self::error(err.code(), err.message().to_string(), request_id)
    }

    /// 把桥内 [`BridgeError`] 直接序列化为命令面裸 `Value` 错误信封（供
    /// `core_subscribe` 等返回 `serde_json::Value` 的命令复用）。序列化本身失败时
    /// 用等价 `json!` 兜底（保留 code/message/request_id），保证绝不 panic/abort。
    pub(crate) fn bridge_error_to_value(err: &BridgeError, request_id: &str) -> Value {
        let reply = Self::from_bridge_error(err, request_id);
        serde_json::to_value(reply).unwrap_or_else(|_| {
            serde_json::json!({
                "ok": false,
                "error": {
                    "code": err.code(),
                    "message": err.message(),
                    "retryable": false,
                    "request_id": request_id,
                }
            })
        })
    }

    fn from_result(result: Result<Value, BridgeError>, request_id: &str) -> Self {
        match result {
            Ok(data) => CoreReply::ok(data),
            Err(err) => CoreReply::Err {
                ok: false,
                error: CoreError {
                    code: err.code(),
                    message: err.message().to_string(),
                    retryable: err.retryable(),
                    retry_after_ms: None,
                    request_id: request_id.to_string(),
                },
            },
        }
    }
}

/// 平台能力的**运行时探测结果**（首次 `core_capabilities` 时 `ensure_platform_caps`
/// 懒探测并缓存；keyring 后台探测完成后回填；`capabilities(core)` 只读这份缓存，绝不硬编码 `true`）。
///
/// 每个 bool 都对应一次真实探测：钥匙串走 keyring 探针键 set/get/delete；
/// 通知/自启走插件功能调用；快捷键/对话框/剪贴板走插件托管状态是否存在；
/// 托盘走一次 build+drop 探针图标。未探测（如单元测试直接 `CoreState::new()`）时
/// 全部为 `false`——宁可保守报不可用，也不在没探测时谎报能力。
#[derive(Clone, Default, Debug)]
pub(crate) struct PlatformCaps {
    pub secrets_os_backed: bool,
    pub tray: bool,
    pub notifications: bool,
    pub autostart: bool,
    pub global_shortcuts: bool,
    pub file_picker: bool,
    pub clipboard: bool,
}

/// 桥自身的状态（与 AppState 分开管理：只放会话投影、锁、上传摘要、事件日志）。
pub struct CoreState {
    /// 当前会话投影的账号部分（user_id/name/avatar）。
    account: Mutex<Option<Value>>,
    lock: Mutex<LockState>,
    /// 上传会话的常量内存增量 SHA-256 累加器（只存哈希器，不缓存分片字节）。
    upload_digests: Mutex<HashMap<String, UploadDigestState>>,
    event_seq: AtomicU64,
    /// 本进程事件流的标识：游标只在同一 epoch 内可比（见 [`subscribe`]）。
    epoch: String,
    /// `emit_core` 发过的信封日志 + 补发去重表（见 [`subscribe`]）。
    events: Mutex<EventJournal>,
    /// QR 登录轮询的代次：新一次 create/取消会抬版本，旧线程自灭。
    qr_poll_generation: AtomicU64,
    qr_active: Mutex<Option<String>>,
    /// 平台能力运行时探测缓存（Mutex：同步探测先写，后台 keyring 探测完成后回填
    /// secrets_os_backed；capabilities 只读这份缓存）。
    platform_caps: Mutex<PlatformCaps>,
    /// 同步能力探测是否已发起（ensure_platform_caps 只跑一次；keyring 后台线程另算）。
    caps_probed: AtomicBool,
    /// 事件持久化层最近一次写入是否成功（失败置 false，订阅回执 persisted 据此如实反映）。
    persist_health: AtomicBool,
    /// 事件持久化写入失败累计次数（记账，不静默丢）。
    persist_failures: AtomicU64,
    /// secrets 后端的**运行时已确认**状态：首次成功读写前为 None（status 报 unknown，
    /// 不乐观报 file）；成功后写入 OsKeychain/EncryptedFile。
    secrets_runtime: Mutex<Option<SecretsBackend>>,
    /// Windows 密钥文件 ACL 收紧结果（None=非 Windows 或尚未尝试；Some 为真实执行结果）。
    secrets_acl: Mutex<Option<SecretsAclStatus>>,
    /// `messaging.send` 客户端幂等去重缓存（契约 §4.2）：同 key 重发直接返回首次结果，
    /// 不二次发送、不二次 emit `message.created`；只缓存成功 / `LOCAL_QUEUED`，错误不缓存。
    /// 内存表是同进程快路径；挂了 [`SendDedupeStore`] 后结果与在途 marker 落盘，
    /// 跨进程 / 重启仍可去重（见 send_dedupe_store.inc 与 docs/desktop-messaging-idempotency.md）。
    send_dedupe: Mutex<SendDedupeCache>,
    /// 进行中占位完成/失败时唤醒等待同一 key 的并发请求（合并并发发送）。
    send_dedupe_cv: Condvar,
}

/// Windows 密钥文件 DACL 收紧（icacls）的真实执行结果，供 capabilities notes 如实反映。
#[derive(Clone, Debug, Default)]
pub(crate) struct SecretsAclStatus {
    pub ok: bool,
    pub error: String,
}

#[derive(Default)]
struct LockState {
    locked: bool,
    /// 锁口令的 sha256（未设置 = None，此时解锁不需要口令）。
    passcode_sha: Option<String>,
}

/// 上传会话的**常量内存**增量摘要状态（不是字节缓冲）。
///
/// native `POST /api/v1/uploads/{id}/complete` 强制校验原始文件 SHA-256，而前端只在
/// 分片流经时给分片摘要；桥在 part 转发时对连续新偏移累计一个 [`Sha256`]，complete 时
/// 产出真实摘要。只存哈希器与下一个连续字节偏移，不缓存任何分片字节（旧的
/// `UploadSession.buf: Vec<u8>` 内存缓冲已随真实转发删除）。
struct UploadDigestState {
    hasher: Sha256,
    next_offset: u64,
}

impl UploadDigestState {
    fn new() -> Self {
        Self {
            hasher: Sha256::new(),
            next_offset: 0,
        }
    }
}

/// 有界事件环形日志（`core_subscribe` 的补发来源）。
///
/// 只在内存：本地 SQLite 存的是消息/会话投影，不是事件流，跨进程重启无历史可
/// 言——所以 [`subscribe`] 对"游标来自上一个进程"如实报 gap，让调用方重新拉列表。
#[derive(Default)]
struct EventJournal {
    /// `(seq, 信封)`，按 seq 升序；超过 [`JOURNAL_CAP`] 时挤掉最旧的。
    entries: VecDeque<(u64, Value)>,
    /// 已被挤掉的最高 seq：补发窗口若落在这之下就说明中间有洞。
    dropped_through: u64,
    /// 去重表：`游标 -> 该游标已经补发到的最高 seq`。同一游标反复
    /// 卸载重订不会二次投递（#296 要求的 "not double-deliver"）。
    resumed: HashMap<String, u64>,
}

/// `messaging.send` 的客户端幂等去重缓存（契约 §4.2）。
///
/// `entries` 是同进程快路径（含 Condvar 合并）；`store` 为 `Some` 时，成功结果与
/// 跨进程在途 marker 同时落盘（[`SendDedupeStore`]），重启 / 同机多进程仍可命中。
/// `store = None`（单测直接 `CoreState::new()`、无头 mock）时退化为纯进程内缓存，
/// 跨进程重启后丢失——此时同 key 重发只能依赖服务端自身去重（本桥不保证）。
struct SendDedupeCache {
    /// key = `(conv_id, 幂等键或 client_msg_id)`；值为已完成结果或进行中占位。
    entries: HashMap<SendDedupeKey, SendDedupeEntry>,
    /// 跨进程 / 重启持久层；None = 纯内存模式（单测 / 未装配）。
    store: Option<Arc<SendDedupeStore>>,
}

/// 去重缓存键：会话 + 幂等令牌（请求级 idempotency_key 优先，缺省退回 client_msg_id）。
type SendDedupeKey = (String, String);

#[derive(Clone)]
enum SendDedupeEntry {
    /// 首次发送已完成且可复用：完整返回值 + 完成时间（TTL）/最近取用时间（LRU）。
    Done {
        value: Value,
        at_ms: u64,
        last_used_ms: u64,
    },
    /// 首个请求正在锁外执行网络发送；并发同 key 请求等待它，不重复发出。
    InFlight { started_at_ms: u64 },
}

/// `send_dedupe_begin` 的裁决结果。
enum SendDedupeBegin {
    /// 本调用成为发送者：发送结束后必须调用 `send_dedupe_complete`/`send_dedupe_abort`。
    Leader,
    /// 命中新鲜的已完成缓存，直接返回该值。
    Cached(Value),
    /// 同 key 已有进行中的发送，调用方应 `send_dedupe_wait` 等待。
    InFlight,
}

impl CoreState {
    pub fn new() -> Self {
        Self {
            account: Mutex::new(None),
            lock: Mutex::new(LockState::default()),
            upload_digests: Mutex::new(HashMap::new()),
            event_seq: AtomicU64::new(1),
            epoch: new_epoch(),
            events: Mutex::new(EventJournal::default()),
            qr_poll_generation: AtomicU64::new(0),
            qr_active: Mutex::new(None),
            platform_caps: Mutex::new(PlatformCaps::default()),
            caps_probed: AtomicBool::new(false),
            persist_health: AtomicBool::new(true),
            persist_failures: AtomicU64::new(0),
            secrets_runtime: Mutex::new(None),
            secrets_acl: Mutex::new(None),
            send_dedupe: Mutex::new(SendDedupeCache {
                entries: HashMap::new(),
                store: None,
            }),
            send_dedupe_cv: Condvar::new(),
        }
    }

    /// 挂上跨进程 / 重启持久化去重层（生产装配见 `install_send_dedupe_store`）。
    pub(crate) fn attach_send_dedupe_store(&self, store: Arc<SendDedupeStore>) {
        self.send_dedupe
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .store = Some(store);
    }

    /// 测试 / 便携装配：用指定数据目录创建带持久层的 CoreState（目录由调用方管理，
    /// 单测必须传 tempdir，禁止写用户真实数据目录）。
    pub(crate) fn new_with_dedupe_dir(dir: &std::path::Path) -> std::io::Result<Self> {
        let store = Arc::new(SendDedupeStore::new(dir)?);
        let core = Self::new();
        core.attach_send_dedupe_store(store);
        Ok(core)
    }

    /// 缓存平台能力探测结果（同步探测先写一份；后台 keyring 探测再回填单字段）。
    pub(crate) fn set_platform_caps(&self, caps: PlatformCaps) {
        *self.platform_caps.lock().unwrap_or_else(PoisonError::into_inner) = caps;
    }

    /// 后台 keyring 探测完成后只回填 secrets_os_backed，不动其它已探测 flag。
    pub(crate) fn set_secrets_os_backed(&self, backed: bool) {
        self.platform_caps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .secrets_os_backed = backed;
    }

    /// 读取平台能力探测结果；未探测时返回全 false 的保守默认值。
    pub(crate) fn platform_caps(&self) -> PlatformCaps {
        self.platform_caps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 事件持久化写入成功记账。
    pub(crate) fn record_persist_ok(&self) {
        self.persist_health.store(true, Ordering::Relaxed);
    }

    /// 事件持久化写入失败记账（累计次数 + 健康位 false），订阅回执据此报 persisted=false。
    pub(crate) fn record_persist_failure(&self) {
        self.persist_health.store(false, Ordering::Relaxed);
        self.persist_failures.fetch_add(1, Ordering::Relaxed);
    }

    /// 持久化层当前是否健康（最近一次写入成功/未失败）。
    pub(crate) fn persist_available(&self) -> bool {
        self.persist_health.load(Ordering::Relaxed)
    }

    /// 记录 secrets 后端的运行时确认结果（首次成功读写后调用）。
    pub(crate) fn record_secrets_backend(&self, backend: SecretsBackend) {
        *self.secrets_runtime.lock().unwrap_or_else(PoisonError::into_inner) = Some(backend);
    }

    /// 读运行时已确认的 secrets 后端（未确认 = None，status 据此报 unknown）。
    pub(crate) fn secrets_runtime(&self) -> Option<SecretsBackend> {
        self.secrets_runtime
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 记录 Windows 密钥文件 ACL 收紧结果。
    pub(crate) fn record_secrets_acl(&self, status: SecretsAclStatus) {
        *self.secrets_acl.lock().unwrap_or_else(PoisonError::into_inner) = Some(status);
    }

    /// 读 Windows 密钥文件 ACL 状态（None = 非 Windows/未尝试）。
    pub(crate) fn secrets_acl_status(&self) -> Option<SecretsAclStatus> {
        self.secrets_acl
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    // ---- messaging.send 幂等去重（契约 §4.2）----

    /// 去重入口：有 key 时按 key 合并/缓存，无 key 时直接执行 `run`（保持原行为）。
    ///
    /// 锁只在查/写缓存的短临界区内持有；`run`（网络发送 + emit）在锁外执行，
    /// 绝不跨阻塞发送持有锁。并发同 key：首个调用成为 Leader，其余在
    /// [`send_dedupe_wait`] 上等待同一次结果，不会各发一条。
    pub(crate) fn send_dedupe<F>(
        &self,
        key: Option<&SendDedupeKey>,
        run: F,
    ) -> Result<Value, BridgeError>
    where
        F: FnOnce() -> Result<Value, BridgeError>,
    {
        let Some(key) = key else {
            return run();
        };
        loop {
            match self.send_dedupe_begin(key) {
                SendDedupeBegin::Cached(value) => return Ok(value),
                SendDedupeBegin::Leader => {
                    let outcome = run();
                    match &outcome {
                        Ok(value) if send_result_cacheable(value) => {
                            self.send_dedupe_complete(key, value.clone());
                        }
                        Ok(_) => {
                            // 理论上不会发生：message_send 的 Ok 只有 SERVER_ACCEPTED/
                            // LOCAL_QUEUED；保守起见不缓存未知形状，移除占位让后续可重试。
                            self.send_dedupe_abort(key);
                        }
                        Err(_) => {
                            // 错误不缓存：移除进行中占位，允许后续请求重试。
                            self.send_dedupe_abort(key);
                        }
                    }
                    return outcome;
                }
                SendDedupeBegin::InFlight => match self.send_dedupe_wait(key) {
                    Some(value) => return Ok(value),
                    None => continue, // 占位被失败方移除或等待超时：重新竞争 Leader
                },
            }
        }
    }

    /// 查缓存并原子占位：新鲜 Done → Cached；已有 InFlight → InFlight；
    /// 过期 Done/缺失 → 成为候选 Leader（有持久层时再做跨进程磁盘 claim）。
    ///
    /// 阶段 A 在**一把内存锁**内完成"检查 + 插入 InFlight 占位"，保证同进程并发
    /// 只有一个候选；阶段 B 释放锁后做磁盘 claim（OS 锁 + 文件 IO，短事务，绝不跨
    /// 网络发送）。磁盘 claim 结果再回锁落内存：Cached 覆盖占位、InFlight 走等待、
    /// Leader 直接发送。
    fn send_dedupe_begin(&self, key: &SendDedupeKey) -> SendDedupeBegin {
        let now = wxlike_core::types::now_ms();
        // 阶段 A：内存快路径 + 候选占位（原子）。
        let store = {
            let mut cache = self.send_dedupe.lock().unwrap_or_else(PoisonError::into_inner);
            match cache.entries.get(key).cloned() {
                Some(SendDedupeEntry::Done { value, at_ms, .. }) => {
                    if now.saturating_sub(at_ms) <= SEND_DEDUPE_TTL_MS {
                        if let Some(SendDedupeEntry::Done { last_used_ms, .. }) =
                            cache.entries.get_mut(key)
                        {
                            *last_used_ms = now;
                        }
                        return SendDedupeBegin::Cached(value);
                    }
                    // 内存条目过期：占位覆盖，进入磁盘 claim（另一进程可能已写新鲜结果）。
                    cache.entries.insert(
                        key.clone(),
                        SendDedupeEntry::InFlight { started_at_ms: now },
                    );
                    cache.store.clone()
                }
                Some(SendDedupeEntry::InFlight { .. }) => return SendDedupeBegin::InFlight,
                None => {
                    cache.entries.insert(
                        key.clone(),
                        SendDedupeEntry::InFlight { started_at_ms: now },
                    );
                    cache.store.clone()
                }
            }
        };

        let Some(store) = store else {
            // 无持久层（单测 / 无头 mock）：占位已在阶段 A 插入，本调用即 Leader。
            return SendDedupeBegin::Leader;
        };

        // 阶段 B：锁外跨进程 claim（OS 锁仅在文件读写期间持有）。
        match store.claim(key, now) {
            Ok(SendDedupeClaim::Cached(value)) => {
                let mut cache = self.send_dedupe.lock().unwrap_or_else(PoisonError::into_inner);
                cache.entries.insert(
                    key.clone(),
                    SendDedupeEntry::Done {
                        value: value.clone(),
                        at_ms: now,
                        last_used_ms: now,
                    },
                );
                SendDedupeBegin::Cached(value)
            }
            Ok(SendDedupeClaim::InFlight) => {
                // 另一进程在途：内存占位已在阶段 A 插入，走 Condvar + 磁盘轮询等待。
                SendDedupeBegin::InFlight
            }
            Ok(SendDedupeClaim::Leader) => {
                // 磁盘 marker 与内存占位均已就位：本调用成为发送者。
                SendDedupeBegin::Leader
            }
            Err(e) => {
                // 磁盘不可用（权限 / 损坏）：降级纯内存，占位已在阶段 A，不阻断发送。
                eprintln!("[send-dedupe] 磁盘 claim 失败，降级进程内去重：{e}");
                SendDedupeBegin::Leader
            }
        }
    }

    /// 等待同 key 的进行中发送完成：完成返回首次结果；占位消失（失败/超时）返回 None。
    ///
    /// 同进程 leader 完成时 notify Condvar；跨进程 leader 不会 notify 本进程，
    /// 因此挂了持久层时每 ~100ms 额外轮询磁盘 marker/record。
    fn send_dedupe_wait(&self, key: &SendDedupeKey) -> Option<Value> {
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_millis(SEND_DEDUPE_WAIT_TIMEOUT_MS);
        loop {
            // 1) 内存快查（短锁）。
            let store = {
                let cache = self.send_dedupe.lock().unwrap_or_else(PoisonError::into_inner);
                match cache.entries.get(key) {
                    Some(SendDedupeEntry::Done { value, .. }) => return Some(value.clone()),
                    Some(SendDedupeEntry::InFlight { .. }) => cache.store.clone(),
                    None => return None,
                }
            };

            // 2) 磁盘轮询（跨进程 leader 完成后这里能读到 Done）。
            if let Some(store) = &store {
                let now = wxlike_core::types::now_ms();
                match store.poll(key, now) {
                    Ok(Some(value)) => {
                        let mut cache =
                            self.send_dedupe.lock().unwrap_or_else(PoisonError::into_inner);
                        cache.entries.insert(
                            key.clone(),
                            SendDedupeEntry::Done {
                                value: value.clone(),
                                at_ms: now,
                                last_used_ms: now,
                            },
                        );
                        return Some(value);
                    }
                    Ok(None) => {}
                    Err(e) => eprintln!("[send-dedupe] 磁盘轮询失败：{e}"),
                }
            }

            // 3) 等同进程 Condvar 通知（最多 100ms），避免空转；超时后回到循环重查。
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return None;
            }
            let wait = remaining.min(std::time::Duration::from_millis(100));
            let cache = self.send_dedupe.lock().unwrap_or_else(PoisonError::into_inner);
            let (guard, _) = self
                .send_dedupe_cv
                .wait_timeout(cache, wait)
                .unwrap_or_else(|e| e.into_inner());
            drop(guard);
        }
    }

    /// 发送成功后回填 Done（含容量淘汰），唤醒等待者，并把结果落盘（跨进程/重启可命中）。
    fn send_dedupe_complete(&self, key: &SendDedupeKey, value: Value) {
        let now = wxlike_core::types::now_ms();
        let store = {
            let mut cache = self.send_dedupe.lock().unwrap_or_else(PoisonError::into_inner);
            cache.entries.insert(
                key.clone(),
                SendDedupeEntry::Done {
                    value: value.clone(),
                    at_ms: now,
                    last_used_ms: now,
                },
            );
            while cache.entries.len() > SEND_DEDUPE_CAP {
                // 只淘汰已完成条目里最久未用的；进行中占位不参与淘汰（避免误删在途发送）。
                let oldest = cache
                    .entries
                    .iter()
                    .filter_map(|(k, e)| match e {
                        SendDedupeEntry::Done { last_used_ms, .. } => Some((*last_used_ms, k.clone())),
                        SendDedupeEntry::InFlight { .. } => None,
                    })
                    .min_by_key(|(ts, _)| *ts)
                    .map(|(_, k)| k);
                match oldest {
                    Some(k) => {
                        cache.entries.remove(&k);
                    }
                    None => break, // 全是进行中：允许临时超容量，等完成后再淘汰
                }
            }
            self.send_dedupe_cv.notify_all();
            cache.store.clone()
        };
        // 磁盘写在内存锁外：失败只记账，进程内去重仍有效（不影响本次返回）。
        if let Some(store) = store {
            if let Err(e) = store.complete(key, &value, now) {
                eprintln!("[send-dedupe] 结果落盘失败（进程内去重仍有效）：{e}");
            }
        }
    }

    /// 发送失败/未知结果时移除自己的 InFlight 占位并唤醒等待者（错误不缓存、不落盘）。
    fn send_dedupe_abort(&self, key: &SendDedupeKey) {
        let store = {
            let mut cache = self.send_dedupe.lock().unwrap_or_else(PoisonError::into_inner);
            let was_inflight = matches!(
                cache.entries.get(key),
                Some(SendDedupeEntry::InFlight { .. })
            );
            if was_inflight {
                cache.entries.remove(key);
                self.send_dedupe_cv.notify_all();
            }
            cache.store.clone()
        };
        if let Some(store) = store {
            if let Err(e) = store.abort(key) {
                eprintln!("[send-dedupe] marker 清理失败：{e}");
            }
        }
    }

    /// 把进程内事件序号抬到至少 `min`（重启后从持久水位之上继续数，避免 seq 回退/主键冲突）。
    pub(crate) fn advance_event_seq_to(&self, min: u64) {
        self.event_seq.fetch_max(min + 1, Ordering::Relaxed);
    }

    fn account(&self) -> Option<Value> {
        self.account
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// 只读当前账号 user_id（未登录/投影缺失/空串返回 None）。
    /// 供持久层 scope key（server + '\n' + account）与清理端同源使用。
    pub(crate) fn account_user_id(&self) -> Option<String> {
        self.account()
            .and_then(|a| a["user_id"].as_str().map(str::to_string))
            .filter(|id| !id.trim().is_empty())
    }

    /// 应用锁当前是否锁定。锁真值的唯一来源是 [`CoreState::lock`]；
    /// `core_dispatch` 与 `win_control` 等命令面都必须复用本方法，不得另造一份锁状态。
    pub(crate) fn is_locked(&self) -> bool {
        self.lock_state().locked
    }

    /// 仅单元测试：直接置锁态。生产锁迁移走 `security.lock`/`security.unlock`
    /// action（那里还会同步会话投影与口令摘要），不要在生产代码调用本方法。
    #[cfg(test)]
    pub(crate) fn set_locked_for_test(&self, locked: bool) {
        self.lock_state().locked = locked;
    }

    /// 丢掉内存里的账号投影（换服务端/会话边界用）。
    ///
    /// 应用锁也必须一起失效：否则换到另一个服务端、登录另一个账号后，
    /// 上一个账号的口令摘要还会锁住新会话。
    pub(crate) fn clear_account(&self) {
        self.account
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let mut lock = self.lock_state();
        lock.locked = false;
        lock.passcode_sha = None;
    }

    fn lock_state(&self) -> MutexGuard<'_, LockState> {
        self.lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn journal(&self) -> MutexGuard<'_, EventJournal> {
        self.events.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 已发事件的最高序号（= 下一次补发的右边界）。
    fn head(&self) -> u64 {
        self.event_seq.load(Ordering::Relaxed).saturating_sub(1)
    }

    /// 记一条已发信封（超容量挤掉最旧的，并记下被挤掉的序号以便如实报 gap）。
    fn record(&self, seq: u64, envelope: Value) {
        let mut journal = self.journal();
        journal.entries.push_back((seq, envelope));
        while journal.entries.len() > JOURNAL_CAP {
            if let Some((dropped, _)) = journal.entries.pop_front() {
                journal.dropped_through = journal.dropped_through.max(dropped);
            }
        }
    }

    /// 游标字符串（契约里的 `EventCursor.cursor` 形状：`"<epoch>:<seq>"`）。
    fn cursor_at(&self, seq: u64) -> String {
        format!("{}:{seq}", self.epoch)
    }
}

/// 每次 boot 唯一的进程流标识（pid + 启动毫秒 + 本进程内计数）。
///
/// 它同时出现在 `event_id` 与游标里：`event_id` 因此全局唯一，重启后新事件的
/// id 不会与上一个进程发过的相撞——调用方按 id 幂等合并才有保证（#296 的
/// "不重复投递"半边）。
fn new_epoch() -> String {
    static BOOT: AtomicU64 = AtomicU64::new(0);
    let n = BOOT.fetch_add(1, Ordering::Relaxed);
    format!(
        "{:x}-{:x}-{:x}",
        std::process::id(),
        wxlike_core::types::now_ms() as u64,
        n
    )
}

impl Default for CoreState {
    fn default() -> Self {
        Self::new()
    }
}

/// 同步范围的"全部"档位（act_sync_range_set 的合法值之一）。
const SYNC_RANGE_MONTH_DAYS: i64 = 30;
const SYNC_RANGE_ALL_DAYS: i64 = 90;
/// QR 票据状态轮询间隔（毫秒）。
const QR_POLL_INTERVAL_MS: u64 = 1500;
/// 搜索命中标题/摘要的截断宽度（字符）。
const SEARCH_TITLE_CHARS: usize = 30;
const SEARCH_SNIPPET_CHARS: usize = 50;
/// 列表类 action 的默认页大小与页上限。
const DEFAULT_PAGE_SIZE: u64 = 30;
const MAX_PAGE_SIZE: u64 = 100;
/// 事件补发日志容量（条）。桌面桥的事件都是"投影增量"，512 条足够覆盖一次
/// webview 刷新/断线重连期间的漏事件；再老的就只能报 gap 让调用方重拉。
const JOURNAL_CAP: usize = 512;
/// [`JOURNAL_CAP`] 的十倍：去重表按游标键增长，超过这个数就清空（防御性上限）。
const RESUME_DEDUPE_CAP: usize = 64;
/// `messaging.send` 幂等去重缓存容量（条）：超限淘汰最久未用的已完成条目。
const SEND_DEDUPE_CAP: usize = 1024;
/// `messaging.send` 幂等缓存 TTL（毫秒）：完成超过 10 分钟的条目视为过期，允许重发。
const SEND_DEDUPE_TTL_MS: u64 = 10 * 60 * 1000;
/// 并发同 key 等待进行中发送的最长时间（毫秒）；超时后等待方重新竞争成为发送者。
const SEND_DEDUPE_WAIT_TIMEOUT_MS: u64 = 120_000;

/// 只有发送成功（`SERVER_ACCEPTED`）或仅落本地 outbox（`LOCAL_QUEUED`）才允许缓存；
/// 错误走 `Err` 分支不进缓存（失败必须允许重试）。
fn send_result_cacheable(value: &Value) -> bool {
    matches!(
        value["state"].as_str(),
        Some("SERVER_ACCEPTED") | Some("LOCAL_QUEUED")
    )
}
/// 本桥的事件流 id（只有一条；契约 `EventCursor.stream_id` 用它）。
pub const EVENT_STREAM_ID: &str = "core";

/// 这些 action_id 有真实实现（capabilities 如实上报）。
///
/// 不变式（由 `tests/catalog_drift.rs` 逐条将源码对账，漂移即红）：
/// 路由表里出现的 action == `IMPLEMENTED_ACTIONS ∪ STUBBED_ACTIONS`，
/// 且两者互斥。也就是说：
/// * 只在 `dispatch_inner`/子路由里挂了钩子却没登记在本表 → UI 无法发现（#296）；
/// * 登记在本表却没路由/处理器只会回 `NOT_IMPLEMENTED` → capabilities 说谎。
///
/// 新增"已路由但服务端能力缺失、如实拒绝"的 action 请登记到
/// [`STUBBED_ACTIONS`]，不要塞进本表。
// @@gen:implemented-actions BEGIN
/// 有真实实现的 action_id（capabilities 如实上报）；由 registry status=implemented 生成。
pub const IMPLEMENTED_ACTIONS: &[&str] = &[
    "app.connection.reconnect", "app.connection.status", "app.connection.watermark.clear", "app.info",
    "app.server.config.get", "app.server.config.set", "backup.create", "backup.import",
    "backup.verify", "call.accept", "call.camera", "call.cancel",
    "call.end", "call.hand", "call.invite", "call.join",
    "call.kick", "call.leave", "call.live.leave", "call.live.stop",
    "call.live.watch", "call.lock", "call.mute", "call.mute_all",
    "call.record", "call.records.list", "call.reject", "call.session.state",
    "call.signal.post", "call.signal.take", "call.start", "call.state",
    "call.track.mute", "call.track.switch", "card.create", "card.render",
    "card.request_friend", "card.resolve", "card.revoke_all", "card.rotate",
    "card.save", "card.share", "channel.comment", "channel.delete",
    "channel.detail", "channel.feed", "channel.follow", "channel.like",
    "channel.play", "channel.publish", "channel.unfollow", "channel.unlike",
    "commerce.balance.get", "commerce.card.bind", "commerce.card.list", "commerce.card.unbind",
    "commerce.entitlement.barcode", "commerce.entitlement.claim", "commerce.entitlement.get", "commerce.entitlement.issue",
    "commerce.entitlement.redeem", "commerce.entitlement.rule.publish", "commerce.entitlement.token", "commerce.order.cancel",
    "commerce.order.create", "commerce.order.fulfil", "commerce.order.get", "commerce.order.pay",
    "commerce.order.payment", "commerce.payment.create", "commerce.payment.get", "commerce.payment.pay",
    "commerce.payment.qr.pay", "commerce.payment.refresh", "commerce.reconcile.list", "commerce.reconcile.resolve",
    "commerce.reconcile.run", "commerce.redpacket.claim", "commerce.redpacket.create", "commerce.redpacket.expire",
    "commerce.redpacket.get", "commerce.refund.create", "commerce.refund.refresh", "commerce.statement.page",
    "commerce.topup.confirm", "commerce.topup.create", "commerce.topup.get", "commerce.transfer.accept",
    "commerce.transfer.create", "commerce.transfer.expire", "commerce.transfer.get", "commerce.transfer.prepare",
    "commerce.transfer.reject", "commerce.withdrawal.create", "commerce.withdrawal.get", "commerce.withdrawal.refresh",
    "device.list", "device.revoke", "device.verify", "discover.order_create",
    "discover.order_get", "discover.order_refund", "discover.orders", "discover.quote",
    "discover.services", "favorite.add", "favorite.delete", "favorite.get",
    "favorite.list", "favorite.message.add", "favorite.object.add", "favorite.one",
    "favorite.remove", "favorite.reorder", "favorite.search", "favorite.update",
    "file.list", "file.remove", "file.rename", "file.share",
    "identity.account.delete", "identity.account.job.cancel", "identity.account.jobs", "identity.device.list",
    "identity.device.revoke", "identity.export.request", "identity.export.status", "identity.login",
    "identity.login.challenge", "identity.login.methods", "identity.login.verify", "identity.logout",
    "identity.preferences.patch", "identity.qr_login.approve", "identity.qr_login.bind", "identity.qr_login.cancel",
    "identity.qr_login.create", "identity.qr_login.exchange", "identity.qr_login.poll", "identity.qr_login.refresh",
    "identity.qr_login.reject", "identity.qr_login.scan", "identity.qr_login.switch_account", "identity.refresh",
    "identity.session.list", "identity.session.login", "identity.session.logout", "identity.session.projection",
    "identity.session.register", "identity.session.restore", "identity.session.revoke", "live.danmaku",
    "live.join", "live.leave", "live.start", "live.state",
    "live.stop", "live.watch", "location.geo.block", "location.geo.nearby",
    "location.geo.opt_in", "location.geo.publish", "location.geo.report", "location.geo.revoke",
    "location.match.cancel", "location.match.confirm", "location.match.join", "location.match.start",
    "location.navigate", "location.poi.search", "location.share.join", "location.share.latest",
    "location.share.leave", "location.share.start", "location.share.stop", "location.share.update",
    "media.blob.get", "media.upload.begin", "media.upload.cancel", "media.upload.complete",
    "media.upload.part", "messaging.conversation.ensure", "messaging.conversation.mute", "messaging.conversation.pin",
    "messaging.conversation.read_all", "messaging.conversations.list", "messaging.draft.clear", "messaging.draft.get",
    "messaging.draft.save", "messaging.forward", "messaging.history.jump", "messaging.history.page",
    "messaging.history.retention.get", "messaging.history.retention.set", "messaging.history.search", "messaging.messages.page",
    "messaging.read", "messaging.recall", "messaging.retry", "messaging.send",
    "messaging.session.archive", "messaging.session.batch", "messaging.session.delete_local", "messaging.session.list",
    "messaging.session.mark_read", "messaging.session.mark_unread", "messaging.session.mute", "messaging.session.pin",
    "messaging.session.recover_window", "messaging.session.restore", "mini.catalog.favorite", "mini.catalog.install",
    "mini.catalog.recent", "mini.catalog.recommend", "mini.catalog.search", "mini.catalog.uninstall",
    "mini.catalog.upgrade", "mini.grant", "mini.grants", "mini.list",
    "mini.releases", "mini.revoke", "mini.uninstall", "moment.album",
    "moment.comment", "moment.comment.delete", "moment.comment.remove", "moment.delete",
    "moment.detail", "moment.draft.delete", "moment.draft.list", "moment.draft.save",
    "moment.feed", "moment.like", "moment.media_url", "moment.publish",
    "moment.remove", "moment.report", "moment.unlike", "note.autosave",
    "note.create", "note.delete", "note.get", "note.list",
    "note.update", "note.versions", "notification.list", "notification.read",
    "ocr.speech.transcribe", "ocr.vision.consent.grant", "ocr.vision.consent.revoke", "ocr.vision.data.delete",
    "ocr.vision.identify", "ocr.vision.ocr", "official.article.create", "official.article.delete",
    "official.article.get", "official.article.react", "official.article.read", "official.article.update",
    "official.publisher.articles", "official.publisher.create", "official.publisher.follow", "official.publisher.get",
    "official.publisher.list", "official.publisher.unfollow", "official.publisher.unread", "platform.autostart.get",
    "platform.autostart.set", "platform.clipboard.write", "platform.file.close", "platform.file.open",
    "platform.file.pick", "platform.file.read_chunk", "platform.file.save", "platform.notification.permission",
    "platform.notification.request", "platform.notification.show", "platform.secrets.delete", "platform.secrets.get",
    "platform.secrets.set", "platform.shortcut.register", "platform.shortcut.unregister", "platform.tray.set_badge",
    "platform.window.close", "platform.window.fullscreen", "platform.window.minimize", "platform.window.toggle_maximize",
    "preferences.get", "preferences.set", "qr.render", "qr.scan.approve_payment",
    "qr.scan.confirm_external", "qr.scan.decode", "relations.block", "relations.common_groups",
    "relations.group.announcement.get", "relations.group.announcement.set", "relations.group.kick", "relations.group.member.add",
    "relations.group.member.remove", "relations.group.members", "relations.group.remark.set", "relations.group.settings.get",
    "relations.group.settings.set", "relations.list", "relations.note.set", "relations.profile",
    "relations.request.accept", "relations.request.decline", "relations.request.send", "relations.requests.incoming",
    "relations.star.set", "relations.tag.set", "report.create", "rtc.device.select",
    "rtc.e2ee.key.rotate", "rtc.recording.consent", "rtc.recording.request", "rtc.recording.stop",
    "rtc.turn.credentials", "search.content", "search.query", "search.trends",
    "secret.message.burn", "secret.message.tick", "secret.policy.get", "secret.session.disable",
    "secret.session.exit_clear", "secret.session.status", "secrets.lock", "secrets.migrate",
    "secrets.status", "security.device.verify", "security.keys.claim", "security.keys.list",
    "security.keys.publish", "security.keys.rotate", "security.lock", "security.unlock",
    "services.catalog.get", "services.catalog.list", "services.games.external_link", "services.games.launch",
    "services.games.list", "services.games.purchase", "services.games.save.delete", "services.games.save.read",
    "services.games.save.write", "services.order.cancel", "services.order.create", "services.order.fulfill",
    "services.order.get", "services.order.list", "services.order.query", "services.order.refund",
    "services.quote.create", "services.quote.get", "services.reservations.cancel", "services.reservations.confirm",
    "services.reservations.hold", "services.reservations.profile.delete", "services.reservations.profile.open", "services.reservations.profile.seal",
    "services.reservations.search", "services.retail.cart.add", "services.retail.cart.remove", "services.retail.checkout",
    "services.retail.search", "services.utilities.bill_lookup", "services.utilities.donate", "services.utilities.pay_bill",
    "status.background.get", "status.background.save", "status.clear", "status.detail",
    "status.list", "status.react", "status.set", "status.sweep",
    "sticker.delete", "sticker.install", "sticker.list", "sticker.order",
    "sticker.pack.create", "sticker.pack.delete", "sticker.pack.get", "sticker.pack.list",
    "sticker.packs", "sticker.send", "sticker.uninstall", "storage.cache.clear",
    "storage.location", "storage.status", "sync.range.get", "sync.range.set",
    "translate.consent.grant", "translate.consent.revoke", "translate.data.delete", "translate.local.cancel",
    "translate.local.consent.grant", "translate.local.consent.revoke", "translate.local.consent.status", "translate.local.mode.get",
    "translate.local.mode.set", "translate.local.text", "translate.text", "video.feed",
    "video.meta", "video.stats", "video.view", "wallet.balance.get",
    "wallet.ledger.page", "wallet.redpacket.claim", "wallet.redpacket.create", "wallet.redpacket.get",
    "wallet.transfer",
];
// @@gen:implemented-actions END

/// 已在路由表登记、但处理器如实返回 `NOT_IMPLEMENTED` 的 action（服务端能力缺失，
/// 拒绝伪造成功）。它们**不得**出现在 [`IMPLEMENTED_ACTIONS`] 里；登记在此是为了
/// 让"路由 == 目录 ∪ 本表"这条不变式可被机器检查（见 `tests/catalog_drift.rs`）。
///
/// #296 之前 `relations.group.kick` 属于本表：它的旧注释声称"服务端暂无群成员
/// 移除路由"，实际 `crates/platform/src/groups.rs` 挂了
/// `DELETE /api/groups/{group_id}/members/{user_id}`（CLI 的 `group.kick` 用的
/// 就是它），所以已改为真实实现并移入 [`IMPLEMENTED_ACTIONS`]。
///
/// #293 的钱包切片里只有这一条是真的做不到：`crates/platform/src/wallet.rs`
/// 只挂了 `POST /api/wallet/redpacket`、`GET /api/wallet/redpacket/{id}`、
/// `POST /api/wallet/redpacket/{id}/claim`、`GET /api/wallet/balance`、
/// `GET /api/wallet/ledger`、`POST /api/wallet/transfer`——**没有**红包列表路由。
/// 没有可读来源就不许拿"我发出去的红包 ∩ 本地消息镜像"糊一份列表出来：
/// 那会漏掉别人在群里发的包，还会把 UI 的"领取"按钮点进死路。等服务端补
/// `GET /api/wallet/redpacket`（见 #293 交付说明）时，这条搬到
/// [`IMPLEMENTED_ACTIONS`] 并接上 [`authed_json`]。
// @@gen:stubbed-actions BEGIN
/// 已路由但如实拒绝的 action（服务端能力缺失/假能力降级）；由 registry 非 implemented 状态生成。
pub const STUBBED_ACTIONS: &[&str] = &[
    "app.update.check", "call.track.list", "messaging.history.clear", "messaging.history.purge",
    "messaging.history.stats", "messaging.session.delete_everywhere", "mini.host.launch", "mini.host.pause",
    "mini.host.request", "mini.host.resume", "mini.host.status", "mini.host.terminate",
    "mini.release.install", "mini.release.rollback", "mini.release.update", "mini.release.verify",
    "relations.group.qr.get", "rtc.device.list", "rtc.e2ee.status", "secret.session.agree",
    "secret.session.enable", "security.privacy.evaluate", "wallet.redpacket.list",
];
// @@gen:stubbed-actions END
