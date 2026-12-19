//! M-06：登录失败的按账号 / 按来源退避。
//!
//! 为什么不是"输错 5 次就锁死账号"：那等于把"知道用户名"变成拒绝服务
//! 武器——攻击者故意输错就能把运维锁在门外。这里改成**指数退避**：
//! 前 [`FREE_FAILURES`] 次自由尝试，之后每次失败的等待时间翻倍，封顶
//! [`MAX_DELAY_MS`]；一次成功立即清零。成本足够高（离线爆破按秒级被拖住），
//! 又不给攻击者长期锁人的能力。
//!
//! 状态是进程内的：adminx 是单进程运维面（默认只绑回环）。多实例部署要
//! 共享计数器时，这个类型就是替换点，调用方不需要改。

use std::collections::HashMap;
use std::sync::Mutex;

/// 前几次失败不惩罚。低于这个数只记账，不阻塞。
pub const FREE_FAILURES: u32 = 5;
/// 第一次退避的时长。
pub const BASE_DELAY_MS: i64 = 30_000;
/// 单次退避的上限：15 分钟。
pub const MAX_DELAY_MS: i64 = 15 * 60_000;
/// 空闲多久的计数可以丢。超过这个窗口的失败不再累计。
pub const IDLE_TTL_MS: i64 = 24 * 60 * 60_000;
/// 计数器条目上限。满了先清过期，再淘汰最久没出现的键。
const MAX_ENTRIES: usize = 4_096;

#[derive(Clone, Debug, Default)]
struct Attempt {
    failures: u32,
    blocked_until: i64,
    last_seen: i64,
}

#[derive(Debug, Default)]
pub struct LoginThrottle {
    entries: Mutex<HashMap<String, Attempt>>,
}

impl LoginThrottle {
    pub fn new() -> Self {
        Self::default()
    }

    /// 还在退避期就返回剩余毫秒（取所有键里最长的那个）。
    pub fn blocked_for(&self, keys: &[String], now: i64) -> Option<i64> {
        let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        keys.iter()
            .filter_map(|key| entries.get(key))
            .map(|a| a.blocked_until - now)
            .filter(|remaining| *remaining > 0)
            .max()
    }

    /// 记一次失败，返回这次之后要等多少毫秒（0 = 还没到退避门槛）。
    pub fn record_failure(&self, keys: &[String], now: i64) -> i64 {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let mut delay = 0;
        for key in keys {
            // 只在新键插入且容量已满时淘汰；已有键续记失败不得触发淘汰，
            // 否则最后一个满容量键会因自身尚未封禁而被逐出（#654 测试暴露）。
            if !entries.contains_key(key) && entries.len() >= MAX_ENTRIES {
                evict(&mut entries, now);
            }
            let entry = entries.entry(key.clone()).or_default();
            entry.failures = entry.failures.saturating_add(1);
            entry.last_seen = now;
            // 第 FREE_FAILURES 次失败就开始退避：这一次之后的下一次尝试
            // 会被挡在门外（"5 次自由尝试" 的语义）。
            if entry.failures >= FREE_FAILURES {
                let step = entry.failures - FREE_FAILURES;
                let factor = 1i64 << step.min(5);
                let wait = BASE_DELAY_MS.saturating_mul(factor).min(MAX_DELAY_MS);
                entry.blocked_until = entry.blocked_until.max(now.saturating_add(wait));
                delay = delay.max(entry.blocked_until - now);
            }
        }
        delay
    }

    /// 成功一次就清零：合法用户不该背着之前的失败继续被退避。
    pub fn record_success(&self, keys: &[String]) {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        for key in keys {
            entries.remove(key);
        }
    }

