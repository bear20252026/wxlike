//! 转码入库流水线：哈希 → ffprobe → 逐档编码 HLS → 缩略图 → 改名落位。

use std::path::{Path, PathBuf};

use anyhow::Context as _;

use super::media::{Ingested, Rendition, TranscodeInfo, VideoMeta};
use super::probe::Probe;
use super::rendition::{master_playlist, rendition_heights};
use super::tools::{ensure_dir_budget, ffmpeg_bin, ffprobe, run_tool};
use super::upload::UploadTemp;
use crate::VideoStore;

/// Segment target length.
pub const HLS_SECONDS: f64 = 4.0;

impl VideoStore {
    /// 兼容字节调用方的入口：先把字节落临时文件，再走 [`Self::ingest_file`]。
    /// 不再 `to_vec`，也不会把 500 MiB 的副本搬进 blocking 任务；HTTP 上传
    /// 直接调用 `ingest_file`，不会经过这里。
    pub async fn ingest(&self, bytes: &[u8]) -> anyhow::Result<Ingested> {
        anyhow::ensure!(!bytes.is_empty(), "empty upload");
        let temp = UploadTemp::new(self.root(), "ingest")?;
        temp.write_bytes(bytes)?;
        self.ingest_file(temp.path()).await
    }

    /// 从已落盘文件 ingest。哈希、转码都只读文件，不在内存里复制源字节。
    /// 调用方拥有 `source` 的生命周期：成功/失败后自行删除。
    pub async fn ingest_file(&self, source: &Path) -> anyhow::Result<Ingested> {
        anyhow::ensure!(source.is_file(), "ingest source is missing");
        let source = source.to_path_buf();
        let store = self.clone();
        let hash_source = source.clone();
        let (video_id, source_size) =
            tokio::task::spawn_blocking(move || store.hash_file(&hash_source))
                .await
                .context("hash task panicked")??;
        anyhow::ensure!(source_size > 0, "empty upload");
        if self.contains(&video_id) {
            return self.ingested_from_meta(&video_id);
        }

        let store = self.clone();
        let task_id = video_id.clone();
        let meta = tokio::task::spawn_blocking(move || {
            store.transcode_from_path(&task_id, &source, source_size)
        })
        .await
        .context("transcode task panicked")??;

        Ok(Ingested::from_meta(&video_id, &meta))
    }

    /// 由已落盘的 `meta.json` 造出消息侧要的引用（不重跑 ffmpeg）。
    ///
    /// 同步上传、作业队列、重复上传三条路都收敛到这里，所以"对象存在"和
    /// "客户端拿到的地址"不可能对不上。
    pub fn ingested_from_meta(&self, video_id: &str) -> anyhow::Result<Ingested> {
        let meta = self.meta(video_id)?;
        Ok(Ingested::from_meta(video_id, &meta))
    }

    /// The blocking pipeline: probe → transcode → thumb → rename into place.
    /// `source` 是已落盘的源文件；本函数不再复制源字节。
    fn transcode_from_path(
        &self,
        video_id: &str,
        source: &Path,
        source_size: u64,
    ) -> anyhow::Result<VideoMeta> {
        let final_dir = self.dir(video_id);
        let temp_dir = self
            .root()
            .join(format!(".tmp-{video_id}-{}", wxlike_core::types::now_ms()));
        std::fs::create_dir_all(temp_dir.join("hls"))
            .with_context(|| "create temp transcode dir".to_string())?;

        match self.run_pipeline(video_id, source, source_size, &temp_dir) {
            Ok(meta) => self.finish_transcode(video_id, meta, &temp_dir, &final_dir),
            Err(err) => {
                cleanup(&temp_dir);
                Err(err)
            }
        }
    }

