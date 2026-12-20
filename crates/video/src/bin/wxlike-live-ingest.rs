//! wxlike-live-ingest — 直播**接入节点**（E2）。
//!
//! # 它做什么
//!
//! 把一路实时源（RTMP 拉流、RTSP、或任何 ffmpeg 读得动的输入）切成 MPEG-TS
//! 分片，逐片推给 video-service 的直播打包面：
//!
//! ```text
//! OBS ──RTMP──▶ 终止节点(Xiu/ffmpeg) ──rtmp://…──▶ 本节点 ──HTTP PUT 分片──▶ wxlike-server
//!                                                                     └──▶ /live/{channel}/index.m3u8
//! ```
//!
//! # 为什么协议不在本仓库里
//!
//! ADR-21 与 `docs/p5-report.md`：不在进程内跑媒体服务器。本节点只做"终止之后"
//! 的搬运与实测时长，HLS 清单与窗口由服务端的 `crates/video/src/live.rs` 生成
//! ——这样两个进程只有一份窗口真相，改窗口策略不用同时改两处。
//!
//! # 用法
//!
//! ```bash
//! # 开播（拿到 channel_id、私有 stream_key 与 ingest_token）
//! RESP=$(curl -s -X POST http://127.0.0.1:8099/api/live/{channel}/start \
//!        -H "authorization: Bearer $TOKEN" -d '{"recording":false}')
//! CH=$(echo "$RESP" | jq -r .session.channel_id)
//! KEY=$(echo "$RESP" | jq -r .session.stream_key)
//! TOK=$(echo "$RESP" | jq -r .ingest_token)
//!
//! # RTMP 源仍用私有 stream_key 终止到外部媒体节点；推给 video 边缘时
//! # 路径只用公开 channel id，stream_key 经 x-wxlike-stream-key 头传递。
//! cargo run -p wxlike-video --bin wxlike-live-ingest -- \
//!     --source rtmp://127.0.0.1:1935/live/$KEY \
//!     --channel $CH --stream-key $KEY --token $TOK \
//!     --server http://127.0.0.1:8099 --segment-seconds 4
//! ```
//!
//! 退出码即结论：0 = 正常收尾（已写 `#EXT-X-ENDLIST`）；非 0 = 有分片没推上去或
//! ffmpeg 异常退出，stderr 说明原因。**不静默丢片**。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use wxlike_video::{LIVE_SEGMENT_MS_HEADER, LIVE_STREAM_KEY_HEADER, LIVE_TOKEN_HEADER};

/// 默认切片时长（秒）。与服务端 `LIVE_TARGET_MS` 一致。
const DEFAULT_SEGMENT_SECONDS: u32 = 4;
/// 单片推送重试次数（不含首次）。直播对延迟敏感，重试太多不如丢一片继续跑。
const PUSH_ATTEMPTS: u32 = 3;
/// 重试间隔基数（毫秒），线性递增。
/// 单次推送超时（秒）。
const PUSH_TIMEOUT_SECS: u64 = 15;

const PUSH_RETRY_MS: u64 = 250;
/// 轮询分片文件的间隔。
const POLL_MS: u64 = 120;
/// ffmpeg 无输出多久后认定它卡死（毫秒）。0 = 不检测。
const STALL_EXIT_MS: u64 = 60_000;

/// 运行参数。
struct Config {
    /// ffmpeg 读得动的输入：`rtmp://…`、`rtsp://…`、本地文件（自测用）
    source: String,
    /// 公开频道 id（开播响应里的 `session.channel_id`）；用于边缘路由路径
    channel: String,
    /// 平台开播时下发的私有流密钥；只经 `x-wxlike-stream-key` 头传递，不进 URL
    stream_key: String,
    /// 平台开播时下发的自包含推流凭据 `<exp_ms>.<hmac>`
    token: String,
    /// video-service 地址
    server: String,
    segment_seconds: u32,
    /// 分片暂存目录（默认临时目录下的 `wxlike-ingest-{channel}`）
    work_dir: PathBuf,
}

fn main() {
    if let Err(err) = run() {
        eprintln!("wxlike-live-ingest 退出: {err:#}");
        std::process::exit(1);
    }
}

