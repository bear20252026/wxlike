use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use serde::Serialize;

use crate::audit::AuditLog;
use crate::error::{AdminError, Result};
use crate::read::now_ms;
use crate::store::Store;

// ---------------------------------------------------------------------------
// 可观测面
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct HealthSummary {
    pub ok: bool,
    pub uptime_ms: u128,
    /// 各表行数。只有计数，没有内容。
    pub counts: HashMap<&'static str, i64>,
    /// 审计链状态：`broken_at` 非空就是出事了。
    pub audit_entries: i64,
    pub audit_chain_ok: bool,
    pub audit_broken_at: Option<i64>,
    /// 留痕写入失败次数（M-09 起跨重启累计）。非 0 就是"有动作没记上"，
    /// 链校验看不见这种缺口，只能靠它。
    pub audit_write_failures: u64,
    /// 明确写出这个面提供了什么、没提供什么，避免有人来要"更细的"。
    pub exposed: &'static str,
    pub withheld: &'static str,
}

/// 采集健康摘要。审计链校验在同一次调用里做——健康面要是说"一切都好"，
/// 至少得真的验过链。
pub fn health_summary(store: &Store, audit: &AuditLog, uptime_ms: u128) -> Result<HealthSummary> {
    let mut counts = HashMap::new();
    {
        let conn = store.lock();
        for (label, table) in [
            ("cases", "g14_case"),
            ("review_items", "g14_review_item"),
            ("jobs", "g14_job"),
            ("privacy_requests", "g14_privacy_request"),
            ("refunds", "g14_refund"),
            ("recon_diffs", "g14_recon_diff"),
        ] {
            let n: i64 =
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            counts.insert(label, n);
        }
    }
    let chain = audit.verify()?;
    Ok(HealthSummary {
        // 链断了是事故；链自洽但有写失败同样是事故——有动作没留下追责记录。
        ok: chain.broken_at.is_none() && chain.append_failures == 0,
        uptime_ms,
        counts,
        audit_entries: chain.entries,
        audit_chain_ok: chain.broken_at.is_none(),
        audit_broken_at: chain.broken_at,
        audit_write_failures: chain.append_failures,
        exposed: "任务/审核/退款/差异计数 + 审计链完整性 + 留痕写入失败数（跨重启）+ 运行时长",
        withheld: "配置值、连接串、密钥、令牌、任何用户内容与个人信息",
    })
}

// ---------------------------------------------------------------------------
// 限流
// ---------------------------------------------------------------------------

/// 令牌桶限流（按操作者）。管理员不多，用内存就够；重启清零是可以接受的
/// ——重启本身就是一次运维事件。
pub struct RateLimiter {
    inner: Mutex<HashMap<String, Bucket>>,
    capacity: f64,
    refill_per_sec: f64,
}

#[derive(Clone, Copy)]
struct Bucket {
    tokens: f64,
    at_ms: i64,
}

impl RateLimiter {
    pub fn new(capacity: u32, refill_per_sec: f64) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            capacity: capacity.max(1) as f64,
            refill_per_sec: refill_per_sec.max(0.001),
        }
    }

    /// 每次管理写操作前调一次。超限返回 429 并带"等多久"。
    pub fn check(&self, actor: &str) -> Result<()> {
        self.check_at(actor, now_ms())
    }

    pub(super) fn check_at(&self, actor: &str, now: i64) -> Result<()> {
        let mut map = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let bucket = map.entry(actor.to_string()).or_insert(Bucket {
            tokens: self.capacity,
            at_ms: now,
        });
        let elapsed = ((now - bucket.at_ms).max(0) as f64) / 1000.0;
        bucket.tokens = (bucket.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        bucket.at_ms = now;
        if bucket.tokens < 1.0 {
            let wait_s = ((1.0 - bucket.tokens) / self.refill_per_sec).ceil() as i64;
            return Err(AdminError::RateLimited(format!(
                "管理 API 触发限流（{actor}）：约 {wait_s} 秒后可重试"
            )));
        }
        bucket.tokens -= 1.0;
        Ok(())
    }
}
