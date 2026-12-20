//! 风控状态的存储抽象。
//!
//! 引擎只依赖 [`RiskStore`]，不关心计数放在进程内还是 Redis。默认实现
//! [`MemoryStore`] 是原来的进程内滑动窗口；多节点部署换用 `gcra` 模块的
//! Redis 实现（feature `redis`）。
//!
//! 存储层只回答"这一下超没超"，不生成 `Verdict`：Challenge 还是 Throttle
//! 由引擎按动作的 captcha 属性决定，reason 文案也归引擎。这样换存储不会
//! 改变对外裁决的形状。

use std::collections::{HashMap, HashSet, VecDeque};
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
/// 内存有界（不变量）：
/// * 读路径（[`RiskStore::check`]/[`RiskStore::count`]）**不插入、不淘汰**任何 key，
///   避免只读探测把表撑大；
/// * 写路径维护 `max_keys` 上限：超容量时按 LRU（队首时间戳最小）淘汰最久未活动
///   的 key，且绝不淘汰本次写入的受保护键；
/// * 隔离表 `quarantined` 同样有硬上限 `max_quarantined`：先清过期条目，仍超限时
///   按最早到期（剩余 TTL 最短）淘汰，循环新 key 无法撑爆两张表；
/// * **仅 deny 档受害者才隔离**：淘汰时只有已达 `deny_at`（写路径裁决为 Deny，
///   记录在 `denied` 集合）的键进入 `quarantined`，TTL 至少覆盖剩余滑动窗口
///   （fail-closed，明显超限攻击者不会被按 0 计数静默放行）；Allow/Throttle 档的
///   正常活跃用户被 LRU 淘汰时**只删窗口、不进隔离表、不产生 Deny**，绝不能因表满
///   把正常用户误锁；
/// * 已处于 Deny（隔离命中或窗口计数达 deny_at）时 `record` 不再追加事件，
///   队列长度有界；Throttle 档仍落账以保留 throttle→deny 升级语义；
///   隔离/窗口过期后自然恢复。
pub struct MemoryStore {
    state: Mutex<State>,
    max_keys: usize,
    /// deny 档受害者被淘汰后的基础隔离时长（TTL 下限之一）。
    quarantine_ms: u64,
    /// 隔离表硬上限，防止攻击者循环新 key 让隔离表无界增长。
    max_quarantined: usize,
}

type Key = (Action, String);
type Windows = HashMap<Key, VecDeque<u64>>;
/// key → (淘汰时刻, 隔离 TTL)。
type Quarantined = HashMap<Key, (u64, u64)>;

struct State {
    windows: Windows,
    quarantined: Quarantined,
    /// 写路径裁决已达 deny 档的键；淘汰时仅这些键进入隔离表。
    /// 该集合是 `windows` 键的子集（deny 档键的窗口非空），随淘汰/恢复/clear 清理。
    denied: HashSet<Key>,
}

/// 默认最大 `(action,key)` 条目数（超出走 LRU 淘汰 + 隔离）。
pub const DEFAULT_MAX_KEYS: usize = 10_000;
/// 默认容量淘汰隔离时长（毫秒）。
pub const DEFAULT_EVICT_QUARANTINE_MS: u64 = 60_000;
/// 默认隔离表硬上限（与 windows 上限同量级，防止循环新 key 撑爆隔离表）。
pub const DEFAULT_MAX_QUARANTINED: usize = 10_000;

impl MemoryStore {
    pub fn new() -> Self {
        Self::with_limits_and_quarantine_cap(
            DEFAULT_MAX_KEYS,
            DEFAULT_EVICT_QUARANTINE_MS,
            DEFAULT_MAX_QUARANTINED,
        )
    }

    /// 自定义 windows 容量与隔离时长（测试/调优用）。`max_keys` 至少为 1，
    /// `quarantine_ms` 至少为 1ms，保证淘汰后立刻访问也处于隔离态（fail-closed）；
    /// 隔离表硬上限默认取 windows 容量的 2 倍。
    pub fn with_limits(max_keys: usize, quarantine_ms: u64) -> Self {
        Self::with_limits_and_quarantine_cap(
            max_keys,
            quarantine_ms,
            max_keys.saturating_mul(2).max(1),
        )
    }

