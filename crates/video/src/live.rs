//! E2：直播 ingest 的**落盘面与授权面**。
//!
//! # 为什么这一层不碰 RTMP
//!
//! ADR-21 与 `docs/p5-report.md` 定的纪律是"不在进程内跑媒体服务器"。RTMP 的
//! 协议终止交给外部节点（Xiu，或一台跑 `ffmpeg` 的接入机），本模块只做它做完
//! 之后的三件事：
//!
//! 1. **凭据校验**：与 `crates/platform/src/domain/live.rs` 同一套自包含凭据
//!    `<exp_ms>.<hmac_sha256(secret, channel|stream_key|exp)>`，**不查库**。
//!    签名同时绑定路径里的公开 channel 与请求头里的私有 stream_key：A 频道签发的
//!    token 不能推到 B 频道（#669 HIGH #4）。接入节点可能
//!    在另一台机器上，让它依赖平台数据库等于把直播绑死在单点（这条纪律是
//!    p5-report 里写着的，本模块是它的第一次落地）。
//! 2. **滚动窗口 HLS 打包**：分片进来 → 落盘 → 重写 `index.m3u8`
//!    （`#EXT-X-MEDIA-SEQUENCE` + 只保留最近 N 片）。
//! 3. **目录约定打通**：产物落在 `{video_root}/live/{channel}/`，观众播放地址是
//!    `/live/{channel}/index.m3u8`——与平台 `live_state().hls_url` 生成的
//!    字符串**逐字节相同**。`channel` 是公开频道 id；私有推流密钥 `stream_key`
//!    只在推流/停播时经请求头 `x-wxlike-stream-key` 传递并用于 HMAC 校验，
//!    绝不进入观众 URL、清单或回执。
//!
//! # 单写者
//!
//! `window.json` 读—改—写由一把进程内互斥锁串行化。跨进程（两台接入机推同一个
//! key）不支持：直播推流本来就该是单源的，多个写者只会产出互相覆盖的清单。

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, PoisonError};

use anyhow::Context as _;
use axum::body::{Body, Bytes};
use axum::extract::{Path as AxumPath, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hmac::{Hmac, Mac as _};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use wxlike_api::{ApiError, ApiResult};

use crate::{timing::constant_time_eq, VideoState, VideoStore};

type HmacSha256 = Hmac<Sha256>;

/// 分片目标时长（与 VOD 的 `HLS_SECONDS` 同一个值，两处不一致会让播放器
/// 在直播/点播之间切一下就没法对齐缓冲）。
pub const LIVE_TARGET_MS: u64 = 4_000;
/// 播放窗口保留多少个分片（默认 12 片 ≈ 48 秒可回看）。
pub const LIVE_DEFAULT_WINDOW: usize = 12;
/// 窗口上限：再多就是在本地堆一个 DVR，那是另一件事。
pub const LIVE_MAX_WINDOW: usize = 120;
/// 推流凭据环境变量（与平台共用同一个 secret）。
pub const LIVE_SECRET_ENV: &str = "WXLIKE_LIVE_INGEST_SECRET";
/// 窗口大小环境变量。
pub const LIVE_WINDOW_ENV: &str = "WXLIKE_LIVE_WINDOW_SEGMENTS";
/// 推流凭据所在请求头。
pub const LIVE_TOKEN_HEADER: &str = "x-wxlike-live-token";
/// 推流端私有流密钥所在请求头。路由路径只用公开 channel id；stream_key 经此头
/// 传递，HMAC 凭据仍针对它校验。它绝不出现在观众可见的 URL/清单/回执里。
pub const LIVE_STREAM_KEY_HEADER: &str = "x-wxlike-stream-key";
/// 分片时长所在请求头（毫秒）。打包器不猜时长，猜错会让清单里的
/// `#EXT-X-TARGETDURATION` 与 `#EXTINF` 打架，播放器直接拒收。
pub const LIVE_SEGMENT_MS_HEADER: &str = "x-wxlike-segment-duration-ms";
/// 单个直播分片请求体的硬上限（字节）。HLS 分片通常数 MB；64 MiB 足以容纳
/// 高码率 4s 分片，又能挡住单请求把内存/磁盘吃光。鉴权通过后才按此限长读体。
pub const LIVE_SEGMENT_MAX_BYTES: usize = 64 * 1024 * 1024;
/// 覆盖 [`LIVE_SEGMENT_MAX_BYTES`] 的环境变量（正整数，字节）。运维调参或
/// 集成测试缩小阈值用；非法值显式告警并回退默认，不静默吞掉。
pub const LIVE_SEGMENT_MAX_BYTES_ENV: &str = "WXLIKE_LIVE_SEGMENT_MAX_BYTES";

/// 播放窗口里的一片。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LiveSegment {
    /// 相对 `live/{channel}/` 的文件名，如 `seg_000012.ts`
    pub name: String,
    /// 实测时长（来自接入节点的 ffprobe）
    pub duration_ms: u64,
    /// HLS 序号（`#EXT-X-MEDIA-SEQUENCE` 由窗口第一片给出）
    pub seq: u64,
}

