//! `CoreHandle`：给 Flutter 的**唯一**入口（ADR-11）。
//!
//! 形状是"排队 + 拉取"，不是"Rust 回调 Dart"：
//!
//! ```text
//!   Dart worker isolate          Rust
//!   ─────────────────           ────────────────────────────
//!   dispatch(json) ───────────> 入队，立刻返回 request_id
//!   poll(timeout_ms) ─────────> 阻塞等结果/事件，成批返回 JSON
//! ```
//!
//! 为什么**默认**不做回调（poll 是兜底）：
//!
//! * 从 Rust 的**工作线程**直接调进 Dart 需要跨 isolate 端口，一旦 Dart 侧
//!   卡住，Rust 的发送路径就被反向阻塞（"UI 卡住导致消息发不出去"）；
//! * worker isolate 本来就在跑循环，`poll` 是它的自然形状；
//! * 取消与销毁的语义更干净：`dispose` 之后 `poll` 直接返回空、`dispatch`
//!   直接报错，不存在"晚到的回调打到已销毁的对象上"。
//!
//! D3 / ADR-29 的扩展：原生移动端（iOS/Android）轮询费电费延迟，所以新增
//! [`EventSink`] 回调 + `subscribe(sink)`。关键是**回调不在工作线程上触发**，
//! 而是每个 sink 一条专用分发线程——慢回调卡的是它自己那条线程，不会反向
//! 阻塞发送路径，上面三条顾虑因此不成立。`poll` 保留为兜底：结果是**扇出**
//! （既进 poll 队列也推给回调），不是二选一。销毁后分发线程随 closed 退出。
//!
//! 三条硬约束（每条都有测试）：
//!
//! 1. **长任务可取消**：`cancel(request_id)` 之后该请求不会再发出/不会产出结果；
//! 2. **销毁后拒绝晚到**：`dispose()` 之后 `dispatch` 报 `disposed`，
//!    `poll` 返回空数组而不是阻塞；
//! 3. **panic 不跨 FFI 展开**：所有导出函数都用 `catch_unwind` 包住，
//!    转成 `WxlikeError`——Rust panic 穿过 FFI 是未定义行为，会直接杀进程。

use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::{json, Value};
use wxlike_client_core::ports::{Secret, SecretError, Secrets};
use wxlike_client_native::{NativeConfig, NativeCore};
use wxlike_types::{ActionRequest, ActionResult, DomainError};

use crate::error::WxlikeError;

/// FFI 事件帧（S2 / ADR-29）：poll 与 subscribe 推出的每条消息都是这些**类型化
/// 帧**之一，serde 序列化而非手写 `json!`。
///
/// 关键：result 帧把规范 [`ActionResult`] 整个 flatten 进来——`action_id` /
/// `status` / `data` / `error` / `cursor` / `completed_at_ms` 与
/// `action.schema.json` 逐字段一致，生成的 `decodeActionResult` 能直接解
/// `frame.result`。旧手写形状把业务数据包在 `payload`（= 重序列化的 outcome，
/// 含重复 status）、丢掉 cursor、把失败拍平成 code/message——那套与契约不同源，
/// 生成解码器解不了（2026-11-16 审计根因 1）。这里以规范类型为唯一事实源。
///
/// 帧只多两个传输层字段：`kind`（分流判别）与 `request_id`（对齐并发请求）。
#[derive(Serialize)]
struct ResultFrame<'a> {
    kind: &'static str,
    request_id: &'a str,
    #[serde(flatten)]
    result: &'a ActionResult,
}

#[derive(Serialize)]
struct ErrorFrame<'a> {
    kind: &'static str,
    request_id: &'a str,
    error: &'a DomainError,
    retryable: bool,
}

#[derive(Serialize)]
struct FatalFrame<'a> {
    kind: &'static str,
    message: &'a str,
}

/// 事件回调接口（D3 / ADR-29）：原生壳实现它来**接收推送**，而不是轮询。
///
/// iOS 侧把 `on_event` hop 到主线程转 `AsyncStream`，Android 侧转 `Flow`。
/// 这是对"CoreHandle 刻意无回调"旧设计的**显式扩展**：`poll` 保留为兜底，
/// 回调只是把同一条结果**额外**推一份给已注册的 sink（扇出，不替换）。
///
/// 硬约束：回调在**专用分发线程**上触发，不在工作线程上——慢回调卡住的是
/// 它自己那条线程，不会反向阻塞 dispatch 的发送路径（旧设计担心的正是这个）。
#[uniffi::export(callback_interface)]
pub trait EventSink: Send + Sync {
    /// 收到一条事件（JSON 字符串，形状与 `poll` 返回的数组元素一致）。
    fn on_event(&self, event_json: String);
}

