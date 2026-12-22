//! IndexedDB 实现：[`LocalStore`] 的浏览器侧唯一实现。
//!
//! 键的设计（一个库、两个 store）：
//!
//! | store | 键 | 值 |
//! |---|---|---|
//! | `kv` | `o:<幂等键>` / `m:cursor` / `c:<缓存键>` | JSON 文本 / 字符串 / Uint8Array |
//! | `events` | `e:<event_id>` | 事件 JSON 对象（附 `_seq` 排序字段） |
//!
//! 事件**按 `event_id` 键**：`seq` 是**每会话**的序列号，两个会话的 seq=7
//! 是两条不同的事件——曾经"只用补零 seq 当键"的写法会把后者静默顶掉
//! （跨会话事件丢失，且 dedup 判定跟着错）。
//!
//! 修剪（丢最旧）走 `by_seq` 索引：值里带 20 位补零的 `_seq` 排序字段，
//! `getAllKeys` 按索引序返回主键，删头部即可，不必全表扫描。
//!
//! 已知取舍：`events_after` 取全量再过滤，所以**必须限长**（[`MAX_EVENTS`]）。
//! 事件是"可重建的缓存"（真相在服务端），超过上限就丢最旧的。
//!
//! 失败语义按 [`crate::policy::classify`] 映射：配额用尽 → `QuotaExceeded`；
//! 私有模式 / 被策略禁用 → `Unavailable`（**不可重试**，界面据此降级）。

use std::cell::RefCell;
use std::rc::Rc;

use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{IdbDatabase, IdbOpenDbRequest, IdbRequest, IdbTransaction, IdbTransactionMode};

use wxlike_client_core::ports::store_schema::{
    IDB_INDEX_BY_SEQ, IDB_STORE_EVENTS, IDB_STORE_KV, UNIFIED_SCHEMA_VERSION,
};
use wxlike_client_core::ports::{
    check_cursor_advance, cursor_should_advance, decode_event_cursor, event_cursor_floor,
    event_cursor_for, page_events, LocalStore, OutboxRecord, StoreError,
};
use wxlike_types::{ConvId, Cursor, CursorKind, EventEnvelope, IdempotencyKey};

use crate::policy::classify;

/// 库名。
const DB_NAME: &str = "wxlike-client";
/// 结构版本：与原生 `SqliteStore` 的 `PRAGMA user_version` 共用 client-core 常量。
/// v2：事件改按 `event_id` 键、值带 `_seq` 排序字段并建索引；v3：与原生统一 schema 同构。
const DB_VERSION: u32 = UNIFIED_SCHEMA_VERSION;
/// 键值 store（命名与原生 `meta`/`cache`/`outbox` 语义对应，见共享 schema 描述）。
const STORE_KV: &str = IDB_STORE_KV;
/// 事件 store。
const STORE_EVENTS: &str = IDB_STORE_EVENTS;
/// 事件按 seq 修剪用的索引名（keyPath = 值里的 `_seq` 排序字段）。
const INDEX_BY_SEQ: &str = IDB_INDEX_BY_SEQ;
/// 事件保留上限（超出丢最旧）。
const MAX_EVENTS: usize = 500;
/// seq 补零宽度：20 位足够覆盖 u64，补零后字符串序 = 数值序。
const SEQ_PAD: usize = 20;

/// IndexedDB 本地库。
pub struct IdbStore {
    db: IdbDatabase,
    /// 打开失败后的降级模式（私有模式等）。
    degraded: Rc<RefCell<Option<StoreError>>>,
    /// 敏感缓存的加解密器。密钥来自 `WebSecrets`（localStorage），
    /// load-or-create；拿不到密钥存储时为 `None`——敏感缓存会明确报
    /// "不可用"而不是明文落盘。
    cipher: Option<crate::crypto::WebCacheCipher>,
}

impl IdbStore {
    /// 同一事务内幂等插入事件：已存在不重复写，新写入则顺带修剪旧事件。
    ///
    /// 调用方保证 `tx` 包含 `events` store；拆成独立函数是为了让
    /// `append_event_with_cursor` 的决策点保持在质量闸门热点阈值以内。
    async fn put_event_if_absent(
        &self,
        tx: &Tx,
        events_store: &web_sys::IdbObjectStore,
        event: &EventEnvelope,
        key: &str,
    ) -> Result<bool, StoreError> {
        let existing = tx
            .request(
                events_store
                    .get(&JsValue::from_str(key))
                    .map_err(|err| dom_error(&err))?,
            )
            .await?;
        if !existing.is_undefined() && !existing.is_null() {
            return Ok(false);
        }
        let text =
            serde_json::to_string(event).map_err(|err| StoreError::Corrupt(err.to_string()))?;
        // 值存成 JSON 对象（不是字符串）：索引的 keyPath 要从值里取 `_seq`。
        let value = js_sys::JSON::parse(&text)
            .map_err(|err| StoreError::Corrupt(format!("事件不是合法 JSON：{err:?}")))?;
        let _ = js_sys::Reflect::set(
            &value,
            &JsValue::from_str("_seq"),
            &JsValue::from_str(&seq_sort_key(event.seq.get())),
        );
        tx.request(
            events_store
                .put_with_key(&value, &JsValue::from_str(key))
                .map_err(|err| dom_error(&err))?,
        )
        .await?;
        self.prune_within(tx, events_store).await?;
        Ok(true)
    }

