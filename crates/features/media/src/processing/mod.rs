//! Isolated media decoding and transcoding jobs.
//!
//! Every job has one row keyed by `(object_id, preset)`, so a retried submit is
//! the same job instead of a second copy. Inputs are already stored objects
//! copied into a private work directory: remote URLs never reach a decoder, and
//! the FFmpeg child runs with `-protocol_whitelist file`, an empty environment,
//! a wall-clock deadline and (on Unix) CPU/memory/file-size rlimits.
//!
//! The runner is injected. Production uses [`FfmpegRunner`]; tests use a
//! fixture runner to exercise scheduling, budgets and cancellation without
//! depending on a machine-installed codec.

use std::io::Read as _;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sqlx::Row;

#[cfg(test)]
use crate::db::now_ms;
use crate::error::{MediaError, Result};
#[cfg(test)]
use crate::ids;
#[cfg(test)]
use crate::model::Purpose;
use crate::model::{Artifact, JobState, Preset};
use crate::{GIB, MIB};

/// 魔数嗅探框长（RIFF/WEBP/FTYP 的头部跨度）。
pub const SNIFF_BOX_LEN: usize = 12;
/// 探针 fallback 波形的字节数（与真实波形条数无关，仅占位）。
pub const FALLBACK_WAVEFORM_BARS: usize = 64;
pub const MAX_DURATION_MS: u64 = 2 * 3600 * 1000;
pub const MAX_PIXELS: u64 = 3840 * 2160;
pub const MAX_FRAMES: u64 = 30 * 60 * 30;
pub const MAX_INPUT_BYTES: u64 = 2 * GIB;
pub const MAX_OUTPUT_BYTES: u64 = 512 * MIB;
pub const JOB_TIMEOUT_MS: u64 = 10 * 60 * 1000;
pub const MAX_CPU_SECONDS: u64 = 600;
pub const MAX_MEMORY_BYTES: u64 = GIB;
pub const MAX_THREADS: u16 = 2;
pub const WAVEFORM_RATE: u32 = 8000;
pub const WAVEFORM_BARS: usize = 40;
pub const WAVEFORM_MAX: u8 = 100;
pub const PROBE_HEAD_BYTES: usize = 4096;
pub const THUMBNAIL_EDGE: u32 = 640;
pub const AUDIO_BITRATE_KBPS: u32 = 96;
pub const RETRY_BACKOFF_MS: i64 = 30 * 1000;
pub const SAMPLE_BYTES: usize = 2;
pub const BYTE_MAX: u8 = 255;
const PERCENT: u8 = 100;
const POLL_MS: u64 = 50;
const SAMPLE_MAX: i16 = 32767;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Budget {
    pub max_input_bytes: u64,
    pub max_duration_ms: u64,
    pub max_pixels: u64,
    pub max_frames: u64,
    pub max_output_bytes: u64,
    pub timeout_ms: u64,
    pub cpu_seconds: u64,
    pub memory_bytes: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_input_bytes: MAX_INPUT_BYTES,
            max_duration_ms: MAX_DURATION_MS,
            max_pixels: MAX_PIXELS,
            max_frames: MAX_FRAMES,
            max_output_bytes: MAX_OUTPUT_BYTES,
            timeout_ms: JOB_TIMEOUT_MS,
            cpu_seconds: MAX_CPU_SECONDS,
            memory_bytes: MAX_MEMORY_BYTES,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ProbeInfo {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub frames: u64,
    pub has_video: bool,
    pub has_audio: bool,
    pub format: String,
}

#[derive(Clone, Debug)]
pub struct TransformRequest {
    pub input: PathBuf,
    pub preset: Preset,
    pub output_dir: PathBuf,
    pub budget: Budget,
    pub deadline_ms: i64,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Clone, Debug)]
pub struct TransformOutput {
    pub kind: String,
    pub path: PathBuf,
    pub mime: String,
}