    /// 诊断用：当前记账的键数量。
    pub fn len(&self) -> usize {
        self.entries.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn evict(entries: &mut HashMap<String, Attempt>, now: i64) {
    // 1) 先清空闲过期（超过 IDLE_TTL 没再出现的键）。
    entries.retain(|_, a| now.saturating_sub(a.last_seen) < IDLE_TTL_MS);
    if entries.len() < MAX_ENTRIES {
        return;
    }
    // 2) 容量仍满：只在「当前不在封禁期」的条目里按最久未出现淘汰。
    //    绝不能驱逐 blocked_until > now 的活跃封禁——否则攻击者可以灌入大量
    //    新键把自己的封禁挤出 LRU，退避被绕过（#654 HIGH 7）。
    let oldest_non_blocked = entries
        .iter()
        .filter(|(_, a)| a.blocked_until <= now)
        .min_by_key(|(_, a)| a.last_seen)
        .map(|(k, _)| k.clone());
    if let Some(oldest) = oldest_non_blocked {
        entries.remove(&oldest);
    }
    // 若全部条目都在封禁期，没有安全可淘汰候选：保留全部活跃封禁，允许容量
    // 在极端洪泛下临时超过软上限（fail-safe 优先于内存上限；活跃封禁本身就是
    // 攻击者需要付出 5 次失败/键的成本堆出来的，不会无限增长）。
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(name: &str, ip: &str) -> Vec<String> {
        vec![format!("user:{name}"), format!("ip:{ip}")]
    }

    #[test]
    fn free_failures_do_not_block() {
        let t = LoginThrottle::new();
        for _ in 0..FREE_FAILURES - 1 {
            assert_eq!(t.record_failure(&keys("alice", "1.1.1.1"), 1_000), 0);
        }
        assert_eq!(t.blocked_for(&keys("alice", "1.1.1.1"), 1_000), None);
    }

    #[test]
    fn delay_doubles_up_to_the_cap_and_expires() {
        let t = LoginThrottle::new();
        let k = keys("alice", "1.1.1.1");
        for _ in 0..FREE_FAILURES - 1 {
            t.record_failure(&k, 0);
        }
        // 第 5 次失败 → 30s
        assert_eq!(t.record_failure(&k, 0), BASE_DELAY_MS);
        assert_eq!(t.blocked_for(&k, 1_000), Some(BASE_DELAY_MS - 1_000));
        // 第 6 次（退避期里又试）→ 60s，取 max 不会变短
        assert_eq!(t.record_failure(&k, 0), BASE_DELAY_MS * 2);
        // 一直失败会封顶
        for _ in 0..20 {
            t.record_failure(&k, 0);
        }
        assert_eq!(t.record_failure(&k, 0), MAX_DELAY_MS);
        // 退避期过去后自动放行
        assert_eq!(t.blocked_for(&k, MAX_DELAY_MS), None);
    }

    #[test]
    fn success_clears_the_account() {
        let t = LoginThrottle::new();
        let k = keys("alice", "1.1.1.1");
        for _ in 0..FREE_FAILURES {
            t.record_failure(&k, 0);
        }
        assert!(t.blocked_for(&k, 0).is_some());
        t.record_success(&k);
        assert_eq!(t.blocked_for(&k, 0), None);
        assert_eq!(t.len(), 0);
    }

    #[test]
    fn keys_are_independent() {
        let t = LoginThrottle::new();
        let alice = keys("alice", "1.1.1.1");
        let bob = keys("bob", "2.2.2.2");
        for _ in 0..FREE_FAILURES {
            t.record_failure(&alice, 0);
        }
        assert!(t.blocked_for(&alice, 0).is_some());
        assert_eq!(t.blocked_for(&bob, 0), None, "别的账号不受影响");
    }

    #[test]
    fn stale_entries_are_evicted_when_full() {
        let t = LoginThrottle::new();
        for i in 0..MAX_ENTRIES {
            t.record_failure(&[format!("user:u{i}")], 0);
        }
        assert_eq!(t.len(), MAX_ENTRIES);
        // 新键进来会先清过期（这里全都是旧的），容量不涨
        t.record_failure(&["user:fresh".into()], IDLE_TTL_MS + 1);
        assert!(t.len() <= MAX_ENTRIES);
    }

    #[test]
    fn active_ban_is_never_evicted_by_capacity_pressure() {
        let t = LoginThrottle::new();
        // 打满 4096 个**已封禁**键（每个 5 次失败 → blocked_until 在未来）。
        for i in 0..MAX_ENTRIES {
            let k = format!("user:u{i}");
            for _ in 0..FREE_FAILURES {
                t.record_failure(std::slice::from_ref(&k), 0);
            }
        }
        let victim = "user:u0".to_string();
        assert!(t
            .blocked_for(std::slice::from_ref(&victim), 1_000)
            .is_some());
        // 容量打满后再灌新键：不得驱逐任何活跃封禁。
        t.record_failure(&["user:fresh".into()], 1_000);
        assert!(
            t.blocked_for(&[victim], 1_000).is_some(),
            "活跃封禁不得被 LRU 容量压力淘汰（否则退避可被灌键绕过）"
        );
        // 其余封禁键也都还在。
        assert!(t.blocked_for(&["user:u4095".into()], 1_000).is_some());
    }

    #[test]
    fn non_blocked_old_entry_is_evicted_before_active_ban() {
        let t = LoginThrottle::new();
        // 4095 个活跃封禁 + 1 个未封禁的旧键（只失败 1 次，blocked_until=0）。
        for i in 0..MAX_ENTRIES - 1 {
            let k = format!("user:ban{i}");
            for _ in 0..FREE_FAILURES {
                t.record_failure(std::slice::from_ref(&k), 0);
            }
        }
        t.record_failure(&["user:cold".into()], 0);
        assert_eq!(t.len(), MAX_ENTRIES);
        // 新键进来：应淘汰唯一未封禁的旧键 user:cold，活跃封禁全部保留。
        t.record_failure(&["user:new".into()], 1_000);
        assert!(t.blocked_for(&["user:ban0".into()], 1_000).is_some());
        assert!(t.blocked_for(&["user:cold".into()], 1_000).is_none());
        assert_eq!(t.len(), MAX_ENTRIES);
    }
}