/// 推一个已写完的分片；失败时记下文件名，不中断整路直播。
fn push_segment(packager: &Packager, seg: &Path, lost: &mut Vec<String>) -> bool {
    match packager.push(seg) {
        Ok(()) => true,
        Err(err) => {
            eprintln!("分片 {} 推送失败: {err:#}", seg.display());
            lost.push(
                seg.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
            false
        }
    }
}

fn run() -> anyhow::Result<()> {
    let cfg = Config::from_args()?;
    std::fs::create_dir_all(&cfg.work_dir)
        .with_context(|| format!("create work dir {}", cfg.work_dir.display()))?;
    println!(
        "接入节点启动: source={} channel={} server={} 切片={}s 暂存={}",
        cfg.source,
        cfg.channel,
        cfg.server,
        cfg.segment_seconds,
        cfg.work_dir.display()
    );

    let pattern = cfg.work_dir.join("seg_%05d.ts");
    let mut child = spawn_ffmpeg(&cfg, &pattern)?;
    let packager = Packager::new(&cfg);
    let mut next_index: usize = 0;
    let mut lost: Vec<String> = Vec::new();
    let mut last_change = Instant::now();

    follow(
        &cfg,
        &mut child,
        &packager,
        &mut next_index,
        &mut lost,
        &mut last_change,
    )?;
    drain_tail(&cfg, &packager, &mut next_index, &mut lost);

    let status = child.wait().with_context(|| "wait ffmpeg")?;
    match packager.stop() {
        Ok(()) => println!("已通知服务端停播（清单已写 #EXT-X-ENDLIST）"),
        Err(err) => eprintln!("通知停播失败: {err:#}"),
    }
    check_outcome(next_index, &lost, status)
}

/// 跟着 ffmpeg 的分片产出：只推已经写完的片，卡死就退出。
fn follow(
    cfg: &Config,
    child: &mut Child,
    packager: &Packager,
    next_index: &mut usize,
    lost: &mut Vec<String>,
    last_change: &mut Instant,
) -> anyhow::Result<()> {
    loop {
        let running = child.try_wait().with_context(|| "poll ffmpeg")?.is_none();
        let next = path_at(&cfg.work_dir, *next_index);
        // 只推已经写完的片：下一片出现（或 ffmpeg 已退出）才算写完
        let ready =
            next.is_file() && (!running || path_at(&cfg.work_dir, *next_index + 1).is_file());
        if !ready {
            if !running {
                return Ok(());
            }
            if STALL_EXIT_MS > 0 && last_change.elapsed() > Duration::from_millis(STALL_EXIT_MS) {
                anyhow::bail!(
                    "ffmpeg {STALL_EXIT_MS}ms 没有产出新分片，判定卡死（源断了？），退出以免一直占着这路流"
                );
            }
            std::thread::sleep(Duration::from_millis(POLL_MS));
            continue;
        }
        if push_segment(packager, &next, lost) {
            *last_change = Instant::now();
        }
        *next_index += 1;
        std::fs::remove_file(&next).ok();
    }
}

/// 收尾：把还没推的碎片推完（失败的文件名已由 `push_segment` 记下）。
fn drain_tail(cfg: &Config, packager: &Packager, next_index: &mut usize, lost: &mut Vec<String>) {
    while path_at(&cfg.work_dir, *next_index).is_file() {
        let seg = path_at(&cfg.work_dir, *next_index);
        push_segment(packager, &seg, lost);
        std::fs::remove_file(&seg).ok();
        *next_index += 1;
    }
}

/// 一个分片都没产出、或丢了分片，都要让进程失败退出（不留下半成品）。
fn check_outcome(next_index: usize, lost: &[String], status: ExitStatus) -> anyhow::Result<()> {
    if next_index == 0 {
        anyhow::bail!("ffmpeg 一个分片都没产出（source 读不到？），不留下半成品");
    }
    if !lost.is_empty() {
        anyhow::bail!(
            "ffmpeg 退出码 {status:?}，但有 {} 个分片没推上去: {:?}",
            lost.len(),
            lost
        );
    }
    println!("正常收尾，共推送 {next_index} 片");
    Ok(())
}

impl Config {
    fn from_args() -> anyhow::Result<Self> {
        let mut source: Option<String> = None;
        let mut channel: Option<String> = None;
        let mut stream_key: Option<String> = None;
        let mut token: Option<String> = None;
        let mut server = Some("http://127.0.0.1:8099".to_string());
        let mut segment_seconds = DEFAULT_SEGMENT_SECONDS;
        let mut work_dir: Option<PathBuf> = None;
        let mut args = std::env::args().skip(1);
        while let Some(flag) = args.next() {
            let mut value = || {
                args.next()
                    .ok_or_else(|| anyhow::anyhow!("{flag} 需要一个值"))
            };
            match flag.as_str() {
                "--source" => source = Some(value()?),
                "--channel" => channel = Some(value()?),
                "--stream-key" => stream_key = Some(value()?),
                "--token" => token = Some(value()?),
                "--server" => server = Some(value()?),
                "--segment-seconds" => {
                    segment_seconds = value()?
                        .parse()
                        .with_context(|| "--segment-seconds 必须是整数")?
                }
                "--work-dir" => work_dir = Some(PathBuf::from(value()?)),
                other => anyhow::bail!("未知参数 {other}"),
            }
        }
        let channel = channel.context("缺 --channel（平台开播响应里的 session.channel_id）")?;
        let stream_key = stream_key.context("缺 --stream-key（平台开播时下发的私有推流密钥）")?;
        let source = source.context("缺 --source（RTMP 拉流地址或任何 ffmpeg 读得动的输入）")?;
        let token = token.context("缺 --token（平台开播时下发的自包含推流凭据）")?;
        anyhow::ensure!(segment_seconds >= 1, "--segment-seconds 至少 1 秒");
        let base = server.unwrap_or_default().trim_end_matches('/').to_string();
        let work_dir = work_dir
            .unwrap_or_else(|| std::env::temp_dir().join(format!("wxlike-ingest-{channel}")));
        Ok(Self {
            source,
            channel,
            stream_key,
            token,
            server: base,
            segment_seconds,
            work_dir,
        })
    }
}

/// 第 `index` 个分片的路径（与 ffmpeg 的 `seg_%05d.ts` 命名一致）。
fn path_at(dir: &Path, index: usize) -> PathBuf {
    dir.join(format!("seg_{index:05}.ts"))
}

fn spawn_ffmpeg(cfg: &Config, pattern: &Path) -> anyhow::Result<std::process::Child> {
    let status = Command::new(wxlike_video::ffmpeg_bin())
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            &cfg.source,
            // 不重编码：接入节点不该是算力瓶颈，转码是 VOD 流水线的事
            "-c",
            "copy",
            "-f",
            "segment",
            "-segment_format",
            "mpegts",
            "-segment_time",
            &cfg.segment_seconds.to_string(),
            "-reset_timestamps",
            "1",
            pattern.to_str().context("ffmpeg pattern path")?,
        ])
        .stdin(Stdio::null())
        // stderr 继承：ffmpeg 的错误要让人在终端看见
        .stdout(Stdio::null())
        .spawn()
        .with_context(|| format!("spawn ffmpeg ({} 在 PATH 吗？)", wxlike_video::ffmpeg_bin()))?;
    Ok(status)
}