    /// 同一事务内单调推进游标：读 kv 当前值，仅严格领先才写。
    ///
    /// 重复事件但游标落后（旧实现崩溃在两步之间）仍在此补推进；
    /// 回退/乱序静默跳过，不报错、不倒退。
    async fn advance_cursor_in_tx(
        &self,
        tx: &Tx,
        kv_store: &web_sys::IdbObjectStore,
        ckey: &str,
        target: &Cursor,
        cursor_text: &str,
    ) -> Result<(), StoreError> {
        let current_value = tx
            .request(
                kv_store
                    .get(&JsValue::from_str(ckey))
                    .map_err(|err| dom_error(&err))?,
            )
            .await?;
        let current = if current_value.is_undefined() || current_value.is_null() {
            None
        } else {
            current_value.as_string()
        };
        if cursor_should_advance(current.as_deref(), target)? {
            tx.request(
                kv_store
                    .put_with_key(&JsValue::from_str(cursor_text), &JsValue::from_str(ckey))
                    .map_err(|err| dom_error(&err))?,
            )
            .await?;
        }
        Ok(())
    }

    /// 打开（必要时建库）。
    ///
    /// # Errors
    /// 打不开时返回映射后的 [`StoreError`]；调用方应据此进入
    /// [`crate::policy::StorageMode`] 的降级路径。
    pub async fn open() -> Result<Self, StoreError> {
        let window =
            web_sys::window().ok_or_else(|| StoreError::Unavailable("没有 window".to_string()))?;
        let factory = window
            .indexed_db()
            .map_err(|err| classify("SecurityError", &format!("{err:?}")))?
            .ok_or_else(|| StoreError::Unavailable("IndexedDB 被禁用（私有模式？）".to_string()))?;
        let request: IdbOpenDbRequest = factory
            .open_with_u32(DB_NAME, DB_VERSION)
            .map_err(|err| classify("InvalidStateError", &format!("{err:?}")))?;
        attach_upgrade(&request);
        let value = JsFuture::from(request_promise(&request))
            .await
            .map_err(|err| dom_error(&err))?;
        let db: IdbDatabase = value
            .dyn_into()
            .map_err(|_| StoreError::Unavailable("open 结果不是数据库".to_string()))?;
        // 敏感缓存的密钥：load-or-create（localStorage 里的 WebSecrets）。
        // 失败不炸库：普通缓存照用，敏感缓存明确报不可用。
        let cipher = match crate::crypto::WebSecrets::new() {
            Ok(secrets) => crate::crypto::WebCacheCipher::load_or_create(&secrets)
                .await
                .ok(),
            Err(_) => None,
        };
        Ok(Self {
            db,
            degraded: Rc::new(RefCell::new(None)),
            cipher,
        })
    }

    /// 降级模式（只读/不可用）时返回原因。
    #[must_use]
    pub fn degraded_reason(&self) -> Option<StoreError> {
        self.degraded
            .try_borrow()
            .ok()
            .and_then(|slot| slot.clone())
    }

    fn tx(&self, stores: &[&str], mode: IdbTransactionMode) -> Result<Tx, StoreError> {
        Tx::new(&self.db, stores, mode)
    }

    async fn put(&self, store: &str, key: &str, value: &JsValue) -> Result<(), StoreError> {
        let tx = self.tx(&[store], IdbTransactionMode::Readwrite)?;
        let object = tx.store(store)?;
        let request = object
            .put_with_key(value, &JsValue::from_str(key))
            .map_err(|err| dom_error(&err))?;
        tx.request(request).await?;
        tx.commit().await
    }

    async fn get(&self, store: &str, key: &str) -> Result<Option<JsValue>, StoreError> {
        let tx = self.tx(&[store], IdbTransactionMode::Readonly)?;
        let object = tx.store(store)?;
        let request = object
            .get(&JsValue::from_str(key))
            .map_err(|err| dom_error(&err))?;
        let value = tx.request(request).await?;
        tx.commit().await?;
        if value.is_undefined() || value.is_null() {
            return Ok(None);
        }
        Ok(Some(value))
    }

