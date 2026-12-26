//! `platform.file` 句柄令牌表（P0 安全修复：任意路径读 → 句柄 + 允许根白名单）。
//!
//! 安全模型（Rust 侧强制，前端拦截不是边界）：
//! 1. `platform.file.open {path}` 先 `std::fs::canonicalize` 解析 `../` 与符号链接，
//!    再校验规范化后的真实路径必须落在**允许根**之一（app data / app cache / 系统
//!    临时目录），或在**用户经系统对话框显式授权**的路径集合内（`platform.file.pick`
//!    / `platform.file.save` 成功后 `grant`）。否则拒绝（`FileHandleError::Permission`）。
//! 2. 授权通过后只发一个不透明 u64 句柄，服务端在 [`FileHandleTable`] 里维护
//!    `handle -> (canonical path, opened_at, last_used_ms, created_seq, last_used_seq)`，
//!    带上限 [`FILE_HANDLE_MAX`] 与空闲 TTL [`FILE_HANDLE_TTL_MS`]。**LRU 淘汰按单调
//!    递增的 `last_used_seq` 取最小（序号唯一、不依赖时钟精度）**；`last_used_ms` 只用于
//!    TTL 过期判断，二者解耦，避免同毫秒连续 open 时间戳并列导致淘汰错乱。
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
    /// 打开时刻（毫秒），仅用于诊断/TTL 参考。
    pub(crate) opened_at_ms: u64,
    /// 最近一次使用时刻（毫秒）。**只用于 TTL 过期判断**，不参与 LRU 淘汰排序，
    /// 避免同一毫秒内连续 open 时间戳并列导致淘汰对象不确定（CI 曾因此红）。
    pub(crate) last_used_ms: u64,
    /// 打开时分配的单调递增序号（唯一，不依赖时钟）。
    pub(crate) created_seq: u64,
    /// 最近一次使用对应的单调序号；**LRU 淘汰按它取最小值**，天然无并列。
    pub(crate) last_used_seq: u64,
}

