//! `platform.file` 句柄令牌表（P0 安全修复：任意路径读 → 句柄 + 允许根白名单）。
//!
//! 安全模型（Rust 侧强制，前端拦截不是边界）：
//! 1. `platform.file.open {path}` 先 `std::fs::canonicalize` 解析 `../` 与符号链接，
//!    再校验规范化后的真实路径必须落在**允许根**之一（app data / app cache / 系统
//!    临时目录），或在**用户经系统对话框显式授权**的路径集合内（`platform.file.pick`
//!    / `platform.file.save` 成功后 `grant`）。否则拒绝（`FileHandleError::Permission`）。
//! 2. 授权通过后只发一个不透明 u64 句柄，服务端在 [`FileHandleTable`] 里维护
//!    `handle -> (canonical path, opened_at, last_used)`，带上限 [`FILE_HANDLE_MAX`]
//!    与空闲 TTL [`FILE_HANDLE_TTL_MS`]，超限按 LRU 淘汰，避免内存膨胀。
//! 3. `platform.file.read_chunk {handle, offset, length}` 只认句柄：句柄不存在/过期
//!    → `NotFound`；每次读取前重新 canonicalize + 重新授权（防打开后被替换成符号链接
//!    的 TOCTOU）；`platform.file.close` 显式注销。
//!
//! 本模块不依赖 `BridgeError`（core_bridge 私有枚举），只返回自己的
//! [`FileHandleError`]，由 `platform.inc` 映射成契约错误码，便于在 `app_state`
//! 单测里直接驱动。

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// 同时存活的打开句柄上限（LRU 淘汰最久未用者）。
pub(crate) const FILE_HANDLE_MAX: usize = 64;
/// 句柄空闲 TTL：超过该时长未被 read/close 触碰即失效（毫秒）。
pub(crate) const FILE_HANDLE_TTL_MS: u64 = 30 * 60 * 1000;

/// 句柄表操作的语义错误；`platform.inc` 负责映射到 `BridgeError` 契约码。
#[derive(Debug)]
pub(crate) enum FileHandleError {
    /// 路径不在允许根内、也未经对话框授权（403 权限类）。
    Permission(String),
    /// 句柄不存在/已过期，或目标文件不存在（404 类）。
    NotFound(String),
    /// 参数形状/范围非法（400 类）。
    Validation(String),
    /// 文件系统 IO 失败（500 类，禁止映射成 NOT_IMPLEMENTED）。
    Io(String),
}

impl FileHandleError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            FileHandleError::Permission(_) => "FORBIDDEN",
            FileHandleError::NotFound(_) => "NOT_FOUND",
            FileHandleError::Validation(_) => "VALIDATION",
            FileHandleError::Io(_) => "IO_ERROR",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct FileHandleEntry {
    /// 授权时规范化（canonicalize）后的真实路径；每次读取前会再校验一次。
    pub(crate) path: PathBuf,
    pub(crate) opened_at_ms: u64,
    pub(crate) last_used_ms: u64,
}

/// 进程内句柄表 + 对话框授权路径集合。`AppState` 以 `Mutex<FileHandleTable>` 持有。
pub(crate) struct FileHandleTable {
    handles: HashMap<u64, FileHandleEntry>,
    next_id: AtomicU64,
    /// 用户经系统文件对话框显式选择/保存过的文件（canonical 路径）。
    /// 对话框本身就是用户授权动作，pick/save 成功后写入；open 时精确匹配。
    authorized: HashSet<PathBuf>,
    max_handles: usize,
    ttl_ms: u64,
}

impl Default for FileHandleTable {
    fn default() -> Self {
        Self::new()
    }
}

impl FileHandleTable {
    pub(crate) fn new() -> Self {
        Self::new_with(FILE_HANDLE_MAX, FILE_HANDLE_TTL_MS)
    }

    /// 测试可注入更小的上限/TTL。
    pub(crate) fn new_with(max_handles: usize, ttl_ms: u64) -> Self {
        Self {
            handles: HashMap::new(),
            next_id: AtomicU64::new(1),
            authorized: HashSet::new(),
            max_handles,
            ttl_ms,
        }
    }