    async fn delete(&self, store: &str, key: &str) -> Result<(), StoreError> {
        let tx = self.tx(&[store], IdbTransactionMode::Readwrite)?;
        let object = tx.store(store)?;
        let request = object
            .delete(&JsValue::from_str(key))
            .map_err(|err| dom_error(&err))?;
        tx.request(request).await?;
        tx.commit().await
    }

    async fn all(&self, store: &str) -> Result<Vec<JsValue>, StoreError> {
        let tx = self.tx(&[store], IdbTransactionMode::Readonly)?;
        let object = tx.store(store)?;
        let request = object.get_all().map_err(|err| dom_error(&err))?;
        let value = tx.request(request).await?;
        tx.commit().await?;
        let array = js_sys::Array::from(&value);
        Ok(array.iter().collect())
    }
}

/// 一次 IndexedDB 事务：请求与 `oncomplete` 一起等。
///
/// 审计 M-16：旧实现每个操作单独开事务，`await` 到 request success 就返回——
/// 但 IndexedDB 的持久化在 **transaction complete** 才成立（浏览器可能在
/// success 之后、commit 之前丢数据）。这里把完成事件也包成 promise：
/// 所有写方法返回时，数据已经 commit；事务 abort 则向上报错，而不是静默成功。
struct Tx {
    tx: IdbTransaction,
    done: js_sys::Promise,
    /// `commit()` 成功完成（transaction complete）后置 true；Drop 时不再 abort。
    committed: bool,
    /// `commit()` 已因 onabort 失败：事务已被 IndexedDB 中止，Drop 不重复 abort。
    abort_confirmed: bool,
}

impl Tx {
    fn new(
        db: &IdbDatabase,
        stores: &[&str],
        mode: IdbTransactionMode,
    ) -> Result<Self, StoreError> {
        let names = js_sys::Array::new();
        for name in stores {
            names.push(&JsValue::from_str(name));
        }
        // 先挂完成监听、再发请求：complete 只会在所有请求结束后触发，
        // 但监听必须在控制权回到事件循环之前就绪。
        let tx = db
            .transaction_with_str_sequence_and_mode(&names.into(), mode)
            .map_err(|err| dom_error(&err))?;
        let done = transaction_promise(&tx);
        Ok(Self {
            tx,
            done,
            committed: false,
            abort_confirmed: false,
        })
    }

    fn store(&self, name: &str) -> Result<web_sys::IdbObjectStore, StoreError> {
        self.tx.object_store(name).map_err(|err| dom_error(&err))
    }

    async fn request(&self, request: IdbRequest) -> Result<JsValue, StoreError> {
        JsFuture::from(request_promise(&request))
            .await
            .map_err(|err| dom_error(&err))
    }

    async fn commit(mut self) -> Result<(), StoreError> {
        // 克隆 Promise 句柄而非 move 字段：Tx 实现了 Drop，不能把 `done`
        // 移出 self（E0509）；Promise 仅为 JS 引用句柄，克隆廉价。
        match JsFuture::from(self.done.clone()).await {
            Ok(_) => {
                // 事务已 complete：Drop 不得再 abort 已提交事务。
                self.committed = true;
                Ok(())
            }
            Err(err) => {
                // onabort 已触发，IndexedDB 已回滚；标记后 Drop 不重复 abort。
                self.abort_confirmed = true;
                Err(dom_error(&err))
            }
        }
    }
}

impl Drop for Tx {
    fn drop(&mut self) {
        if self.committed || self.abort_confirmed {
            return;
        }
        // #653 问题 4【CRITICAL】：未显式成功 commit（`?` 提前返回 Err、
        // commit future 被 drop/取消、或调用方忘记 commit）时必须主动 abort。
        // 否则 IndexedDB 会在控制权回到事件循环且无新请求时自动提交，造成
        // “事件已落库/旧事件已被裁剪删除而游标未前移”的半提交状态。
        if let Err(err) = self.tx.abort() {
            // Drop 无法向上传播错误；若事务已处于终态（commit 失败的竞态），
            // abort 会抛 InvalidStateError，此时回滚已由 IndexedDB 完成，
            // 显式丢弃该重复中止错误即可。
            drop(err);
        }
    }
}