/// 进程内句柄表 + 对话框授权路径集合。`AppState` 以 `Mutex<FileHandleTable>` 持有。
pub(crate) struct FileHandleTable {
    handles: HashMap<u64, FileHandleEntry>,
    next_id: AtomicU64,
    /// 单调递增的使用序号计数器：每次 open 与每次成功 read 都分配新 seq。
    /// 所有访问都在 `Mutex<FileHandleTable>` 锁内（`&mut self`），普通 u64 即可。
    next_seq: u64,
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
            next_seq: 0,
            authorized: HashSet::new(),
            max_handles,
            ttl_ms,
        }
    }

    /// 分配一个进程内单调递增、全局唯一的使用序号（open/read 各取一个）。
    fn alloc_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        seq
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
        path.components().fold(PathBuf::new(), |mut out, comp| {
            match comp {
                Component::CurDir => {}
                Component::ParentDir => {
                    out.pop();
                }
                other => out.push(other.as_os_str()),
            }
            out
        })
    }

    /// 把 `std::io::ErrorKind` 映射成语义化 [`FileHandleError`]（IO 错误禁止映射成
    /// NOT_IMPLEMENTED）；`context` 给出是哪一步规范化失败，便于定位。
    fn classify_io(err: std::io::Error, context: &str) -> FileHandleError {
        match err.kind() {
            std::io::ErrorKind::NotFound => FileHandleError::NotFound(format!("{context}：{err}")),
            std::io::ErrorKind::PermissionDenied => {
                FileHandleError::Permission(format!("{context}：{err}"))
            }
            _ => FileHandleError::Io(format!("{context}：{err}")),
        }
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
        std::fs::canonicalize(Path::new(path))
            .map_err(|e| Self::classify_io(e, &format!("文件不存在或无权访问：{path}")))
    }

    /// 授权判定：规范化目标必须位于任一允许根之下，或精确命中对话框授权集合。
    fn authorize(&self, target: &Path, roots: &[PathBuf]) -> Result<(), FileHandleError> {
        // 允许根前缀匹配与对话框授权精确匹配合并为一条布尔迭代器链，语义等价于
        // `roots.iter().any(...) || authorized.contains(...)`，但不引入额外分支决策点。
        let allowed = roots
            .iter()
            .map(|root| target.starts_with(root))
            .chain(std::iter::once(self.authorized.contains(target)))
            .any(std::convert::identity);
        // `ok_or` 直接持有已构造错误；错误字符串仅在拒绝路径上被使用，提前构造无副作用。
        allowed
            .then_some(())
            .ok_or(FileHandleError::Permission(format!(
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
        // LRU 淘汰按单调序号 last_used_seq 取最小：序号唯一，不会因时钟同 tick 并列
        // 而选错对象（时间戳只用于上面的 TTL 清理，不参与排序）。容量不变量保证插入前
        // len ≤ max（每次 open 后都已淘汰到上限内、close 只减不增），故满容时淘汰一个即可。
        // 用 Option::filter 承载满容判定，避免额外分支决策点。
        self.handles
            .iter()
            .min_by_key(|(_, entry)| entry.last_used_seq)
            .map(|(id, _)| *id)
            .filter(|_| self.handles.len() >= self.max_handles)
            .inspect(|id| {
                self.handles.remove(id);
            });

        let handle = self.next_id.fetch_add(1, Ordering::Relaxed);
        let seq = self.alloc_seq();
        self.handles.insert(
            handle,
            FileHandleEntry {
                path: target.clone(),
                opened_at_ms: now,
                last_used_ms: now,
                created_seq: seq,
                last_used_seq: seq,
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
        let stored_path = self
            .handles
            .get_mut(&handle)
            .ok_or(FileHandleError::NotFound(
                "文件句柄不存在或已过期，请重新调用 platform.file.open".into(),
            ))?
            .path
            .clone();

        // 防 TOCTOU：open 后路径可能被替换成指向允许根之外的符号链接，每次读取重验。
        let current = std::fs::canonicalize(&stored_path).map_err(|e| {
            Self::classify_io(
                e,
                &format!("句柄对应文件已不存在或无权访问：{}", stored_path.display()),
            )
        })?;
        let normalized_roots: Vec<PathBuf> =
            roots.iter().map(|r| Self::normalize_root(r)).collect();
        self.authorize(&current, &normalized_roots)?;

        // 授权通过后再刷新：TTL 时间戳（last_used_ms）+ LRU 单调序号（last_used_seq）
        // 与规范化路径。序号每次成功 read 都递增，保证最近读过的句柄在 LRU 排序中最新。
        let seq = self.alloc_seq();
        self.handles.get_mut(&handle).map(|entry| {
            entry.last_used_ms = now;
            entry.last_used_seq = seq;
            entry.path = current.clone();
        });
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
        let (handle, canonical) = table
            .open(inside.to_str().unwrap(), &[root.clone()])
            .unwrap();
        assert!(handle > 0);
        assert_eq!(canonical, fs::canonicalize(&inside).unwrap());

        // 对话框授权集合：root 之外的文件经 grant 后可 open。
        let outside_dir = temp_dir("grant");
        let picked = write_file(&outside_dir, "picked.txt", b"picked");
        table.grant(picked.to_str().unwrap());
        let (h2, _) = table
            .open(picked.to_str().unwrap(), &[root.clone()])
            .unwrap();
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
        let (handle, _) = table
            .open(inside.to_str().unwrap(), &[root.clone()])
            .unwrap();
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
        let (handle, _) = table
            .open(inside.to_str().unwrap(), &[root.clone()])
            .unwrap();
        assert!(table.close(handle));
        let err = table.resolve_for_read(handle, &[root.clone()]).unwrap_err();
        assert_eq!(err.code(), "NOT_FOUND");
        assert!(!table.close(handle));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lru_eviction_uses_monotonic_seq_not_clock() {
        // 回归 CI：旧实现按 last_used_ms 排序，连续 open 落在同一毫秒时时间戳并列，
        // 淘汰对象不确定（本地快/慢恰好不撞，CI 真挂）。改为 last_used_seq 单调序号后，
        // 排序唯一、与时钟精度完全解耦；TTL 时间戳只负责过期判断。
        let root = temp_dir("lru-seq");
        let mut table = FileHandleTable::new_with(3, FILE_HANDLE_TTL_MS);
        let f1 = write_file(&root, "f1.txt", b"1");
        let f2 = write_file(&root, "f2.txt", b"2");
        let f3 = write_file(&root, "f3.txt", b"3");
        let f4 = write_file(&root, "f4.txt", b"4");
        let roots = vec![root.clone()];

        let (h1, _) = table.open(f1.to_str().unwrap(), &roots).unwrap();
        let (h2, _) = table.open(f2.to_str().unwrap(), &roots).unwrap();
        let (h3, _) = table.open(f3.to_str().unwrap(), &roots).unwrap();

        // 读 h1：其 last_used_seq 被刷新为最新序号（即使三次 open 落在同一毫秒）。
        table.resolve_for_read(h1, &roots).unwrap();
        assert!(
            table.handles[&h1].last_used_seq > table.handles[&h2].last_used_seq,
            "读过的 h1 序号必须大于未读的 h2"
        );
        assert!(
            table.handles[&h1].last_used_seq > table.handles[&h3].last_used_seq,
            "读过的 h1 序号必须大于未读的 h3"
        );

        // 容量 3：open h4 触发淘汰，最久未用 = h2（seq 最小），而不是刚读过的 h1。
        let (h4, _) = table.open(f4.to_str().unwrap(), &roots).unwrap();
        assert_eq!(table.handle_count(), 3);
        assert!(
            table.resolve_for_read(h2, &roots).is_err(),
            "h2 应按 seq LRU 被淘汰"
        );
        assert!(
            table.resolve_for_read(h1, &roots).is_ok(),
            "刚读过的 h1 不应被淘汰"
        );
        assert!(
            table.resolve_for_read(h3, &roots).is_ok(),
            "h3 比 h2 新，应保留"
        );
        assert!(
            table.resolve_for_read(h4, &roots).is_ok(),
            "新打开的 h4 应保留"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn concurrent_open_read_close_is_safe_and_no_leak() {
        // 4 线程并发 open/read/close：Mutex 串行化下不得 panic、不得丢句柄；
        // 全部 close 后表必须为空（无泄漏）。TTL 用默认 30min，活跃句柄不会过期，
        // LRU 由单调 seq 排序，不存在时钟并列误淘汰。
        use std::sync::{Arc, Mutex};
        let root = temp_dir("concurrent");
        let mut files = Vec::new();
        for i in 0..12 {
            files.push(write_file(
                &root,
                &format!("f{i}.bin"),
                format!("data-{i}").as_bytes(),
            ));
        }
        let table = Arc::new(Mutex::new(FileHandleTable::new_with(
            64,
            FILE_HANDLE_TTL_MS,
        )));
        let roots = Arc::new(vec![root.clone()]);

        let mut workers = Vec::new();
        for thread_id in 0..4 {
            let table = table.clone();
            let roots = roots.clone();
            let files = files.clone();
            workers.push(std::thread::spawn(move || {
                for iter in 0..25 {
                    let idx = (thread_id * 7 + iter) % files.len();
                    let path = files[idx].to_str().unwrap().to_string();
                    let handle = {
                        let mut guard = table.lock().unwrap();
                        guard
                            .open(&path, roots.as_slice())
                            .expect("并发 open 不应失败")
                    };
                    // 容量 64、每线程串行 open→read→close，活跃句柄远低于上限，必须可读。
                    {
                        let mut guard = table.lock().unwrap();
                        guard
                            .resolve_for_read(handle.0, roots.as_slice())
                            .expect("并发 read 不应失败或被误淘汰");
                    }
                    let mut guard = table.lock().unwrap();
                    assert!(guard.close(handle.0), "close 存活句柄应返回 true");
                }
            }));
        }
        for worker in workers {
            worker.join().expect("并发线程不得 panic");
        }
        let guard = table.lock().unwrap();
        assert_eq!(guard.handle_count(), 0, "所有句柄都应被 close，无泄漏");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_file_open_returns_not_found_not_io_impl() {
        let root = temp_dir("missing");
        let mut table = FileHandleTable::new();
        let missing = root.join("nope.txt");
        let err = table
            .open(missing.to_str().unwrap(), &[root.clone()])
            .unwrap_err();
        assert_eq!(err.code(), "NOT_FOUND");

        let _ = fs::remove_dir_all(&root);
    }
}
