//! Domain acceptance tests for G04. These use the real SQLite schema, the real
//! filesystem store and the real authorization rules; only the FFmpeg child and
//! the G02/G05 ports are replaced by deterministic fixtures.

use std::path::Path;

use std::sync::{Arc, Mutex};

use std::time::Duration;

use async_trait::async_trait;
use wxlike_media::backup;

use wxlike_media::backup::{
    ChatImportReport, ChatSnapshotMessage, ChatSnapshotPort, KeyEscrowPort,
};

use wxlike_media::files::{AttachmentKind, AttachmentManifest, FileSort};

use wxlike_media::platform;

use wxlike_media::platform::{
    PlatformBroker, PlatformKind, PlatformRequest, PlatformResult, SaveDestination,
};

use wxlike_media::processing::{FixtureRunner, ProbeInfo};

use wxlike_media::*;

struct Port {
    conversations: Vec<(String, String)>,
    groups: Vec<(String, String)>,
}

impl Default for Port {
    fn default() -> Self {
        Self {
            conversations: vec![("u2".into(), "c1".into()), ("u3".into(), "c1".into())],
            groups: vec![("u2".into(), "g1".into())],
        }
    }
}

#[async_trait]
impl AudiencePort for Port {
    async fn may_read_conversation(&self, user_id: &str, conv_id: &str) -> bool {
        self.conversations
            .iter()
            .any(|(user, conv)| user == user_id && conv == conv_id)
    }

    async fn may_read_group(&self, user_id: &str, group_id: &str) -> bool {
        self.groups
            .iter()
            .any(|(user, group)| user == user_id && group == group_id)
    }

    async fn visible_conversations(&self, user_id: &str) -> Vec<String> {
        self.conversations
            .iter()
            .filter(|(user, _)| user == user_id)
            .map(|(_, conv)| conv.clone())
            .collect()
    }

    async fn visible_groups(&self, user_id: &str) -> Vec<String> {
        self.groups
            .iter()
            .filter(|(user, _)| user == user_id)
            .map(|(_, group)| group.clone())
            .collect()
    }
}

async fn service_at(root: &Path) -> MediaService {
    MediaService::open(MediaConfig::new(root), None, Arc::new(Port::default()))
        .await
        .unwrap()
}

async fn chunked_service(root: &Path, chunk: u64) -> MediaService {
    let config = MediaConfig::new(root).with_limits(GIB, chunk);
    MediaService::open(config, None, Arc::new(Port::default()))
        .await
        .unwrap()
}

async fn upload(
    service: &MediaService,
    owner: &str,
    name: &str,
    mime: &str,
    purpose: Purpose,
    bytes: &[u8],
) -> CompletedUpload {
    let start = service
        .upload_start(
            owner,
            UploadStart {
                purpose,
                name: name.into(),
                size: bytes.len() as u64,
                mime: mime.into(),
                digest: ids::sha256_hex(bytes),
                duration_ms: None,
                waveform: None,
            },
        )
        .await
        .unwrap();
    // 秒传：同内容的对象已经就绪时 upload_start 就把会话落成 completed，
    // 不再有 open 会话可以接分片。
    if matches!(start.status, UploadStatus::Completed) {
        return service
            .upload_complete(owner, &start.upload_id, Some(&ids::sha256_hex(bytes)))
            .await
            .unwrap();
    }
    let step = start.chunk_size as usize;
    for (index, chunk) in bytes.chunks(step).enumerate() {
        service
            .upload_chunk(
                owner,
                &start.upload_id,
                (index * step) as u64,
                chunk,
                Some(&ids::sha256_hex(chunk)),
            )
            .await
            .unwrap();
    }
    service
        .upload_complete(owner, &start.upload_id, Some(&ids::sha256_hex(bytes)))
        .await
        .unwrap()
}

fn png_bytes() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend([b'x'; 64]);
    bytes
}

fn fixture_probe() -> ProbeInfo {
    ProbeInfo {
        duration_ms: 5_000,
        width: 640,
        height: 360,
        frames: 150,
        has_video: true,
        has_audio: true,
        format: "fixture".into(),
    }
}

struct ChatFixture {
    snapshot: Vec<ChatSnapshotMessage>,
    imported: Mutex<Vec<ChatSnapshotMessage>>,
    report: ChatImportReport,
    /// Fault injection for the G05 snapshot port: #122's rollback semantics
    /// can only be exercised against an import that really fails halfway —
    /// this is the vendor-fault fixture the card explicitly allows.
    fail: std::sync::atomic::AtomicBool,
    /// 聊天记录游标被交接的次数；落盘失败时必须仍是 0。
    import_calls: std::sync::atomic::AtomicUsize,
}