/// 事务完成/中止 → promise。abort 时优先取 `transaction.error`（QuotaExceeded
/// 等分类信息在它里面），拿不到再给一句通用错误。
fn transaction_promise(tx: &IdbTransaction) -> js_sys::Promise {
    js_sys::Promise::new(&mut |resolve, reject| {
        let on_complete = {
            let resolve = resolve.clone();
            Closure::once_into_js(move |_event: web_sys::Event| {
                let _ = resolve.call0(&JsValue::UNDEFINED);
            })
        };
        tx.set_oncomplete(Some(on_complete.unchecked_ref()));
        let on_abort = {
            let reject = reject.clone();
            Closure::once_into_js(move |event: web_sys::Event| {
                let error = event
                    .target()
                    .and_then(|target| target.dyn_into::<IdbTransaction>().ok())
                    .and_then(|tx| tx.error())
                    .map(JsValue::from)
                    .unwrap_or_else(|| JsValue::from_str("IndexedDB 事务中止"));
                let _ = reject.call1(&JsValue::UNDEFINED, &error);
            })
        };
        tx.set_onabort(Some(on_abort.unchecked_ref()));
    })
}

/// 建库 / 升级时整理 store 与索引（幂等）。
///
/// * 全新库（oldVersion=0）：创建 `kv`、`events` 与 `by_seq` 索引；
/// * v1 → v2：事件 store 从"补零 seq 当键"改成"event_id 当键 + `_seq` 索引"。
///   事件是**可重建的缓存**（真相在服务端），升级时直接清掉旧 store 重建，
///   不做逐条迁移——下次订阅 / 重放会重新落盘；
/// * v2 → v3（统一 schema 同构）：`kv`/`events` 与索引均已存在，**保留既有数据**，
///   仅幂等补齐缺失的 store/索引，不删库、不重建。
fn attach_upgrade(request: &IdbOpenDbRequest) {
    let upgrade = Closure::<dyn FnMut(web_sys::Event)>::new(|event: web_sys::Event| {
        let Some(target) = event.target() else {
            return;
        };
        let Ok(request) = target.dyn_into::<IdbOpenDbRequest>() else {
            return;
        };
        let Ok(result) = request.result() else {
            return;
        };
        let Ok(db) = result.dyn_into::<IdbDatabase>() else {
            return;
        };
        // old_version 来自 versionchange 事件。取不到时绝不能默认 0：那会落入
        // v1→v2 分支删重建 events，误删旧库数据。保守中止本次升级，让 open 请求
        // 失败并保留旧库；事务不可用时直接返回（不做任何删除/重建）。
        let Ok(version_event) = event.dyn_into::<web_sys::IdbVersionChangeEvent>() else {
            if let Some(tx) = request.transaction() {
                let _ = tx.abort();
            }
            return;
        };
        let old_version = version_event.old_version();

        // kv 库自 v1 起存在，任何升级都幂等补齐且保留数据。
        if !db.object_store_names().contains(STORE_KV) {
            let _ = db.create_object_store(STORE_KV);
        }

        if old_version < 2.0 {
            // v1 的事件按补零 seq 键、值是字符串——索引不了也键不对，
            // 丢掉重建（缓存语义，见函数注释）。
            if db.object_store_names().contains(STORE_EVENTS) {
                let _ = db.delete_object_store(STORE_EVENTS);
            }
            if let Ok(store) = db.create_object_store(STORE_EVENTS) {
                let _ = store.create_index_with_str(INDEX_BY_SEQ, "_seq");
            }
        } else {
            // v2+（含 v2→v3 同构升级）：events 库与 by_seq 索引幂等补齐，
            // 已存在则原样保留，绝不在升级时清空事件/kv 数据。
            if !db.object_store_names().contains(STORE_EVENTS) {
                if let Ok(store) = db.create_object_store(STORE_EVENTS) {
                    let _ = store.create_index_with_str(INDEX_BY_SEQ, "_seq");
                }
            } else if let Some(store) = request
                .transaction()
                .and_then(|tx| tx.object_store(STORE_EVENTS).ok())
            {
                // 已存在的 store 只能经 versionchange 事务句柄检查/补索引；
                // IdbDatabase 没有 object_store 方法（那是 IdbTransaction 的 API）。
                if !store.index_names().contains(INDEX_BY_SEQ) {
                    let _ = store.create_index_with_str(INDEX_BY_SEQ, "_seq");
                }
            }
        }
    });
    request.set_onupgradeneeded(Some(upgrade.as_ref().unchecked_ref()));
    upgrade.forget();
}

