use super::*;
use std::sync::Arc;

/// `messaging.send` 的客户端幂等去重缓存（契约 §4.2）。
///
/// `entries` 是同进程快路径（含 Condvar 合并）；`store` 为 `Some` 时，成功结果与
/// 跨进程在途 marker 同时落盘（[`SendDedupeStore`]），重启 / 同机多进程仍可命中。
/// `store = None`（单测直接 `CoreState::new()`、无头 mock）时退化为纯进程内缓存，
/// 跨进程重启后丢失——此时同 key 重发只能依赖服务端自身去重（本桥不保证）。
pub struct SendDedupeCache {
    /// key = `(conv_id, 幂等键或 client_msg_id)`；值为已完成结果或进行中占位。
    pub entries: HashMap<SendDedupeKey, SendDedupeEntry>,
    /// 跨进程 / 重启持久层；None = 纯内存模式（单测 / 未装配）。
    pub store: Option<Arc<SendDedupeStore>>,
}

/// 去重缓存键：会话 + 幂等令牌（请求级 idempotency_key 优先，缺省退回 client_msg_id）。
pub type SendDedupeKey = (String, String);

#[derive(Clone)]
pub enum SendDedupeEntry {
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
pub enum SendDedupeBegin {
    /// 本调用成为发送者：发送结束后必须调用 `send_dedupe_complete`/`send_dedupe_abort`。
    Leader,
    /// 命中新鲜的已完成缓存，直接返回该值。
    Cached(Value),
    /// 同 key 已有进行中的发送，调用方应 `send_dedupe_wait` 等待。
    InFlight,
}

impl CoreState {
    // ---- messaging.send 幂等去重（契约 §4.2）----

    /// 去重入口：有 key 时按 key 合并/缓存，无 key 时直接执行 `run`（保持原行为）。
    ///
    /// 锁只在查/写缓存的短临界区内持有；`run`（网络发送 + emit）在锁外执行，
    /// 绝不跨阻塞发送持有锁。并发同 key：首个调用成为 Leader，其余在
    /// [`send_dedupe_wait`] 上等待同一次结果，不会各发一条。
    pub fn send_dedupe<F>(&self, key: Option<&SendDedupeKey>, run: F) -> Result<Value, BridgeError>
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
    pub(crate) fn send_dedupe_begin(&self, key: &SendDedupeKey) -> SendDedupeBegin {
        let now = wxlike_core::types::now_ms();
        // 阶段 A：内存快路径 + 候选占位（原子）。
        let store = {
            let mut cache = self
                .send_dedupe
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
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
                let mut cache = self
                    .send_dedupe
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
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
    pub(crate) fn send_dedupe_wait(&self, key: &SendDedupeKey) -> Option<Value> {
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_millis(SEND_DEDUPE_WAIT_TIMEOUT_MS);
        loop {
            // 1) 内存快查（短锁）。
            let store = {
                let cache = self
                    .send_dedupe
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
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
                        let mut cache = self
                            .send_dedupe
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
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
            let cache = self
                .send_dedupe
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let (guard, _) = self
                .send_dedupe_cv
                .wait_timeout(cache, wait)
                .unwrap_or_else(|e| e.into_inner());
            drop(guard);
        }
    }

    /// 发送成功后回填 Done（含容量淘汰），唤醒等待者，并把结果落盘（跨进程/重启可命中）。
    pub(crate) fn send_dedupe_complete(&self, key: &SendDedupeKey, value: Value) {
        let now = wxlike_core::types::now_ms();
        let store = {
            let mut cache = self
                .send_dedupe
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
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
                        SendDedupeEntry::Done { last_used_ms, .. } => {
                            Some((*last_used_ms, k.clone()))
                        }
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
    pub(crate) fn send_dedupe_abort(&self, key: &SendDedupeKey) {
        let store = {
            let mut cache = self
                .send_dedupe
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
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
}

/// `messaging.send` 幂等去重缓存容量（条）：超限淘汰最久未用的已完成条目。
pub const SEND_DEDUPE_CAP: usize = 1024;
/// `messaging.send` 幂等缓存 TTL（毫秒）：完成超过 10 分钟的条目视为过期，允许重发。
pub const SEND_DEDUPE_TTL_MS: u64 = 10 * 60 * 1000;
/// 并发同 key 等待进行中发送的最长时间（毫秒）；超时后等待方重新竞争成为发送者。
pub const SEND_DEDUPE_WAIT_TIMEOUT_MS: u64 = 120_000;