    fn now_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    /// 词法规范化绝对/相对路径（解析 `.`/`..`，不要求路径存在）。
    /// 用于尚不存在的允许根（如 mock 测试里未创建的 app_data_dir）。
    fn lexical_normalize(path: &Path) -> PathBuf {
        let mut out = PathBuf::new();
        for comp in path.components() {
            match comp {
                Component::CurDir => {}
                Component::ParentDir => {
                    out.pop();
                }
                other => out.push(other.as_os_str()),
            }
        }
        out
    }

    /// 允许根规范化：存在则 canonicalize（解析符号链接），不存在则词法绝对化。
    fn normalize_root(root: &Path) -> PathBuf {
        std::fs::canonicalize(root).unwrap_or_else(|_| Self::lexical_normalize(root))
    }

    /// 目标路径规范化：open 要求文件已存在，canonicalize 同时解析 `../` 与符号链接。
    fn canonical_target(path: &str) -> Result<PathBuf, FileHandleError> {
        if path.trim().is_empty() {
            return Err(FileHandleError::Validation("path 不能为空".into()));
        }
        match std::fs::canonicalize(Path::new(path)) {
            Ok(canon) => Ok(canon),
            Err(e) => Err(match e.kind() {
                std::io::ErrorKind::NotFound => {
                    FileHandleError::NotFound(format!("文件不存在：{path}"))
                }
                std::io::ErrorKind::PermissionDenied => {
                    FileHandleError::Permission(format!("无权访问路径：{path}"))
                }
                _ => FileHandleError::Io(format!("规范化路径失败：{e}")),
            }),
        }
    }

    /// 授权判定：规范化目标必须位于任一允许根之下，或精确命中对话框授权集合。
    fn authorize(&self, target: &Path, roots: &[PathBuf]) -> Result<(), FileHandleError> {
        if roots.iter().any(|root| target.starts_with(root)) {
            return Ok(());
        }
        if self.authorized.contains(target) {
            return Ok(());
        }
        Err(FileHandleError::Permission(format!(
            "路径不在允许的文件根目录内，且未经系统对话框显式授权：{}",
            target.display()
        )))
    }

    /// 清理空闲过期句柄。
    fn prune_locked(&mut self, now: u64) {
        let ttl = self.ttl_ms;
        self.handles
            .retain(|_, entry| now.saturating_sub(entry.last_used_ms) <= ttl);
    }

    /// `platform.file.open`：校验允许根 → 入表（TTL 清理 + LRU 上限淘汰）→ 发句柄。
    pub(crate) fn open(
        &mut self,
        path: &str,
        roots: &[PathBuf],
    ) -> Result<(u64, PathBuf), FileHandleError> {
        let target = Self::canonical_target(path)?;
        let normalized_roots: Vec<PathBuf> =
            roots.iter().map(|r| Self::normalize_root(r)).collect();
        self.authorize(&target, &normalized_roots)?;

        let now = Self::now_ms();
        self.prune_locked(now);
        while self.handles.len() >= self.max_handles {
            let oldest = self
                .handles
                .iter()
                .min_by_key(|(_, entry)| entry.last_used_ms)
                .map(|(id, _)| *id);
            match oldest {
                Some(id) => {
                    self.handles.remove(&id);
                }
                None => break,
            }
        }

        let handle = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.handles.insert(
            handle,
            FileHandleEntry {
                path: target.clone(),
                opened_at_ms: now,
                last_used_ms: now,
            },
        );
        Ok((handle, target))
    }