/// 把 `IdbRequest` 包成 promise（success 时 resolve 结果，error 时 reject）。
fn request_promise(request: &IdbRequest) -> js_sys::Promise {
    js_sys::Promise::new(&mut |resolve, reject| {
        let on_success = {
            let resolve = resolve.clone();
            Closure::once_into_js(move |event: web_sys::Event| {
                let value = event
                    .target()
                    .and_then(|target| target.dyn_into::<IdbRequest>().ok())
                    .and_then(|request| request.result().ok())
                    .unwrap_or(JsValue::NULL);
                let _ = resolve.call1(&JsValue::UNDEFINED, &value);
            })
        };
        request.set_onsuccess(Some(on_success.unchecked_ref()));
        let on_error = {
            let reject = reject.clone();
            Closure::once_into_js(move |event: web_sys::Event| {
                let error = event
                    .target()
                    .and_then(|target| target.dyn_into::<IdbRequest>().ok())
                    .and_then(|request| request.error().ok())
                    .flatten()
                    .map(JsValue::from)
                    .unwrap_or_else(|| JsValue::from_str("IndexedDB 操作失败"));
                let _ = reject.call1(&JsValue::UNDEFINED, &error);
            })
        };
        request.set_onerror(Some(on_error.unchecked_ref()));
    })
}

/// `DOMException` → [`StoreError`]。
fn dom_error(error: &JsValue) -> StoreError {
    let name = js_sys::Reflect::get(error, &JsValue::from_str("name"))
        .ok()
        .and_then(|value| value.as_string())
        .unwrap_or_else(|| "UnknownError".to_string());
    let message = js_sys::Reflect::get(error, &JsValue::from_str("message"))
        .ok()
        .and_then(|value| value.as_string())
        .unwrap_or_default();
    classify(&name, &message)
}

fn outbox_key(key: &IdempotencyKey) -> String {
    format!("o:{}", key.as_str())
}

/// 事件主键：**event_id**。seq 是每会话的，跨会话会撞键（见模块注释）。
fn event_key(event_id: &wxlike_types::EventId) -> String {
    format!("e:{}", event_id.as_str())
}

/// `_seq` 排序字段：20 位补零，字符串序 = 数值序（索引按它修剪最旧）。
fn seq_sort_key(seq: u64) -> String {
    format!("{seq:0width$}", width = SEQ_PAD)
}

/// 事件游标按会话分键；`None` 是全局事件，和旧版单一 `m:cursor` 不混用。
fn cursor_key(conv: Option<&ConvId>) -> String {
    match conv {
        Some(conv) => format!("m:cursor:{}", conv.as_str()),
        None => "m:cursor:global".to_string(),
    }
}