/// 一次 `poll` 最多返回多少条。
const POLL_BATCH: usize = 64;
/// `poll` 的超时上限（毫秒）：再长就是在拿 Dart 的线程开玩笑。
const MAX_POLL_MS: u64 = 30_000;
/// 队列容量上限（S3 / ADR-29）。**有界**是硬约束：纯回调模式下消费端不 poll，
/// 无界队列会随消息量线性吃内存直到 OOM（2026-11-16 审计探针实证）。满了丢最旧
/// 并累计溢出数，drain 时前置一条 `overflow` 帧让消费者知道丢了多少、据此重同步。
const QUEUE_CAP: usize = 1024;

/// 一条排队的请求。
struct Job {
    request_id: String,
    request: ActionRequest,
}

/// 有界事件队列（S3）：results 兜底队列与每个 sink 队列共用此结构。
///
/// 容量 [`QUEUE_CAP`]，满则丢最旧（`pop_front`）并 `dropped += 1`。`drain` 取走
/// 一批时，若期间有溢出，先在批首插一条 `{"kind":"overflow","dropped":N}` 帧
/// 再给真实事件——消费者据此知道"中间丢了 N 条"，可以触发重同步而不是静默缺数据。
struct BoundedQueue {
    items: Mutex<QueueState>,
    signal: Condvar,
}

#[derive(Default)]
struct QueueState {
    items: VecDeque<String>,
    dropped: u64,
}

impl Default for BoundedQueue {
    fn default() -> Self {
        Self {
            items: Mutex::new(QueueState::default()),
            signal: Condvar::new(),
        }
    }
}

impl BoundedQueue {
    /// 入队；满则丢最旧并累计溢出。非阻塞。
    fn push(&self, text: String) {
        let mut state = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if state.items.len() >= QUEUE_CAP {
            state.items.pop_front();
            state.dropped += 1;
        }
        state.items.push_back(text);
        self.signal.notify_all();
    }

    /// 取走一批（最多 `batch` 条）。若期间有溢出，批首前置 overflow 帧。
    /// 空则等到超时。overflow 帧不占 batch 名额（它是元信息，不是事件）。
    fn drain(&self, timeout: Duration, batch: usize) -> Vec<String> {
        let mut state = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if state.items.is_empty() && state.dropped == 0 {
            let (next, _timeout) = self
                .signal
                .wait_timeout(state, timeout)
                .unwrap_or_else(|e| e.into_inner());
            state = next;
        }
        let mut out = Vec::new();
        let mut meta = 0usize;
        if state.dropped > 0 {
            out.push(json!({"kind": "overflow", "dropped": state.dropped}).to_string());
            state.dropped = 0;
            meta = 1;
        }
        // R5：overflow 是元信息，不占 batch 名额——batch=1 的 sink 线程也能
        // 在同一批里拿到 overflow + 首条真实事件，不再延迟一个 tick。
        while let Some(item) = state.items.pop_front() {
            out.push(item);
            if out.len() >= batch + meta {
                break;
            }
        }
        out
    }

    /// 当前积压条数（测试用）。
    #[cfg(test)]
    fn len(&self) -> usize {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .len()
    }
}

/// 已注册的事件回调 + 它们的专用分发队列（D3）。
///
/// 扇出语义：每条结果既进 `results`（poll 兜底），也进这里每个 sink 的队列。
/// 每个 sink 配一条分发线程，回调在那条线程上触发——慢回调不阻塞工作线程。
#[derive(Default)]
struct Sinks {
    inner: Mutex<Vec<SinkEntry>>,
}

/// 每个 sink 一条队列 + **自己的** condvar。condvar 必须与它等待的那把
/// mutex 一一绑定：pthread（macOS/Linux）禁止同一个 condvar 配多把 mutex
/// （"attempted to use a condition variable with two mutexes"），所以不能
/// 全体 sink 共享一条 condvar——每个 sink 各带一条。
struct SinkEntry {
    queue: Arc<BoundedQueue>,
}

impl Sinks {
    /// 把一条事件扇出给所有已注册 sink（非阻塞：有界入队 + 叫醒各自的 condvar）。
    fn fan_out(&self, text: &str) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for entry in inner.iter() {
            entry.queue.push(text.to_string());
        }
    }

    /// 注册一个 sink，起一条分发线程。`closed` 用 Shared 的销毁标志，
    /// dispose 置位后分发线程随之退出。
    fn register(&self, sink: Arc<dyn EventSink>, closed: &Arc<AtomicBool>) {
        let queue = Arc::new(BoundedQueue::default());
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.push(SinkEntry {
                queue: queue.clone(),
            });
        }
        let closed = closed.clone();
        // 分发线程：从有界队列取事件 → 调回调。closed 后退出（dispose 会叫醒）。
        // 每次取一条（batch=1），溢出时 drain 会前置 overflow 帧，回调据此重同步。
        std::thread::Builder::new()
            .name("wxlike-sink".to_string())
            .spawn(move || loop {
                if closed.load(Ordering::SeqCst) {
                    break;
                }
                let batch = queue.drain(Duration::from_millis(WORKER_TICK_MS), 1);
                for text in batch {
                    if closed.load(Ordering::SeqCst) {
                        break;
                    }
                    sink.on_event(text);
                }
            })
            .ok();
    }

    /// 叫醒所有分发线程（dispose 时让它们看到 closed 后退出）。
    fn wake_all(&self) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for entry in inner.iter() {
            entry.queue.signal.notify_all();
        }
    }
}

