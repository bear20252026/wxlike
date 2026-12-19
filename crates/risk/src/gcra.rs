//! Redis 上的 GCRA（Generic Cell Rate Algorithm）风控后端。
//!
//! 每个 `(action, key)` 一个 Hash，里面按"窗口:阈值"存两格 TAT（理论到达
//! 时间）：`throttle` 与 `deny` 各一格。判定与推进由一段 Lua 脚本原子完成，
//! 所以多个服务进程看到的是**同一份**计数——这正是单进程滑动窗口做不到的。
//!
//! 语义取舍：
//! * **降速档是标准 GCRA**：窗口内允许 `throttle_at` 次，第 `throttle_at + 1`
//!   次降速；被拒的请求不推进 TAT（admission control，重试不惩罚自己）；
//! * **拒绝档是硬计数**：第 `deny_at` 次尝试即拒，与进程内实现的
//!   `n >= deny_at` 对齐；被降速的尝试**照样计入**拒绝档，否则
//!   `deny_at > throttle_at` 时永远到不了 Deny（降速先把路堵死了）；
//! * 已经被 Deny 的尝试不推进任何 TAT，让惩罚按窗口自然消退；
//! * **默认用 Redis `TIME`**（[`Clock::Redis`]）：多节点共享同一时钟，避免
//!   机器间时钟漂移导致误判；仅在显式配置（`WXLIKE_RISK_CLOCK=caller` 或
//!   `GcraStore::with_clock`）时才用调用方注入的 `now_ms`（测试可确定性注入）。
//! * 零参数（`window_ms`/`throttle_at`/`deny_at` 为 0）在 Rust 侧直接拒绝：
//!   否则 Lua 里 `window/0` 产生 inf/nan，会让比较恒假而 fail-open。
//!
//! 与进程内实现的差别只在降速档的边界：内存版"第 N 次即标记"，GCRA 是
//! "前 N 次放行、第 N+1 次降速"——限流语义是"窗口内允许 N 次"，这是
//! GCRA 的标准口径。
//!
//! 需要 `redis` feature：`cargo test -p wxlike-risk --features redis`。

use crate::store::Rule;
use crate::{Result, RiskError};

#[cfg(feature = "redis")]
use std::sync::Mutex;

#[cfg(feature = "redis")]
use redis::Connection;

#[cfg(feature = "redis")]
use crate::store::{RiskStore, StoreVerdict};
#[cfg(feature = "redis")]
use crate::Action;

/// 时间来源。默认 `Redis`（多节点时钟一致）；`Caller` 仅用于显式配置/测试注入。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    Caller,
    Redis,
}

/// GCRA 后端。持有一条阻塞连接；方法内部串行化，Redis 端的脚本仍是原子的。
#[cfg(feature = "redis")]
pub struct GcraStore {
    conn: Mutex<Connection>,
    clock: Clock,
    namespace: String,
}

#[cfg(feature = "redis")]
impl GcraStore {
    /// 默认命名空间 `wxlike:risk`，默认使用 Redis 时钟（多节点一致）。
    pub fn connect(url: &str) -> Result<Self> {
        Self::connect_with_namespace(url, "wxlike:risk")
    }

    /// 测试用独立命名空间，避免并行用例互相污染。默认 Redis 时钟；
    /// 测试需要确定性注入时间时显式 `.with_clock(Clock::Caller)`。
    pub fn connect_with_namespace(url: &str, namespace: &str) -> Result<Self> {
        let client = redis::Client::open(url).map_err(store_err)?;
        let conn = client.get_connection().map_err(store_err)?;
        Ok(Self {
            conn: Mutex::new(conn),
            clock: Clock::Redis,
            namespace: namespace.to_string(),
        })
    }

    pub fn with_clock(mut self, clock: Clock) -> Self {
        self.clock = clock;
        self
    }

    fn key(&self, action: Action, key: &str) -> String {
        format!("{}:{}:{}", self.namespace, action.as_str(), key)
    }