/// 服务端直播打包面的客户端。
struct Packager {
    base: String,
    /// 公开频道 id：拼进观众可见的路由路径
    channel: String,
    /// 私有流密钥：只放进 `x-wxlike-stream-key` 请求头，不进 URL
    stream_key: String,
    token: String,
}

impl Packager {
    fn new(cfg: &Config) -> Self {
        Self {
            base: cfg.server.clone(),
            channel: cfg.channel.clone(),
            stream_key: cfg.stream_key.clone(),
            token: cfg.token.clone(),
        }
    }

    /// 推一片：时长由 ffprobe 实测后随头带过去（服务端不猜时长）。
    fn push(&self, segment: &Path) -> anyhow::Result<()> {
        let name = segment
            .file_name()
            .context("segment has no file name")?
            .to_string_lossy()
            .to_string();
        let duration_ms = measured_duration_ms(segment)?;
        let bytes =
            std::fs::read(segment).with_context(|| format!("read {}", segment.display()))?;
        let url = format!("/live/{}/segment/{name}", self.channel);
        self.send("PUT", &url, &bytes, Some(duration_ms))
    }

    /// 停播。
    fn stop(&self) -> anyhow::Result<()> {
        self.send("POST", &format!("/live/{}/stop", self.channel), b"", None)
    }