    /// `platform.file.read_chunk` 前解析句柄：存在 + 未过期 + 重新 canonicalize/授权，
    /// 返回当前真实路径；同时刷新 last_used（LRU/TTL 计时）。
    pub(crate) fn resolve_for_read(
        &mut self,
        handle: u64,
        roots: &[PathBuf],
    ) -> Result<PathBuf, FileHandleError> {
        let now = Self::now_ms();
        self.prune_locked(now);

        // 先在短可变借用内取出登记路径；借用必须在调用 `self.authorize`
        // （整体不可变借用 self）之前释放，否则 E0502。调用方持 Mutex 锁，
        // 期间无其他线程能改表，句柄不会在两步之间消失。
        let stored_path = {
            let entry = self.handles.get_mut(&handle).ok_or_else(|| {
                FileHandleError::NotFound(
                    "文件句柄不存在或已过期，请重新调用 platform.file.open".into(),
                )
            })?;
            entry.path.clone()
        };

        // 防 TOCTOU：open 后路径可能被替换成指向允许根之外的符号链接，每次读取重验。
        let current = std::fs::canonicalize(&stored_path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => {
                FileHandleError::NotFound(format!("句柄对应文件已不存在：{}", stored_path.display()))
            }
            std::io::ErrorKind::PermissionDenied => {
                FileHandleError::Permission(format!("无权访问：{}", stored_path.display()))
            }
            _ => FileHandleError::Io(format!("重新规范化路径失败：{e}")),
        })?;
        let normalized_roots: Vec<PathBuf> =
            roots.iter().map(|r| Self::normalize_root(r)).collect();
        self.authorize(&current, &normalized_roots)?;