/// 一路直播的窗口状态，落盘为 `window.json`。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct LiveWindow {
    /// 公开频道 id（也是落盘目录名与观众 URL 路径段）；不是私有推流密钥。
    pub channel: String,
    /// 清单里最多留几片
    pub window: usize,
    /// 下一片的序号
    pub next_seq: u64,
    pub segments: Vec<LiveSegment>,
    /// 收到 stop 后为真：清单追加 `#EXT-X-ENDLIST`，不再接受新分片
    pub ended: bool,
    /// 最近一片的文件名。重推同一片要挡住：清单里出现两条相同 `#EXTINF`
    /// 会让播放器把时长算错（实测 12 秒的片子被读成 16.5 秒）。
    #[serde(default)]
    pub last_name: Option<String>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

impl LiveWindow {
    /// 新建一路直播的窗口（`window` 会被夹到 1..=`LIVE_MAX_WINDOW`）。
    pub fn new(channel: &str, window: usize, now_ms: i64) -> Self {
        Self {
            channel: channel.to_string(),
            window: window.clamp(1, LIVE_MAX_WINDOW),
            next_seq: 0,
            segments: Vec::new(),
            ended: false,
            last_name: None,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        }
    }

    /// 落盘前的纯校验：已结束 / 时长非法 / 重复分片名。**不修改 `self`**，
    /// 供存储层在锁内"先校验、后写盘"（issue #669 MEDIUM #15）；[`Self::append`]
    /// 通过后才真正变更窗口。
    pub fn check_appendable(&self, name: &str, duration_ms: u64) -> anyhow::Result<()> {
        anyhow::ensure!(
            !self.ended,
            "live window for {} already ended",
            self.channel
        );
        anyhow::ensure!(duration_ms > 0, "segment duration must be positive");
        anyhow::ensure!(
            !self.contains_name(name),
            "segment {name} was already packed into this session"
        );
        Ok(())
    }

    /// 追加一片并裁窗口。已结束的窗口拒绝追加（`Err`）——推流端还在发而平台
    /// 已停播，这是要人看的问题，不能默默丢掉。
    pub fn append(&mut self, name: &str, duration_ms: u64, now_ms: i64) -> anyhow::Result<()> {
        self.check_appendable(name, duration_ms)?;
        self.segments.push(LiveSegment {
            name: name.to_string(),
            duration_ms,
            seq: self.next_seq,
        });
        self.next_seq += 1;
        while self.segments.len() > self.window {
            self.segments.remove(0);
        }
        self.updated_at_ms = now_ms;
        self.last_name = Some(name.to_string());
        Ok(())
    }

    /// 这个名字是否还在记忆里（窗口内、或紧邻窗口的上一片）。
    ///
    /// 记忆只有窗口这么大：比窗口更早的旧名字重推会被当成"新的一片"赋新序号。
    /// 要防接入节点重放历史，正确做法是停播后换新流密钥，而不是让打包器无界
    /// 地记住所有见过的文件名。
    pub fn contains_name(&self, name: &str) -> bool {
        self.last_name.as_deref() == Some(name) || self.segments.iter().any(|s| s.name == name)
    }