/// 工作线程与它共享的状态。
struct Shared {
    jobs: Mutex<VecDeque<Job>>,
    job_signal: Condvar,
    results: BoundedQueue,
    /// D3：已注册的事件回调（扇出推送，poll 仍是兜底）。
    sinks: Sinks,
    cancelled: Mutex<HashSet<String>>,
    closed: Arc<AtomicBool>,
    /// 用于生成 request_id（单调，避免随机数依赖）。
    sequence: AtomicU64,
    /// 工作线程退出信号：dispose 带超时等它，而不是无限 join。
    worker_exited: Mutex<bool>,
    worker_exit_signal: Condvar,
}

impl Shared {
    fn is_cancelled(&self, request_id: &str) -> bool {
        self.cancelled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(request_id)
    }
}

/// 内存密钥后端：壳把 Android Keystore / iOS Keychain 里的密钥以 JSON 字符串
/// 注入（`CoreHandle::open_with_secrets`），核心只在内存里持有，不落 `secrets.tsv`。
///
/// 与 `wxlike_client_core` 测试里的 `MemSecrets` 同形，但放在 FFI 层（测试
/// 支持模块不对外导出）。`put` 走 async trait，构造期的同步注入用 [`MemSecrets::insert`]。
#[derive(Default)]
struct MemSecrets {
    items: Mutex<HashMap<String, Vec<u8>>>,
}

impl MemSecrets {
    fn new() -> Self {
        Self::default()
    }

    /// 同步写入（构造 `open_with_secrets` 时用）。
    fn insert(&self, key: &str, value: Vec<u8>) {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.to_string(), value);
    }
}

#[async_trait::async_trait]
impl Secrets for MemSecrets {
    async fn get(&self, key: &str) -> Result<Option<Secret>, SecretError> {
        let items = self.items.lock().unwrap_or_else(|e| e.into_inner());
        Ok(items.get(key).map(|bytes| Secret::new(bytes.clone())))
    }

    async fn put(&self, key: &str, value: Secret) -> Result<(), SecretError> {
        self.insert(key, value.expose().to_vec());
        Ok(())
    }

    async fn delete(&self, key: &str) -> Result<(), SecretError> {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        Ok(())
    }
}

/// Flutter 侧的核心句柄。
#[derive(uniffi::Object)]
pub struct CoreHandle {
    shared: Arc<Shared>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// 共享核心：worker 线程与 FFI 同步方法（token/outbox）都用它。
    core: Arc<NativeCore>,
    /// 供 outbox 等异步 FFI 方法在壳调用线程上 `block_on` 的多线程运行时。
    runtime: tokio::runtime::Runtime,
}

/// 结果帧：规范 ActionResult 整个 flatten，生成解码器可直接解（S2）。
fn result_json(request_id: &str, result: &ActionResult) -> String {
    serde_json::to_string(&ResultFrame {
        kind: "result",
        request_id,
        result,
    })
    .unwrap_or_else(|_| json!({"kind": "fatal", "message": "结果序列化失败"}).to_string())
}

/// 传输层错误帧（取消 / 投递失败等，非动作业务失败——后者走 result 帧的
/// status=failed + error）。error 用规范 DomainError 序列化。
fn error_json(request_id: &str, error: &DomainError) -> String {
    serde_json::to_string(&ErrorFrame {
        kind: "error",
        request_id,
        error,
        retryable: error.is_retryable(),
    })
    .unwrap_or_else(|_| json!({"kind": "fatal", "message": "错误序列化失败"}).to_string())
}

/// 把 panic 转成可返回的错误。
fn guard<T>(work: impl FnOnce() -> Result<T, WxlikeError>) -> Result<T, WxlikeError> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        let detail = panic
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "未知 panic".to_string());
        Err(WxlikeError::unexpected(format!("Rust panic：{detail}")))
    })
}

impl CoreHandle {
    fn new(shared: Arc<Shared>, core: Arc<NativeCore>, runtime: tokio::runtime::Runtime) -> Self {
        let worker_shared = shared.clone();
        let worker_core = core.clone();
        let handle = std::thread::Builder::new()
            .name("wxlike-core".to_string())
            .spawn(move || run_worker(worker_shared, worker_core))
            .ok();
        Self {
            shared,
            worker: Mutex::new(handle),
            core,
            runtime,
        }
    }

