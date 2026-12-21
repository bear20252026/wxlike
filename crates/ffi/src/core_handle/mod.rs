//! `CoreHandle`：通用 JSON 命令通道（排队 + 拉取）与 [`EventSink`] 事件回调。
//!
//! 形状是“排队 + 拉取”：`dispatch(json)` 入队并立刻返回 `request_id`，
//! `poll(timeout_ms)` 阻塞等结果/事件、成批返回 JSON；原生壳也可通过
//! `subscribe(sink)` 注册 [`EventSink`] 接收推送。类型化业务面（登录、会话、
//! 消息、outbox、媒体等）以 [`crate::WxlikeClient`] 为准，本通道保留给需要
//! 通用 `domain.verb` JSON 分发的壳与绑定。
//!
//! `poll` 作为兜底拉取形状保留：
//!
//! * 工作线程按队列顺序处理请求，`poll` 是消费结果的自然形状；
//! * 取消与销毁语义干净：`dispose` 之后 `poll` 直接返回空、`dispatch`
//!   直接报错，不存在“晚到的回调打到已销毁的对象上”。
//!
//! [`EventSink`] 回调的关键是**不在工作线程上触发**，而是每个 sink 一条专用
//! 分发线程——慢回调只卡它自己那条线程，不会反向阻塞发送路径。`poll` 与回调
//! 是**扇出**关系（结果既进 poll 队列也推给回调），不是二选一；销毁后分发
//! 线程随 closed 退出。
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

// ===== Batch C (issue #528 C1): core_handle 按子职责拆分 =====
// mod.rs 保留 UniFFI 导出对象 CoreHandle / EventSink 与装配 impl；
// 帧序列化、有界队列、事件扇出、共享状态、密钥、worker 运行时拆到子模块。
mod events;
mod frames;
mod queue;
mod secrets;
mod state;
#[cfg(test)]
mod tests;
mod worker;

// 私有 glob：把各子模块的 `pub(super)` 条目引入 core_handle 作用域，供本文件 impl 与
// 兄弟子模块经 `use super::*` 访问；不向 crate 根再导出（CoreHandle/EventSink 已在本文件 pub）。
pub(crate) use events::Sinks;
use events::*;
use frames::*;
use queue::*;
use secrets::*;
use state::*;
use worker::*;

// SecretsCallback 是 UniFFI 回调接口，需经 crate 根 `pub use` 暴露给原生壳；
// 私有 glob `use secrets::*` 只在 core_handle 内可见，故在此显式再导出。
pub use secrets::SecretsCallback;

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

    /// 打开核心并注入**原生密钥回调**（Android Keystore / iOS Keychain）。
    ///
    /// 壳实现 [`SecretsCallback`]（get/put/delete），Rust 侧用薄适配器实现
    /// client-core 的 async [`Secrets`] 端口；回调不存在返回 `None`，权限拒绝映射
    /// 为 [`SecretError::Denied`]，其余错误为 [`SecretError::Unavailable`]。
    /// 与 [`CoreHandle::open_with_secrets`] 的内存注入不同，密钥持久化在系统安全
    /// 存储里，Rust 侧不落地明文 `secrets.tsv`。
    ///
    /// # Errors
    /// 配置非法、回调装配失败、已有实例在跑或本地库不可用。
    #[uniffi::constructor]
    pub fn open_with_secrets_callback(
        config_json: String,
        secrets: Box<dyn SecretsCallback>,
    ) -> Result<Arc<Self>, WxlikeError> {
        guard(|| {
            let adapter = Arc::new(CallbackSecrets::new(secrets));
            Self::build_core_handle(&config_json, Some(adapter))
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
        // 与其它导出函数一致：panic 不得穿过 FFI，兜底返回空数组。
        catch_unwind(AssertUnwindSafe(|| {
            if self.shared.closed.load(Ordering::SeqCst) {
                return "[]".to_string();
            }
            let timeout = Duration::from_millis(timeout_ms.min(MAX_POLL_MS));
            let items = self.shared.results.drain(timeout, POLL_BATCH);
            format!("[{}]", items.join(","))
        }))
        .unwrap_or_else(|_| "[]".to_string())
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
        let _ = guard(|| {
            let mut cancelled = self
                .shared
                .cancelled
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            cancelled.insert(request_id);
            Ok(())
        });
    }

    /// 还排着几条（角标/诊断用）。
    #[must_use]
    pub fn pending(&self) -> u32 {
        catch_unwind(AssertUnwindSafe(|| {
            let jobs = self.shared.jobs.lock().unwrap_or_else(|e| e.into_inner());
            u32::try_from(jobs.len()).unwrap_or(u32::MAX)
        }))
        .unwrap_or(0)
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
        // dispose 也可能在 Drop 路径被调用：panic 不得穿过 FFI / 析构。
        let _ = catch_unwind(AssertUnwindSafe(|| {
            self.shared.closed.store(true, Ordering::SeqCst);
            self.shared.job_signal.notify_all();
            // 叫醒回调分发线程，让它们看到 closed 后退出（D3）。
            self.shared.sinks.wake_all();
            // 清空取消集合：worker 正常处理完会 forget，这里兜底回收
            // 关闭前从未被处理的 cancel 记录，避免 HashSet 随句柄生命周期累积。
            self.shared
                .cancelled
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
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
                        .wait_timeout_while(
                            flag,
                            Duration::from_millis(DISPOSE_TIMEOUT_MS),
                            |exited| !*exited,
                        )
                        .unwrap_or_else(|e| e.into_inner());
                    *flag
                };
                if exited {
                    // 已退出：join 只回收句柄，立刻返回
                    let _ = handle.join();
                } else {
                    // 超时：worker 可能卡在长 HTTP 上。直接触发核心幂等 shutdown
                    // （停补发、取消订阅、释放泵句柄），不能只靠分离线程退出时兜底，
                    // 否则资源/锁要等那条请求结束才释放。shutdown 幂等，worker 退出时再调一次无害。
                    self.core.shutdown();
                    drop(handle);
                }
            }
        }));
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