    /// 停播：清单收尾，保留窗口内最后几片（回放尾巴）。
    pub fn end(&mut self, now_ms: i64) {
        self.ended = true;
        self.updated_at_ms = now_ms;
    }
}

/// 生成滚动窗口清单（`#EXTM3U`）。
///
/// 纯函数，不需要 ffmpeg：`TARGETDURATION` 取窗口内最长片（RFC 8216 要求它
/// ≥ 所有 `#EXTINF`），`MEDIA-SEQUENCE` 取窗口第一片的序号——播放器靠这两个
/// 字段判断"老片可以扔了"。
pub fn live_playlist(segments: &[LiveSegment], ended: bool) -> String {
    let mut out = String::from("#EXTM3U\n#EXT-X-VERSION:3\n");
    if segments.is_empty() {
        // 空窗口也要是一份**合法**清单：播放器轮询时会拿到它。
        // `#EXT-X-TARGETDURATION` 给个保守值，不能省略（省略=不合规）。
        out.push_str(&format!(
            "#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:0\n",
            LIVE_TARGET_MS.div_ceil(1000)
        ));
        if ended {
            out.push_str("#EXT-X-ENDLIST\n");
        }
        return out;
    }
    let target_ms = segments
        .iter()
        .map(|s| s.duration_ms)
        .max()
        .unwrap_or(LIVE_TARGET_MS)
        .max(1);
    out.push_str(&format!(
        "#EXT-X-TARGETDURATION:{}\n#EXT-X-MEDIA-SEQUENCE:{}\n",
        target_ms.div_ceil(1000),
        segments[0].seq
    ));
    for seg in segments {
        out.push_str(&format!(
            "#EXTINF:{:.3},\n{}\n",
            seg.duration_ms as f64 / 1000.0,
            seg.name
        ));
    }
    if ended {
        out.push_str("#EXT-X-ENDLIST\n");
    }
    out
}

/// 一份 `window.json` → 清单文本。
pub fn playlist_of(window: &LiveWindow) -> String {
    live_playlist(&window.segments, window.ended)
}

// ---------------------------------------------------------------------------
// 推流凭据
// ---------------------------------------------------------------------------