    /// 自定义 windows 容量、基础隔离时长与隔离表硬上限（测试/调优用）。
    /// 三个参数均至少为 1，保证淘汰后立刻访问也处于隔离态（fail-closed）。
    pub fn with_limits_and_quarantine_cap(
        max_keys: usize,
        quarantine_ms: u64,
        max_quarantined: usize,
    ) -> Self {
        Self {
            state: Mutex::new(State {
                windows: HashMap::new(),
                quarantined: HashMap::new(),
                denied: HashSet::new(),
            }),
            max_keys: max_keys.max(1),
            quarantine_ms: quarantine_ms.max(1),
            max_quarantined: max_quarantined.max(1),
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, State>> {
        self.state.lock().map_err(|_| RiskError::Poisoned)
    }

    /// 读路径：若 key 在隔离期内，返回 fail-closed 裁决；过期返回 `None`
    /// （读路径不删表，过期标记留给写路径清理）。TTL 在淘汰入表时按风险与
    /// 剩余窗口确定，读路径只认存储的 TTL，不再按当前 rule 窗口延长，避免
    /// 普通用户被最长 1h 的动作窗口二次拉长隔离。
    fn quarantine_verdict(state: &State, key: &Key, now_ms: u64) -> Option<StoreVerdict> {
        let (at, ttl) = state.quarantined.get(key)?;
        let ttl = (*ttl).max(1);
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
        if let Some(verdict) = Self::quarantine_verdict(&state, &k, now_ms) {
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
        // 隔离期内直接 Deny：不追加事件（持续 Deny 期间队列必须有界），
        // 隔离过期后自然恢复滑动窗口计数。
        if let Some(verdict) = Self::quarantine_verdict(&state, &k, now_ms) {
            return Ok(verdict);
        }
        // 本次尝试计入裁决（extra=1），与 check 口径一致；Deny 档不再落账，
        // 避免已达 deny 阈值后反复 record 把队列无界追加。Throttle 档仍追加，
        // 保证 throttle→deny 的升级语义（被降速的尝试照样计入 deny 档）。
        // 先在局部作用域内完成队列读写并结束 windows 的可变借用，再更新 denied，
        // 避免同一 State 同时持有 windows 与 denied 的可变借用。
        let verdict = {
            let events = state.windows.entry(k.clone()).or_default();
            evict(events, now_ms, rule.window_ms);
            let verdict = decide_from_stats(events.len(), events.front().copied(), now_ms, rule, 1);
            if !matches!(verdict, StoreVerdict::Deny { .. }) {
                events.push_back(now_ms);
            }
            verdict
        };
        if matches!(verdict, StoreVerdict::Deny { .. }) {
            // 标记 deny 档：淘汰时仅这些键进入隔离表（fail-closed）。
            state.denied.insert(k.clone());
        } else {
            // 窗口滑出后恢复到 Allow/Throttle：清除 deny 标记。
            state.denied.remove(&k);
        }
        enforce_capacity(
            &mut state,
            &k,
            now_ms,
            self.max_keys,
            self.max_quarantined,
            self.quarantine_ms,
            rule,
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
        if let Some(verdict) = Self::quarantine_verdict(&state, &k, now_ms) {
            return Ok(verdict);
        }
        // 同一把锁内先按「本次尝试计入」裁决（extra=1），放行才落账：
        // 50 路并发下前 throttle_at-1 路放行、其后全部限流，确定性 19/31，
        // 不会出现 check 全部 Allow 后再 record 的 TOCTOU 穿透。
        // 队列读写在局部作用域内完成并结束 windows 借用，再更新 denied。
        let verdict = {
            let events = state.windows.entry(k.clone()).or_default();
            evict(events, now_ms, rule.window_ms);
            let verdict = decide_from_stats(events.len(), events.front().copied(), now_ms, rule, 1);
            if matches!(verdict, StoreVerdict::Allow) {
                events.push_back(now_ms);
            }
            verdict
        };
        if matches!(verdict, StoreVerdict::Deny { .. }) {
            state.denied.insert(k.clone());
        } else {
            state.denied.remove(&k);
        }
        enforce_capacity(
            &mut state,
            &k,
            now_ms,
            self.max_keys,
            self.max_quarantined,
            self.quarantine_ms,
            rule,
        );
        Ok(verdict)
    }

    fn clear(&self, action: Action, key: &str) -> Result<()> {
        let mut state = self.lock()?;
        let k = (action, key.to_string());
        state.windows.remove(&k);
        state.quarantined.remove(&k);
        state.denied.remove(&k);
        Ok(())
    }

    fn count(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<usize> {
        let state = self.lock()?;
        let k = (action, key.to_string());
        // 隔离期内按 deny_at 高计数返回（fail-closed），不返回 0 放行。
        if Self::quarantine_verdict(&state, &k, now_ms).is_some() {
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
            if oldest.is_none_or(|o| t < o) {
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

/// 写路径容量维护：先清空空队列与过期隔离标记（过期优先），windows 仍超
/// `max_keys` 时按最久未活动（队首时间戳最小）淘汰；**仅 deny 档受害者**
/// （`state.denied` 命中）进入隔离表，Allow/Throttle 正常用户只删窗口、不产生
/// Deny；最后维护隔离表硬上限 `max_quarantined`。
fn enforce_capacity(
    state: &mut State,
    protected: &Key,
    now_ms: u64,
    max_keys: usize,
    max_quarantined: usize,
    quarantine_ms: u64,
    rule: &Rule,
) {
    state.windows.retain(|_, q| !q.is_empty());
    state
        .quarantined
        .retain(|_, (at, ttl)| now_ms.saturating_sub(*at) < *ttl);

    while state.windows.len() > max_keys {
        // 受保护键 = 本次刚写入的键，绝不能把它自己淘汰；其余取队首最老的 victim。
        // 队首时间戳在移除前从只读引用取出，避免二次查找与 panic。
        let picked = state
            .windows
            .iter()
            .filter(|(k, _)| *k != protected)
            .min_by_key(|(_, q)| q.front().copied().unwrap_or(u64::MAX))
            .map(|(k, q)| (k.clone(), q.front().copied()));
        let Some((victim, oldest)) = picked else {
            break;
        };
        // 仅 deny 档高风险受害者隔离（fail-closed）；Allow/Throttle 正常用户
        // 淘汰后直接释放窗口，不进隔离表、不产生 Deny。
        let is_denied = state.denied.contains(&victim);
        state.windows.remove(&victim);
        state.denied.remove(&victim);
        if is_denied {
            let remaining_window = oldest
                .map(|oldest| rule.window_ms.saturating_sub(now_ms.saturating_sub(oldest)))
                .unwrap_or(rule.window_ms)
                .max(1);
            let ttl = quarantine_ttl(remaining_window, quarantine_ms);
            state.quarantined.insert(victim, (now_ms, ttl));
        }
    }

    enforce_quarantine_cap(state, max_quarantined);
}

/// deny 档受害者的隔离 TTL（毫秒）：至少覆盖剩余滑动窗口与基础隔离时长，
/// 明显超限的攻击者被淘汰后不能按 0 计数立即放行。
fn quarantine_ttl(remaining_window_ms: u64, quarantine_ms: u64) -> u64 {
    quarantine_ms.max(remaining_window_ms).max(1)
}

/// 隔离表硬上限维护：过期条目已在调用前清理；仍超限时按最早到期
/// （`at + ttl` 最小，并列按入表时刻）淘汰，即优先释放最接近自然过期的条目，
/// 把提前放行的窗口压到最小。
fn enforce_quarantine_cap(state: &mut State, max_quarantined: usize) {
    while state.quarantined.len() > max_quarantined {
        // 表非空（while 条件保证），min_by 必返回 Some；if let 仅作安全兜底，
        // 取不到时跳过本轮，生产路径不 panic。
        let victim = state
            .quarantined
            .iter()
            .min_by_key(|(_, (at, ttl))| (at.saturating_add(*ttl), *at))
            .map(|(k, _)| k.clone());
        if let Some(victim) = victim {
            state.quarantined.remove(&victim);
        }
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
    fn capacity_eviction_quarantines_deny_tier_victim_and_fails_closed() {
        let s = MemoryStore::with_limits(2, 60_000);
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 2,
            deny_at: 4,
        };
        // k1 先刷到 deny 档（第 4 次 Deny 不落账，队列停在 3，denied 标记置位）。
        for _ in 0..4 {
            s.record(Action::Send, "k1", 0, &r).unwrap();
        }
        // 时间戳递增，保证 k1 是最久未活动的 victim；k3 写入触发淘汰。
        s.record(Action::Send, "k2", 10, &r).unwrap();
        s.record(Action::Send, "k3", 20, &r).unwrap();

        let state = s.lock().unwrap();
        assert_eq!(state.windows.len(), 2, "超容量必须淘汰到上限内");
        assert_eq!(state.quarantined.len(), 1, "deny 档被淘汰键必须进隔离表");
        let evicted = state.quarantined.keys().next().unwrap().clone();
        drop(state);
        assert_eq!(evicted.1, "k1");

        // 隔离期内：check 直接 Deny（不按 0 计数放行），count 返回高计数
        assert!(matches!(
            s.check(Action::Send, "k1", 30, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
        assert_eq!(s.count(Action::Send, "k1", 30, &r).unwrap(), r.deny_at);
        // 未被淘汰的新近键最多 Throttle，不得被 Deny/隔离
        assert!(!matches!(
            s.check(Action::Send, "k3", 30, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
    }

    #[test]
    fn quarantine_expires_after_ttl_and_window() {
        let s = MemoryStore::with_limits(1, 1_000);
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 2,
            deny_at: 4,
        };
        // k1 刷到 deny 档后被 k2 挤掉：t=10 隔离，TTL=max(1000, 剩余990)=1000。
        for _ in 0..4 {
            s.record(Action::Send, "k1", 0, &r).unwrap();
        }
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
            throttle_at: 2,
            deny_at: 4,
        };
        for _ in 0..4 {
            s.record(Action::Send, "k1", 0, &r).unwrap();
        }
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

    #[test]
    fn pressure_cycling_keys_keeps_windows_bounded_and_spares_recent_users() {
        // 攻击者循环新 key（每个仅 1 条事件，均为 Allow 档）：windows 必须有硬上限，
        // 且这些未达 deny_at 的 key 被 LRU 淘汰时不得进隔离表、不得被误打成 Deny。
        let s = MemoryStore::with_limits_and_quarantine_cap(5, 60_000, 3);
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 100,
            deny_at: 200,
        };
        for i in 0..60u64 {
            s.record(Action::Send, &format!("atk{i}"), i, &r).unwrap();
        }
        let state = s.lock().unwrap();
        assert!(state.windows.len() <= 5, "windows 必须有硬上限");
        assert!(
            state.quarantined.is_empty(),
            "未达 deny_at 的循环 key 淘汰后不得进隔离表"
        );
        // LRU 保留最近写入的 5 个 key
        let mut window_keys: Vec<String> = state.windows.keys().map(|(_, k)| k.clone()).collect();
        window_keys.sort();
        assert_eq!(
            window_keys,
            (55..60u64).map(|i| format!("atk{i}")).collect::<Vec<_>>()
        );
        for i in 55..60u64 {
            assert!(
                !state
                    .quarantined
                    .contains_key(&(Action::Send, format!("atk{i}"))),
                "新近活跃 key 不得进隔离表"
            );
        }
        drop(state);
        for i in 55..60u64 {
            assert!(
                s.check(Action::Send, &format!("atk{i}"), 60, &r)
                    .unwrap()
                    .is_allowed(),
                "新近活跃 key 不得被误打成 Deny"
            );
        }
        // 压力过后新进入的正常活跃用户（少量事件）仍放行、不被误隔离。
        s.record(Action::Send, "alice", 60, &r).unwrap();
        s.record(Action::Send, "alice", 61, &r).unwrap();
        assert!(s.check(Action::Send, "alice", 61, &r).unwrap().is_allowed());
        let state = s.lock().unwrap();
        assert!(!state
            .quarantined
            .contains_key(&(Action::Send, "alice".to_string())));
    }

    #[test]
    fn sustained_deny_record_keeps_queue_bounded_and_recovers_after_window() {
        let s = MemoryStore::new();
        let r = rule(); // throttle=2, deny=4, window=1000
        for _ in 0..4 {
            s.record(Action::Send, "u", 0, &r).unwrap();
        }
        assert!(matches!(
            s.check(Action::Send, "u", 0, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
        // Deny 期间反复 record：队列停在 deny_at-1=3，裁决恒 Deny，不无限追加。
        for _ in 0..30 {
            assert!(matches!(
                s.record(Action::Send, "u", 0, &r).unwrap(),
                StoreVerdict::Deny { .. }
            ));
        }
        // check_and_record 在 stats-Deny 档同样返回 Deny（不追加、置 deny 标记）。
        assert!(matches!(
            s.check_and_record(Action::Send, "u", 0, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
        let state = s.lock().unwrap();
        assert_eq!(
            state
                .windows
                .get(&(Action::Send, "u".to_string()))
                .unwrap()
                .len(),
            3,
            "Deny 期间不得继续追加事件"
        );
        drop(state);
        // 窗口滑出后旧事件清空，record 重新放行。
        assert!(s.record(Action::Send, "u", 1_001, &r).unwrap().is_allowed());
    }

    #[test]
    fn repeated_record_during_quarantine_is_bounded_and_recovers_after_ttl() {
        let s = MemoryStore::with_limits(1, 1_000);
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 2,
            deny_at: 4,
        };
        // k1 刷到 deny 档后被 k2 挤掉隔离。
        for _ in 0..4 {
            s.record(Action::Send, "k1", 0, &r).unwrap();
        }
        s.record(Action::Send, "k2", 10, &r).unwrap();
        assert!(matches!(
            s.check(Action::Send, "k1", 20, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
        for _ in 0..20 {
            assert!(matches!(
                s.record(Action::Send, "k1", 20, &r).unwrap(),
                StoreVerdict::Deny { .. }
            ));
        }
        // check_and_record 在隔离期内同样直接 Deny，不写窗口。
        assert!(matches!(
            s.check_and_record(Action::Send, "k1", 20, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
        let state = s.lock().unwrap();
        assert!(
            !state
                .windows
                .contains_key(&(Action::Send, "k1".to_string())),
            "隔离键的 window 已移除，record 不得重建/追加"
        );
        assert_eq!(state.quarantined.len(), 1);
        drop(state);
        // 隔离 TTL 过期后恢复。
        assert!(s
            .record(Action::Send, "k1", 1_011, &r)
            .unwrap()
            .is_allowed());
    }

    #[test]
    fn high_risk_evicted_victim_is_quarantined_for_remaining_window() {
        let s = MemoryStore::with_limits(2, 1_000);
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 2,
            deny_at: 4,
        };
        // k1 先刷到 deny 档（第 4 次 Deny 不落账，denied 标记置位），再被 k2/k3 挤掉。
        s.record(Action::Send, "k1", 0, &r).unwrap();
        s.record(Action::Send, "k1", 10, &r).unwrap();
        s.record(Action::Send, "k1", 20, &r).unwrap();
        s.record(Action::Send, "k1", 30, &r).unwrap();
        s.record(Action::Send, "k2", 40, &r).unwrap();
        s.record(Action::Send, "k3", 50, &r).unwrap();
        let state = s.lock().unwrap();
        assert_eq!(state.windows.len(), 2);
        let (at, ttl) = state
            .quarantined
            .get(&(Action::Send, "k1".to_string()))
            .copied()
            .expect("deny 档 k1 应被隔离");
        assert_eq!(at, 50);
        // 高风险受害者：TTL 覆盖剩余窗口（950ms）与基础隔离（1000ms）→ 1000ms。
        assert_eq!(ttl, 1_000);
        drop(state);
        assert!(matches!(
            s.check(Action::Send, "k1", 1_049, &r).unwrap(),
            StoreVerdict::Deny { .. }
        ));
        assert_eq!(s.count(Action::Send, "k1", 1_049, &r).unwrap(), r.deny_at);
        // 最近写入的 k3 仍在窗口内，最多 Throttle，不得被 Deny/隔离。
        assert!(matches!(
            s.check(Action::Send, "k3", 50, &r).unwrap(),
            StoreVerdict::Throttle { .. }
        ));
    }

    #[test]
    fn normal_and_throttle_victims_are_not_quarantined_when_evicted() {
        // issue #655 原文：绝不能因表满把正常活跃用户误打成 Deny。
        // Allow 档（1 条事件）与 Throttle 档（2 条事件，throttle=2/deny=4）
        // 的受害者被 LRU 淘汰时只删窗口，不进 quarantined、不产生 Deny。
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 2,
            deny_at: 4,
        };

        // Allow 档普通用户
        let s = MemoryStore::with_limits(2, 60_000);
        s.record(Action::Send, "allow-u", 0, &r).unwrap();
        s.record(Action::Send, "k2", 10, &r).unwrap();
        s.record(Action::Send, "k3", 20, &r).unwrap(); // 淘汰 allow-u
        let state = s.lock().unwrap();
        assert!(state.quarantined.is_empty(), "Allow 档受害者不得进隔离表");
        assert!(!state
            .windows
            .contains_key(&(Action::Send, "allow-u".to_string())));
        drop(state);
        let verdict = s.check(Action::Send, "allow-u", 30, &r).unwrap();
        assert!(
            !matches!(verdict, StoreVerdict::Deny { .. }),
            "Allow 档用户淘汰后不得 Deny: {verdict:?}"
        );
        assert!(verdict.is_allowed());

        // Throttle 档活跃用户（已被限流但未达 deny_at）
        let s2 = MemoryStore::with_limits(2, 60_000);
        s2.record(Action::Send, "throttle-u", 0, &r).unwrap();
        let second = s2.record(Action::Send, "throttle-u", 10, &r).unwrap();
        assert!(matches!(second, StoreVerdict::Throttle { .. }));
        s2.record(Action::Send, "k2", 20, &r).unwrap();
        s2.record(Action::Send, "k3", 30, &r).unwrap(); // 淘汰 throttle-u
        let state = s2.lock().unwrap();
        assert!(
            state.quarantined.is_empty(),
            "Throttle 档受害者不得进隔离表"
        );
        assert!(!state
            .windows
            .contains_key(&(Action::Send, "throttle-u".to_string())));
        drop(state);
        let verdict = s2.check(Action::Send, "throttle-u", 40, &r).unwrap();
        assert!(
            !matches!(verdict, StoreVerdict::Deny { .. }),
            "Throttle 档用户淘汰后不得 Deny: {verdict:?}"
        );
        // 窗口已随淘汰清空，重新计数为 Allow（而非按 0 放行攻击者——
        // 真正的 deny 档攻击者由 denied 标记隔离，见 high_risk 测试）。
        assert!(verdict.is_allowed());
    }

    #[test]
    fn quarantine_table_has_hard_cap_and_evicts_earliest_expiry() {
        let s = MemoryStore::with_limits_and_quarantine_cap(2, 1_000, 2);
        let r = Rule {
            window_ms: 1_000,
            throttle_at: 2,
            deny_at: 4,
        };
        // 每个 key 刷到 deny 档后再循环新 key：被淘汰的都是 deny 档受害者，
        // 隔离表会被填满并触发硬上限淘汰。
        for i in 0..10u64 {
            for _ in 0..4 {
                s.record(Action::Send, &format!("k{i}"), i, &r).unwrap();
            }
        }
        let state = s.lock().unwrap();
        assert!(state.quarantined.len() <= 2, "隔离表必须有硬上限");
        assert!(state.windows.len() <= 2);
    }
}
