//! 生产 FFmpeg 转码器：子进程隔离、管道采集、截止/取消与波形/探测解析。

use super::*;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::db::now_ms;
use crate::error::{MediaError, Result};
use crate::model::Preset;

/// Real FFmpeg adapter. `ffmpeg`/`ffprobe` are looked up next to the binary
/// (`WXLIKE_FFMPEG_DIR`) or on `PATH`; nothing is executed through a shell.
pub struct FfmpegRunner {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

impl FfmpegRunner {
    pub fn new(ffmpeg: impl Into<PathBuf>, ffprobe: impl Into<PathBuf>) -> Self {
        Self {
            ffmpeg: ffmpeg.into(),
            ffprobe: ffprobe.into(),
        }
    }

    pub fn from_env() -> Self {
        let dir = std::env::var_os("WXLIKE_FFMPEG_DIR").map(PathBuf::from);
        let join = |name: &str| match &dir {
            Some(dir) => dir.join(name),
            None => PathBuf::from(name),
        };
        Self::new(join("ffmpeg"), join("ffprobe"))
    }

    fn base_command(&self, program: &Path, cwd: &Path) -> Command {
        let mut cmd = Command::new(program);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .current_dir(cwd)
            .env_clear();
        cmd
    }

    fn probe_json(&self, input: &Path, budget: &Budget) -> Result<serde_json::Value> {
        let cwd = input.parent().unwrap_or(Path::new("."));
        let mut cmd = self.base_command(&self.ffprobe, cwd);
        cmd.args(probe_args(input));
        // ffprobe 与 ffmpeg 套用同一套 CPU/AS/FSIZE/NO_NEW_PRIVS 限制：探测子进程
        // 同样会解析病态容器/元数据，不能只靠超时，必须在 spawn 前压住资源上限。
        Self::apply_rlimits(&mut cmd, budget);
        let deadline = Instant::now() + Duration::from_millis(budget.timeout_ms);
        let output = self.wait_with_deadline(&mut cmd, deadline, &AtomicBool::new(false))?;
        serde_json::from_slice(&output.stdout).map_err(MediaError::from)
    }

    #[cfg(unix)]
    fn apply_rlimits(cmd: &mut Command, budget: &Budget) {
        use std::os::unix::process::CommandExt as _;
        let limits = child_rlimits(budget);
        let configure = move || {
            // SAFETY: setrlimit/prctl only mutate the child after fork; no
            // allocation or locks happen in this pre-exec closure.
            unsafe {
                let cpu_limit = libc::rlimit {
                    rlim_cur: limits.cpu_seconds,
                    rlim_max: limits.cpu_seconds,
                };
                libc::setrlimit(libc::RLIMIT_CPU, &cpu_limit);
                let mem_limit = libc::rlimit {
                    rlim_cur: limits.memory_bytes,
                    rlim_max: limits.memory_bytes,
                };
                libc::setrlimit(libc::RLIMIT_AS, &mem_limit);
                let file_limit = libc::rlimit {
                    rlim_cur: limits.fsize_bytes,
                    rlim_max: limits.fsize_bytes,
                };
                libc::setrlimit(libc::RLIMIT_FSIZE, &file_limit);
                // prctl(PR_SET_NO_NEW_PRIVS) is Linux-only; rlimits cover the
                // rest of the platforms.
                #[cfg(target_os = "linux")]
                libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
            }
            Ok(())
        };
        // SAFETY: see `configure`.
        unsafe {
            cmd.pre_exec(configure);
        }
    }

    #[cfg(not(unix))]
    fn apply_rlimits(_cmd: &mut Command, _budget: &Budget) {}