/// 与平台同形的签名：`hmac_sha256(secret, "{channel}|{stream_key}|{exp_ms}")`。
/// channel 是路径里的公开频道 id，纳入签名以绑定频道，防止跨频道复用凭据。
pub fn sign_ingest(secret: &str, channel: &str, stream_key: &str, exp_ms: u64) -> String {
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        // HMAC 接受任意长度密钥；不可达错误按空签名 fail-closed。
        return String::new();
    };
    mac.update(channel.as_bytes());
    mac.update(b"|");
    mac.update(stream_key.as_bytes());
    mac.update(b"|");
    mac.update(exp_ms.to_string().as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// 自包含凭据 `<exp_ms>.<sig>`（接入节点自己签，用于测试与本地起流）。
pub fn ingest_token(secret: &str, channel: &str, stream_key: &str, exp_ms: u64) -> String {
    format!(
        "{exp_ms}.{}",
        sign_ingest(secret, channel, stream_key, exp_ms)
    )
}

/// 校验凭据：签名（绑定 channel+stream_key）+ 有效期。**不查库**（见模块头）。
///
/// 会话是否还在播由平台侧的 `verify_ingest` 管；接入节点只关心"这把 channel+key
/// 配这个过期时间是不是平台签发的"。`channel` 必须与请求路径段一致，否则签名不符。
pub fn verify_ingest_token(
    secret: &str,
    channel: &str,
    stream_key: &str,
    token: &str,
    now_ms: u64,
) -> anyhow::Result<()> {
    let (exp_s, sig) = token
        .split_once('.')
        .context("ingest token must be `<exp_ms>.<hmac>`")?;
    let exp: u64 = exp_s
        .trim()
        .parse()
        .context("ingest token expiry is not a number")?;
    anyhow::ensure!(now_ms <= exp, "ingest token expired at {exp}");
    let expected = sign_ingest(secret, channel, stream_key, exp);
    anyhow::ensure!(
        constant_time_eq(sig.as_bytes(), expected.as_bytes()),
        "ingest token signature mismatch"
    );
    Ok(())
}

/// 平台读同一个环境变量（`server/src/lib.rs` 把它塞进 `PlatformOptions`）。
/// 没配就是**拒绝一切推流**——不提供 dev 默认密钥，`docs/audit-report.md` 已经
/// 点过一次这个名。
pub fn ingest_secret_from_env() -> Option<String> {
    std::env::var(LIVE_SECRET_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 窗口大小配置（env，非法值报错而不是悄悄用默认值）。
fn window_from_env() -> anyhow::Result<usize> {
    match std::env::var(LIVE_WINDOW_ENV) {
        Ok(raw) => {
            let value: usize = raw
                .trim()
                .parse()
                .with_context(|| format!("{LIVE_WINDOW_ENV} is not a number: {raw:?}"))?;
            anyhow::ensure!(
                (1..=LIVE_MAX_WINDOW).contains(&value),
                "{LIVE_WINDOW_ENV} must be 1..={LIVE_MAX_WINDOW}"
            );
            Ok(value)
        }
        Err(_) => Ok(LIVE_DEFAULT_WINDOW),
    }
}

// ---------------------------------------------------------------------------
// store side
// ---------------------------------------------------------------------------

/// `window.json` 的读—改—写串行化。见模块头"单写者"。
fn live_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

impl VideoStore {
    /// `live/{channel}` 目录。channel 已由 [`check_channel_id`] 校验过才走到这里。
    pub fn live_dir(&self, channel: &str) -> PathBuf {
        self.root().join("live").join(channel)
    }

    /// 当前窗口（`None` = 这路直播还没有分片进来过）。
    pub fn live_window(&self, channel: &str) -> anyhow::Result<Option<LiveWindow>> {
        let path = self.live_dir(channel).join("window.json");
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err).with_context(|| format!("read {}", path.display())),
        }
    }

    /// 收一片：**锁内先校验，再落盘**（issue #669 MEDIUM #15）。
    ///
    /// 旧实现先写临时文件 + rename 覆盖目标分片，再 `window.append` 校验
    /// ended/重复；并发或窗口已结束时会覆盖既有分片文件，而 window.json 因
    /// `?` 未更新，留下"文件被换、清单没变"的撕裂状态。现在在 `live_lock`
    /// 临界区内先读窗口并做 [`LiveWindow::check_appendable`]（不写任何文件），
    /// 通过后才建目录、temp+rename、更新窗口与清单；校验失败时既有分片与
    /// window.json 原样保留。
    pub fn live_append_segment(
        &self,
        channel: &str,
        name: &str,
        bytes: &[u8],
        duration_ms: u64,
    ) -> anyhow::Result<LiveWindow> {
        check_channel_id(channel).map_err(|err| anyhow::anyhow!("live segment: {err}"))?;
        check_live_segment_name(name).map_err(|err| anyhow::anyhow!("live segment: {err}"))?;
        let _guard = live_lock().lock().unwrap_or_else(PoisonError::into_inner);
        let now = wxlike_core::types::now_ms() as i64;
        // 1) 锁内先读窗口 + 纯校验（此步不碰文件系统写）。
        let mut window = match self.live_window(channel)? {
            Some(window) => window,
            None => LiveWindow::new(channel, window_from_env()?, now),
        };
        window.check_appendable(name, duration_ms)?;
        // 2) 校验通过后才建目录、写临时文件并原子 rename。
        let dir = self.live_dir(channel);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("create live dir {}", dir.display()))?;
        let tmp = dir.join(format!(".{name}.part"));
        std::fs::write(&tmp, bytes)
            .with_context(|| format!("write live segment {}", tmp.display()))?;
        std::fs::rename(&tmp, dir.join(name))
            .with_context(|| format!("stage live segment {name}"))?;
        // 3) 落盘成功后再改内存窗口并持久化（check_appendable 已保证 append 不会失败）。
        window.append(name, duration_ms, now)?;
        std::fs::write(dir.join("window.json"), serde_json::to_vec_pretty(&window)?)?;
        std::fs::write(dir.join("index.m3u8"), playlist_of(&window).as_bytes())?;
        // 出窗口的分片**不删**：那正是回放/录制的原料，而直播时长的磁盘上限
        // 是运维策略（挂几块盘、留几天），不该由打包器靠猜文件名来代劳。
        // 需要回收时由部署侧按 `window.json` 里的 seq 删。
        Ok(window)
    }

    /// 停播：清单加 `#EXT-X-ENDLIST`，之后的推流一律拒。
    pub fn live_end(&self, channel: &str) -> anyhow::Result<LiveWindow> {
        check_channel_id(channel).map_err(|err| anyhow::anyhow!("live end: {err}"))?;
        let _guard = live_lock().lock().unwrap_or_else(PoisonError::into_inner);
        let dir = self.live_dir(channel);
        let mut window = self
            .live_window(channel)?
            .with_context(|| format!("no live session for {channel}"))?;
        window.end(wxlike_core::types::now_ms() as i64);
        std::fs::write(dir.join("window.json"), serde_json::to_vec_pretty(&window)?)?;
        std::fs::write(dir.join("index.m3u8"), playlist_of(&window).as_bytes())?;
        Ok(window)
    }

    /// 清单字节（无会话时 `None` → handler 回 404，不回空清单假装在播）。
    pub fn live_playlist_bytes(&self, channel: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let path = self.live_dir(channel).join("index.m3u8");
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err).with_context(|| format!("read {}", path.display())),
        }
    }

    /// 直播分片路径（handler 再用 `crate::range` 处理 Range）。
    pub fn live_segment_path(&self, channel: &str, name: &str) -> PathBuf {
        self.live_dir(channel).join(name)
    }
}

