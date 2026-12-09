// send_dedupe_store.inc — messaging.send 客户端幂等的跨进程 / 重启持久层。
//
// 由 support.inc 在 support_state.inc 之后 include：CoreState 的内存去重表
// （SendDedupeCache）是同进程快路径 + Condvar 合并；本文件负责把"已成功结果"
// 与"跨进程进行中占位（marker）"落到应用数据目录，使重启与同机多进程仍然只发一次。
//
// 落盘格式（send_dedupe.json，JSON）：
//   { "version": 1,
//     "records": [ {conv_id, token, value, state, msg_id, at_ms, last_used_ms} ],
//     "markers": [ {conv_id, token, started_at_ms, pid} ] }
// - records 只存成功态（SERVER_ACCEPTED / LOCAL_QUEUED）；Err 与未知形状不写。
// - markers 是跨进程"首个发送者在途"的租约占位，不存结果；崩溃残留靠租约超时接管。
//
// 锁机制：
// - send_dedupe.write.lock 是独立锁文件，所有读-改-写事务都先取 std::fs::File
//   的排他咨询锁（flock / LockFileEx，1.97 稳定）；临界区内只做文件读写，**不跨
//   网络发送**，因此持有者崩溃/被 kill 时 OS 自动释放锁，不会死锁。
// - 数据文件用"同目录临时文件 + rename"原子替换，崩溃时要么旧文件要么新文件，
//   不会出现半截 JSON；锁文件本身永不替换（锁绑定 inode/句柄）。
//
// 边界（详见 docs/desktop-messaging-idempotency.md）：本层只保证"同一台机器、
// 同一数据目录、同一 (conv_id, token)"的客户端侧去重；服务端自身幂等、不同 token、
// 跨设备 / 跨数据目录重复发送均不由本实现保证。

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 去重结果数据文件名（位于应用数据目录；WXLIKE_DATA_DIR 可覆盖，见 install 函数）。
const SEND_DEDUPE_FILE_NAME: &str = "send_dedupe.json";
/// 跨进程写事务锁文件名（独立于数据文件，避免原子 rename 换 inode 导致锁失效）。
const SEND_DEDUPE_LOCK_FILE_NAME: &str = "send_dedupe.write.lock";
/// 落盘格式版本；未来不兼容变更时升级并在 read_locked 里迁移。
const SEND_DEDUPE_STORE_VERSION: u32 = 1;
/// 跨进程在途 marker 的租约（毫秒）：超过它认为持有者已崩溃/卡死，后来者可接管。
/// 与同进程 Condvar 等待上限对齐（SEND_DEDUPE_WAIT_TIMEOUT_MS）。
const SEND_DEDUPE_MARKER_LEASE_MS: u64 = SEND_DEDUPE_WAIT_TIMEOUT_MS;

/// 一条已成功发送的持久化记录（value 为首次返回给前端的完整 JSON）。
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub(crate) struct SendDedupeRecord {
    pub(crate) conv_id: String,
    pub(crate) token: String,
    /// 首次发送的完整返回值（含 msg_id / state / client_msg_id），重发时原样返回。
    pub(crate) value: Value,
    /// 冗余状态字段，便于不解析 value 直接审计（SERVER_ACCEPTED / LOCAL_QUEUED）。
    pub(crate) state: String,
    /// 冗余 msg_id（LOCAL_QUEUED 可能为 None）。
    pub(crate) msg_id: Option<String>,
    /// 首次完成时间（毫秒），TTL 判定基准。
    pub(crate) at_ms: u64,
    /// 最近取用时间（毫秒），CAP LRU 淘汰基准。
    pub(crate) last_used_ms: u64,
}

/// 跨进程"发送进行中"占位（租约）。
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub(crate) struct SendDedupeMarker {
    pub(crate) conv_id: String,
    pub(crate) token: String,
    pub(crate) started_at_ms: u64,
    pub(crate) pid: u32,
}

/// 磁盘文件根结构。
#[derive(serde::Serialize, serde::Deserialize, Default, Debug)]
struct SendDedupeFile {
    version: u32,
    records: Vec<SendDedupeRecord>,
    markers: Vec<SendDedupeMarker>,
}

/// 磁盘 claim 的裁决结果（与内存 SendDedupeBegin 对应，但只描述磁盘事务）。
#[derive(Debug)]
pub(crate) enum SendDedupeClaim {
    /// 本实例成为发送者：已写入 marker，发送结束必须 complete/abort。
    Leader,
    /// 同 key 已有新鲜 marker（另一进程在途）：调用方应等待 poll。
    InFlight,
    /// 命中新鲜已完成记录：直接返回首次结果。
    Cached(Value),
}