    /// 返回 `(level, retry_after_ms, used)`；level 0=allow 1=throttle 2=deny。
    fn run(
        &self,
        mode: u64,
        action: Action,
        key: &str,
        now_ms: u64,
        rule: &Rule,
    ) -> Result<(i64, i64, i64)> {
        // 零参数 fail-closed：Lua 内 window/0 会得 inf/nan，比较恒假导致 fail-open。
        validate_rule(rule)?;
        let mut conn = self.conn.lock().map_err(|_| RiskError::Poisoned)?;
        let now_arg: i64 = match self.clock {
            Clock::Caller => now_ms as i64,
            Clock::Redis => -1,
        };
        let script = redis::Script::new(GCRA_LUA);
        script
            .key(self.key(action, key))
            .arg(mode)
            .arg(rule.window_ms)
            .arg(rule.throttle_at as u64)
            .arg(rule.deny_at as u64)
            .arg(now_arg);
        script.invoke(&mut *conn).map_err(store_err)
    }
}

#[cfg(feature = "redis")]
fn verdict(raw: (i64, i64, i64)) -> StoreVerdict {
    let (level, retry_after_ms, _) = raw;
    let retry_after_ms = u64::try_from(retry_after_ms).unwrap_or(0);
    match level {
        2 => StoreVerdict::Deny { retry_after_ms },
        1 => StoreVerdict::Throttle { retry_after_ms },
        _ => StoreVerdict::Allow,
    }
}

#[cfg(feature = "redis")]
fn store_err(err: redis::RedisError) -> RiskError {
    RiskError::Store(err.to_string())
}

/// 规则参数校验：窗口与两档阈值必须为正。零值会让 Lua 除法产生 inf/nan，
/// 使 `new_deny >= now+window` 等比较恒假而 fail-open，故在进脚本前拒绝。
///
/// 该函数不依赖 Redis 连接，默认构建下也会编译并被单元测试覆盖。
pub fn validate_rule(rule: &Rule) -> Result<()> {
    if rule.window_ms == 0 || rule.throttle_at == 0 || rule.deny_at == 0 {
        return Err(RiskError::Store(format!(
            "invalid GCRA rule: window_ms/throttle_at/deny_at must be > 0 \
             (got window={}, throttle={}, deny={}); zero would yield inf/nan and fail-open",
            rule.window_ms, rule.throttle_at, rule.deny_at
        )));
    }
    Ok(())
}