/// 直播播放地址。**与平台 `live_state().hls_url` 的拼法逐字对齐**
/// （`crates/platform/src/domain/live.rs` 里是 `format!("/live/{channel}/index.m3u8")`），
/// 所以平台发出的地址能直接打到本模块的路由上；单测会断言这两处一致。
/// 入参是**公开频道 id**，绝不是私有 stream_key。
pub fn live_url(channel: &str) -> String {
    format!("/live/{channel}/index.m3u8")
}

/// 公开频道 id：平台 `validate::id` 只发字母数字，这里放宽到 alnum/-/_ 以兼容
/// 既有频道命名，但同样**先校验再拼路径**，拒绝 `..`、路径分隔符与空白。
/// 观众 GET 与推流/停播路由的路径段都用它；私有 stream_key 走请求头，见
/// [`LIVE_STREAM_KEY_HEADER`]。
pub fn check_channel_id(channel: &str) -> Result<(), String> {
    if channel.is_empty() || channel.len() > 64 {
        return Err("channel id must be 1..=64 characters".into());
    }
    if channel.contains("..") || channel.contains('/') || channel.contains('\\') {
        return Err("channel id must not contain path separators or `..`".into());
    }
    if !channel
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("channel id must be alphanumeric (with - and _)".into());
    }
    Ok(())
}

/// 流密钥：平台发的是 24 位 hex（`auth::random_hex(12)`），这里放宽到
/// hex/alnum/-/_ 且 ≤ 64 字符——**先校验再用于 HMAC 校验**。它是私有推流凭据，
/// 只从 [`LIVE_STREAM_KEY_HEADER`] 请求头读取，绝不进入观众 URL/清单/回执。
pub fn check_stream_key(stream_key: &str) -> Result<(), String> {
    if stream_key.is_empty() || stream_key.len() > 64 {
        return Err("stream key must be 1..=64 characters".into());
    }
    if stream_key.contains("..") {
        return Err("stream key must not contain `..`".into());
    }
    if !stream_key
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("stream key must be alphanumeric (with - and _)".into());
    }
    Ok(())
}