    pub(super) fn wait_with_deadline(
        &self,
        cmd: &mut Command,
        deadline: Instant,
        cancel: &AtomicBool,
    ) -> Result<std::process::Output> {
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(map_spawn_error)?;
        // M-12：必须先起读取线程，再等退出。FFmpeg 往管道写满 64KB 就会阻塞，
        // 而 `try_wait` 只有在子进程退出后才返回 Some——边写边等 = 互相等到死。
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| pipe_error("stdout 没有被接管"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| pipe_error("stderr 没有被接管"))?;
        let out_reader = std::thread::spawn(move || read_capped(stdout, PIPE_CAP_BYTES));
        let err_reader = std::thread::spawn(move || read_capped(stderr, PIPE_CAP_BYTES));

        let status = loop {
            if let Err(stop) = check_stop(&mut child, deadline, cancel) {
                // 已经 kill：先收尸，再让两个读取线程跑到 EOF，不能把线程漏在后台。
                let _ = child.wait();
                break Err(stop);
            }
            if let Some(status) = child.try_wait()? {
                break Ok(status);
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
        };

        let (stdout, stderr) = collect_pipes(out_reader, err_reader)?;
        match status {
            Ok(status) if status.success() => Ok(std::process::Output {
                status,
                stdout,
                stderr,
            }),
            Ok(status) => Err(status_error(status, &stderr)),
            Err(stop) => Err(stop),
        }
    }
}

/// 子进程 rlimit 三元组（CPU 秒 / 地址空间字节 / 文件大小字节）。ffmpeg 与
/// ffprobe 共用同一套预算字段；probe 只做元数据读取，FSIZE 仍显式取预算上限，
/// 不另设隐式常量。抽成纯函数便于离线断言预算映射。
#[cfg(unix)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChildRlimits {
    cpu_seconds: u64,
    memory_bytes: u64,
    fsize_bytes: u64,
}

#[cfg(unix)]
fn child_rlimits(budget: &Budget) -> ChildRlimits {
    ChildRlimits {
        cpu_seconds: budget.cpu_seconds,
        memory_bytes: budget.memory_bytes,
        fsize_bytes: budget.max_output_bytes,
    }
}

/// ffprobe 允许的本地安全 demuxer/格式白名单：只覆盖常见本地容器与音频格式，
/// 显式排除 `concat`/`image2`/`tee`/`hls` 等可被用来读本地文件或拉网络的格式；
/// 网络协议由 `-protocol_whitelist file,pipe` 另行禁止。
const PROBE_FORMAT_WHITELIST: &str = "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,ogg,mp3,wav,flac,aac";

/// ffprobe 输入参数。源是媒体仓里的本地暂存文件：强制 `file,pipe` 协议白名单与
/// 本地安全格式白名单，禁止 ffprobe 跟随 `http/rtmp` 等远端协议，也不让播放列表/
/// concat/image2/tee 经协议层或 demuxer 层外带本地文件（H-19 协议白名单 + MEDIUM #13）。
/// 参数构造抽成纯函数以便离线断言。
fn probe_args(input: &Path) -> Vec<std::ffi::OsString> {
    vec![
        "-v".into(),
        "error".into(),
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-format_whitelist".into(),
        PROBE_FORMAT_WHITELIST.into(),
        "-print_format".into(),
        "json".into(),
        "-show_format".into(),
        "-show_streams".into(),
        input.as_os_str().to_owned(),
    ]
}

/// 单侧管道最多留在内存里的字节数。超过就不再增长，但仍然继续读空——
/// 停止读取只会把子进程重新堵死，那正是 M-12 要修的东西。
const PIPE_CAP_BYTES: usize = 32 * 1024 * 1024;
/// 单次 `read` 的块大小。
const PIPE_CHUNK_BYTES: usize = 64 * 1024;
/// 波形 PCM 读取的时长外余量。
const WAVEFORM_PCM_SLACK_BYTES: u64 = 1024 * 1024;
/// 波形 PCM 的硬上限（防止预算本身被配成天文数字）。
const WAVEFORM_PCM_HARD_CAP: u64 = 256 * 1024 * 1024;

fn pipe_error(msg: &str) -> MediaError {
    MediaError::Io(std::io::Error::other(msg.to_string()))
}

pub(super) fn read_capped<R: std::io::Read>(
    mut reader: R,
    cap: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut kept = Vec::new();
    let mut chunk = [0u8; PIPE_CHUNK_BYTES];
    loop {
        let read = reader.read(&mut chunk)?;
        if read == 0 {
            return Ok((kept, false));
        }
        let room = cap.saturating_sub(kept.len());
        let take = room.min(read);
        kept.extend_from_slice(&chunk[..take]);
        if take < read {
            // 超限：把剩下的读空再返回，子进程不会因为没人读而阻塞。
            let mut sink = [0u8; PIPE_CHUNK_BYTES];
            while reader.read(&mut sink)? > 0 {}
            return Ok((kept, true));
        }
    }
}

/// 收齐两个读取线程；任一侧被截断就按"输出超预算"拒绝，而不是拿半截数据继续。
fn collect_pipes(
    out_reader: std::thread::JoinHandle<std::io::Result<(Vec<u8>, bool)>>,
    err_reader: std::thread::JoinHandle<std::io::Result<(Vec<u8>, bool)>>,
) -> Result<(Vec<u8>, Vec<u8>)> {
    let (stdout, out_cut) = join_pipe(out_reader, "stdout")?;
    let (stderr, err_cut) = join_pipe(err_reader, "stderr")?;
    if out_cut || err_cut {
        return Err(MediaError::BudgetExceeded(format!(
            "ffmpeg 输出超过 {PIPE_CAP_BYTES} 字节上限"
        )));
    }
    Ok((stdout, stderr))
}

fn join_pipe(
    handle: std::thread::JoinHandle<std::io::Result<(Vec<u8>, bool)>>,
    which: &str,
) -> Result<(Vec<u8>, bool)> {
    match handle.join() {
        Ok(Ok(pair)) => Ok(pair),
        Ok(Err(err)) => Err(MediaError::Io(err)),
        Err(_) => Err(pipe_error(&format!("ffmpeg {which} 读取线程异常结束"))),
    }
}

fn check_stop(child: &mut Child, deadline: Instant, cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::SeqCst) {
        kill(child);
        return Err(MediaError::Canceled);
    }
    if Instant::now() >= deadline {
        kill(child);
        return Err(MediaError::BudgetExceeded("wall clock".into()));
    }
    Ok(())
}

