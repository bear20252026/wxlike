//! VOD 媒体元数据模型、入库引用与播放地址生成。

use serde::{Deserialize, Serialize};

/// What ffprobe told us about the source, persisted as `meta.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct VideoMeta {
    pub video_id: String,
    /// Exact source size in bytes.
    pub source_size: u64,
    pub duration_ms: u32,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub video_codec: String,
    #[serde(default)]
    pub audio_codec: String,
    /// Transcode parameters actually used（最高档，兼容单档时代字段）。
    pub transcode: TranscodeInfo,
    /// P5 多分辨率档位。老 `meta.json` 没有这个字段 → 空（播放仍走 master）。
    #[serde(default)]
    pub renditions: Vec<Rendition>,
}

/// 一个分辨率档位。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Rendition {
    pub height: u32,
    pub width: u32,
    /// 实测码率 = mp4 字节数 × 8 / 时长（master playlist 的 BANDWIDTH）。
    pub bandwidth_bps: u64,
    /// 相对 `hls/` 的播放列表路径，如 `720/playlist.m3u8`。
    pub playlist: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TranscodeInfo {
    pub resolution: String,
    pub video_codec: String,
    pub audio_codec: String,
    pub created_at_ms: u64,
}

/// The ingest result: what the message-side reference needs plus the
/// human-facing dimensions.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ingested {
    pub video_id: String,
    pub playlist_url: String,
    /// Progressive MP4 remux of the same transcode — browsers' native
    /// `<video>` cannot read HLS, so in-app playback (and the 倍速 control)
    /// runs off this file; HLS stays the interop surface (players, P5 live).
    pub play_url: String,
    pub thumb_url: String,
    pub duration_ms: u32,
    pub width: u32,
    pub height: u32,
    /// 多分辨率档位（客户端可据此选初始档位，不必先读 master）。
    pub renditions: Vec<Rendition>,
}

impl Ingested {
    /// 由元数据造引用。地址是相对路径，与 `meta.json` 同源于内容哈希。
    pub fn from_meta(video_id: &str, meta: &VideoMeta) -> Self {
        Self {
            video_id: video_id.to_string(),
            playlist_url: playlist_url(video_id),
            play_url: play_url(video_id),
            thumb_url: thumb_url(video_id),
            duration_ms: meta.duration_ms,
            width: meta.width,
            height: meta.height,
            renditions: meta.renditions.clone(),
        }
    }
}

pub fn playlist_url(video_id: &str) -> String {
    format!("/api/video/{video_id}/playlist.m3u8")
}

pub fn thumb_url(video_id: &str) -> String {
    format!("/api/video/{video_id}/thumb.png")
}

pub fn play_url(video_id: &str) -> String {
    format!("/api/video/{video_id}/play.mp4")
}