    fn send(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        duration_ms: Option<u64>,
    ) -> anyhow::Result<()> {
        let url = format!("{}{path}", self.base);
        let mut last_err = None;
        for attempt in 0..=PUSH_ATTEMPTS {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(PUSH_RETRY_MS * u64::from(attempt)));
            }
            match self.push_once(&url, method, body, duration_ms) {
                Ok(()) => return Ok(()),
                Err(PushFailure::Fatal(err)) => return Err(err),
                Err(PushFailure::Retry(err)) => last_err = Some(err),
            }
        }
        Err(last_err.unwrap_or_else(|| anyhow::anyhow!("推送失败")))
    }

    /// 单次推送：成功、可重试失败、不可重试失败三态。
    fn push_once(
        &self,
        url: &str,
        method: &str,
        body: &[u8],
        duration_ms: Option<u64>,
    ) -> Result<(), PushFailure> {
        // ureq 3：`set` → `header`，`response.status()` 是 `http::StatusCode`，
        // 比较用 `as_u16()`。超时在下面的 agent 上设。
        let mut request = match method {
            "PUT" => ureq::put(url),
            "POST" => ureq::post(url),
            other => return Err(PushFailure::Fatal(anyhow::anyhow!("internal: {other}"))),
        };
        request = request
            .config()
            .timeout_global(Some(Duration::from_secs(PUSH_TIMEOUT_SECS)))
            .build();
        let mut request = request
            .header(LIVE_TOKEN_HEADER, &self.token)
            // 私有 stream_key 只走请求头；路由路径里只有公开 channel id。
            .header(LIVE_STREAM_KEY_HEADER, &self.stream_key)
            .header("content-type", "video/mp2t");
        if let Some(ms) = duration_ms {
            request = request.header(LIVE_SEGMENT_MS_HEADER, ms.to_string());
        }
        // send(&[u8])：TS 是二进制，走字符串会被按 UTF-8 改写而损坏
        match request.send(body) {
            Ok(response) if response.status().is_success() => Ok(()),
            Ok(response) => {
                let code = response.status().as_u16();
                let err = anyhow::anyhow!("服务端回了 {code}");
                // 4xx 是配置/凭据问题，重试不会变好——一次就退
                if (400..500).contains(&code) {
                    Err(PushFailure::Fatal(err))
                } else {
                    Err(PushFailure::Retry(err))
                }
            }
            Err(err) => Err(PushFailure::Retry(anyhow::anyhow!("{err}"))),
        }
    }
}

/// 单次推送的失败分类：`Fatal` 不再重试，`Retry` 交给外层退避。
enum PushFailure {
    Fatal(anyhow::Error),
    Retry(anyhow::Error),
}

/// ffprobe 实测分片时长（毫秒）。
fn measured_duration_ms(segment: &Path) -> anyhow::Result<u64> {
    let out = Command::new(wxlike_video::ffprobe_bin())
        .args(["-v", "quiet", "-print_format", "json", "-show_format"])
        .arg(segment)
        .stderr(Stdio::piped())
        .output()
        .with_context(|| {
            format!(
                "spawn ffprobe ({} 在 PATH 吗？)",
                wxlike_video::ffprobe_bin()
            )
        })?;
    if !out.status.success() {
        let mut pipe = std::io::stderr();
        let _ = pipe.write_all(&out.stderr);
        anyhow::bail!("ffprobe 失败于 {}", segment.display());
    }
    let probe: wxlike_video::Probe =
        serde_json::from_slice(&out.stdout).context("parse ffprobe json")?;
    let ms = probe.duration_ms()?;
    anyhow::ensure!(ms > 0, "ffprobe 报出 0 时长：{segment:?}");
    Ok(u64::from(ms))
}
