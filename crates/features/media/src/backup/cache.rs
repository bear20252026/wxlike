//! 缓存容量计划：候选分类、预算规划与执行回收。

use super::*;

use crate::error::Result;
use crate::ids;
use crate::MediaService;

impl MediaService {
    /// Plan a cache sweep. A candidate is recoverable only when the server still
    /// holds a ready copy; anything unique stays protected, so an unsent
    /// attachment is never deleted by a budget decision.
    pub fn plan_cache(
        &self,
        user_id: &str,
        budget_bytes: u64,
        candidates: Vec<CacheCandidate>,
    ) -> Result<CachePlan> {
        let mut entries = Vec::new();
        let mut protected = Vec::new();
        for candidate in candidates {
            let entry = self.classify_cache_candidate(user_id, candidate)?;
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

    fn classify_cache_candidate(
        &self,
        user_id: &str,
        candidate: CacheCandidate,
    ) -> Result<CacheEntry> {
        let key_valid = validate_cache_key(&candidate.key);
        let server_ready = match candidate.object_id.as_deref() {
            Some(id) if ids::is_sha256_hex(id) => {
                // 除对象就绪、字节在仓外，还要求调用方对 backing object 有读权限，
                // 不把他人私密对象的缓存纳入可回收计划。
                let authorized = match self.authorize_read(user_id, id) {
                    Ok(_) => true,
                    Err(MediaError::Forbidden) | Err(MediaError::NotFound) => false,
                    Err(other) => return Err(other),
                };
                if !authorized {
                    false
                } else {
                    // 就绪探测的意外错误（DB/存储）直接上抛，不静默当成"不可回收"。
                    let object = self.object(id)?;
                    object.ready() && self.store.size(id)?.is_some()
                }
            }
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
    ///
    /// 计划体来自客户端（`POST /cache/execute`），**不可信**：执行端不能信任
    /// `recoverable=true` 或 `key` 形状，必须逐条重新做权威归属校验——
    /// 1. key 形状合法（拒绝 `..`/路径分隔/点前缀）；
    /// 2. 必须带合法 sha256 `object_id`，且调用方对该对象有读权限（属主/授权），
    ///    否则不能删（杜绝无对象背书时按客户端 key 误删他人临时缓存）；
    /// 3. 对象仍 ready 且仓内字节仍在；
    /// 4. 解析出的路径是缓存目录内的普通文件才删除。
    pub fn execute_cache_plan(&self, user_id: &str, plan: &CachePlan) -> Result<u64> {
        let mut freed = 0u64;
        for entry in &plan.entries {
            if !entry.recoverable {
                continue;
            }
            if !validate_cache_key(&entry.key) {
                continue;
            }
            let Some(id) = entry.object_id.as_deref() else {
                // 没有服务端对象背书的缓存文件，绝不按客户端给的 key 删除。
                continue;
            };
            if !ids::is_sha256_hex(id) {
                continue;
            }
            match self.authorize_read(user_id, id) {
                Ok(_) => {}
                Err(MediaError::Forbidden) | Err(MediaError::NotFound) => continue,
                Err(other) => return Err(other),
            }
            // 就绪复核的意外错误上抛（不静默跳过）；未就绪则跳过删除（fail-closed）。
            let object = self.object(id)?;
            let ready = object.ready() && self.store.size(id)?.is_some();
            if !ready {
                continue;
            }
            let path = self.store.cache_path(&entry.key);
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                freed += meta.len();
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