    /// 两个构造器共用的装配：解析 config、建运行时、打开 NativeCore（文件或
    /// 内存密钥后端）、起 worker。
    fn build_core_handle(
        config_json: &str,
        secrets: Option<Arc<dyn Secrets>>,
    ) -> Result<Arc<Self>, WxlikeError> {
        let config: Value = serde_json::from_str(config_json)
            .map_err(|err| WxlikeError::invalid(format!("配置不是合法 JSON：{err}")))?;
        let base_url = config["base_url"]
            .as_str()
            .ok_or_else(|| WxlikeError::invalid("缺少 base_url"))?;
        let data_dir = config["data_dir"]
            .as_str()
            .ok_or_else(|| WxlikeError::invalid("缺少 data_dir"))?;
        // 多线程运行时：既用于 open 时 block_on，也供 outbox 等异步 FFI 方法
        // 在壳调用线程上 block_on（Runtime 是 Send + Sync）。
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .map_err(|err| WxlikeError::unexpected(format!("运行时创建失败：{err}")))?;
        let native_config = NativeConfig::new(base_url, data_dir);
        let core = match secrets {
            Some(secrets) => runtime
                .block_on(NativeCore::open_with_secrets(native_config, secrets))
                .map_err(|err| WxlikeError::unexpected(err.to_string()))?,
            None => runtime
                .block_on(NativeCore::open(native_config))
                .map_err(|err| WxlikeError::unexpected(err.to_string()))?,
        };
        let core = Arc::new(core);
        let shared = Arc::new(Shared {
            jobs: Mutex::new(VecDeque::new()),
            job_signal: Condvar::new(),
            results: BoundedQueue::default(),
            sinks: Sinks::default(),
            cancelled: Mutex::new(HashSet::new()),
            closed: Arc::new(AtomicBool::new(false)),
            sequence: AtomicU64::new(1),
            worker_exited: Mutex::new(false),
            worker_exit_signal: Condvar::new(),
        });
        Ok(Arc::new(Self::new(shared, core, runtime)))
    }
}

/// 工作线程的 tokio 运行时（current_thread：整个 FFI 通道是单消费者）。
fn worker_runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("tokio 运行时创建失败：{err}"))
}

/// 单条任务的 panic 边界：坏了这一条，不坏整个通道——panic 转成 failed
/// 结果，下一条照常服务。
fn dispatch_guarded(
    runtime: &tokio::runtime::Runtime,
    core: &NativeCore,
    request: ActionRequest,
) -> wxlike_types::ActionResult {
    let action_id = request.action_id.clone();
    catch_unwind(AssertUnwindSafe(move || {
        runtime.block_on(core.dispatch(request))
    }))
    .unwrap_or_else(|panic| {
        let detail = panic
            .downcast_ref::<&str>()
            .map(|text| (*text).to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "未知 panic".to_string());
        wxlike_types::ActionResult::failed(
            action_id,
            DomainError::internal(format!("Rust panic：{detail}")),
            0,
        )
    })
}

/// 空闲节拍：驱动一轮补发（有界频率，空闲时每 [`PUMP_INTERVAL_MS`] 一次）。
///
/// 原生侧的 `NativeCore::start_pump` 依赖常驻 tokio 运行时，而这里的
/// runtime 只在 `block_on` 期间有进展——所以泵改由工作循环按节拍驱动，
/// 语义等价：worker 活着，待发消息就有人管。
fn idle_pump(
    runtime: &tokio::runtime::Runtime,
    core: &NativeCore,
    last_pump: &mut std::time::Instant,
) {
    if last_pump.elapsed() < Duration::from_millis(PUMP_INTERVAL_MS) {
        return;
    }
    *last_pump = std::time::Instant::now();
    let _ = runtime.block_on(core.pump_now(PUMP_BATCH));
}

/// 已取消的任务：把"已取消"回给调用方（否则 UI 会一直等），再清掉记录。
fn reject_cancelled(shared: &Shared, request_id: &str) {
    emit(shared, error_json(request_id, &DomainError::cancelled()));
    forget_cancelled(shared, request_id);
}

/// 结果落队列：失败转 error JSON，其余按 result JSON（Dart 侧按 `kind` 分流）。
fn push_outcome(shared: &Shared, request_id: &str, outcome: &wxlike_types::ActionResult) {
    let text = match &outcome.outcome {
        wxlike_types::ActionOutcome::Failed { error } => error_json(request_id, error),
        _ => result_json(request_id, outcome),
    };
    emit(shared, text);
}

/// 扇出：一条结果既进 poll 队列（兜底），也推给已注册的回调（D3）。
fn emit(shared: &Shared, text: String) {
    shared.results.push(text.clone());
    shared.sinks.fan_out(&text);
}