fn cache_key(key: &str) -> String {
    format!("c:{key}")
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl LocalStore for IdbStore {
    async fn put_outbox(&self, record: &OutboxRecord) -> Result<(), StoreError> {
        let text =
            serde_json::to_string(record).map_err(|err| StoreError::Corrupt(err.to_string()))?;
        self.put(
            STORE_KV,
            &outbox_key(&record.idempotency_key),
            &JsValue::from_str(&text),
        )
        .await
    }

    async fn due_outbox(&self, now_ms: i64, limit: u32) -> Result<Vec<OutboxRecord>, StoreError> {
        let mut rows: Vec<OutboxRecord> = Vec::new();
        for value in self.all(STORE_KV).await? {
            let Some(text) = value.as_string() else {
                continue;
            };
            let Ok(record) = serde_json::from_str::<OutboxRecord>(&text) else {
                continue;
            };
            if record.next_attempt_at_ms <= now_ms {
                rows.push(record);
            }
        }
        rows.sort_by_key(|record| record.created_at_ms);
        rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        Ok(rows)
    }

    async fn mark_outbox_done(&self, key: &IdempotencyKey) -> Result<(), StoreError> {
        self.delete(STORE_KV, &outbox_key(key)).await
    }

    async fn defer_outbox(
        &self,
        key: &IdempotencyKey,
        retry_at_ms: i64,
        error: &str,
    ) -> Result<(), StoreError> {
        // 读—改—写必须同事务：两个 tab 同时 defer 同一条时，后写者不能把
        // 前者加的 attempts 覆盖掉。
        let tx = self.tx(&[STORE_KV], IdbTransactionMode::Readwrite)?;
        let object = tx.store(STORE_KV)?;
        let key = outbox_key(key);
        let value = tx
            .request(
                object
                    .get(&JsValue::from_str(&key))
                    .map_err(|err| dom_error(&err))?,
            )
            .await?;
        if value.is_undefined() || value.is_null() {
            tx.commit().await?;
            return Ok(());
        }
        let Some(text) = value.as_string() else {
            tx.commit().await?;
            return Ok(());
        };
        let mut record: OutboxRecord =
            serde_json::from_str(&text).map_err(|err| StoreError::Corrupt(err.to_string()))?;
        record.attempts += 1;
        record.next_attempt_at_ms = retry_at_ms;
        record.last_error = Some(error.to_string());
        let text =
            serde_json::to_string(&record).map_err(|err| StoreError::Corrupt(err.to_string()))?;
        tx.request(
            object
                .put_with_key(&JsValue::from_str(&text), &JsValue::from_str(&key))
                .map_err(|err| dom_error(&err))?,
        )
        .await?;
        tx.commit().await
    }

    async fn append_event(&self, event: &EventEnvelope) -> Result<bool, StoreError> {
        let key = event_key(&event.event_id);
        // get 与 put 在同一个 readwrite 事务里：两个 tab 同时收到同一条事件时，
        // 后一个事务会看到前一个已提交的行，返回 false 而不是重复插入。
        let tx = self.tx(&[STORE_EVENTS], IdbTransactionMode::Readwrite)?;
        let object = tx.store(STORE_EVENTS)?;
        let existing = tx
            .request(
                object
                    .get(&JsValue::from_str(&key))
                    .map_err(|err| dom_error(&err))?,
            )
            .await?;
        if !existing.is_undefined() && !existing.is_null() {
            tx.commit().await?;
            return Ok(false);
        }
        let text =
            serde_json::to_string(event).map_err(|err| StoreError::Corrupt(err.to_string()))?;
        // 值存成 JSON **对象**（不是字符串）：索引的 keyPath 要从值里取
        // `_seq`。额外注入 `_seq` = 补零排序字段，供 `by_seq` 索引修剪用。
        let value = js_sys::JSON::parse(&text)
            .map_err(|err| StoreError::Corrupt(format!("事件不是合法 JSON：{err:?}")))?;
        let _ = js_sys::Reflect::set(
            &value,
            &JsValue::from_str("_seq"),
            &JsValue::from_str(&seq_sort_key(event.seq.get())),
        );
        tx.request(
            object
                .put_with_key(&value, &JsValue::from_str(&key))
                .map_err(|err| dom_error(&err))?,
        )
        .await?;
        self.prune_within(&tx, &object).await?;
        tx.commit().await?;
        Ok(true)
    }

    async fn append_event_with_cursor(&self, event: &EventEnvelope) -> Result<bool, StoreError> {
        let key = event_key(&event.event_id);
        let target = event_cursor_for(event);
        let ckey = cursor_key(event.conv.as_ref());
        let cursor_text = target.as_str().to_string();
        // events 与 kv 两个 store 必须在同一个 readwrite 事务里：事件插入与游标
        // 推进要么一起 commit，要么一起 abort（IndexedDB 事务 abort 时全部回滚）。
        let tx = self.tx(&[STORE_EVENTS, STORE_KV], IdbTransactionMode::Readwrite)?;
        let events_store = tx.store(STORE_EVENTS)?;
        let kv_store = tx.store(STORE_KV)?;
        let fresh = self
            .put_event_if_absent(&tx, &events_store, event, &key)
            .await?;
        self.advance_cursor_in_tx(&tx, &kv_store, &ckey, &target, &cursor_text)
            .await?;
        tx.commit().await?;
        Ok(fresh)
    }

    async fn events_after(
        &self,
        conv: Option<&ConvId>,
        cursor: Option<&Cursor>,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        let after = event_cursor_floor(cursor, conv)?;
        let mut rows = Vec::new();
        for value in self.all(STORE_EVENTS).await? {
            let Some(text) = value_as_event_text(&value) else {
                continue;
            };
            if let Ok(event) = serde_json::from_str::<EventEnvelope>(&text) {
                rows.push(event);
            }
        }
        Ok(page_events(rows, conv, after, limit))
    }

    async fn put_cursor(&self, cursor: &Cursor) -> Result<(), StoreError> {
        let incoming = decode_event_cursor(cursor)?;
        let key = cursor_key(incoming.conv.as_ref());
        // 检查与写入同事务：两个 tab 同时推进游标时，不能让较旧的游标
        // 在检查之后、写入之前挤进去（那会导致事件重复交付）。
        let tx = self.tx(&[STORE_KV], IdbTransactionMode::Readwrite)?;
        let object = tx.store(STORE_KV)?;
        let value = tx
            .request(
                object
                    .get(&JsValue::from_str(&key))
                    .map_err(|err| dom_error(&err))?,
            )
            .await?;
        let current = if value.is_undefined() || value.is_null() {
            None
        } else {
            value.as_string()
        };
        check_cursor_advance(current.as_deref(), cursor)?;
        tx.request(
            object
                .put_with_key(
                    &JsValue::from_str(cursor.as_str()),
                    &JsValue::from_str(&key),
                )
                .map_err(|err| dom_error(&err))?,
        )
        .await?;
        tx.commit().await
    }

    async fn cursor(&self, conv: Option<&ConvId>) -> Result<Option<Cursor>, StoreError> {
        let key = cursor_key(conv);
        let Some(value) = self.get(STORE_KV, &key).await? else {
            return Ok(None);
        };
        let Some(text) = value.as_string() else {
            return Err(StoreError::Corrupt("本地事件游标不是字符串".to_string()));
        };
        let cursor =
            Cursor::parse_text(&text).map_err(|err| StoreError::Corrupt(err.to_string()))?;
        let decoded = cursor
            .decode()
            .map_err(|err| StoreError::Corrupt(err.to_string()))?;
        if decoded.kind != CursorKind::Event
            || decoded.conv.as_ref().map(|conv| conv.as_str()) != conv.map(|conv| conv.as_str())
        {
            return Err(StoreError::Corrupt(
                "本地事件游标缺少会话身份或作用域不一致".to_string(),
            ));
        }
        Ok(Some(cursor))
    }

    async fn put_cache(&self, key: &str, value: &[u8], sensitive: bool) -> Result<(), StoreError> {
        // 敏感内容**先加密再落盘**（AEAD 与原生侧同一套，密钥在 WebSecrets）。
        // 密钥存储不可用时明确报错：明文落盘不是可接受的降级。
        let body = if sensitive {
            let cipher = self.cipher.as_ref().ok_or_else(|| {
                StoreError::Unavailable("敏感缓存不可用：没有密钥存储".to_string())
            })?;
            cipher
                .seal(value)
                .map_err(|err| StoreError::Unavailable(err.to_string()))?
        } else {
            value.to_vec()
        };
        // 首字节标记敏感与否：读取时据此决定要不要解密
        let mut payload = Vec::with_capacity(body.len() + 1);
        payload.push(u8::from(sensitive));
        payload.extend_from_slice(&body);
        let bytes = js_sys::Uint8Array::from(payload.as_slice());
        self.put(STORE_KV, &cache_key(key), &bytes.buffer()).await
    }

    async fn get_cache(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let Some(value) = self.get(STORE_KV, &cache_key(key)).await? else {
            return Ok(None);
        };
        let Ok(bytes) = value.dyn_into::<js_sys::Uint8Array>() else {
            return Ok(None);
        };
        let mut raw = bytes.to_vec();
        if raw.is_empty() {
            return Ok(None);
        }
        let sensitive = raw.remove(0) != 0;
        if !sensitive {
            return Ok(Some(raw));
        }
        // 解不开（换机 / 清了 localStorage 的密钥）是错误，不是把密文当明文还
        let cipher = self
            .cipher
            .as_ref()
            .ok_or_else(|| StoreError::Unavailable("敏感缓存不可用：没有密钥存储".to_string()))?;
        let plain = cipher
            .open(&raw)
            .map_err(|err| StoreError::Corrupt(err.to_string()))?;
        Ok(Some(plain))
    }

    async fn purge(&self) -> Result<(), StoreError> {
        // 两个 store 必须在同一个事务里清：中途失败时不能留下"kv 清了、events 没清"
        // 的半清状态（下次启动会把旧事件当成新事件重放）。
        let tx = self.tx(&[STORE_KV, STORE_EVENTS], IdbTransactionMode::Readwrite)?;
        for store in [STORE_KV, STORE_EVENTS] {
            let object = tx.store(store)?;
            let request = object.clear().map_err(|err| dom_error(&err))?;
            tx.request(request).await?;
        }
        tx.commit().await
    }
}

impl IdbStore {
    /// 事件超过上限时丢最旧的几条：走 `by_seq` 索引按序取主键，
    /// 删头部即可——不需要把全部事件读回内存再排序。
    ///
    /// 注意 IndexedDB 的事务会在"控制权回到事件循环且没有新请求"时自动
    /// 提交：`get_all_keys` 与后续 `delete` 必须落在**同一个事务**里，中间
    /// 只能经由 promise 的微任务续体（`request_promise` 在 onsuccess 里
    /// resolve，续体仍在同一轮任务里发出 delete——与 js 侧 `idb` 库同一套
    /// 约定），跨 `await` 再开新事务是删不动已提交事务的。
    async fn prune_within(
        &self,
        tx: &Tx,
        object: &web_sys::IdbObjectStore,
    ) -> Result<(), StoreError> {
        let index = object.index(INDEX_BY_SEQ).map_err(|err| dom_error(&err))?;
        let keys_request = index.get_all_keys().map_err(|err| dom_error(&err))?;
        let keys = tx.request(keys_request).await?;
        let all = js_sys::Array::from(&keys);
        let total = all.length() as usize;
        if total <= MAX_EVENTS {
            return Ok(());
        }
        // 索引序（补零 seq 字符串序）= 旧→新；删掉头部多余的主键。
        // 全部请求留在 append_event 的同一个事务里，提交前不会"删一半"。
        let excess = total - MAX_EVENTS;
        for key in all.iter().take(excess) {
            let request = object.delete(&key).map_err(|err| dom_error(&err))?;
            tx.request(request).await?;
        }
        Ok(())
    }
}

impl IdbStore {
    /// 记下"已经降级"的原因，供界面提示（例如"当前浏览模式不能离线保存"）。
    ///
    /// `try_borrow_mut`：重入（正在读降级原因的调用栈里又写）时丢弃这条
    /// 记录而不是 panic——降级提示是尽力而为的信息，不是不变量。
    pub fn note_degraded(&self, error: StoreError) {
        if let Ok(mut slot) = self.degraded.try_borrow_mut() {
            *slot = Some(error);
        }
    }
}

/// 事件值 → JSON 文本。v2 起值是 JSON 对象（带 `_seq` 排序字段），
/// 读回时 stringify；防御性地兼容字符串值（万一有旧数据残留）。
fn value_as_event_text(value: &JsValue) -> Option<String> {
    if let Some(text) = value.as_string() {
        return Some(text);
    }
    let stringified = js_sys::JSON::stringify(value).ok()?;
    stringified.as_string()
}

// #653 问题 4【CRITICAL】：Tx 必须在未显式成功 commit 时自动 abort。
// 这些用例在真实浏览器 IndexedDB 里跑（wasm-pack test），原生无法编译本模块。
#[cfg(all(test, target_arch = "wasm32"))]
mod tx_drop_tests {
    use super::*;
    use wasm_bindgen_test::wasm_bindgen_test;
    use wasm_bindgen_test::wasm_bindgen_test_configure;

    wasm_bindgen_test_configure!(run_in_browser);

    async fn fresh_store() -> IdbStore {
        let store = IdbStore::open().await.expect("打开 IndexedDB");
        store.purge().await.expect("清空");
        store
    }

    fn put_request(tx: &Tx, key: &str, value: &str) -> IdbRequest {
        let object = tx.store(STORE_KV).expect("object store");
        object
            .put_with_key(&JsValue::from_str(value), &JsValue::from_str(key))
            .expect("构造 put 请求")
    }

    /// drop 未 commit 的事务：写入必须随 abort 回滚，不能被 IndexedDB 自动提交。
    #[wasm_bindgen_test]
    async fn dropped_tx_without_commit_aborts_writes() {
        let store = fresh_store().await;
        let tx = Tx::new(&store.db, &[STORE_KV], IdbTransactionMode::Readwrite).expect("tx");
        let request = put_request(&tx, "k:drop", "drop-me");
        tx.request(request).await.expect("写入请求");
        drop(tx);

        let got = store.get(STORE_KV, "k:drop").await.expect("读回");
        assert!(
            got.is_none(),
            "未 commit 的 Tx drop 必须 abort，不得自动提交"
        );
        store.purge().await.expect("收尾");
    }

    /// Err 提前返回路径（模拟 append_event_with_cursor 写事件后游标决策报错）：
    /// Tx 被 drop，已发出的写请求必须整体回滚。
    #[wasm_bindgen_test]
    async fn tx_error_path_does_not_commit() {
        let store = fresh_store().await;
        let tx = Tx::new(&store.db, &[STORE_KV], IdbTransactionMode::Readwrite).expect("tx");
        let request = put_request(&tx, "k:err", "err-me");
        tx.request(request).await.expect("写入请求");
        // 后续决策点返回 Err：`?` 提前退出，Tx 随函数返回被 drop。
        assert!(tx.store("no-such-store").is_err());
        drop(tx);

        let got = store.get(STORE_KV, "k:err").await.expect("读回");
        assert!(got.is_none(), "Err 路径 drop 必须回滚已写请求");
        store.purge().await.expect("收尾");
    }

    /// 成功 commit 后写入必须持久化；Drop 不得误 abort 已提交事务。
    #[wasm_bindgen_test]
    async fn committed_tx_persists_writes() {
        let store = fresh_store().await;
        let tx = Tx::new(&store.db, &[STORE_KV], IdbTransactionMode::Readwrite).expect("tx");
        let request = put_request(&tx, "k:commit", "commit-me");
        tx.request(request).await.expect("写入请求");
        tx.commit().await.expect("commit 成功");

        let got = store.get(STORE_KV, "k:commit").await.expect("读回");
        assert_eq!(
            got.and_then(|value| value.as_string()),
            Some("commit-me".to_string()),
            "成功 commit 后写入必须持久化"
        );
        store.purge().await.expect("收尾");
    }
}