/// The decoding seam. Implementations must refuse URLs, repeated presets and
/// inputs outside `request.input`.
pub trait TransformRunner: Send + Sync {
    fn probe(&self, input: &Path, budget: &Budget) -> Result<ProbeInfo>;
    fn transform(&self, request: &TransformRequest) -> Result<Vec<TransformOutput>>;
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct JobView {
    pub job_id: String,
    pub object_id: String,
    pub preset: Preset,
    pub state: JobState,
    pub attempts: u32,
    pub progress: u8,
    pub outputs: Vec<Artifact>,
    pub error: Option<String>,
    pub can_cancel: bool,
}

#[derive(Clone, Debug)]
struct JobRow {
    job_id: String,
    owner: String,
    object_id: String,
    preset: Preset,
    state: JobState,
    attempts: u32,
    budget: Budget,
    outputs: Vec<Artifact>,
    error: Option<String>,
}

fn row_from_sql(row: &sqlx::postgres::PgRow) -> Result<JobRow> {
    let budget: String = row.get(6);
    let outputs: String = row.get(7);
    Ok(JobRow {
        job_id: row.get(0),
        owner: row.get(1),
        object_id: row.get(2),
        preset: Preset::parse(&row.get::<String, _>(3))?,
        state: JobState::parse(&row.get::<String, _>(4))?,
        attempts: row.get::<i64, _>(5).max(0) as u32,
        budget: serde_json::from_str(&budget).unwrap_or_default(),
        outputs: serde_json::from_str(&outputs).unwrap_or_default(),
        error: row.get(8),
    })
}

fn view_of(row: JobRow) -> JobView {
    let progress = if row.state == JobState::Succeeded {
        PERCENT
    } else {
        0
    };
    JobView {
        job_id: row.job_id,
        object_id: row.object_id,
        preset: row.preset,
        state: row.state,
        attempts: row.attempts,
        progress,
        outputs: row.outputs,
        error: row.error,
        can_cancel: !row.state.terminal(),
    }
}

/// Match the first bytes against known container signatures. Executables and
/// scripts are refused before a decoder ever sees them.
pub fn sniff_container(head: &[u8]) -> Result<&'static str> {
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G'];
    const JPEG: &[u8] = &[0xFF, 0xD8, 0xFF];
    const GIF: &[u8] = b"GIF8";
    const RIFF: &[u8] = b"RIFF";
    const WEBP: &[u8] = b"WEBP";
    const FTYP: &[u8] = b"ftyp";
    if head.starts_with(PNG) {
        return Ok("image/png");
    }
    if head.starts_with(JPEG) {
        return Ok("image/jpeg");
    }
    if head.starts_with(GIF) {
        return Ok("image/gif");
    }
    if head.starts_with(RIFF) && head.len() > SNIFF_BOX_LEN && &head[8..SNIFF_BOX_LEN] == WEBP {
        return Ok("image/webp");
    }
    if head.len() > SNIFF_BOX_LEN && &head[4..SNIFF_BOX_LEN] == FTYP {
        return Ok("video/mp4");
    }
    if head.starts_with(b"ELF") || head.starts_with(b"MZ") || head.starts_with(b"#!") {
        return Err(MediaError::Unsupported("executables are not media".into()));
    }
    Err(MediaError::Unsupported("unrecognised container".into()))
}

fn validate_probe(probe: &ProbeInfo, preset: Preset, budget: &Budget) -> Result<()> {
    if probe.duration_ms == 0 || probe.duration_ms > budget.max_duration_ms {
        return Err(MediaError::BudgetExceeded("duration".into()));
    }
    if probe.frames > budget.max_frames {
        return Err(MediaError::BudgetExceeded("frame count".into()));
    }
    if preset != Preset::Waveform {
        if !probe.has_video {
            return Err(MediaError::Unsupported(
                "preset needs a video stream".into(),
            ));
        }
        let pixels = u64::from(probe.width) * u64::from(probe.height);
        if probe.width == 0 || probe.height == 0 || pixels > budget.max_pixels {
            return Err(MediaError::BudgetExceeded("pixel count".into()));
        }
    }
    if preset == Preset::Waveform && !probe.has_audio {
        return Err(MediaError::Unsupported(
            "waveform needs an audio stream".into(),
        ));
    }
    Ok(())
}

//
// 拆分说明：作业调度与执行在 [`jobs`]，生产 FFmpeg 适配器在 [`ffmpeg`]，
// 测试用确定性 runner 在 [`fixture`]；本模块保留常量、共享数据形状、
// `TransformRunner` trait 与纯函数。公开路径
// `crate::features::media::processing::*` 与 `wxlike_media::processing::*` 不变。

mod ffmpeg;
mod fixture;
mod jobs;