/// 工作线程主循环：取一条、跑一条、写结果。
///
/// 三条本轮修的硬规则：
///
/// * **每条任务 catch_unwind**：一条命令把 Rust 侧 panic 了（例如底层
///   库的断言），转成 error 结果继续服务下一条——工作线程死了整条
///   FFI 通道就没了；
/// * **后台补发**：空闲节拍上顺带跑一轮 outbox 补发（见 [`idle_pump`]）；
/// * **取消记录用完即清**：完成的 request_id 从 `cancelled` 里移除，
///   否则 HashSet 随会话寿命无限增长。
fn run_worker(shared: Arc<Shared>, core: Arc<NativeCore>) {
    let runtime = match worker_runtime() {
        Ok(runtime) => runtime,
        Err(message) => {
            emit(
                &shared,
                serde_json::to_string(&FatalFrame {
                    kind: "fatal",
                    message: &message,
                })
                .unwrap_or_else(|_| {
                    json!({"kind": "fatal", "message": "致命错误序列化失败"}).to_string()
                }),
            );
            note_worker_exit(&shared);
            return;
        }
    };
    let mut last_pump = std::time::Instant::now();
    loop {
        if shared.closed.load(Ordering::SeqCst) {
            break;
        }
        let job = {
            let mut jobs = shared.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if jobs.is_empty() {
                let (next, _) = shared
                    .job_signal
                    .wait_timeout(jobs, Duration::from_millis(WORKER_TICK_MS))
                    .unwrap_or_else(|e| e.into_inner());
                jobs = next;
            }
            jobs.pop_front()
        };
        let Some(job) = job else {
            idle_pump(&runtime, &core, &mut last_pump);
            continue;
        };
        if shared.is_cancelled(&job.request_id) {
            reject_cancelled(&shared, &job.request_id);
            continue;
        }
        let outcome = dispatch_guarded(&runtime, &core, job.request);
        if shared.is_cancelled(&job.request_id) {
            // 已经取消：结果丢弃，但把"已取消"回给调用方
            reject_cancelled(&shared, &job.request_id);
            continue;
        }
        push_outcome(&shared, &job.request_id, &outcome);
        forget_cancelled(&shared, &job.request_id);
    }
    core.shutdown();
    note_worker_exit(&shared);
}

/// 取消记录用完即清：HashSet 不随会话寿命增长。
fn forget_cancelled(shared: &Shared, request_id: &str) {
    shared
        .cancelled
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(request_id);
}

/// 工作线程退出后叫醒 dispose 的等待者。
fn note_worker_exit(shared: &Shared) {
    let mut exited = shared
        .worker_exited
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    *exited = true;
    shared.worker_exit_signal.notify_all();
}

/// 工作线程空闲等待的节拍（毫秒）。只影响"销毁后多久退出"与补发频率。
const WORKER_TICK_MS: u64 = 100;
/// 空闲时驱动补发的间隔（毫秒）。与桌面端 pump 的建议节拍一致。
const PUMP_INTERVAL_MS: u64 = 5_000;
/// 一轮补发最多处理几条（与 `NativeCore` 一致）。
const PUMP_BATCH: u32 = 20;
/// dispose 最多等多久让工作线程退出；超时就放手（句柄 drop = 分离线程）。
pub const DISPOSE_TIMEOUT_MS: u64 = 2_000;

#[uniffi::export]
impl CoreHandle {
    /// 打开核心（文件密钥后端）。`config_json` 形如
    /// `{"base_url":"http://...","data_dir":"/path"}`。
    ///
    /// **密钥回退**：本构造器走 `data_dir/secrets.tsv` 明文文件后端，仅适合
    /// 开发/调试；生产壳应改用 [`CoreHandle::open_with_secrets`] 注入
    /// Android Keystore / iOS Keychain 中的密钥。打开时会向 stderr 打一条
    /// 明文警告。
    ///
    /// # Errors
    /// 配置非法、已有实例在跑、本地库不可用。
    #[uniffi::constructor]
    pub fn open(config_json: String) -> Result<Arc<Self>, WxlikeError> {
        guard(|| {
            eprintln!(
                "[wxlike-ffi] 警告：CoreHandle::open 使用明文 secrets.tsv 文件后端，仅适合开发/调试；\
                 生产请改用 open_with_secrets 注入 Android Keystore / iOS Keychain。"
            );
            Self::build_core_handle(&config_json, None)
        })
    }

    /// 打开核心并注入密钥（内存后端，不落 `secrets.tsv`）。
    ///
    /// `secrets_json` 是 `{ "key": "hex-or-utf8-value", ... }` 的扁平 JSON
    /// 对象；目前核心消费 `cache-key`（32 字节，hex 编码，见
    /// `contracts/mobile/core-config.md`）。壳应把该密钥持久化在
    /// Keystore/Keychain，每次启动通过本构造器注入。
    ///
    /// # Errors
    /// 配置/密钥 JSON 非法、已有实例在跑、本地库不可用。
    #[uniffi::constructor]
    pub fn open_with_secrets(
        config_json: String,
        secrets_json: String,
    ) -> Result<Arc<Self>, WxlikeError> {
        guard(|| {
            let map: serde_json::Map<String, Value> =
                serde_json::from_str(&secrets_json).map_err(|err| {
                    WxlikeError::invalid(format!("secrets_json 不是合法 JSON 对象：{err}"))
                })?;
            let mem = MemSecrets::new();
            for (key, value) in map {
                let text = value
                    .as_str()
                    .ok_or_else(|| WxlikeError::invalid(format!("secrets[{key}] 必须是字符串")))?;
                // cache-key 与文件后端 secrets.tsv 同形：64 位 hex = 32 字节。
                // 其余键按 UTF-8 原文存（未来扩展）。
                let bytes = if key == wxlike_client_core::cache_cipher::CACHE_KEY_NAME {
                    let decoded = wxlike_client_core::cache_cipher::hex::decode(text.trim())
                        .ok_or_else(|| {
                            WxlikeError::invalid(
                                "secrets.cache-key 必须是合法十六进制（64 个字符 = 32 字节）",
                            )
                        })?;
                    if decoded.len() != wxlike_client_core::cache_cipher::KEY_LEN {
                        return Err(WxlikeError::invalid(format!(
                            "secrets.cache-key 必须是 {} 字节，实际 {} 字节",
                            wxlike_client_core::cache_cipher::KEY_LEN,
                            decoded.len()
                        )));
                    }
                    decoded
                } else {
                    text.as_bytes().to_vec()
                };
                mem.insert(&key, bytes);
            }
            Self::build_core_handle(&config_json, Some(Arc::new(mem)))
        })
    }