/// 直播分片名：不带路径、`seg_*.ts` 或 `init.mp4`/`*.m4s`（fMP4 直播预留），
/// 拒绝 `..`。与 [`crate::check_segment_name`] 分开，因为直播文件名由接入节点
/// 决定、不受 ffmpeg 的 `seg_%03d.ts` 约束。
pub fn check_live_segment_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 96 {
        return Err("segment name must be 1..=96 characters".into());
    }
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err("segment name must be a bare file name".into());
    }
    let ok_ext = name.ends_with(".ts") || name.ends_with(".m4s") || name.ends_with(".mp4");
    if !ok_ext {
        return Err("segment name must end with .ts, .m4s or .mp4".into());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
    {
        return Err("segment name has forbidden characters".into());
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// HTTP surface
// ---------------------------------------------------------------------------

pub(crate) fn routes(state: VideoState) -> Router {
    Router::new()
        // 观众面：路径段是公开 channel id，GET 清单/分片无需凭据。
        .route("/live/{channel}/index.m3u8", get(get_playlist))
        .route(
            "/live/{channel}/segment/{name}",
            get(get_segment).put(push_segment),
        )
        // 推流/停播控制面：路径段仍是 channel，但私有 stream_key 只经请求头传递。
        .route("/live/{channel}/stop", post(stop_session))
        .with_state(state)
}

/// 接入节点推上一片之后的回执。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LiveAppendReply {
    /// 这一片的 HLS 序号
    pub seq: u64,
    /// 窗口里的片数
    pub in_window: usize,
    /// 清单当前的 `#EXT-X-MEDIA-SEQUENCE`
    pub media_sequence: u64,
    /// 观众该拉的地址（与平台 `live_state().hls_url` 同形，路径段是公开 channel id）
    pub playlist_url: String,
}

/// 推流授权：私有 stream_key 经 [`LIVE_STREAM_KEY_HEADER`] 请求头传递，HMAC 凭据
/// 只在内存里校验，**不查库**（见模块头）。签名同时绑定路径里的公开 `channel`，
/// 因此 A 频道签发的 token 无法用于 B 频道路径（#669 HIGH #4）。
///
/// 状态码区分是有意的：
/// * 503 = 服务端没配 `WXLIKE_LIVE_INGEST_SECRET`（部署问题，配上就好）
/// * 401 = 没带 stream_key 头 / 没带 token / 签名不对（含频道不匹配）/ 已过期
///   （接入节点的问题，重试也没用）
///
/// 把这两种混成一个 403，运维就只能靠猜。
fn authorize(headers: &HeaderMap, channel: &str) -> ApiResult<String> {
    let Some(secret) = ingest_secret_from_env() else {
        return Err(ApiError::unavailable(format!(
            "{LIVE_SECRET_ENV} is not set; refusing all ingest (no dev default secret)"
        )));
    };
    let Some(stream_key) = headers
        .get(LIVE_STREAM_KEY_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return Err(ApiError::unauthorized(format!(
            "missing {LIVE_STREAM_KEY_HEADER} header"
        )));
    };
    check_stream_key(&stream_key).map_err(|err| {
        ApiError::unauthorized(format!("invalid {LIVE_STREAM_KEY_HEADER}: {err}"))
    })?;
    let Some(token) = headers
        .get(LIVE_TOKEN_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
    else {
        return Err(ApiError::unauthorized(format!(
            "missing {LIVE_TOKEN_HEADER}"
        )));
    };
    verify_ingest_token(
        &secret,
        channel,
        &stream_key,
        &token,
        wxlike_core::types::now_ms(),
    )
    .map_err(|err| ApiError::unauthorized(err.to_string()))?;
    Ok(stream_key)
}

/// 拉直播清单。
///
/// `Cache-Control: no-store` 是直播面的硬要求：清单是滚动窗口，被中间层缓存住
/// 就等于观众停在 48 秒以前。
async fn get_playlist(
    State(state): State<VideoState>,
    AxumPath(channel): AxumPath<String>,
) -> ApiResult<Response> {
    check_channel_id(&channel).map_err(not_found)?;
    let bytes = state
        .store
        .live_playlist_bytes(&channel)
        .map_err(|e| crate::internal_error(&e, "live playlist read failed"))?;
    Ok(match bytes {
        Some(body) => (
            StatusCode::OK,
            [
                (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            body,
        )
            .into_response(),
        // 没有会话就是 404：回一份空清单会让播放器以为"在播但没内容"。
        // 以前这里手拼 `{"error":"no live session"}`——形状对、但是硬编码的字符串，
        // 多一个字段就得改字面量。现在走统一契约。
        None => ApiError::not_found("no live session").into_response(),
    })
}

/// 拉直播分片（支持 Range：观众掉线重传时用得上）。
async fn get_segment(
    State(state): State<VideoState>,
    AxumPath((channel, name)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    check_channel_id(&channel).map_err(not_found)?;
    check_live_segment_name(&name).map_err(not_found)?;
    let path = state.store.live_segment_path(&channel, &name);
    Ok(crate::serve_file(path, "video/mp2t", headers).await)
}

/// 接入节点推一片上来。
///
/// **鉴权先于读体**（issue #654 HIGH-1，流式 DoS）：`body` 用原始 [`Body`]
/// 提取器，而不是 `Bytes`——后者会在进入 handler 前就把整个请求体缓冲进内存，
/// 未认证请求也能先灌到全局 500 MiB 上限。这里先完成流密钥校验、HMAC 授权、
/// 分片名/时长/窗口状态等所有不依赖请求体的检查，**通过之后**才用
/// [`read_live_segment_body`] 按 [`LIVE_SEGMENT_MAX_BYTES`] 限长读体；超限在
/// 读取阶段即 413 拒绝，不会先缓冲整包、也不会落盘。
async fn push_segment(
    State(state): State<VideoState>,
    AxumPath((channel, name)): AxumPath<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> ApiResult<(StatusCode, Json<LiveAppendReply>)> {
    check_channel_id(&channel).map_err(bad_request)?;
    // 私有 stream_key 只从请求头取，HMAC 针对路径 channel + 头里的 key 校验；
    // 路由路径只用公开 channel。频道不匹配的 token 在此 401，不会进入读体/落盘。
    let _stream_key = authorize(&headers, &channel)?;
    check_live_segment_name(&name).map_err(bad_request)?;
    let duration_ms = header_ms(&headers)?;
    if duration_ms == 0 {
        return Err(ApiError::bad_request(format!(
            "{LIVE_SEGMENT_MS_HEADER} must be positive"
        )));
    }
    // 快速预检（无锁、不读 body）：已结束的会话、重推的同一片尽早 409，避免
    // 白读请求体。**它不能替代存储层锁内校验**——并发/窗口变化时权威判定在
    // `live_append_segment` 的 `live_lock` 临界区内完成（issue #669 MEDIUM #15）。
    let existing = state
        .store
        .live_window(&channel)
        .map_err(|e| crate::internal_error(&e, "live window read failed"))?;
    if let Some(window) = existing {
        if window.ended {
            return Err(ApiError::conflict(format!(
                "live session {channel} already ended"
            )));
        }
        if window.contains_name(&name) {
            return Err(ApiError::conflict(format!(
                "segment {name} was already packed into this session"
            )));
        }
    }
    // 所有不依赖 body 的闸门（含鉴权）都通过后，才限长读取请求体。
    let bytes = read_live_segment_body(body, live_segment_limit()).await?;
    let store = state.store.clone();
    let ch = channel.clone();
    let window = tokio::task::spawn_blocking(move || {
        store.live_append_segment(&ch, &name, &bytes, duration_ms)
    })
    .await
    .map_err(crate::panic_as_internal)?
    .map_err(|e| crate::internal_error(&e, "live segment append failed"))?;
    let last_seq = window
        .segments
        .last()
        .map(|s| s.seq)
        .unwrap_or_else(|| window.next_seq.saturating_sub(1));
    let media_sequence = window.segments.first().map(|s| s.seq).unwrap_or(0);
    Ok((
        StatusCode::CREATED,
        Json(LiveAppendReply {
            seq: last_seq,
            in_window: window.segments.len(),
            media_sequence,
            playlist_url: live_url(&channel),
        }),
    ))
}

/// 停播：清单加 `#EXT-X-ENDLIST`，窗口冻结。
async fn stop_session(
    State(state): State<VideoState>,
    AxumPath(channel): AxumPath<String>,
    headers: HeaderMap,
) -> ApiResult<Json<LiveWindow>> {
    check_channel_id(&channel).map_err(bad_request)?;
    authorize(&headers, &channel)?;
    let store = state.store.clone();
    let ch = channel.clone();
    let result = tokio::task::spawn_blocking(move || store.live_end(&ch))
        .await
        .map_err(crate::panic_as_internal)?;
    match result {
        Ok(window) => Ok(Json(window)),
        // 没推过流、或已经停过：404，而不是"成功停了一个空会话"
        Err(err) if err.to_string().contains("no live session") => {
            Err(ApiError::not_found(err.to_string()))
        }
        Err(err) => Err(crate::internal_error(&err, "live session end failed")),
    }
}

/// 毫秒时长头：缺失/非数字都是 400，不猜时长（清单里的 `TARGETDURATION` 与
/// `#EXTINF` 一旦打架，播放器会整段拒收）。
fn header_ms(headers: &HeaderMap) -> ApiResult<u64> {
    let raw = headers
        .get(LIVE_SEGMENT_MS_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| ApiError::bad_request(format!("missing {LIVE_SEGMENT_MS_HEADER}")))?;
    raw.parse::<u64>().map_err(|err| {
        ApiError::bad_request(format!("{LIVE_SEGMENT_MS_HEADER} is not a number: {err}"))
    })
}

fn not_found(msg: String) -> ApiError {
    ApiError::not_found(msg)
}

fn bad_request(msg: String) -> ApiError {
    ApiError::bad_request(msg)
}

/// 解析当前生效的分片体上限：环境变量缺失用默认；非法或为 0 时显式告警并回退，
/// 不把配置错误静默当成"无限制"。
fn live_segment_limit() -> usize {
    match std::env::var(LIVE_SEGMENT_MAX_BYTES_ENV) {
        Ok(raw) => match raw.trim().parse::<usize>() {
            Ok(value) => {
                if value > 0 {
                    value
                } else {
                    tracing::warn!(
                        "{LIVE_SEGMENT_MAX_BYTES_ENV}={raw:?} 必须为正整数，回退默认 {LIVE_SEGMENT_MAX_BYTES}"
                    );
                    LIVE_SEGMENT_MAX_BYTES
                }
            }
            Err(err) => {
                tracing::warn!(
                    "{LIVE_SEGMENT_MAX_BYTES_ENV}={raw:?} 不是合法字节数（{err}），回退默认 {LIVE_SEGMENT_MAX_BYTES}"
                );
                LIVE_SEGMENT_MAX_BYTES
            }
        },
        Err(std::env::VarError::NotPresent) => LIVE_SEGMENT_MAX_BYTES,
        Err(err) => {
            tracing::warn!(
                "读取 {LIVE_SEGMENT_MAX_BYTES_ENV} 失败：{err}，回退默认 {LIVE_SEGMENT_MAX_BYTES}"
            );
            LIVE_SEGMENT_MAX_BYTES
        }
    }
}

/// 鉴权通过后限长读取分片体。超过 `limit` 返回 413；其它读体错误（连接中断、
/// 非法分块等）返回 400，不把"读失败"误报成"文件过大"。
///
/// 走 [`axum::body::to_bytes`] 的 `Limited` 收集器：累计超过 `limit` 立即停止并
/// 返回 `LengthLimitError`，不会先把整个 body 缓冲完。
async fn read_live_segment_body(body: Body, limit: usize) -> ApiResult<Bytes> {
    match axum::body::to_bytes(body, limit).await {
        Ok(bytes) => Ok(bytes),
        Err(err) => {
            if error_chain_contains(&err, "length limit exceeded") {
                Err(ApiError::payload_too_large(format!(
                    "live segment body exceeds {limit} bytes"
                )))
            } else {
                Err(ApiError::bad_request(format!(
                    "failed to read live segment body: {err}"
                )))
            }
        }
    }
}

/// 沿 `std::error::Error::source` 链查找某段文案。
///
/// 仅用于在不直接依赖 `http_body_util::LengthLimitError` 类型（Cargo.toml 冻结，
/// 该 crate 只是 axum 的传递依赖）的前提下识别限长错误；文案来自
/// `http_body_util::LengthLimitError` 的 `Display`（"length limit exceeded"）。
fn error_chain_contains(err: &dyn std::error::Error, needle: &str) -> bool {
    let mut current = Some(err);
    while let Some(source) = current {
        if source.to_string().contains(needle) {
            return true;
        }
        current = source.source();
    }
    false
}