impl TransformRunner for FfmpegRunner {
    fn probe(&self, input: &Path, budget: &Budget) -> Result<ProbeInfo> {
        let json = self.probe_json(input, budget)?;
        Ok(probe_from_json(&json))
    }

    fn transform(&self, request: &TransformRequest) -> Result<Vec<TransformOutput>> {
        validate_input_path(&request.input)?;
        match request.preset {
            Preset::Thumbnail => self.render_thumbnail(request),
            Preset::Waveform => self.render_waveform(request),
            preset => self.render_playback(request, preset),
        }
    }
}

fn probe_from_json(json: &serde_json::Value) -> ProbeInfo {
    let format = &json["format"];
    let streams = json["streams"].as_array().cloned().unwrap_or_default();
    let video = streams
        .iter()
        .find(|stream| stream["codec_type"] == "video");
    let audio = streams
        .iter()
        .find(|stream| stream["codec_type"] == "audio");
    let fps = video
        .and_then(|v| v["avg_frame_rate"].as_str())
        .and_then(parse_fraction)
        .unwrap_or_default();
    let duration_ms = format["duration"]
        .as_str()
        .and_then(|value| value.parse::<f64>().ok())
        .map(|secs| (secs * 1000.0) as u64)
        .unwrap_or_default();
    let frames = video
        .and_then(|v| v["nb_frames"].as_str())
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or_else(|| (duration_ms as f64 / 1000.0 * fps) as u64);
    ProbeInfo {
        duration_ms,
        width: video.and_then(|v| v["width"].as_u64()).unwrap_or_default() as u32,
        height: video.and_then(|v| v["height"].as_u64()).unwrap_or_default() as u32,
        frames,
        has_video: video.is_some(),
        has_audio: audio.is_some(),
        format: format["format_name"].as_str().unwrap_or("unknown").into(),
    }
}

fn parse_fraction(raw: &str) -> Option<f64> {
    let (num, den) = raw.split_once('/')?;
    let num: f64 = num.parse().ok()?;
    let den: f64 = den.parse().ok()?;
    if den <= 0.0 {
        return None;
    }
    Some(num / den)
}