    /// 投递一条命令，**立刻**返回 request_id。
    ///
    /// # Errors
    /// 请求非法、核心已销毁。
    pub fn dispatch(&self, request_json: String) -> Result<String, WxlikeError> {
        guard(|| {
            if self.shared.closed.load(Ordering::SeqCst) {
                return Err(WxlikeError::disposed());
            }
            let request: ActionRequest = serde_json::from_str(&request_json)
                .map_err(|err| WxlikeError::invalid(format!("请求不是合法 JSON：{err}")))?;
            let sequence = self.shared.sequence.fetch_add(1, Ordering::SeqCst);
            let request_id = format!("req-{sequence}");
            {
                let mut jobs = self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner());
                jobs.push_back(Job {
                    request_id: request_id.clone(),
                    request,
                });
            }
            self.shared.job_signal.notify_all();
            Ok(request_id)
        })
    }

    /// 阻塞等结果，成批返回 JSON 数组（`kind` 区分 result / error）。
    ///
    /// 销毁之后立刻返回空数组，不会挂住 Dart 的 worker isolate。
    #[must_use]
    pub fn poll(&self, timeout_ms: u64) -> String {
        if self.shared.closed.load(Ordering::SeqCst) {
            return "[]".to_string();
        }
        let timeout = Duration::from_millis(timeout_ms.min(MAX_POLL_MS));
        let items = self.shared.results.drain(timeout, POLL_BATCH);
        format!("[{}]", items.join(","))
    }

    /// 注册一个事件回调（D3）：此后每条结果除了进 `poll` 队列，还会推给
    /// 这个 sink。可注册多个；`poll` 始终可用作兜底。销毁后回调停止。
    ///
    /// # Errors
    /// 核心已销毁。
    pub fn subscribe(&self, sink: Box<dyn EventSink>) -> Result<(), WxlikeError> {
        guard(|| {
            if self.shared.closed.load(Ordering::SeqCst) {
                return Err(WxlikeError::disposed());
            }
            self.shared
                .sinks
                .register(Arc::from(sink), &self.shared.closed);
            Ok(())
        })
    }

    /// 取消一条还没跑完的请求。
    pub fn cancel(&self, request_id: String) {
        let mut cancelled = self
            .shared
            .cancelled
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        cancelled.insert(request_id);
    }

    /// 还排着几条（角标/诊断用）。
    #[must_use]
    pub fn pending(&self) -> u32 {
        let jobs = self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner());
        u32::try_from(jobs.len()).unwrap_or(u32::MAX)
    }

    /// 设置登录令牌：此后 `dispatch` 的鉴权请求头走该 token（由传输层
    /// `Http::set_live_token` 注入 `Authorization: Bearer <token>`）。
    ///
    /// 仅保存在内存共享槽（`Arc<Mutex<Option<String>>>`），**不写盘**；
    /// 进程重启后需重新 `set_token` 或在 `open_with_secrets` 里注入。
    /// 传空串等价于 [`CoreHandle::clear_token`]。
    ///
    /// # Errors
    /// 核心已销毁。
    pub fn set_token(&self, token: String) -> Result<(), WxlikeError> {
        guard(|| {
            if self.shared.closed.load(Ordering::SeqCst) {
                return Err(WxlikeError::disposed());
            }
            self.core.set_token(Some(token));
            Ok(())
        })
    }

    /// 清除登录令牌：此后 `dispatch` 回到未登录（不带 Authorization 头）。
    ///
    /// # Errors
    /// 核心已销毁。
    pub fn clear_token(&self) -> Result<(), WxlikeError> {
        guard(|| {
            if self.shared.closed.load(Ordering::SeqCst) {
                return Err(WxlikeError::disposed());
            }
            self.core.set_token(None);
            Ok(())
        })
    }

    /// 读取本地 outbox 全部待发/退避记录，返回 JSON 数组字符串。
    ///
    /// 每条含 `idempotency_key`、`action_id`、`attempts`、`next_attempt_at_ms`
    /// 等（`OutboxRecord` 序列化形状）。壳据此渲染"待发送/重试中"队列，
    /// 不必自己排队列。
    ///
    /// # Errors
    /// 核心已销毁或存储读取失败。
    pub fn outbox_status(&self) -> Result<String, WxlikeError> {
        guard(|| {
            if self.shared.closed.load(Ordering::SeqCst) {
                return Err(WxlikeError::disposed());
            }
            let records = self
                .runtime
                .block_on(self.core.outbox_status())
                .map_err(|err| WxlikeError::unexpected(err.to_string()))?;
            serde_json::to_string(&records)
                .map_err(|err| WxlikeError::unexpected(format!("outbox 序列化失败：{err}")))
        })
    }

    /// 立刻补发一轮 outbox。`limit` 会被夹到 1..=200。
    ///
    /// 返回 JSON 报告 `{attempted,sent,deferred,failed}`。
    ///
    /// # Errors
    /// 核心已销毁或补发失败。
    pub fn outbox_flush(&self, limit: u32) -> Result<String, WxlikeError> {
        guard(|| {
            if self.shared.closed.load(Ordering::SeqCst) {
                return Err(WxlikeError::disposed());
            }
            let limit = limit.clamp(1, 200);
            let report = self
                .runtime
                .block_on(self.core.outbox_flush(limit))
                .map_err(|err| WxlikeError::unexpected(err.to_string()))?;
            Ok(json!({
                "attempted": report.attempted,
                "sent": report.sent,
                "deferred": report.deferred,
                "failed": report.failed,
            })
            .to_string())
        })
    }

    /// 手动重试一条 outbox 记录（重置重试预算）。`task_id` 即幂等键。
    ///
    /// 返回 `true` 表示找到并已触发重试；`false` 表示没有该记录。
    ///
    /// # Errors
    /// 核心已销毁、task_id 非法或重试失败。
    pub fn outbox_retry(&self, task_id: String) -> Result<bool, WxlikeError> {
        guard(|| {
            if self.shared.closed.load(Ordering::SeqCst) {
                return Err(WxlikeError::disposed());
            }
            self.runtime
                .block_on(self.core.outbox_retry(&task_id))
                .map_err(|err| WxlikeError::unexpected(err.to_string()))
        })
    }

    /// 从 outbox 删除一条记录（**不发送**）。`task_id` 即幂等键。
    ///
    /// 返回 `true` 表示存在并已删除；`false` 表示没有该记录。
    ///
    /// # Errors
    /// 核心已销毁、task_id 非法或存储删除失败。
    pub fn outbox_drop(&self, task_id: String) -> Result<bool, WxlikeError> {
        guard(|| {
            if self.shared.closed.load(Ordering::SeqCst) {
                return Err(WxlikeError::disposed());
            }
            self.runtime
                .block_on(self.core.outbox_drop(&task_id))
                .map_err(|err| WxlikeError::unexpected(err.to_string()))
        })
    }

    /// 销毁：停工作线程、取消在飞请求、释放单实例锁。幂等。
    ///
    /// 等工作线程退出**有上限**（`DISPOSE_TIMEOUT_MS` = 2s）：曾经是无限
    /// `join()`——一条 10 秒的 HTTP 请求能把 Dart 的销毁路径卡 10 秒。
    /// 超时后放弃等待（JoinHandle drop = 线程分离），锁由工作线程退出时
    /// 的 `core.shutdown()` 释放。
    pub fn dispose(&self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        self.shared.job_signal.notify_all();
        // 叫醒回调分发线程，让它们看到 closed 后退出（D3）。
        self.shared.sinks.wake_all();
        let mut worker = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(handle) = worker.take() {
            let exited = {
                let flag = self
                    .shared
                    .worker_exited
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let (flag, _timeout) = self
                    .shared
                    .worker_exit_signal
                    .wait_timeout_while(flag, Duration::from_millis(DISPOSE_TIMEOUT_MS), |exited| {
                        !*exited
                    })
                    .unwrap_or_else(|e| e.into_inner());
                *flag
            };
            if exited {
                // 已退出：join 只回收句柄，立刻返回
                let _ = handle.join();
            } else {
                // 超时：分离线程（drop JoinHandle），不再阻塞 Dart
                drop(handle);
            }
        }
    }
}