pub use ffmpeg::FfmpegRunner;
pub use fixture::FixtureRunner;
// 内联测试在本模块，经测试模块内的 `use super::*` 访问 ffmpeg 侧纯函数。
#[cfg(test)]
use ffmpeg::read_capped;
#[cfg(test)]
use ffmpeg::waveform_bars;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MediaService;
    // 只被 `#[cfg(unix)]` 的管道死锁回归测试使用，按同一 cfg 收口。
    #[cfg(unix)]
    use std::time::{Duration, Instant};

    #[test]
    fn read_capped_keeps_the_prefix_but_drains_the_rest() {
        let data = vec![7u8; 1024 * 1024];
        let (kept, cut) = read_capped(std::io::Cursor::new(data.clone()), 4096).unwrap();
        assert!(cut);
        assert_eq!(kept.len(), 4096);
        assert!(kept.iter().all(|b| *b == 7));

        let (kept, cut) = read_capped(std::io::Cursor::new(b"short".to_vec()), 4096).unwrap();
        assert!(!cut);
        assert_eq!(kept, b"short");
    }

    /// M-12 的回归：子进程往两个管道各写 300KB（远超 64KB 管道缓冲）。
    /// 旧实现先 `try_wait` 后 `wait_with_output`，父子互相等，测试会挂死；
    /// 新实现边等边读，必须正常返回完整输出。
    #[test]
    #[cfg(unix)]
    fn large_child_output_does_not_deadlock_the_waiter() {
        let runner = FfmpegRunner::new("/bin/true", "/bin/true");
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            "head -c 300000 /dev/zero; head -c 300000 /dev/zero >&2",
        ]);
        let output = runner
            .wait_with_deadline(
                &mut cmd,
                Instant::now() + Duration::from_secs(30),
                &AtomicBool::new(false),
            )
            .expect("draining pipes must not deadlock");
        assert_eq!(output.stdout.len(), 300_000);
        assert_eq!(output.stderr.len(), 300_000);
    }

    #[test]
    fn executables_are_refused_before_decoding() {
        assert!(sniff_container(b"MZ\x90\x00").is_err());
        assert!(sniff_container(b"#!/bin/sh\n").is_err());
        assert!(sniff_container(b"\x89PNG\r\n").is_ok());
        assert!(sniff_container(b"not media").is_err());
    }

    #[test]
    fn budget_rejects_oversized_metadata() {
        let probe = ProbeInfo {
            duration_ms: MAX_DURATION_MS + 1,
            width: 10,
            height: 10,
            frames: 1,
            has_video: true,
            has_audio: true,
            format: "test".into(),
        };
        assert!(matches!(
            validate_probe(&probe, Preset::Thumbnail, &Budget::default()),
            Err(MediaError::BudgetExceeded(_))
        ));
    }

    struct DenyAll;
    #[async_trait::async_trait]
    impl crate::access::AudiencePort for DenyAll {
        async fn may_read_conversation(&self, _: &str, _: &str) -> bool {
            false
        }
        async fn may_read_group(&self, _: &str, _: &str) -> bool {
            false
        }
    }

    /// DB-backed service. Only built when `WXLIKE_TEST_PG_URL` is set; the
    /// default test tier runs without PG and these tests skip.
    async fn pg_service(dir: &Path, runner: Arc<dyn TransformRunner>) -> Option<MediaService> {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return None;
        };
        if url.trim().is_empty() {
            return None;
        }
        let pool = sqlx::PgPool::connect(&url).await.ok()?;
        MediaService::open_pg(
            crate::MediaConfig::new(dir).with_limits(64 * MIB, MIB),
            pool,
            Arc::new(DenyAll),
        )
        .await
        .ok()
        .map(|service| service.with_runner(runner))
    }

    async fn upload_png(service: &MediaService) -> crate::uploads::CompletedUpload {
        let mut bytes = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        bytes.extend(b"fixture-bytes");
        let start = service
            .upload_start(
                "u1",
                crate::UploadStart {
                    purpose: Purpose::Video,
                    name: "clip.png".into(),
                    size: bytes.len() as u64,
                    mime: "image/png".into(),
                    digest: ids::sha256_hex(&bytes),
                    duration_ms: None,
                    waveform: None,
                },
            )
            .await
            .unwrap();
        service
            .upload_chunk("u1", &start.upload_id, 0, &bytes, None)
            .await
            .unwrap();
        service
            .upload_complete("u1", &start.upload_id, Some(&ids::sha256_hex(&bytes)))
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn stale_running_jobs_are_reclaimed() {
        let dir = tempfile::tempdir().unwrap();
        let Some(service) = pg_service(
            dir.path(),
            Arc::new(FixtureRunner::new(ProbeInfo {
                duration_ms: 1000,
                width: 64,
                height: 64,
                frames: 5,
                has_video: true,
                has_audio: false,
                format: "fixture".into(),
            })),
        )
        .await
        else {
            eprintln!("skip: WXLIKE_TEST_PG_URL not set");
            return;
        };
        let done = upload_png(&service).await;
        let job = service
            .submit_job("u1", &done.object_id, Preset::Thumbnail)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE media.media_job SET state = 'running', updated_at = 0 WHERE job_id = $1",
        )
        .bind(job.job_id.clone())
        .execute(service.db.pool())
        .await
        .unwrap();
        assert_eq!(service.run_due_jobs(10).await.unwrap(), 1);
        assert_eq!(
            service.job_status("u1", &job.job_id).await.unwrap().state,
            JobState::Succeeded
        );
    }

    #[tokio::test]
    async fn derived_artifacts_are_removed_with_their_source() {
        let dir = tempfile::tempdir().unwrap();
        let Some(service) = pg_service(
            dir.path(),
            Arc::new(FixtureRunner::new(ProbeInfo {
                duration_ms: 1000,
                width: 64,
                height: 64,
                frames: 5,
                has_video: true,
                has_audio: false,
                format: "fixture".into(),
            })),
        )
        .await
        else {
            eprintln!("skip: WXLIKE_TEST_PG_URL not set");
            return;
        };
        let done = upload_png(&service).await;
        let job = service
            .submit_job("u1", &done.object_id, Preset::Thumbnail)
            .await
            .unwrap();
        service.run_due_jobs(10).await.unwrap();
        let artifact = service.job_status("u1", &job.job_id).await.unwrap().outputs[0]
            .object_id
            .clone();
        assert!(service.open_object(&artifact).await.unwrap().is_some());
        service.trash_file("u1", &done.file_id).await.unwrap();
        service.purge_file("u1", &done.file_id).await.unwrap();
        assert!(service
            .open_object(&done.object_id)
            .await
            .unwrap()
            .is_none());
        assert!(service.open_object(&artifact).await.unwrap().is_none());
    }

    #[test]
    #[ignore = "requires ffmpeg and ffprobe on PATH"]
    fn ffmpeg_thumbnail_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("input.mp4");
        let generated = Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=1:size=64x64:rate=5",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&input)
            .status();
        let Ok(status) = generated else {
            eprintln!("ffmpeg is not installed; skipping");
            return;
        };
        assert!(status.success());
        let runner = FfmpegRunner::from_env();
        let probe = runner.probe(&input, &Budget::default()).unwrap();
        assert!(probe.has_video);
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let request = TransformRequest {
            input,
            preset: Preset::Thumbnail,
            output_dir: out,
            budget: Budget::default(),
            deadline_ms: now_ms() + JOB_TIMEOUT_MS as i64,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let outputs = runner.transform(&request).unwrap();
        assert_eq!(outputs.len(), 1);
        assert!(outputs[0].path.is_file());
    }

    /// M-12 的端到端证据：10 分钟音频的 PCM 是 9.6MB，远超 64KB 管道缓冲。
    /// 旧实现会在这里卡到 deadline；新实现（PCM 落文件）应当秒级返回。
    #[test]
    #[ignore = "requires ffmpeg and ffprobe on PATH"]
    fn long_audio_waveform_finishes_without_pipe_backpressure() {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("long.wav");
        let generated = Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=600:sample_rate=8000",
                "-ac",
                "1",
            ])
            .arg(&input)
            .status();
        let Ok(status) = generated else {
            eprintln!("ffmpeg is not installed; skipping");
            return;
        };
        assert!(status.success());
        let runner = FfmpegRunner::from_env();
        let out = dir.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let request = TransformRequest {
            input,
            preset: Preset::Waveform,
            output_dir: out,
            budget: Budget::default(),
            deadline_ms: now_ms() + JOB_TIMEOUT_MS as i64,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let outputs = runner
            .transform(&request)
            .expect("10 分钟音频的波形不能被管道卡死");
        assert_eq!(outputs.len(), 1);
        let json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&outputs[0].path).unwrap()).unwrap();
        assert!(
            json["duration_ms"].as_u64().unwrap() >= 590_000,
            "时长应接近 10 分钟: {json}"
        );
        assert_eq!(json["bars"].as_array().unwrap().len(), WAVEFORM_BARS);
        assert!(
            !request.output_dir.join("waveform.pcm").exists(),
            "PCM 临时文件必须清掉"
        );
    }

    #[test]
    fn waveform_bars_are_bounded() {
        let samples: Vec<u8> = (0..WAVEFORM_RATE)
            .flat_map(|i| ((i % 1000) as i16).to_le_bytes())
            .collect();
        let bars = waveform_bars(&samples).unwrap();
        assert_eq!(bars.len(), WAVEFORM_BARS);
        assert!(bars.iter().all(|bar| *bar <= WAVEFORM_MAX));
    }
}