fn validate_input_path(input: &Path) -> Result<()> {
    let raw = input.to_string_lossy();
    if raw.contains("://") {
        return Err(MediaError::Unsupported(
            "remote inputs are not allowed".into(),
        ));
    }
    if !input.is_file() {
        return Err(MediaError::NotFound);
    }
    Ok(())
}

fn map_spawn_error(err: std::io::Error) -> MediaError {
    if err.kind() == std::io::ErrorKind::NotFound {
        return MediaError::Unsupported("ffmpeg is not installed".into());
    }
    MediaError::Io(err)
}

fn status_error(status: ExitStatus, stderr: &[u8]) -> MediaError {
    let text = String::from_utf8_lossy(stderr);
    let tail: String = text
        .chars()
        .rev()
        .take(400)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    tracing::warn!(?status, %tail, "ffmpeg failed");
    MediaError::Unsupported("decoder rejected the input".into())
}

fn kill(child: &mut Child) {
    child.kill().ok();
    child.wait().ok();
}

impl FfmpegRunner {
    fn render_thumbnail(&self, request: &TransformRequest) -> Result<Vec<TransformOutput>> {
        let path = request.output_dir.join("thumbnail.jpg");
        let scale = format!("scale={THUMBNAIL_EDGE}:-2");
        let mut cmd = self.base_command(&self.ffmpeg, &request.output_dir);
        cmd.args([
            "-nostdin",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "file",
        ])
        .args(["-i"])
        .arg(&request.input)
        .args(["-frames:v", "1", "-vf"])
        .arg(scale)
        .arg(&path);
        Self::apply_rlimits(&mut cmd, &request.budget);
        let deadline = deadline_of(request);
        self.wait_with_deadline(&mut cmd, deadline, &request.cancel)?;
        Ok(vec![output_of("thumbnail", path, "image/jpeg")])
    }

    fn render_playback(
        &self,
        request: &TransformRequest,
        preset: Preset,
    ) -> Result<Vec<TransformOutput>> {
        let height = preset
            .height()
            .ok_or_else(|| MediaError::bad("preset is not a playback rendition"))?;
        let path = request.output_dir.join(format!("playback_{height}.mp4"));
        let scale = format!("scale=-2:{height}");
        let bitrate = format!("{AUDIO_BITRATE_KBPS}k");
        let limit = format!("{}", request.budget.max_duration_ms as f64 / 1000.0);
        let threads = MAX_THREADS.to_string();
        let mut cmd = self.base_command(&self.ffmpeg, &request.output_dir);
        cmd.args([
            "-nostdin",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "file",
        ])
        .args(["-i"])
        .arg(&request.input)
        .args(["-t"])
        .arg(limit)
        .args(["-vf"])
        .arg(scale)
        .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "28"])
        .args(["-c:a", "aac", "-b:a"])
        .arg(bitrate)
        .args(["-movflags", "+faststart", "-threads"])
        .arg(threads)
        .arg(&path);
        Self::apply_rlimits(&mut cmd, &request.budget);
        let deadline = deadline_of(request);
        self.wait_with_deadline(&mut cmd, deadline, &request.cancel)?;
        Ok(vec![output_of("playback", path, "video/mp4")])
    }

    fn render_waveform(&self, request: &TransformRequest) -> Result<Vec<TransformOutput>> {
        // M-12：PCM 落临时文件，不再走 stdout。
        // 8kHz/16bit 单声道 = 16KB/s，一小时的音频就是 57MB；走管道要么被
        // `read_capped` 截断成错数据，要么把整段音频留在内存里。文件同时给了
        // "读之前先看大小"的机会，超预算直接拒绝，连读都不读。
        let pcm_path = request.output_dir.join("waveform.pcm");
        let limit = format!("{}", request.budget.max_duration_ms as f64 / 1000.0);
        let mut cmd = self.base_command(&self.ffmpeg, &request.output_dir);
        cmd.args([
            "-nostdin",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "file",
        ])
        .args(["-i"])
        .arg(&request.input)
        .args(["-t"])
        .arg(limit)
        .args(["-vn", "-ac", "1", "-ar"])
        .arg(WAVEFORM_RATE.to_string())
        .args(["-f", "s16le"])
        .arg(&pcm_path);
        // 与 thumbnail/playback 一致：波形转码也必须在 spawn 前套 CPU/AS/FS 上限，
        // 否则病态音频可让 ffmpeg 吃满内存/磁盘（item4 资源限制）。
        Self::apply_rlimits(&mut cmd, &request.budget);
        let deadline = deadline_of(request);
        let run = self.wait_with_deadline(&mut cmd, deadline, &request.cancel);
        if let Err(err) = run {
            std::fs::remove_file(&pcm_path).ok();
            return Err(err);
        }
        let pcm = read_pcm(&pcm_path, request.budget.max_duration_ms)?;
        let bars = waveform_bars(&pcm)?;
        let path = request.output_dir.join("waveform.json");
        let duration_ms = request.budget.max_duration_ms.min(samples_duration(&pcm));
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "bars": bars,
                "duration_ms": duration_ms,
            }))?,
        )?;
        Ok(vec![output_of("waveform", path, "application/json")])
    }
}