impl ChatFixture {
    fn new(snapshot: Vec<ChatSnapshotMessage>, report: ChatImportReport) -> Self {
        Self {
            snapshot,
            imported: Mutex::new(Vec::new()),
            report,
            fail: std::sync::atomic::AtomicBool::new(false),
            import_calls: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn calls(&self) -> usize {
        self.import_calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl ChatSnapshotPort for ChatFixture {
    fn snapshot(&self, _user_id: &str) -> Result<Vec<ChatSnapshotMessage>> {
        Ok(self.snapshot.clone())
    }

    fn import(
        &self,
        _user_id: &str,
        _device_id: &str,
        messages: &[ChatSnapshotMessage],
    ) -> Result<ChatImportReport> {
        self.import_calls
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(MediaError::Unsupported("snapshot port is down".into()));
        }
        *self.imported.lock().unwrap() = messages.to_vec();
        Ok(self.report.clone())
    }
}

/// 卡在聊天交接阶段的端口：用来证明 `chat_committing` 之后回滚会被拒绝。
struct BlockingChat {
    entered: Mutex<Option<std::sync::mpsc::Sender<()>>>,
    released: Mutex<bool>,
    wake: std::sync::Condvar,
}

impl BlockingChat {
    fn new() -> (Self, std::sync::mpsc::Receiver<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (
            Self {
                entered: Mutex::new(Some(tx)),
                released: Mutex::new(false),
                wake: std::sync::Condvar::new(),
            },
            rx,
        )
    }

    fn release(&self) {
        *self.released.lock().unwrap() = true;
        self.wake.notify_all();
    }
}

impl ChatSnapshotPort for BlockingChat {
    fn import(
        &self,
        _user_id: &str,
        _device_id: &str,
        _messages: &[ChatSnapshotMessage],
    ) -> Result<ChatImportReport> {
        if let Some(tx) = self.entered.lock().unwrap().take() {
            let _ = tx.send(());
        }
        let mut released = self.released.lock().unwrap();
        while !*released {
            released = self.wake.wait(released).unwrap();
        }
        Ok(ChatImportReport::default())
    }
}

struct KeyFixture {
    seen: Mutex<Vec<String>>,
}

impl KeyEscrowPort for KeyFixture {
    fn restore_from_reference(&self, _user_id: &str, _package: &Path, key_ref: &str) -> Result<()> {
        self.seen.lock().unwrap().push(key_ref.to_string());
        Ok(())
    }
}

fn chat_messages() -> Vec<ChatSnapshotMessage> {
    vec![
        ChatSnapshotMessage {
            message_id: "m-1".into(),
            conv_id: "c1".into(),
            seq: 41,
            sender: "u1".into(),
            sent_at_ms: 1,
            body_ref: "hello".into(),
        },
        ChatSnapshotMessage {
            message_id: "m-2".into(),
            conv_id: "c1".into(),
            seq: 42,
            sender: "u1".into(),
            sent_at_ms: 2,
            body_ref: "world".into(),
        },
    ]
}

/// 磁盘故障注入（#122「先落盘再切游标」的证伪面）：
/// `fail_put_at = N` 让第 N 次 `put_file` 失败；`land_then_error` 表示失败
/// 发生在字节已经写完并 rename 到位之后，即「落盘中途断电」那一格。
/// 其余方法一律原样委托，保证除注入点外行为不变。
#[derive(Default)]
struct Faults {
    puts: std::sync::atomic::AtomicUsize,
    fail_put_at: std::sync::atomic::AtomicUsize,
    land_then_error: std::sync::atomic::AtomicBool,
}

impl Faults {
    /// 让「下一次」`put_file` 失败（计数器已含此前的上传落盘）。
    fn fail_next_put(&self, land_then_error: bool) {
        let done = self.puts.load(std::sync::atomic::Ordering::SeqCst);
        self.fail_at(done + 1, land_then_error);
    }

    /// 让第 nth 次 `put_file` 失败（1 起）。
    fn fail_at(&self, nth: usize, land_then_error: bool) {
        self.fail_put_at
            .store(nth, std::sync::atomic::Ordering::SeqCst);
        self.land_then_error
            .store(land_then_error, std::sync::atomic::Ordering::SeqCst);
    }

    fn heal(&self) {
        self.fail_put_at
            .store(0, std::sync::atomic::Ordering::SeqCst);
    }
}

struct FaultStore {
    inner: LocalObjectStore,
    faults: Arc<Faults>,
}

#[async_trait]
impl ObjectStore for FaultStore {
    async fn put_file(&self, object_id: &str, source: &Path) -> Result<u64> {
        let nth = self
            .faults
            .puts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        if self
            .faults
            .fail_put_at
            .load(std::sync::atomic::Ordering::SeqCst)
            == nth
        {
            if self
                .faults
                .land_then_error
                .load(std::sync::atomic::Ordering::SeqCst)
            {
                // 字节真的落盘了，只是"落盘成功"这个回执没跑回来。
                self.inner.put_file(object_id, source).await?;
            }
            return Err(MediaError::Io(std::io::Error::other(
                "injected disk failure",
            )));
        }
        self.inner.put_file(object_id, source).await
    }

    async fn put_bytes(&self, object_id: &str, bytes: &[u8]) -> Result<u64> {
        self.inner.put_bytes(object_id, bytes).await
    }

    async fn open(&self, object_id: &str) -> Result<Option<std::fs::File>> {
        self.inner.open(object_id).await
    }

    async fn read_range(&self, object_id: &str, start: u64, len: usize) -> Result<Option<Vec<u8>>> {
        self.inner.read_range(object_id, start, len).await
    }

    async fn size(&self, object_id: &str) -> Result<Option<u64>> {
        self.inner.size(object_id).await
    }

    async fn delete(&self, object_id: &str) -> Result<bool> {
        self.inner.delete(object_id).await
    }

    fn upload_path(&self, upload_id: &str) -> std::path::PathBuf {
        self.inner.upload_path(upload_id)
    }

    fn work_path(&self, job_id: &str) -> std::path::PathBuf {
        self.inner.work_path(job_id)
    }

    fn cache_path(&self, key: &str) -> Result<std::path::PathBuf> {
        self.inner.cache_path(key)
    }

    fn cache_entry_path(
        &self,
        user_id: &str,
        object_id: &str,
        key: &str,
    ) -> Result<std::path::PathBuf> {
        self.inner.cache_entry_path(user_id, object_id, key)
    }
}

/// 在 `delete` 入口停住，用来把 GC 的“标记已删 -> 物理 unlink”窗口拉长，
/// 验证新的 upload 只能等待，不能在窗口里挂出一条指向缺失字节的文件行。
fn wait_gc_entered(flag: &(Mutex<bool>, std::sync::Condvar)) {
    let (lock, cv) = flag;
    let mut entered = lock.lock().unwrap_or_else(|error| error.into_inner());
    *entered = true;
    cv.notify_all();
}

fn wait_gc_release(flag: &(Mutex<bool>, std::sync::Condvar)) {
    let (lock, cv) = flag;
    let mut release = lock.lock().unwrap_or_else(|error| error.into_inner());
    while !*release {
        release = cv.wait(release).unwrap_or_else(|error| error.into_inner());
    }
}

struct GcBlockStore {
    inner: LocalObjectStore,
    entered: Arc<(Mutex<bool>, std::sync::Condvar)>,
    release: Arc<(Mutex<bool>, std::sync::Condvar)>,
}

#[async_trait]
impl ObjectStore for GcBlockStore {
    async fn put_file(&self, object_id: &str, source: &Path) -> Result<u64> {
        self.inner.put_file(object_id, source).await
    }
    async fn put_bytes(&self, object_id: &str, bytes: &[u8]) -> Result<u64> {
        self.inner.put_bytes(object_id, bytes).await
    }
    async fn open(&self, object_id: &str) -> Result<Option<std::fs::File>> {
        self.inner.open(object_id).await
    }
    async fn read_range(&self, object_id: &str, start: u64, len: usize) -> Result<Option<Vec<u8>>> {
        self.inner.read_range(object_id, start, len).await
    }
    async fn size(&self, object_id: &str) -> Result<Option<u64>> {
        self.inner.size(object_id).await
    }
    async fn delete(&self, object_id: &str) -> Result<bool> {
        wait_gc_entered(&self.entered);
        wait_gc_release(&self.release);
        self.inner.delete(object_id).await
    }
    fn upload_path(&self, upload_id: &str) -> std::path::PathBuf {
        self.inner.upload_path(upload_id)
    }
    fn work_path(&self, job_id: &str) -> std::path::PathBuf {
        self.inner.work_path(job_id)
    }
    fn cache_path(&self, key: &str) -> Result<std::path::PathBuf> {
        self.inner.cache_path(key)
    }

    fn cache_entry_path(
        &self,
        user_id: &str,
        object_id: &str,
        key: &str,
    ) -> Result<std::path::PathBuf> {
        self.inner.cache_entry_path(user_id, object_id, key)
    }
}

fn wait_for(flag: &Arc<(Mutex<bool>, std::sync::Condvar)>) {
    let (lock, cv) = &**flag;
    let mut ready = lock.lock().unwrap_or_else(|error| error.into_inner());
    while !*ready {
        ready = cv.wait(ready).unwrap_or_else(|error| error.into_inner());
    }
}

/// 盘上库 + 故障存储：游标是否前进必须由测试另开一条连接去查，
/// 不能只听被测代码自己报告。
async fn faulty_service_at(root: &Path, faults: Arc<Faults>) -> MediaService {
    let objects = root.join("objects");
    let store = Arc::new(FaultStore {
        inner: LocalObjectStore::new(&objects).unwrap(),
        faults,
    });
    let db = root.join("media.db");
    MediaService::open(
        MediaConfig::new(&objects),
        db.to_str(),
        Arc::new(Port::default()),
    )
    .await
    .unwrap()
    .with_store(store)
}

/// 恢复现场快照：对象目录里到底有哪些字节，加上四张账表的行数与逐条游标。
/// 「回到恢复前状态」只有能被这份快照判定才算数。
#[derive(Debug)]
struct Scene {
    blobs: Vec<(String, u64)>,
    objects: i64,
    live_refs: i64,
    files: i64,
    cursors: Vec<(i64, i64, String)>,
    state: String,
}

fn scene(root: &Path) -> Scene {
    let db = root.join("media.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.busy_timeout(Duration::from_secs(10)).unwrap();
    let base = root.join("objects");
    let mut blobs = Vec::new();
    if let Ok(shards) = std::fs::read_dir(&base) {
        for shard in shards.flatten() {
            let Ok(files) = std::fs::read_dir(shard.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().to_string();
                if name.len() == 64 && name.chars().all(|c| c.is_ascii_hexdigit()) {
                    let bytes = file.metadata().map(|meta| meta.len()).unwrap_or(0);
                    blobs.push((
                        format!("{}/{}", shard.file_name().to_string_lossy(), name),
                        bytes,
                    ));
                }
            }
        }
    }
    blobs.sort();
    let objects: i64 = conn
        .query_row("SELECT COUNT(*) FROM media_object", [], |row| row.get(0))
        .unwrap();
    let live_refs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM media_ref WHERE deleted_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let files: i64 = conn
        .query_row("SELECT COUNT(*) FROM media_file", [], |row| row.get(0))
        .unwrap();
    let cursors = {
        let mut stmt = conn
            .prepare(
                "SELECT entry_idx, imported, object_id FROM media_backup_entry ORDER BY entry_idx",
            )
            .unwrap();
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap();
        rows.collect::<std::result::Result<_, _>>().unwrap()
    };
    let state = conn
        .query_row(
            "SELECT state FROM media_backup ORDER BY created_at DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap_or_default();
    Scene {
        blobs,
        objects,
        live_refs,
        files,
        cursors,
        state,
    }
}

async fn two_entry_package(source_dir: &Path) -> (String, std::path::PathBuf, Vec<String>) {
    let source_chat = Arc::new(ChatFixture::new(
        chat_messages(),
        ChatImportReport::default(),
    ));
    let source = service_at(source_dir).await.with_chat_port(source_chat);
    let first = upload(
        &source,
        "u1",
        "a.bin",
        "application/octet-stream",
        Purpose::File,
        b"the first payload lands",
    )
    .await;
    let second = upload(
        &source,
        "u1",
        "b.bin",
        "application/octet-stream",
        Purpose::File,
        b"the second payload dies",
    )
    .await;
    let summary = source
        .export_backup("u1", "device-a", EncryptionMeta::plaintext())
        .await
        .unwrap();
    let package = source
        .backup_package("u1", &summary.backup_id)
        .await
        .unwrap();
    (
        summary.backup_id,
        package,
        vec![first.object_id, second.object_id],
    )
}

mod crash_recovery;
mod file_center;
mod import_rollback;
mod shares;
mod transcode_backup;
mod upload;