        // 授权通过后再刷新 LRU/TTL 时间戳与规范化路径。
        if let Some(entry) = self.handles.get_mut(&handle) {
            entry.last_used_ms = now;
            entry.path = current.clone();
        }
        Ok(current)
    }

    /// `platform.file.close`：注销句柄；未知句柄幂等返回 false（不报错）。
    pub(crate) fn close(&mut self, handle: u64) -> bool {
        self.handles.remove(&handle).is_some()
    }

    /// 对话框 pick/save 成功后登记用户显式授权的文件路径（canonical 尽力而为）。
    pub(crate) fn grant(&mut self, path: &str) {
        let canonical = std::fs::canonicalize(path)
            .unwrap_or_else(|_| Self::lexical_normalize(Path::new(path)));
        self.authorized.insert(canonical);
    }

    /// 当前存活句柄数（测试/诊断用）。
    pub(crate) fn handle_count(&self) -> usize {
        self.handles.len()
    }

    /// 已授权路径数（测试/诊断用）。
    pub(crate) fn authorized_count(&self) -> usize {
        self.authorized.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// 唯一临时目录（并行测试互不干扰）。
    fn temp_dir(tag: &str) -> PathBuf {
        let uniq = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "wxlike-file-handle-{tag}-{}-{uniq}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let p = dir.join(name);
        fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn open_denies_etc_passwd_and_dotdot_escape() {
        let root = temp_dir("deny");
        let outside_dir = temp_dir("outside");
        let outside = write_file(&outside_dir, "secret.txt", b"x");
        let mut table = FileHandleTable::new();
        let roots = vec![root.clone()];

        // 绝对路径越界（/etc/passwd 在 Linux/macOS 均存在）。
        #[cfg(unix)]
        {
            let err = table.open("/etc/passwd", &roots).unwrap_err();
            assert_eq!(err.code(), "FORBIDDEN", "任意绝对路径必须被拒：{err:?}");
        }

        // ../ 逃逸：root/sub/../../<outside_dir>/secret.txt 规范化后落到 root 之外；
        // 路径上的每一级（含 sub）与目标文件都必须真实存在，canonicalize 才能走到
        // 授权判定（否则会先在不存在的组件处报 NotFound，而不是 FORBIDDEN）。
        fs::create_dir_all(root.join("sub")).unwrap();
        let escape = root
            .join("sub")
            .join("..")
            .join("..")
            .join(outside_dir.file_name().unwrap())
            .join("secret.txt");
        let err = table.open(escape.to_str().unwrap(), &roots).unwrap_err();
        assert_eq!(err.code(), "FORBIDDEN", "../ 逃逸必须被拒：{err:?}");

        // 直接指向 root 之外的真实文件。
        let err = table.open(outside.to_str().unwrap(), &roots).unwrap_err();
        assert_eq!(err.code(), "FORBIDDEN");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside_dir);
    }

    #[test]
    fn open_denies_symlink_pointing_outside_roots() {
        let root = temp_dir("symlink");
        let outside_dir = temp_dir("symlink-out");
        let outside = write_file(&outside_dir, "secret.txt", b"secret");
        let link = root.join("link-to-outside");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        #[cfg(windows)]
        std::os::windows::fs::symlink_file(&outside, &link).unwrap();

        let mut table = FileHandleTable::new();
        let err = table
            .open(link.to_str().unwrap(), &[root.clone()])
            .unwrap_err();
        assert_eq!(err.code(), "FORBIDDEN", "符号链接越界必须被拒：{err:?}");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside_dir);
    }

    #[test]
    fn open_allows_file_inside_root_and_granted_dialog_path() {
        let root = temp_dir("allow");
        let inside = write_file(&root, "a.txt", b"hello");
        let mut table = FileHandleTable::new();

        // 允许根内正常文件 → 发句柄。
        let (handle, canonical) = table.open(inside.to_str().unwrap(), &[root.clone()]).unwrap();
        assert!(handle > 0);
        assert_eq!(canonical, fs::canonicalize(&inside).unwrap());

        // 对话框授权集合：root 之外的文件经 grant 后可 open。
        let outside_dir = temp_dir("grant");
        let picked = write_file(&outside_dir, "picked.txt", b"picked");
        table.grant(picked.to_str().unwrap());
        let (h2, _) = table.open(picked.to_str().unwrap(), &[root.clone()]).unwrap();
        assert!(h2 > 0);

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside_dir);
    }

    #[test]
    fn forged_and_unknown_handles_are_rejected() {
        let root = temp_dir("forged");
        let mut table = FileHandleTable::new();
        let roots = vec![root.clone()];

        let err = table.resolve_for_read(999_999, &roots).unwrap_err();
        assert_eq!(err.code(), "NOT_FOUND", "伪造句柄必须拒绝：{err:?}");

        // close 未知句柄幂等 false。
        assert!(!table.close(999_999));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn expired_handle_is_rejected() {
        let root = temp_dir("ttl");
        let inside = write_file(&root, "a.txt", b"hello");
        // TTL=1ms：open 后睡 5ms 即过期。
        let mut table = FileHandleTable::new_with(64, 1);
        let (handle, _) = table.open(inside.to_str().unwrap(), &[root.clone()]).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let err = table.resolve_for_read(handle, &[root.clone()]).unwrap_err();
        assert_eq!(err.code(), "NOT_FOUND", "过期句柄必须拒绝：{err:?}");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn close_invalidates_handle() {
        let root = temp_dir("close");
        let inside = write_file(&root, "a.txt", b"hello");
        let mut table = FileHandleTable::new();
        let (handle, _) = table.open(inside.to_str().unwrap(), &[root.clone()]).unwrap();
        assert!(table.close(handle));
        let err = table.resolve_for_read(handle, &[root.clone()]).unwrap_err();
        assert_eq!(err.code(), "NOT_FOUND");
        assert!(!table.close(handle));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lru_evicts_oldest_handle_at_capacity() {
        let root = temp_dir("lru");
        let mut table = FileHandleTable::new_with(2, FILE_HANDLE_TTL_MS);
        let f1 = write_file(&root, "f1.txt", b"1");
        let f2 = write_file(&root, "f2.txt", b"2");
        let f3 = write_file(&root, "f3.txt", b"3");
        let (h1, _) = table.open(f1.to_str().unwrap(), &[root.clone()]).unwrap();
        let (h2, _) = table.open(f2.to_str().unwrap(), &[root.clone()]).unwrap();
        // 触碰 h1，使 h2 成为最久未用。
        table.resolve_for_read(h1, &[root.clone()]).unwrap();
        let (h3, _) = table.open(f3.to_str().unwrap(), &[root.clone()]).unwrap();

        assert_eq!(table.handle_count(), 2);
        assert!(table.resolve_for_read(h2, &[root.clone()]).is_err(), "h2 应被 LRU 淘汰");
        assert!(table.resolve_for_read(h1, &[root.clone()]).is_ok());
        assert!(table.resolve_for_read(h3, &[root.clone()]).is_ok());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_file_open_returns_not_found_not_io_impl() {
        let root = temp_dir("missing");
        let mut table = FileHandleTable::new();
        let missing = root.join("nope.txt");
        let err = table.open(missing.to_str().unwrap(), &[root.clone()]).unwrap_err();
        assert_eq!(err.code(), "NOT_FOUND");

        let _ = fs::remove_dir_all(&root);
    }
}
