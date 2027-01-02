//! 缓存容量计划：候选分类、预算规划与执行回收。

use super::*;

use std::path::Path;

use crate::error::Result;
use crate::ids;
use crate::store::validate_cache_key;
use crate::MediaService;

impl MediaService {
    /// Plan a cache sweep. A candidate is recoverable only when the server still
    /// holds a ready copy; anything unique stays protected, so an unsent
    /// attachment is never deleted by a budget decision.
    pub async fn plan_cache(
        &self,
        user_id: &str,
        budget_bytes: u64,
        candidates: Vec<CacheCandidate>,
    ) -> Result<CachePlan> {
        let mut entries = Vec::new();
        let mut protected = Vec::new();
        for candidate in candidates {
            let entry = self.classify_cache_candidate(user_id, candidate).await?;
            if entry.recoverable {
                entries.push(entry);
            } else {
                protected.push(entry);
            }
        }
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.bytes));
        // 预算求和必须溢出安全：客户端可提交 u64::MAX 级别的 bytes，
        // 这里显式报错而不是 panic/wrap 出错误预算。
        let total_bytes =
            checked_byte_sum(entries.iter().chain(protected.iter()).map(|e| e.bytes))?;
        let needed = total_bytes.saturating_sub(budget_bytes);
        let mut reclaim_bytes = 0u64;
        for entry in &mut entries {
            if reclaim_bytes >= needed {
                entry.recoverable = false;
                entry.reason = "not needed for the budget".into();
            } else {
                reclaim_bytes = reclaim_bytes
                    .checked_add(entry.bytes)
                    .ok_or_else(|| MediaError::bad("cache reclaim byte total overflow"))?;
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

    async fn classify_cache_candidate(
        &self,
        user_id: &str,
        candidate: CacheCandidate,
    ) -> Result<CacheEntry> {
        // 非法 key 统一拒绝：plan 与 execute 都不允许把它送到文件系统，
        // 更不能回退到共享的 `cache/invalid` 路径。
        if !validate_cache_key(&candidate.key) {
            return Err(MediaError::bad("invalid cache key"));
        }
        let server_ready = match candidate.object_id.as_deref() {
            Some(id) if ids::is_sha256_hex(id) => {
                // 除对象就绪、字节在仓外，还要求调用方对 backing object 有读权限，
                // 不把他人私密对象的缓存纳入可回收计划。
                let authorized = match self.authorize_read(user_id, id).await {
                    Ok(_) => true,
                    Err(MediaError::Forbidden) | Err(MediaError::NotFound) => false,
                    Err(other) => return Err(other),
                };
                if !authorized {
                    false
                } else {
                    // 就绪探测的意外错误（DB/存储）直接上抛，不静默当成"不可回收"。
                    let object = self.object(id).await?;
                    object.ready() && self.store.size(id).await?.is_some()
                }
            }
            _ => false,
        };
        let (recoverable, reason) = if candidate.kind == CacheKind::UploadStaging {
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
    /// 1. key 形状合法（拒绝 `.`/`..`/路径分隔/点前缀），非法即整体拒绝；
    /// 2. 必须带合法 sha256 `object_id`，且调用方对该对象有读权限（属主/授权），
    ///    否则不能删（杜绝无对象背书时按客户端 key 误删他人临时缓存）；
    /// 3. 对象仍 ready 且仓内字节仍在；
    /// 4. 解析出的路径严格位于 `cache/<user>/<object>/` 作用域内，且是普通文件
    ///    才删除；符号链接/非普通文件跳过，绝不跟随统计或删除。
    pub async fn execute_cache_plan(&self, user_id: &str, plan: &CachePlan) -> Result<u64> {
        let mut freed = 0u64;
        for entry in &plan.entries {
            // 客户端提交的 plan 不可信：先统一校验 key，非法即整体拒绝，
            // 不静默跳过、更不构造任何文件系统路径。
            if !validate_cache_key(&entry.key) {
                return Err(MediaError::bad("invalid cache key in plan"));
            }
            if !entry.recoverable {
                continue;
            }
            let Some(id) = entry.object_id.as_deref() else {
                // 没有服务端对象背书的缓存文件，绝不按客户端给的 key 删除。
                continue;
            };
            if !ids::is_sha256_hex(id) {
                continue;
            }
            match self.authorize_read(user_id, id).await {
                Ok(_) => {}
                Err(MediaError::Forbidden) | Err(MediaError::NotFound) => continue,
                Err(other) => return Err(other),
            }
            // 就绪复核的意外错误上抛（不静默跳过）；未就绪则跳过删除（fail-closed）。
            let object = self.object(id).await?;
            let ready = object.ready() && self.store.size(id).await?.is_some();
            if !ready {
                continue;
            }
            // 路径由 store 按 (user_id, object_id, key) 严格派生并做包含检查，
            // 不再使用未绑定的 `cache/{key}`。
            let path = self.store.cache_entry_path(user_id, id, &entry.key)?;
            let Some(freed_bytes) = remove_cache_file(&path)? else {
                continue;
            };
            freed = freed
                .checked_add(freed_bytes)
                .ok_or_else(|| MediaError::bad("cache freed byte total overflow"))?;
        }
        Ok(freed)
    }

    /// 推导某用户+对象作用域下的缓存文件路径，供生产写入方与回归测试使用。
    pub fn cache_entry_path(
        &self,
        user_id: &str,
        object_id: &str,
        key: &str,
    ) -> Result<std::path::PathBuf> {
        self.store.cache_entry_path(user_id, object_id, key)
    }
}

/// 溢出安全求和：任一累加溢出都显式报错，绝不 panic/wrap。
fn checked_byte_sum<I>(mut bytes: I) -> Result<u64>
where
    I: Iterator<Item = u64>,
{
    bytes
        .try_fold(0u64, |acc, value| acc.checked_add(value))
        .ok_or_else(|| MediaError::bad("cache plan byte total overflow"))
}

/// 删除缓存文件前的安全闸门：
/// 1. `symlink_metadata` 只看链接本身：符号链接/目录/设备一律跳过（不跟随、不计数）；
/// 2. Unix 下再以 `O_NOFOLLOW` 打开并 fstat 复核是普通文件，堵住检查与删除之间
///    被替换成符号链接的 TOCTOU 窗口；
/// 3. `remove_file` 删的是目录项本身，不会跟随符号链接；NotFound 视为已被清理。
///
/// 返回释放字节数；跳过（非普通文件/不存在）返回 `Ok(None)`。
fn remove_cache_file(path: &Path) -> Result<Option<u64>> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        match std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(file) => {
                let fd_meta = file.metadata()?;
                if !fd_meta.is_file() {
                    return Ok(None);
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) if err.raw_os_error() == Some(libc::ELOOP) => return Ok(None),
            Err(err) => return Err(err.into()),
        }
    }
    let len = meta.len();
    match std::fs::remove_file(path) {
        Ok(()) => Ok(Some(len)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_byte_sum_normal_and_overflow() {
        assert_eq!(checked_byte_sum([1u64, 2, 3].into_iter()).unwrap(), 6);
        assert!(checked_byte_sum([u64::MAX, 1].into_iter()).is_err());
        assert!(checked_byte_sum([u64::MAX, u64::MAX].into_iter()).is_err());
    }

    #[test]
    fn cache_key_validator_rejects_dot_and_separators() {
        assert!(validate_cache_key("download_1"));
        assert!(validate_cache_key("a.b-c_d"));
        assert!(!validate_cache_key("."));
        assert!(!validate_cache_key(".."));
        assert!(!validate_cache_key("../x"));
        assert!(!validate_cache_key("a/b"));
        assert!(!validate_cache_key("a\\b"));
        assert!(!validate_cache_key(".hidden"));
        assert!(!validate_cache_key(""));
    }
}