#[cfg(feature = "redis")]
impl RiskStore for GcraStore {
    fn check(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<StoreVerdict> {
        let raw = self.run(0, action, key, now_ms, rule)?;
        Ok(verdict(raw))
    }

    fn record(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<StoreVerdict> {
        let raw = self.run(1, action, key, now_ms, rule)?;
        Ok(verdict(raw))
    }

    fn check_and_record(
        &self,
        action: Action,
        key: &str,
        now_ms: u64,
        rule: &Rule,
    ) -> Result<StoreVerdict> {
        // 原子单步：mode=3 在同一段 Lua 内完成 check + 放行/降速落账，
        // 消除 trait 默认实现 check→record 两次 Redis 往返之间的 TOCTOU 超发。
        let raw = self.run(3, action, key, now_ms, rule)?;
        Ok(verdict(raw))
    }

    fn clear(&self, action: Action, key: &str) -> Result<()> {
        let mut conn = self.conn.lock().map_err(|_| RiskError::Poisoned)?;
        redis::cmd("DEL")
            .arg(self.key(action, key))
            .query::<i64>(&mut *conn)
            .map_err(store_err)?;
        Ok(())
    }

    fn count(&self, action: Action, key: &str, now_ms: u64, rule: &Rule) -> Result<usize> {
        let raw = self.run(2, action, key, now_ms, rule)?;
        Ok(usize::try_from(raw.2).unwrap_or(0))
    }
}

/// KEYS[1] = Hash 键；ARGV = mode, window_ms, throttle_at, deny_at, now_ms。
///
/// mode: 0=check（不写）、1=record（放行/降速按 GCRA 写）、2=count（不写）、
/// 3=check_and_record（原子：同脚本内裁决并按 mode=1 的规则落账，并发不超发）。
/// now_ms < 0 时用 Redis `TIME`；否则用调用方注入的时间。
///
/// 时间单位统一为毫秒；TAT 用 `%.17g` 存，避免多档小数的累积误差。
#[cfg(feature = "redis")]
const GCRA_LUA: &str = r#"
local key = KEYS[1]
local mode = tonumber(ARGV[1])
local window = tonumber(ARGV[2])
local throttle_at = tonumber(ARGV[3])
local deny_at = tonumber(ARGV[4])
local now = tonumber(ARGV[5])

if now < 0 then
    local t = redis.call('TIME')
    now = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
end

local deny_field = 'deny:' .. window .. ':' .. deny_at
local throttle_field = 'throttle:' .. window .. ':' .. throttle_at

local deny_tat = tonumber(redis.call('HGET', key, deny_field)) or now
local throttle_tat = tonumber(redis.call('HGET', key, throttle_field)) or now
if deny_tat < now then deny_tat = now end
if throttle_tat < now then throttle_tat = now end

local new_deny = deny_tat + window / deny_at
local new_throttle = throttle_tat + window / throttle_at
local level = 0
local retry = 0

-- 拒绝档是硬计数（第 deny_at 次尝试即拒）；降速档是标准 GCRA
-- （窗口内允许 throttle_at 次，第 throttle_at+1 次降速）。
if new_deny >= now + window then
    level = 2
    -- 拒绝期还要等降速桶一起排空，否则 Enforce 解除后立刻又被降速。
    retry = math.max(new_deny - now - window, new_throttle - now - window)
elseif new_throttle > now + window then
    level = 1
    retry = new_throttle - now - window
end
if retry < 1 then retry = 1 end

if mode == 1 or mode == 3 then
    if level == 2 then
        -- 拒绝的尝试不推进任何 TAT：惩罚按窗口自然消退。
    elseif level == 1 then
        -- 降速的尝试照样计入拒绝档，反复硬闯最终升级为 Deny。
        redis.call('HSET', key, deny_field, string.format('%.17g', new_deny))
        local ttl = math.max(new_deny, throttle_tat) - now
        if ttl > 0 then
            redis.call('PEXPIRE', key, math.ceil(ttl) + 1000)
        end
    else
        redis.call('HSET', key,
            deny_field, string.format('%.17g', new_deny),
            throttle_field, string.format('%.17g', new_throttle))
        local ttl = math.max(new_deny, new_throttle) - now
        if ttl > 0 then
            redis.call('PEXPIRE', key, math.ceil(ttl) + 1000)
        end
    end
end

-- 窗口内已消耗的尝试数（漏桶水平）：check/count 读已存状态，
-- record 时只有被 Deny 的尝试不算。
local used_tat = deny_tat
if (mode == 1 or mode == 3) and level ~= 2 then
    used_tat = new_deny
end
local used = math.floor((used_tat - now) * deny_at / window)
if used < 0 then used = 0 end
if used > deny_at then used = deny_at end

return {level, math.ceil(retry), used}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_params_are_rejected_before_lua() {
        let base = Rule {
            window_ms: 1_000,
            throttle_at: 2,
            deny_at: 4,
        };
        assert!(validate_rule(&base).is_ok());
        // 任一阈值为 0 都必须在进 Lua 前报错（否则 window/0 → inf/nan → fail-open）
        for bad in [
            Rule {
                window_ms: 0,
                ..base
            },
            Rule {
                throttle_at: 0,
                ..base
            },
            Rule { deny_at: 0, ..base },
        ] {
            let err = validate_rule(&bad).unwrap_err();
            assert!(
                matches!(err, RiskError::Store(_)),
                "zero rule must be a Store error, got {err:?}"
            );
        }
    }
}
