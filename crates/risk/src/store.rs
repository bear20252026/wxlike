//! 风控状态的存储抽象。
//!
//! 引擎只依赖 [`RiskStore`]，不关心计数放在进程内还是 Redis。默认实现
//! [`MemoryStore`] 是原来的进程内滑动窗口；多节点部署换用 `gcra` 模块的
//! Redis 实现（feature `redis`）。
//!
//! 存储层只回答"这一下超没超"，不生成 `Verdict`：Challenge 还是 Throttle
//! 由引擎按动作的 captcha 属性决定，reason 文案也归引擎。这样换存储不会
//! 改变对外裁决的形状。

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use crate::{Action, Result, RiskError};

/// 一次裁决所需的窗口与两档阈值。由 [`crate::RiskConfig`] 派生，存储只读。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rule {
    pub window_ms: u64,
    pub throttle_at: usize,
    pub deny_at: usize,
}

/// 存储层裁决。不含 Challenge 与原因文案——那是引擎的职责。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreVerdict {
    Allow,
    Throttle { retry_after_ms: u64 },
    Deny { retry_after_ms: u64 },
}

impl StoreVerdict {
    pub fn is_allowed(self) -> bool {
        matches!(self, Self::Allow)
    }
}

/// 风控状态后端。实现必须并发安全；多节点一致性由实现自己保证。
///
/// 语义与引擎一致：`check` 只算不进账（把本次尝试计入裁决），`record`
/// 记一次事件后再算。`count` 是运维/测试用的当前窗口计数。
pub trait RiskStore: Send + Sync {
    fn check(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<StoreVerdict>;
    fn record(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<StoreVerdict>;
    /// 原子「裁决 + 预留/记录」：在同一临界区内完成 check 与（放行时的）record，
    /// 消除 `check` 与 `record` 两次独立加锁之间的 TOCTOU 竞态。
    ///
    /// 语义与发送闸门一致：把本次尝试计入裁决（`extra=1`），仅在裁决为 `Allow`
    /// 时把事件落账；`Throttle`/`Deny` 不推进计数（被拒尝试不惩罚自己）。
    /// 默认实现是 check+record 的组合（非原子），具体后端应覆盖为原子实现。
    fn check_and_record(
        &self,
        action: Action,
        key: &str,
        now_ms: u64,
        rule: &Rule,
    ) -> Result<StoreVerdict> {
        let verdict = self.check(action, key, now_ms, rule)?;
        if matches!(verdict, StoreVerdict::Allow) {
            self.record(action, key, now_ms, rule)?;
        }
        Ok(verdict)
    }
    fn clear(&self, action: Action, key: &str) -> Result<()>;
    fn count(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<usize>;
}

/// 进程内滑动窗口（每 `(action, key)` 一条升序时间戳队列）。
///
/// 单节点默认实现；多节点请用 `redis` feature 的 GCRA 后端，否则每个节点
/// 各算各的，全局阈值会变成"节点数 × 阈值"。
///
/// 内存有界：
/// * 读路径（[`RiskStore::check`]/[`RiskStore::count`]）**不插入、不淘汰**任何 key，
///   避免只读探测把表撑大；
/// * 写路径维护 `max_keys` 上限，超容量时淘汰最久未活动的 key，并把它放入
///   「隔离表」`quarantined`：隔离期（至少覆盖一个滑动窗口）内该 key 一律
///   fail-closed 返回 `Deny`/高计数，绝不因淘汰后按 0 计数而放行超额请求。
pub struct MemoryStore {
    state: Mutex<State>,
    max_keys: usize,
    /// 容量淘汰后的基础隔离时长；实际 TTL 取 `max(quarantine_ms, rule.window_ms)`。
    quarantine_ms: u64,
}

type Key = (Action, String);
type Windows = HashMap<Key, VecDeque<u64>>;
/// key → (淘汰时刻, 隔离 TTL)。
type Quarantined = HashMap<Key, (u64, u64)>;

struct State {
    windows: Windows,
    quarantined: Quarantined,
}

/// 默认最大 `(action,key)` 条目数（超出走 LRU 淘汰 + 隔离）。
pub const DEFAULT_MAX_KEYS: usize = 10_000;
/// 默认容量淘汰隔离时长（毫秒）。
pub const DEFAULT_EVICT_QUARANTINE_MS: u64 = 60_000;

impl MemoryStore {
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_MAX_KEYS, DEFAULT_EVICT_QUARANTINE_MS)
    }

    /// 自定义容量与隔离时长（测试/调优用）。`max_keys` 至少为 1，
    /// `quarantine_ms` 至少为 1ms，保证淘汰后立刻访问也处于隔离态（fail-closed）。
    pub fn with_limits(max_keys: usize, quarantine_ms: u64) -> Self {
        Self {
            state: Mutex::new(State {
                windows: HashMap::new(),
                quarantined: HashMap::new(),
            }),
            max_keys: max_keys.max(1),
            quarantine_ms: quarantine_ms.max(1),
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, State>> {
        self.state.lock().map_err(|_| RiskError::Poisoned)
    }

    /// 读路径：若 key 在隔离期内，返回 fail-closed 裁决；过期返回 `None`
    /// （读路径不删表，过期标记留给写路径清理）。
    fn quarantine_verdict(
        state: &State,
        key: &Key,
        now_ms: u64,
        rule: &Rule,
        quarantine_ms: u64,
    ) -> Option<StoreVerdict> {
        let (at, ttl) = state.quarantined.get(key)?;
        let ttl = (*ttl).max(quarantine_ms).max(rule.window_ms).max(1);
        let age = now_ms.saturating_sub(*at);
        if age < ttl {
            Some(StoreVerdict::Deny {
                retry_after_ms: ttl.saturating_sub(age),
            })
        } else {
            None
        }
    }
}

impl Default for MemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl RiskStore for MemoryStore {
    fn check(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<StoreVerdict> {
        let state = self.lock()?;
        let k = (action, key.to_string());
        // 读路径不写表：隔离命中直接 Deny；否则只对现有队列做只读统计。
        if let Some(verdict) =
            Self::quarantine_verdict(&state, &k, now_ms, rule, self.quarantine_ms)
        {
            return Ok(verdict);
        }
        let (active_len, oldest) = match state.windows.get(&k) {
            Some(events) => active_stats(events, now_ms, rule.window_ms),
            None => (0, None),
        };
        // +1：本次尝试也要计入，否则"第 N 次触发阈值"会晚一次才生效
        Ok(decide_from_stats(active_len, oldest, now_ms, rule, 1))
    }

    fn record(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<StoreVerdict> {
        let mut state = self.lock()?;
        let k = (action, key.to_string());
        if let Some(verdict) =
            Self::quarantine_verdict(&state, &k, now_ms, rule, self.quarantine_ms)
        {
            return Ok(verdict);
        }
        let events = state.windows.entry(k.clone()).or_default();
        evict(events, now_ms, rule.window_ms);
        events.push_back(now_ms);
        let verdict = decide_from_stats(
            events.len(),
            events.front().copied(),
            now_ms,
            rule,
            0,
        );
        enforce_capacity(
            &mut state,
            &k,
            now_ms,
            self.max_keys,
            self.quarantine_ms,
            rule.window_ms,
        );
        Ok(verdict)
    }

    fn check_and_record(
        &self,
        action: Action,
        key: &str,
        now_ms: u64,
        rule: &Rule,
    ) -> Result<StoreVerdict> {
        let mut state = self.lock()?;
        let k = (action, key.to_string());
        if let Some(verdict) =
            Self::quarantine_verdict(&state, &k, now_ms, rule, self.quarantine_ms)
        {
            return Ok(verdict);
        }
        let events = state.windows.entry(k.clone()).or_default();
        evict(events, now_ms, rule.window_ms);
        // 同一把锁内先按「本次尝试计入」裁决（extra=1），放行才落账：
        // 50 路并发下前 throttle_at-1 路放行、其后全部限流，确定性 19/31，
        // 不会出现 check 全部 Allow 后再 record 的 TOCTOU 穿透。
        let verdict = decide_from_stats(
            events.len(),
            events.front().copied(),
            now_ms,
            rule,
            1,
        );
        if matches!(verdict, StoreVerdict::Allow) {
            events.push_back(now_ms);
        }
        enforce_capacity(
            &mut state,
            &k,
            now_ms,
            self.max_keys,
            self.quarantine_ms,
            rule.window_ms,
        );
        Ok(verdict)
    }

    fn clear(&self, action: Action, key: &str) -> Result<()> {
        let mut state = self.lock()?;
        let k = (action, key.to_string());
        state.windows.remove(&k);
        state.quarantined.remove(&k);
        Ok(())
    }

    fn count(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<usize> {
        let state = self.lock()?;
        let k = (action, key.to_string());
        // 隔离期内按 deny_at 高计数返回（fail-closed），不返回 0 放行。
        if Self::quarantine_verdict(&state, &k, now_ms, rule, self.quarantine_ms).is_some() {
            return Ok(rule.deny_at);
        }
        let active = match state.windows.get(&k) {
            Some(events) => active_stats(events, now_ms, rule.window_ms).0,
            None => 0,
        };
        Ok(active)
    }
}

/// 只读统计窗口内仍有效的事件数与最老事件时间（不修改队列）。
fn active_stats(events: &VecDeque<u64>, now_ms: u64, window_ms: u64) -> (usize, Option<u64>) {
    let mut len = 0usize;
    let mut oldest: Option<u64> = None;
    for &t in events {
        if now_ms.saturating_sub(t) < window_ms {
            len += 1;
            if oldest.map_or(true, |o| t < o) {
                oldest = Some(t);
            }
        }
    }
    (len, oldest)
}

fn decide_from_stats(
    active_len: usize,
    oldest: Option<u64>,
    now_ms: u64,
    rule: &Rule,
    extra: usize,
) -> StoreVerdict {
    let n = active_len + extra;
    let retry_after_ms = oldest
        .map(|oldest| rule.window_ms.saturating_sub(now_ms.saturating_sub(oldest)))
        .unwrap_or(0);
    if n >= rule.deny_at {
        StoreVerdict::Deny { retry_after_ms }
    } else if n >= rule.throttle_at {
        StoreVerdict::Throttle { retry_after_ms }
    } else {
        StoreVerdict::Allow
    }
}

fn evict(events: &mut VecDeque<u64>, now_ms: u64, window_ms: u64) {
    while let Some(&oldest) = events.front() {
        if now_ms.saturating_sub(oldest) >= window_ms {
            events.pop_front();
        } else {
            break;
        }
    }
}

/// 写路径容量维护：先清空空队列与过期隔离标记，仍超 `max_keys` 时按最久未活动
/// （队首时间戳最小）淘汰，并把受害者放入隔离表（TTL ≥ 一个滑动窗口）。
fn enforce_capacity(
    state: &mut State,
    protected: &Key,
    now_ms: u64,
    max_keys: usize,
    quarantine_ms: u64,
    window_ms: u64,
) {
    state.windows.retain(|_, q| !q.is_empty());
    state.quarantined.retain(|_, (at, ttl)| now_ms.saturating_sub(*at) < *ttl);

    while state.windows.len() > max_keys {
        // 受保护键 = 本次刚写入的键，绝不能把它自己淘汰；其余取队首最老的 victim。
        let victim = state
            .windows
            .iter()
            .filter(|(k, _)| k != protected)
            .min_by_key(|(_, q)| q.front().copied().unwrap_or(u64::MAX))
            .map(|(k, _)| k.clone());
        let Some(victim) = victim else {
            break;
        };
        state.windows.remove(&victim);
        let ttl = quarantine_ms.max(window_ms).max(1);
        state.quarantined.insert(victim, (now_ms, ttl));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};
    use std::thread;

    fn rule() -> Rule {
        Rule {
            window_ms: 1_000,
            throttle_at: 2,
            deny_at: 4,
        }
    }

    #[test]
    fn check_does_not_mutate_but_counts_the_attempt() {
        let s = MemoryStore::new();
        let r = rule();
        assert_eq!(s.count(Action::Send, "u", 0, &r).unwrap(), 0);
        assert_eq!(
            s.check(Action::Send, "u", 0, &r).unwrap(),
            StoreVerdict::Allow
        );
        assert_eq!(s.count(Action::Send, "u", 0, &r).unwrap(), 0);
    }

    #[test]
    fn read_paths_never_insert_keys_and_table_is_bounded() {
        let s = MemoryStore::new();
        let r = rule();
        // 只读 check/count 不得写表（旧实现会 entry().or_default() 插入空队列）
        for _ in 0..5 {
            assert_eq!(s.count(Action::Send, "ro", 0, &r).unwrap(), 0);
            assert_eq!(
                s.check(Action::Send, "ro", 0, &r).unwrap(),
                StoreVerdict::Allow
            );
        }
        let state = s.lock().unwrap();
        assert!(state.windows.is_empty(), "读路径不得插入 window 条目");
        assert!(state.quarantined.is_empty());
    }

    #[test]
    fn record_escalates_throttle_then_deny() {
        let s = MemoryStore::new();
        let r = rule();
        assert_eq!(
            s.record(Action::Send, "u", 0, &r).unwrap(),
            StoreVerdict::Allow
        );
        assert!(matches!(
            s.record(Action::Send, "u", 0, &r).unwrap(),
            StoreVerdict::Throttle { .. }
        ));
        s.record(Action::Send, "u", 0, &r).unwrap();
        assert!(matches!(
            s.record(Action::Send, "u", 0, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
    }

    #[test]
    fn check_and_record_is_atomic_under_burst() {
        let s = MemoryStore::new();
        // 与线上 Send 同形：throttle_at=20、deny_at 更高；extra=1 契约下实际放行 19。
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 20,
            deny_at: 40,
        };
        let mut allowed = 0usize;
        let mut throttled = 0usize;
        for _ in 0..50 {
            match s.check_and_record(Action::Send, "u", 0, &r).unwrap() {
                StoreVerdict::Allow => allowed += 1,
                StoreVerdict::Throttle { .. } => throttled += 1,
                StoreVerdict::Deny { .. } => panic!("突发应被限流而非拒绝"),
            }
        }
        assert_eq!(allowed, 19);
        assert_eq!(throttled, 31);
        // 被限流的 31 次不落账，窗口内恰好 19 条。
        assert_eq!(s.count(Action::Send, "u", 0, &r).unwrap(), 19);
    }

    #[test]
    fn concurrent_check_and_record_does_not_overshoot() {
        // 多线程并发下同一把锁串行化 check+record，放行数不得超过 throttle_at-1。
        let s = Arc::new(MemoryStore::new());
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 20,
            deny_at: 40,
        };
        let barrier = Arc::new(Barrier::new(50));
        let mut handles = Vec::new();
        for _ in 0..50 {
            let s = Arc::clone(&s);
            let barrier = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                barrier.wait();
                s.check_and_record(Action::Send, "u", 0, &r).unwrap()
            }));
        }
        let mut allowed = 0usize;
        let mut throttled = 0usize;
        let mut denied = 0usize;
        for h in handles {
            match h.join().unwrap() {
                StoreVerdict::Allow => allowed += 1,
                StoreVerdict::Throttle { .. } => throttled += 1,
                StoreVerdict::Deny { .. } => denied += 1,
            }
        }
        assert_eq!(allowed, 19, "并发下不得超发");
        assert_eq!(throttled, 31);
        assert_eq!(denied, 0);
        assert_eq!(s.count(Action::Send, "u", 0, &r).unwrap(), 19);
    }

    #[test]
    fn capacity_eviction_quarantines_victim_and_fails_closed() {
        let s = MemoryStore::with_limits(2, 60_000);
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 100,
            deny_at: 200,
        };
        // 时间戳递增，保证 k1 是最久未活动的 victim
        s.record(Action::Send, "k1", 0, &r).unwrap();
        s.record(Action::Send, "k2", 10, &r).unwrap();
        s.record(Action::Send, "k3", 20, &r).unwrap();

        let state = s.lock().unwrap();
        assert_eq!(state.windows.len(), 2, "超容量必须淘汰到上限内");
        assert_eq!(state.quarantined.len(), 1, "被淘汰键必须进隔离表");
        let evicted = state.quarantined.keys().next().unwrap().clone();
        drop(state);
        assert_eq!(evicted.1, "k1");

        // 隔离期内：check 直接 Deny（不按 0 计数放行），count 返回高计数
        assert!(matches!(
            s.check(Action::Send, "k1", 30, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
        assert_eq!(s.count(Action::Send, "k1", 30, &r).unwrap(), r.deny_at);
        // 未被淘汰的键正常裁决
        assert!(s.check(Action::Send, "k3", 30, &r).unwrap().is_allowed());
    }

    #[test]
    fn quarantine_expires_after_ttl_and_window() {
        let s = MemoryStore::with_limits(1, 1_000);
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 100,
            deny_at: 200,
        };
        s.record(Action::Send, "k1", 0, &r).unwrap();
        // k2 写入触发容量淘汰：k1 在 t=10 被隔离，TTL=max(1000,1000)=1000
        s.record(Action::Send, "k2", 10, &r).unwrap();
        assert!(matches!(
            s.check(Action::Send, "k1", 500, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
        // 超过隔离 TTL 且原窗口早已滑出：允许重新开始（滑动窗口正常重置）
        assert!(s.check(Action::Send, "k1", 1_011, &r).unwrap().is_allowed());
    }

    #[test]
    fn clear_removes_quarantine_too() {
        let s = MemoryStore::with_limits(1, 60_000);
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 100,
            deny_at: 200,
        };
        s.record(Action::Send, "k1", 0, &r).unwrap();
        s.record(Action::Send, "k2", 10, &r).unwrap();
        assert!(matches!(
            s.check(Action::Send, "k1", 20, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
        s.clear(Action::Send, "k1").unwrap();
        // clear 后隔离标记一并移除，k1 可重新计数
        assert!(s.check(Action::Send, "k1", 20, &r).unwrap().is_allowed());
    }

    /// 不覆盖 `check_and_record` 的最小后端，用于执行 trait 默认实现
    /// （`check` 后仅在 Allow 时 `record`），覆盖默认组合路径。
    struct DefaultOnlyStore {
        recorded: std::sync::Mutex<usize>,
        allow: bool,
    }

    impl DefaultOnlyStore {
        fn new(allow: bool) -> Self {
            Self {
                recorded: std::sync::Mutex::new(0),
                allow,
            }
        }
    }

    impl RiskStore for DefaultOnlyStore {
        fn check(
            &self,
            _action: Action,
            _key: &str,
            _now_ms: u64,
            _rule: &Rule,
        ) -> Result<StoreVerdict> {
            if self.allow {
                Ok(StoreVerdict::Allow)
            } else {
                Ok(StoreVerdict::Throttle { retry_after_ms: 10 })
            }
        }

        fn record(
            &self,
            _action: Action,
            _key: &str,
            _now_ms: u64,
            _rule: &Rule,
        ) -> Result<StoreVerdict> {
            *self.recorded.lock().unwrap() += 1;
            Ok(StoreVerdict::Allow)
        }

        fn clear(&self, _action: Action, _key: &str) -> Result<()> {
            Ok(())
        }

        fn count(&self, _action: Action, _key: &str, _now_ms: u64, _rule: &Rule) -> Result<usize> {
            Ok(*self.recorded.lock().unwrap())
        }
    }

    #[test]
    fn trait_default_check_and_record_composes_check_and_record() {
        let r = rule();
        // Allow：默认实现 check=Allow 后调用一次 record。
        let allow_store = DefaultOnlyStore::new(true);
        let verdict = allow_store
            .check_and_record(Action::Send, "u", 0, &r)
            .unwrap();
        assert_eq!(verdict, StoreVerdict::Allow);
        assert_eq!(allow_store.count(Action::Send, "u", 0, &r).unwrap(), 1);

        // 非 Allow（Throttle）：默认实现不调用 record（被拒尝试不自我惩罚）。
        let throttle_store = DefaultOnlyStore::new(false);
        let verdict = throttle_store
            .check_and_record(Action::Send, "u", 0, &r)
            .unwrap();
        assert!(matches!(verdict, StoreVerdict::Throttle { .. }));
        assert_eq!(throttle_store.count(Action::Send, "u", 0, &r).unwrap(), 0);
        throttle_store.clear(Action::Send, "u").unwrap();
    }

    #[test]
    fn clear_resets_only_that_key() {
        let s = MemoryStore::new();
        let r = rule();
        s.record(Action::Send, "u", 0, &r).unwrap();
        s.record(Action::Send, "v", 0, &r).unwrap();
        s.clear(Action::Send, "u").unwrap();
        assert_eq!(s.count(Action::Send, "u", 0, &r).unwrap(), 0);
        assert_eq!(s.count(Action::Send, "v", 0, &r).unwrap(), 1);
    }
}
