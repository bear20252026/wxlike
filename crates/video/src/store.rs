//! 内容寻址的视频对象存储：磁盘布局、元数据/分片/缩略图读取与懒建 video.db。

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use sha2::Digest as _;
use tokio::sync::Mutex;

use super::media::VideoMeta;
use crate::db;
use crate::policy;
use crate::stats;

/// On-disk layout, one directory per video (content-addressed):
/// `{root}/{video_id}/source` · `hls/playlist.m3u8` · `hls/seg_NNN.ts` ·
/// `thumb.png` · `meta.json`. A rename-into-place after a full temp
/// transcode keeps partial jobs invisible.
///
/// Zone E adds two siblings: `{root}/video.db`（播放统计 + 转码作业，见 `db` 模块）
/// 与 `{root}/live/{channel}/`（直播窗口，见 `live` 模块；channel 是公开频道 id，
/// 私有 stream_key 只经 `x-wxlike-stream-key` 请求头传递）。对象目录本身仍然
/// 只在转码完整成功后出现，所以老代码的"目录存在=可播"这条不变式没被改动。
#[derive(Clone)]
pub struct VideoStore {
    inner: Arc<Inner>,
}

struct Inner {
    root: PathBuf,
    /// 懒建：只有第一个统计/作业请求才会打开 `video.db`。
    /// 纯 VOD 部署（不碰 E1/E3 的接口）因此依旧一个文件都不多建。
    db: Mutex<Option<Arc<db::VideoDb>>>,
    /// 控制面准入（认证、配额、回调目标）。见 `policy` 模块与 issue #7/#8。
    policy: Arc<policy::VideoPolicy>,
    /// 匿名观看上报的准入（M-13）：令牌桶 + 每视频事件上限 + 保留期。
    watch: stats::WatchLimiter,
    /// #684 3B-3c：PG 原生仓储。`None`（默认）= 节点本地 SQLite `video.db` 路径，
    /// 既有同步实现零回归；`Some` 时 server 组合根已按 PG 后端注入 async 仓储。
    pg: Option<crate::pg::PgVideo>,
}