impl std::fmt::Debug for CoreHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreHandle")
            .field("closed", &self.shared.closed.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl Drop for CoreHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod frame_tests {
    //! S2：帧形状契约——result 帧 flatten 规范 ActionResult，error 帧带规范
    //! DomainError，fatal 帧带 message。生成端 decodeCoreFrame 据此解码。
    use super::*;
    use wxlike_types::{ActionId, ActionResult, Cursor, CursorKind, Seq};

    #[test]
    fn result_frame_flattens_action_result() {
        let result = ActionResult::ok(
            ActionId::parse("me.info").unwrap(),
            json!({"user_id": "u-1"}),
            1_700_000_000_000,
        );
        let frame: Value = serde_json::from_str(&result_json("req-9", &result)).unwrap();
        assert_eq!(frame["kind"], "result");
        assert_eq!(frame["request_id"], "req-9");
        assert_eq!(frame["action_id"], "me.info");
        assert_eq!(frame["status"], "ok");
        assert_eq!(frame["data"]["user_id"], "u-1");
        assert_eq!(frame["completed_at_ms"], 1_700_000_000_000u64);
        assert!(frame.get("payload").is_none(), "不应有 payload 包裹");
    }

    #[test]
    fn result_frame_preserves_cursor_and_failed_error() {
        let mut result = ActionResult::ok(ActionId::parse("conv.history").unwrap(), json!({}), 1);
        result.cursor = Some(Cursor::at(CursorKind::Message, Seq::new(42)));
        let frame: Value = serde_json::from_str(&result_json("req-1", &result)).unwrap();
        assert!(frame["cursor"].is_string(), "cursor 不能丢：{frame}");

        let failed = ActionResult::failed(
            ActionId::parse("msg.send").unwrap(),
            DomainError::InvalidArgument {
                message: "bad".to_string(),
                field: None,
            },
            2,
        );
        let frame: Value = serde_json::from_str(&result_json("req-2", &failed)).unwrap();
        assert_eq!(frame["status"], "failed");
        assert_eq!(frame["error"]["code"], "invalid_argument");
    }

    #[test]
    fn error_frame_nests_domain_error() {
        let err = DomainError::unavailable("net down");
        let frame: Value = serde_json::from_str(&error_json("req-3", &err)).unwrap();
        assert_eq!(frame["kind"], "error");
        assert_eq!(frame["request_id"], "req-3");
        assert_eq!(frame["error"]["code"], "unavailable");
        assert!(frame["retryable"].is_boolean());
        assert!(frame.get("code").is_none(), "code 不应拍平到顶层");
    }

    #[test]
    fn fatal_frame_has_message() {
        let json = serde_json::to_string(&FatalFrame {
            kind: "fatal",
            message: "runtime gone",
        })
        .unwrap();
        let frame: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(frame["kind"], "fatal");
        assert_eq!(frame["message"], "runtime gone");
    }

    /// S3：队列有界——超容量丢最旧，队长不超过 QUEUE_CAP。
    #[test]
    fn bounded_queue_caps_length() {
        let q = BoundedQueue::default();
        for i in 0..(QUEUE_CAP + 500) {
            q.push(format!("evt-{i}"));
        }
        assert_eq!(q.len(), QUEUE_CAP, "队长必须封顶在 QUEUE_CAP");
    }

    /// S3：溢出后 drain 批首前置 overflow 帧，带丢弃数；消费者据此重同步。
    #[test]
    fn bounded_queue_drain_prepends_overflow_marker() {
        let q = BoundedQueue::default();
        for i in 0..(QUEUE_CAP + 10) {
            q.push(format!("evt-{i}"));
        }
        let batch = q.drain(Duration::from_millis(10), POLL_BATCH);
        let first: Value = serde_json::from_str(&batch[0]).unwrap();
        assert_eq!(first["kind"], "overflow", "批首应是 overflow 帧");
        assert_eq!(first["dropped"], 10, "丢了 10 条");
        // overflow 帧不占 batch 名额：其后还有真实事件（裸字符串）。
        assert!(batch.len() > 1, "overflow 后应仍有真实事件");
        assert!(batch[1].starts_with("evt-"), "第二条应是真实事件");
        // 溢出计数已清零：再 drain 不再重复报 overflow。
        let rest = q.drain(Duration::from_millis(10), POLL_BATCH);
        if !rest.is_empty() {
            assert!(
                !rest[0].contains("\"overflow\""),
                "溢出计数应已清零：{}",
                rest[0]
            );
        }
    }

    /// R5：batch=1 且有溢出时，同一批里 overflow + 首条真实事件都拿到
    /// （overflow 不占名额，sink 线程不再延迟一个 tick）。
    #[test]
    fn overflow_does_not_consume_batch_slot() {
        let q = BoundedQueue::default();
        for i in 0..(QUEUE_CAP + 3) {
            q.push(format!("evt-{i}"));
        }
        let batch = q.drain(Duration::from_millis(10), 1);
        assert_eq!(
            batch.len(),
            2,
            "batch=1 应是 overflow + 1 条事件：{batch:?}"
        );
        let first: Value = serde_json::from_str(&batch[0]).unwrap();
        assert_eq!(first["kind"], "overflow");
        assert!(batch[1].starts_with("evt-"), "第二条应是真实事件");
    }

    /// S3：未溢出时 drain 不插 overflow 帧（正常路径不受影响）。
    #[test]
    fn bounded_queue_no_overflow_marker_when_not_full() {
        let q = BoundedQueue::default();
        q.push("a".to_string());
        q.push("b".to_string());
        let batch = q.drain(Duration::from_millis(10), POLL_BATCH);
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0], "a");
        assert_eq!(batch[1], "b");
    }
}
