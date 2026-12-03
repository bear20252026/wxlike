//! 缓存容量计划：候选分类、预算规划与执行回收。

use super::*;

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use rusqlite::{params, OptionalExtension as _, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::access::{add_ref_conn, object_by_id_conn, remove_ref_conn, RefSpec};
use crate::db::now_ms;
use crate::error::{MediaError, Result};
use crate::ids;
use crate::model::{Audience, Purpose, RefType};
use crate::store::STREAM_BUFFER_BYTES;
use crate::{MediaService, GIB, MIB};

impl MediaService {
    /// Plan a cache sweep. A candidate is recoverable only when the server still
    /// holds a ready copy; anything unique stays protected, so an unsent
    /// attachment is never deleted by a budget decision.
    pub fn plan_cache(
        &self,
        _user_id: &str,
        budget_bytes: u64,
        candidates: Vec<CacheCandidate>,
    ) -> Result<CachePlan> {
        let mut entries = Vec::new();
        let mut protected = Vec::new();
        for candidate in candidates {
            let entry = self.classify_cache_candidate(candidate)?;
            if entry.recoverable {
                entries.push(entry);
            } else {
                protected.push(entry);
            }
        }
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.bytes));
        let total_bytes: u64 = entries
            .iter()
            .chain(protected.iter())
            .map(|e| e.bytes)
            .sum();
        let needed = total_bytes.saturating_sub(budget_bytes);
        let mut reclaim_bytes = 0u64;
        for entry in &mut entries {
            if reclaim_bytes >= needed {
                entry.recoverable = false;
                entry.reason = "not needed for the budget".into();
            } else {
                reclaim_bytes += entry.bytes;
            }
        }
        Ok(CachePlan {
            budget_bytes,
            total_bytes,
            reclaim_bytes,
            can_meet_budget: total_bytes.saturating_sub(reclaim_bytes) <= budget_bytes,
            entries,
            protected,
        })
    }

    fn classify_cache_candidate(&self, candidate: CacheCandidate) -> Result<CacheEntry> {
        let key_valid = validate_cache_key(&candidate.key);
        let server_ready = match candidate.object_id.as_deref() {
            Some(id) if ids::is_sha256_hex(id) => self
                .object(id)
                .map(|object| object.ready() && self.store.size(id).ok().flatten().is_some())
                .unwrap_or(false),
            _ => false,
        };
        let (recoverable, reason) = if !key_valid {
            (false, CACHE_REASON_UNIQUE)
        } else if candidate.kind == CacheKind::UploadStaging {
            (false, CACHE_REASON_STAGING)
        } else if server_ready {
            (true, CACHE_REASON_SERVER_COPY)
        } else {
            (false, CACHE_REASON_UNIQUE)
        };
        Ok(CacheEntry {
            key: candidate.key,
            object_id: candidate.object_id,
            bytes: candidate.bytes,
            kind: candidate.kind,
            recoverable,
            reason: reason.into(),
        })
    }

    /// Delete only entries the plan marked recoverable, re-checking the server
    /// copy each time. Returns freed bytes.
    pub fn execute_cache_plan(&self, plan: &CachePlan) -> Result<u64> {
        let mut freed = 0u64;
        for entry in &plan.entries {
            if !entry.recoverable {
                continue;
            }
            if let Some(id) = entry.object_id.as_deref() {
                let ready = self.object(id).map(|o| o.ready()).unwrap_or(false)
                    && self.store.size(id).ok().flatten().is_some();
                if !ready {
                    continue;
                }
            }
            let path = self.store.cache_path(&entry.key);
            if let Ok(meta) = std::fs::metadata(&path) {
                if std::fs::remove_file(&path).is_ok() {
                    freed += meta.len();
                }
            }
        }
        Ok(freed)
    }

}

pub(super) fn validate_cache_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= CACHE_KEY_CHARS
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && !key.contains("..")
        && !key.starts_with('.')
}