fn deadline_of(request: &TransformRequest) -> Instant {
    let remaining = (request.deadline_ms - now_ms()).max(0) as u64;
    Instant::now() + Duration::from_millis(remaining)
}

pub(super) fn output_of(kind: &str, path: PathBuf, mime: &str) -> TransformOutput {
    TransformOutput {
        kind: kind.into(),
        path,
        mime: mime.into(),
    }
}

/// 读回 PCM 临时文件，读前先按预算卡大小；无论成败都删掉临时文件。
fn read_pcm(path: &std::path::Path, max_duration_ms: u64) -> Result<Vec<u8>> {
    // 时长预算换算出的字节数 + 余量；再叠一个硬顶，
    // 防止 `max_duration_ms` 本身被配成天文数字。
    let by_budget = max_duration_ms
        .saturating_mul(u64::from(WAVEFORM_RATE))
        .saturating_mul(SAMPLE_BYTES as u64)
        / 1000
        + WAVEFORM_PCM_SLACK_BYTES;
    let cap = by_budget.min(WAVEFORM_PCM_HARD_CAP);
    let read = (|| -> Result<Vec<u8>> {
        let len = std::fs::metadata(path)?.len();
        if len > cap {
            return Err(MediaError::BudgetExceeded(format!(
                "波形 PCM {len} 字节超过预算上限 {cap}"
            )));
        }
        Ok(std::fs::read(path)?)
    })();
    std::fs::remove_file(path).ok();
    read
}

fn samples_duration(bytes: &[u8]) -> u64 {
    let rate = u64::from(WAVEFORM_RATE);
    let samples = bytes.len() as u64 / SAMPLE_BYTES as u64;
    samples * 1000 / rate.max(1)
}