    /// 把临时目录换到最终位置；同内容并发转码时采用已存在的对象。
    fn finish_transcode(
        &self,
        video_id: &str,
        meta: VideoMeta,
        temp_dir: &std::path::Path,
        final_dir: &std::path::Path,
    ) -> anyhow::Result<VideoMeta> {
        match std::fs::rename(temp_dir, final_dir) {
            Ok(()) => Ok(meta),
            Err(err) => {
                // 同内容并发转码（同步上传撞上班里的同一个作业）时，赢家的
                // 目录已经在那儿了。此时"对象存在"是真话，不是降级——清掉
                // 自己的临时目录，返回同一份结果。
                if self.contains(video_id) {
                    cleanup(temp_dir);
                    tracing::debug!(video_id, error = %err, "并发转码：采用已存在的对象");
                    return Ok(meta);
                }
                cleanup(temp_dir);
                Err(err).with_context(|| "move transcoded artifacts into place".to_string())
            }
        }
    }

    fn run_pipeline(
        &self,
        video_id: &str,
        source: &Path,
        source_size: u64,
        temp_dir: &Path,
    ) -> anyhow::Result<VideoMeta> {
        let probe = ffprobe(source)?;
        let duration_ms = probe.duration_ms()?;
        let (_src_w, src_h) = probe.video_size();
        let heights = rendition_heights(src_h);

        let hls_root = temp_dir.join("hls");
        std::fs::create_dir_all(&hls_root)?;
        let (renditions, (best_h, best_mp4, best_w)) =
            encode_renditions(source, temp_dir, &hls_root, &probe, &heights, duration_ms)?;

        // 渐进播放源 = 最高档（webview 的 <video> 与倍速靠它）
        std::fs::copy(&best_mp4, temp_dir.join("play.mp4"))
            .with_context(|| "copy best rendition to play.mp4".to_string())?;
        publish_playlists(&hls_root, &renditions)?;
        make_thumbnail(source, temp_dir, duration_ms)?;
        ensure_dir_budget(temp_dir)?;

        let meta = VideoMeta {
            video_id: video_id.to_string(),
            source_size,
            duration_ms,
            width: best_w,
            height: best_h,
            video_codec: probe.video_codec(),
            audio_codec: probe.audio_codec(),
            transcode: TranscodeInfo {
                resolution: format!("-2x{best_h}"),
                video_codec: "h264".into(),
                audio_codec: "aac".into(),
                created_at_ms: wxlike_core::types::now_ms(),
            },
            renditions,
        };
        std::fs::write(
            temp_dir.join("meta.json"),
            serde_json::to_vec_pretty(&meta)?,
        )
        .with_context(|| "write meta.json".to_string())?;
        Ok(meta)
    }
}

/// 逐档编码：MP4 + 从 MP4 `-c copy` 切 HLS；返回升序 renditions 与最高档。
fn encode_renditions(
    source: &Path,
    temp_dir: &Path,
    hls_root: &Path,
    probe: &Probe,
    heights: &[u32],
    duration_ms: u32,
) -> anyhow::Result<(Vec<Rendition>, (u32, PathBuf, u32))> {
    let mut renditions = Vec::new();
    let mut best: Option<(u32, PathBuf, u32)> = None;
    for height in heights {
        let (rendition, mp4, width) =
            encode_one(source, temp_dir, hls_root, probe, *height, duration_ms)?;
        // 每档产出后都查一次预算：不等整个 3 档跑完才发现磁盘被写爆。
        ensure_dir_budget(temp_dir)?;
        renditions.push(rendition);
        best = Some((*height, mp4, width));
    }
    let best = best.context("no rendition was produced")?;
    Ok((renditions, best))
}

fn encode_one(
    source: &Path,
    temp_dir: &Path,
    hls_root: &Path,
    probe: &Probe,
    height: u32,
    duration_ms: u32,
) -> anyhow::Result<(Rendition, PathBuf, u32)> {
    let width = probe.width_at(height);
    let mp4 = encode_mp4(source, temp_dir, height)?;
    let playlist = encode_hls(&mp4, hls_root, height)?;
    let bandwidth_bps = bandwidth_of(&mp4, duration_ms)?;
    Ok((
        Rendition {
            height,
            width,
            bandwidth_bps,
            playlist,
        },
        mp4,
        width,
    ))
}