impl VideoStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let inner = Inner {
            root: root.into(),
            db: Mutex::new(None),
            // 默认**关死**控制面：没有认证器就不接受上传/建作业/重试。
            // 装配层（server）必须显式装上认证器——忘了装是"不能用"，
            // 不是"谁都能用"。
            policy: Arc::new(policy::VideoPolicy::default()),
            watch: stats::WatchLimiter::default(),
            pg: None,
        };
        Self {
            inner: Arc::new(inner),
        }
    }

    /// 装上控制面策略（认证器、配额、回调目标）。
    pub fn with_policy(mut self, policy: policy::VideoPolicy) -> Self {
        self.inner = Arc::new(Inner {
            root: self.inner.root.clone(),
            db: Mutex::new(None),
            policy: Arc::new(policy),
            watch: stats::WatchLimiter::default(),
            pg: self.inner.pg.clone(),
        });
        self
    }

    /// 装上原生 async PG 仓储（#684 3B-3c）。默认不装 = SQLite 路径，零回归。
    pub fn with_pg(mut self, pg: crate::pg::PgVideo) -> Self {
        self.inner = Arc::new(Inner {
            root: self.inner.root.clone(),
            db: Mutex::new(None),
            policy: Arc::clone(&self.inner.policy),
            watch: stats::WatchLimiter::default(),
            pg: Some(pg),
        });
        self
    }

    /// PG 后端仓储句柄；`None` 表示当前走节点本地 SQLite。
    pub fn pg(&self) -> Option<&crate::pg::PgVideo> {
        self.inner.pg.as_ref()
    }

    pub fn policy(&self) -> &policy::VideoPolicy {
        &self.inner.policy
    }

    /// 观看上报的限流器（`stats` 用；测试也可以据此设小上限）。
    pub(crate) fn watch_limiter(&self) -> &stats::WatchLimiter {
        &self.inner.watch
    }

    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    /// 播放统计与转码作业共用的库（`{root}/video.db`）。懒初始化：第一个
    /// 统计/作业请求才开库；先查一次（无锁快路径），开库期间不持锁，
    /// 落库时再拿锁，避免守卫跨 await。
    pub(crate) async fn db(&self) -> anyhow::Result<Arc<db::VideoDb>> {
        if let Some(db) = self.inner.db.lock().await.as_ref() {
            return Ok(Arc::clone(db));
        }
        std::fs::create_dir_all(self.root())
            .with_context(|| format!("create video root {}", self.root().display()))?;
        let opened = Arc::new(db::VideoDb::open(&self.root().join("video.db")).await?);
        let mut guard = self.inner.db.lock().await;
        if guard.is_none() {
            *guard = Some(Arc::clone(&opened));
        }
        Ok(opened)
    }

    /// 内容寻址 id：源字节的 SHA-256。`video_id` 与 `job_id` 是同一个值——
    /// 幂等性就从这里来。
    pub fn content_id(&self, bytes: &[u8]) -> String {
        hex::encode(sha2::Sha256::digest(bytes))
    }

    /// 流式哈希一个源文件：只按 64 KiB 块读，不把文件读进内存。
    pub(crate) fn hash_file(&self, path: &Path) -> anyhow::Result<(String, u64)> {
        let mut file = std::fs::File::open(path)
            .with_context(|| format!("open ingest source {}", path.display()))?;
        let mut hasher = sha2::Sha256::new();
        let mut size = 0u64;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = file
                .read(&mut buf)
                .with_context(|| format!("read ingest source {}", path.display()))?;
            if n == 0 {
                break;
            }
            size = size.saturating_add(n as u64);
            hasher.update(&buf[..n]);
        }
        Ok((hex::encode(hasher.finalize()), size))
    }

    pub(super) fn dir(&self, video_id: &str) -> PathBuf {
        self.root().join(video_id)
    }

    pub fn contains(&self, video_id: &str) -> bool {
        self.dir(video_id).join("meta.json").is_file()
    }

    pub fn meta(&self, video_id: &str) -> anyhow::Result<VideoMeta> {
        let bytes = std::fs::read(self.dir(video_id).join("meta.json"))
            .with_context(|| format!("read meta for {video_id}"))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// master playlist（`hls/playlist.m3u8`，与 `hls/master.m3u8` 同内容）。
    /// 单档时代的老对象也满足这个约定：文件里直接是分片列表。
    pub fn playlist(&self, video_id: &str) -> anyhow::Result<Vec<u8>> {
        std::fs::read(self.dir(video_id).join("hls").join("playlist.m3u8"))
            .with_context(|| format!("read playlist for {video_id}"))
    }

    /// 某个档位的播放列表（`hls/{height}/playlist.m3u8`）。
    pub fn rendition_playlist(&self, video_id: &str, height: u32) -> anyhow::Result<Vec<u8>> {
        std::fs::read(
            self.dir(video_id)
                .join("hls")
                .join(height.to_string())
                .join("playlist.m3u8"),
        )
        .with_context(|| format!("read {height}p playlist for {video_id}"))
    }

    /// One HLS segment. `name` was validated by the caller; it may be
    /// `seg_000.ts`（单档老对象）或 `720/seg_000.ts`（多档）。
    pub fn segment(&self, video_id: &str, name: &str) -> anyhow::Result<Vec<u8>> {
        let rel = match name.split_once('/') {
            Some((dir, file)) => {
                anyhow::ensure!(
                    !dir.is_empty() && dir.chars().all(|c| c.is_ascii_digit()),
                    "rendition directory must be numeric"
                );
                PathBuf::from(dir).join(file)
            }
            None => PathBuf::from(name),
        };
        std::fs::read(self.dir(video_id).join("hls").join(rel))
            .with_context(|| format!("read segment {name} for {video_id}"))
    }

    pub fn thumb(&self, video_id: &str) -> anyhow::Result<Vec<u8>> {
        std::fs::read(self.dir(video_id).join("thumb.png"))
            .with_context(|| format!("read thumb for {video_id}"))
    }

    /// The video directory itself (used for artifacts that have no dedicated
    /// reader yet — `play.mp4`); the caller has already validated the id.
    pub fn dir_public(&self, video_id: &str) -> PathBuf {
        self.dir(video_id)
    }
}