pub(super) fn waveform_bars(bytes: &[u8]) -> Result<Vec<u8>> {
    if bytes.is_empty() {
        return Err(MediaError::Unsupported("empty audio stream".into()));
    }
    let samples: Vec<i16> = bytes
        .as_chunks::<SAMPLE_BYTES>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair))
        .collect();
    if samples.is_empty() {
        return Err(MediaError::Unsupported("empty audio stream".into()));
    }
    let chunk = samples.len().div_ceil(WAVEFORM_BARS).max(1);
    let mut bars = Vec::with_capacity(WAVEFORM_BARS);
    for bucket in samples.chunks(chunk).take(WAVEFORM_BARS) {
        let peak = bucket
            .iter()
            .map(|sample| (*sample).unsigned_abs())
            .max()
            .unwrap_or_default();
        let scaled = (u32::from(peak) * u32::from(WAVEFORM_MAX)
            / u32::from(SAMPLE_MAX.unsigned_abs()))
        .min(u32::from(WAVEFORM_MAX));
        bars.push(scaled as u8);
    }
    while bars.len() < WAVEFORM_BARS {
        bars.push(0);
    }
    Ok(bars)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn probe_args_pin_protocol_whitelist_and_input() {
        let input = PathBuf::from("/tmp/media/abc123");
        let args = probe_args(&input);
        let strings: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            strings
                .windows(2)
                .any(|pair| pair[0] == "-protocol_whitelist" && pair[1] == "file,pipe"),
            "probe 必须带 file,pipe 协议白名单: {strings:?}"
        );
        assert_eq!(
            strings.last().map(String::as_str),
            Some("/tmp/media/abc123")
        );
        assert!(strings.contains(&"-show_streams".to_string()));
    }

    #[test]
    fn probe_args_pin_format_whitelist_and_rejects_dangerous_formats() {
        let input = PathBuf::from("/tmp/media/abc123");
        let args = probe_args(&input);
        let strings: Vec<String> = args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let whitelist = strings
            .windows(2)
            .find(|pair| pair[0] == "-format_whitelist")
            .map(|pair| pair[1].as_str())
            .expect("probe 必须带 -format_whitelist");
        let allowed: Vec<&str> = whitelist.split(',').collect();
        // 常见本地安全容器/音频格式必须在白名单内。
        for safe in [
            "mov", "mp4", "m4a", "3gp", "3g2", "mj2", "matroska", "webm", "ogg", "mp3", "wav",
            "flac", "aac",
        ] {
            assert!(
                allowed.contains(&safe),
                "格式白名单应包含本地安全格式 {safe}"
            );
        }
        // 危险 demuxer/协议格式必须显式排除：concat/image2/tee/hls 可被用来读本地
        // 文件或拉网络，http/rtmp 等网络协议也不得出现在格式白名单里。
        for dangerous in [
            "concat", "image2", "tee", "hls", "http", "https", "rtmp", "rtsp", "ftp", "data",
            "subfile",
        ] {
            assert!(
                !allowed.contains(&dangerous),
                "格式白名单不得包含危险格式 {dangerous}"
            );
        }
        // 白名单值本身不得出现危险 token（防止通配/前缀绕过）。
        for dangerous in ["concat", "image2", "tee", "hls"] {
            assert!(
                !whitelist.contains(dangerous),
                "白名单字符串不得包含 {dangerous}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn probe_budget_limits_derive_from_budget() {
        let budget = Budget {
            max_input_bytes: 1,
            max_duration_ms: 2,
            max_pixels: 3,
            max_frames: 4,
            max_output_bytes: 5,
            timeout_ms: 6,
            cpu_seconds: 7,
            memory_bytes: 8,
        };
        let limits = child_rlimits(&budget);
        assert_eq!(limits.cpu_seconds, 7);
        assert_eq!(limits.memory_bytes, 8);
        assert_eq!(limits.fsize_bytes, 5, "probe FSIZE 必须显式取预算字段");
    }

    #[test]
    fn probe_json_applies_rlimits_before_spawn() {
        // 静态接线断言：probe_json 必须在 wait_with_deadline/spawn 前应用 rlimits，
        // 与 ffmpeg 三个渲染路径对齐，防止探测子进程漏掉资源上限。
        let source = include_str!("ffmpeg.rs");
        let probe = source
            .split("fn probe_json")
            .nth(1)
            .expect("probe_json 存在");
        assert!(
            probe.contains("Self::apply_rlimits(&mut cmd, budget)"),
            "probe_json 必须在 spawn 前应用 rlimits"
        );
    }

    #[test]
    fn waveform_render_applies_rlimits_before_spawn() {
        // 静态接线断言：render_waveform 必须在 wait_with_deadline 前应用 rlimits，
        // 与 thumbnail/playback 对齐，防止波形路径漏掉资源上限。
        let source = include_str!("ffmpeg.rs");
        let waveform = source
            .split("fn render_waveform")
            .nth(1)
            .expect("render_waveform 存在");
        assert!(
            waveform.contains("Self::apply_rlimits(&mut cmd, &request.budget)"),
            "render_waveform 必须应用 rlimits"
        );
    }
}