/// 文件锁守卫：drop 时释放 OS 咨询锁（显式 unlock 失败也忽略，fd 关闭同样释放）。
struct SendDedupeFileLock {
    file: File,
}

impl Drop for SendDedupeFileLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// 跨进程持久化去重表。无状态句柄：所有状态都在磁盘文件里，多个实例可指向同一目录。
pub(crate) struct SendDedupeStore {
    data_path: PathBuf,
    lock_path: PathBuf,
}

impl SendDedupeStore {
    /// 在 `dir` 下创建/打开去重文件与锁文件；目录不存在则创建。
    pub(crate) fn new(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self {
            data_path: dir.join(SEND_DEDUPE_FILE_NAME),
            lock_path: dir.join(SEND_DEDUPE_LOCK_FILE_NAME),
        })
    }

    /// 阻塞式获取跨进程排他锁。临界区内只做文件读写；持有者崩溃时 OS 自动释放。
    fn lock(&self) -> std::io::Result<SendDedupeFileLock> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&self.lock_path)?;
        file.lock()?;
        Ok(SendDedupeFileLock { file })
    }

    /// 非阻塞尝试加锁（单测验证跨实例互斥用；生产路径用阻塞 [`Self::lock`]）。
    #[cfg(test)]
    pub(crate) fn try_lock(&self) -> std::io::Result<SendDedupeFileLock> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&self.lock_path)?;
        file.try_lock()?;
        Ok(SendDedupeFileLock { file })
    }

    /// 读数据文件；缺失/空文件按空表处理；JSON 损坏时备份旧文件并按空表启动
    /// （去重缓存丢失最坏后果是可能重发，绝不阻断发送；损坏文件保留供排查）。
    fn read_locked(&self) -> SendDedupeFile {
        let Ok(bytes) = std::fs::read(&self.data_path) else {
            return SendDedupeFile::default();
        };
        if bytes.is_empty() {
            return SendDedupeFile::default();
        }
        match serde_json::from_slice::<SendDedupeFile>(&bytes) {
            Ok(mut file) => {
                file.version = SEND_DEDUPE_STORE_VERSION;
                file
            }
            Err(e) => {
                eprintln!("[send-dedupe] 落盘文件损坏，按空表启动（旧文件备份为 .corrupt）：{e}");
                let _ = std::fs::rename(
                    &self.data_path,
                    self.data_path.with_extension("json.corrupt"),
                );
                SendDedupeFile::default()
            }
        }
    }

    /// 原子写：同目录临时文件 → fsync → rename；rename 后 best-effort fsync 目录。
    fn write_locked(&self, file: &SendDedupeFile) -> std::io::Result<()> {
        let tmp = self.data_path.with_file_name(format!(
            ".{SEND_DEDUPE_FILE_NAME}.tmp-{}",
            std::process::id()
        ));
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)?;
        let bytes = serde_json::to_vec(file)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, &self.data_path)?;
        #[cfg(unix)]
        if let Ok(dir) = std::fs::File::open(
            self.data_path.parent().unwrap_or_else(|| Path::new(".")),
        ) {
            let _ = dir.sync_all();
        }
        Ok(())
    }

    /// 清除过期 records（TTL 10min）；返回是否有删除。marker 不按 TTL 清，
    /// 其租约在 [`Self::claim`] 里按 started_at 判定。
    fn purge_expired(file: &mut SendDedupeFile, now_ms: u64) -> bool {
        let before = file.records.len();
        file.records
            .retain(|r| now_ms.saturating_sub(r.at_ms) <= SEND_DEDUPE_TTL_MS);
        before != file.records.len()
    }

    /// 发送前的跨进程裁决（短事务）：
    /// 新鲜 Done → Cached（顺带刷新 last_used）；新鲜 marker → InFlight；
    /// 过期 marker 或无占位 → 写新 marker 并 Leader。
    pub(crate) fn claim(
        &self,
        key: &SendDedupeKey,
        now_ms: u64,
    ) -> std::io::Result<SendDedupeClaim> {
        let _g = self.lock()?;
        let mut file = self.read_locked();
        Self::purge_expired(&mut file, now_ms);

        if let Some(record) = file
            .records
            .iter_mut()
            .find(|r| r.conv_id == key.0 && r.token == key.1)
        {
            // 能走到这里说明未被 purge（新鲜）；刷新 LRU 时间并回写。
            record.last_used_ms = now_ms;
            let value = record.value.clone();
            self.write_locked(&file)?;
            return Ok(SendDedupeClaim::Cached(value));
        }

        if let Some(marker) = file
            .markers
            .iter()
            .find(|m| m.conv_id == key.0 && m.token == key.1)
        {
            let age = now_ms.saturating_sub(marker.started_at_ms);
            if age <= SEND_DEDUPE_MARKER_LEASE_MS {
                return Ok(SendDedupeClaim::InFlight);
            }
            // 租约过期：持有者崩溃/卡死，接管该 key。
            file.markers
                .retain(|m| !(m.conv_id == key.0 && m.token == key.1));
        }

        file.markers.push(SendDedupeMarker {
            conv_id: key.0.clone(),
            token: key.1.clone(),
            started_at_ms: now_ms,
            pid: std::process::id(),
        });
        self.write_locked(&file)?;
        Ok(SendDedupeClaim::Leader)
    }

    /// 等待方轮询（短事务）：新鲜 Done → Some(value)；marker 在途或无占位 → None。
    /// 调用方负责按 120s 上限重试；marker 过期后的接管由 claim 完成。
    pub(crate) fn poll(
        &self,
        key: &SendDedupeKey,
        now_ms: u64,
    ) -> std::io::Result<Option<Value>> {
        let _g = self.lock()?;
        let file = self.read_locked();
        if let Some(record) = file
            .records
            .iter()
            .find(|r| r.conv_id == key.0 && r.token == key.1)
        {
            if now_ms.saturating_sub(record.at_ms) <= SEND_DEDUPE_TTL_MS {
                return Ok(Some(record.value.clone()));
            }
        }
        Ok(None)
    }

    /// 发送成功后落盘：删 marker、upsert record、清过期、按 CAP 淘汰最旧 LRU。
    pub(crate) fn complete(
        &self,
        key: &SendDedupeKey,
        value: &Value,
        now_ms: u64,
    ) -> std::io::Result<()> {
        let _g = self.lock()?;
        let mut file = self.read_locked();
        file.markers
            .retain(|m| !(m.conv_id == key.0 && m.token == key.1));
        file.records
            .retain(|r| !(r.conv_id == key.0 && r.token == key.1));

        let state = value["state"].as_str().unwrap_or_default().to_string();
        let msg_id = value["msg_id"].as_str().map(str::to_string);
        file.records.push(SendDedupeRecord {
            conv_id: key.0.clone(),
            token: key.1.clone(),
            value: value.clone(),
            state,
            msg_id,
            at_ms: now_ms,
            last_used_ms: now_ms,
        });

        Self::purge_expired(&mut file, now_ms);
        while file.records.len() > SEND_DEDUPE_CAP {
            // 全部是成功态 record；淘汰 last_used_ms 最小者。
            let oldest = file
                .records
                .iter()
                .min_by_key(|r| r.last_used_ms)
                .map(|r| (r.conv_id.clone(), r.token.clone()));
            match oldest {
                Some((conv_id, token)) => file
                    .records
                    .retain(|r| !(r.conv_id == conv_id && r.token == token)),
                None => break,
            }
        }
        self.write_locked(&file)
    }

    /// 发送失败 / 未知形状：删除自己的 marker，**不写 record**（失败可重试）。
    pub(crate) fn abort(&self, key: &SendDedupeKey) -> std::io::Result<()> {
        let _g = self.lock()?;
        let mut file = self.read_locked();
        let before = file.markers.len();
        file.markers
            .retain(|m| !(m.conv_id == key.0 && m.token == key.1));
        if file.markers.len() != before {
            self.write_locked(&file)?;
        }
        Ok(())
    }
}

/// 生产装配：解析数据目录（`WXLIKE_DATA_DIR` 覆盖，与 support_session.inc 同源；
/// 否则用 tauri app_data_dir），创建 store 并挂到 CoreState。任何失败都降级为
/// 纯进程内去重（eprintln 记账），绝不阻断消息发送。
pub(crate) fn install_send_dedupe_store<R: tauri::Runtime>(app: &tauri::App<R>) {
    let dir = std::env::var("WXLIKE_DATA_DIR")
        .ok()
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| app.path().app_data_dir().ok());
    let Some(dir) = dir else {
        return;
    };
    match SendDedupeStore::new(&dir) {
        Ok(store) => {
            if let Some(core) = app.try_state::<CoreState>() {
                core.attach_send_dedupe_store(Arc::new(store));
                eprintln!(
                    "[send-dedupe] 跨进程/重启幂等持久化已启用：{}",
                    dir.display()
                );
            }
        }
        Err(e) => eprintln!("[send-dedupe] 持久化目录初始化失败，降级纯内存：{e}"),
    }
}