/// 一次编码/档：先出 progressive MP4，再从它 `-c copy` 切 HLS。
fn encode_mp4(source: &Path, temp_dir: &Path, height: u32) -> anyhow::Result<PathBuf> {
    // libx264 要求偶数宽高；`-2` 保持比例并取偶
    let scale = format!("scale=-2:{height}");
    let mp4 = temp_dir.join(format!("play_{height}.mp4"));
    run_tool(
        &ffmpeg_bin(),
        &[
            "-y",
            "-i",
            source.to_str().context("source path")?,
            "-vf",
            &scale,
            "-c:v",
            "libx264",
            "-preset",
            "veryfast",
            "-crf",
            "26",
            "-c:a",
            "aac",
            "-b:a",
            "96k",
            "-movflags",
            "+faststart",
            mp4.to_str().context("mp4 path")?,
        ],
    )
    .with_context(|| format!("ffmpeg transcode {height}p to mp4"))?;
    anyhow::ensure!(mp4.is_file(), "ffmpeg produced no {height}p mp4");
    Ok(mp4)
}

/// 从 MP4 `-c copy` 切 HLS；返回相对 hls 根的 playlist 路径。
fn encode_hls(mp4: &Path, hls_root: &Path, height: u32) -> anyhow::Result<String> {
    let rendition_dir = hls_root.join(height.to_string());
    std::fs::create_dir_all(&rendition_dir)?;
    run_tool(
        &ffmpeg_bin(),
        &[
            "-y",
            "-i",
            mp4.to_str().context("mp4 path")?,
            "-c",
            "copy",
            "-hls_time",
            &format!("{HLS_SECONDS}"),
            "-hls_playlist_type",
            "vod",
            "-hls_segment_filename",
            rendition_dir
                .join("seg_%03d.ts")
                .to_str()
                .context("seg path")?,
            rendition_dir
                .join("playlist.m3u8")
                .to_str()
                .context("playlist path")?,
        ],
    )
    .with_context(|| format!("ffmpeg remux {height}p to hls"))?;
    anyhow::ensure!(
        rendition_dir.join("playlist.m3u8").is_file(),
        "ffmpeg produced no {height}p playlist"
    );
    Ok(format!("{height}/playlist.m3u8"))
}

/// 实测码率：比 CRF 猜一个常数靠谱，master 的 BANDWIDTH 直接可用。
fn bandwidth_of(mp4: &Path, duration_ms: u32) -> anyhow::Result<u64> {
    let size = std::fs::metadata(mp4)?.len();
    Ok(if duration_ms > 0 {
        size.saturating_mul(8).saturating_mul(1_000) / u64::from(duration_ms)
    } else {
        0
    })
}

/// master playlist 与老客户端兼容路径。
fn publish_playlists(hls_root: &Path, renditions: &[Rendition]) -> anyhow::Result<()> {
    let master = master_playlist(renditions);
    std::fs::write(hls_root.join("master.m3u8"), master.as_bytes())
        .with_context(|| "write master playlist".to_string())?;
    // 固定路径兼容：老客户端只认 `hls/playlist.m3u8`
    std::fs::write(hls_root.join("playlist.m3u8"), master.as_bytes())
        .with_context(|| "write legacy playlist path".to_string())?;
    Ok(())
}

/// 缩略图：第一条片段的 1s 处；短视频退回第 0 帧。
fn make_thumbnail(source: &Path, temp_dir: &Path, duration_ms: u32) -> anyhow::Result<()> {
    let seek = if duration_ms > 1_500 { "1" } else { "0" };
    let thumb = temp_dir.join("thumb.png");
    run_tool(
        &ffmpeg_bin(),
        &[
            "-y",
            "-ss",
            seek,
            "-i",
            source.to_str().context("source path")?,
            "-frames:v",
            "1",
            thumb.to_str().context("thumb path")?,
        ],
    )
    .context("ffmpeg thumbnail")?;
    anyhow::ensure!(thumb.is_file(), "ffmpeg produced no thumbnail");
    Ok(())
}

/// 尽力删掉临时目录：失败也不影响主流程的错误。
fn cleanup(dir: &std::path::Path) {
    std::fs::remove_dir_all(dir).ok();
}

