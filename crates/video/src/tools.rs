//! 外部工具发现与限时执行：进程组超时杀、Linux rlimit、临时目录预算与 ffprobe。

use std::io::Read as _;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use anyhow::Context as _;

use super::probe::Probe;

/// 外部工具单次执行上限。ffprobe 应该秒级返回；ffmpeg 走大视频时给足
/// 25 分钟，但仍低于 H-20 的 stale-running 阈值（30 分钟）。
pub const FFPROBE_TIMEOUT: Duration = Duration::from_secs(30);

pub const FFMPEG_TIMEOUT: Duration = Duration::from_secs(25 * 60);

const TOOL_VERSION_TIMEOUT: Duration = Duration::from_secs(10);

const TOOL_POLL: Duration = Duration::from_millis(20);

/// 单次转码临时目录上限（源 + 各档 MP4 + HLS 分片 + 缩略图）。
pub const MAX_TRANSCODE_BYTES: u64 = 12 * 1024 * 1024 * 1024;

/// 单个外部工具进程的 CPU 硬上限（秒）；与命令 deadline 同量级。
/// 只被 `#[cfg(target_os = "linux")]` 的 setrlimit 分支使用，按同一 cfg 收口（否则其它平台上是死代码）。
#[cfg(target_os = "linux")]
const TOOL_CPU_LIMIT_SECS: u64 = 25 * 60;

/// 单个输出文件上限；HLS 分片/MP4 都不应该接近这个值。
#[cfg(target_os = "linux")]
const TOOL_FSIZE_LIMIT: u64 = 4 * 1024 * 1024 * 1024;

/// 外部工具地址空间上限（Linux）；防止病态媒体把 ffmpeg 吃成 OOM killer。
#[cfg(target_os = "linux")]
const TOOL_AS_LIMIT: u64 = 8 * 1024 * 1024 * 1024;

fn tool(env_key: &str, default: &str) -> String {
    std::env::var(env_key).unwrap_or_else(|_| default.to_string())
}

pub fn ffmpeg_bin() -> String {
    tool("WXLIKE_FFMPEG", "ffmpeg")
}

pub fn ffprobe_bin() -> String {
    tool("WXLIKE_FFPROBE", "ffprobe")
}

/// Whether the external tools resolve — used by the `--ignored` tests to
/// bail with a clear message instead of a confusing spawn failure.
pub fn tools_available() -> bool {
    for bin in [ffmpeg_bin(), ffprobe_bin()] {
        let mut cmd = Command::new(&bin);
        cmd.arg("-version");
        let Ok(out) = run_limited(cmd, TOOL_VERSION_TIMEOUT, &bin, false) else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
    }
    true
}

pub(super) fn ffprobe(source: &Path) -> anyhow::Result<Probe> {
    let mut cmd = Command::new(ffprobe_bin());
    cmd.args([
        "-v",
        "quiet",
        // 上传的是本地文件；禁止 ffprobe 跟随远端协议（H-19 协议白名单）。
        "-protocol_whitelist",
        "file,pipe",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ])
    .arg(source);
    let out = run_limited(
        cmd,
        FFPROBE_TIMEOUT,
        "ffprobe (is ffmpeg installed? set WXLIKE_FFPROBE)",
        true,
    )
    .context("spawn ffprobe")?;
    anyhow::ensure!(out.status.success(), "ffprobe failed on the upload");
    serde_json::from_slice(&out.stdout).context("parse ffprobe json")
}

/// 递归统计目录字节数；只用于转码临时目录。
fn dir_bytes(path: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        let meta = match entry.metadata() {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        if meta.is_dir() {
            total = total.saturating_add(dir_bytes(&entry.path()));
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

pub(super) fn ensure_dir_budget(path: &Path) -> anyhow::Result<()> {
    ensure_dir_budget_at(path, MAX_TRANSCODE_BYTES)
}

fn ensure_dir_budget_at(path: &Path, max: u64) -> anyhow::Result<()> {
    let used = dir_bytes(path);
    anyhow::ensure!(
        used <= max,
        "transcode temp dir uses {used} bytes, over the {max}-byte budget"
    );
    Ok(())
}

pub(super) fn run_tool(bin: &str, args: &[&str]) -> anyhow::Result<()> {
    let mut cmd = Command::new(bin);
    // 源/目标都是本机路径；HLS 输出也只走 file。禁掉 http/rtmp 等协议，
    // 防止恶意媒体把 ffmpeg 变成出站客户端。
    cmd.args(["-protocol_whitelist", "file,pipe"]);
    cmd.args(args);
    let out =
        run_limited(cmd, FFMPEG_TIMEOUT, bin, false).with_context(|| format!("spawn {bin}"))?;
    anyhow::ensure!(out.status.success(), "{bin} exited non-zero");
    Ok(())
}

/// 限时执行外部工具，超时杀**整个进程组**。
///
/// ffmpeg 的转码进程会再起子进程；只 kill 直接子进程会留下孤儿占着 CPU/磁盘。
/// Unix 上让子进程自成一组（`process_group(0)`），超时对负 pid 发 SIGKILL。
/// 读取管道放在进程退出之后：ffprobe 的输出很小，不会先写满管道再卡死。
fn run_limited(
    mut cmd: Command,
    timeout: Duration,
    label: &str,
    capture_stdout: bool,
) -> anyhow::Result<Output> {
    configure_tool_command(&mut cmd, capture_stdout);
    let mut child = cmd.spawn().with_context(|| format!("spawn {label}"))?;
    let status = wait_with_timeout(&mut child, timeout, label)?;
    let stdout = read_child_stdout(&mut child, capture_stdout)?;
    Ok(Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

/// 配置外部工具：stdout 可丢弃，stderr 一律丢弃；Unix 上让子进程自成
/// 进程组，超时才能对负 pid 发 SIGKILL，连 ffmpeg 的子进程一起收掉。
fn configure_tool_command(cmd: &mut Command, capture_stdout: bool) {
    cmd.stdout(if capture_stdout {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
        #[cfg(target_os = "linux")]
        install_linux_limits(cmd);
    }
}

#[cfg(target_os = "linux")]
fn install_linux_limits(cmd: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    // pre_exec 在 fork 后 exec 前执行；只在这里设置子进程自己的
    // rlimit，不影响 hub 本体。
    unsafe {
        cmd.pre_exec(move || {
            let cpu = libc::rlimit {
                rlim_cur: TOOL_CPU_LIMIT_SECS,
                rlim_max: TOOL_CPU_LIMIT_SECS,
            };
            let fsize = libc::rlimit {
                rlim_cur: TOOL_FSIZE_LIMIT,
                rlim_max: TOOL_FSIZE_LIMIT,
            };
            let address = libc::rlimit {
                rlim_cur: TOOL_AS_LIMIT,
                rlim_max: TOOL_AS_LIMIT,
            };
            if libc::setrlimit(libc::RLIMIT_CPU, &cpu) != 0
                || libc::setrlimit(libc::RLIMIT_FSIZE, &fsize) != 0
                || libc::setrlimit(libc::RLIMIT_AS, &address) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn wait_with_timeout(
    child: &mut Child,
    timeout: Duration,
    label: &str,
) -> anyhow::Result<ExitStatus> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        if started.elapsed() >= timeout {
            kill_tool_group(child);
            let _ = child.wait();
            anyhow::bail!(
                "{label} timed out after {}s",
                timeout.as_secs_f64().round() as u64
            );
        }
        std::thread::sleep(TOOL_POLL);
    }
}

fn kill_tool_group(child: &mut Child) {
    #[cfg(unix)]
    unsafe {
        // 负 pid 表示整个进程组；子进程已退出时 ESRCH 也无害。
        libc::kill(-(child.id() as i32), libc::SIGKILL);
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
}

fn read_child_stdout(child: &mut Child, capture_stdout: bool) -> anyhow::Result<Vec<u8>> {
    let mut stdout = Vec::new();
    if !capture_stdout {
        return Ok(stdout);
    }
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_end(&mut stdout)?;
    }
    Ok(stdout)
}

#[cfg(all(test, unix))]
mod tool_timeout_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    #[test]
    fn external_tool_timeout_kills_the_process_tree() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-tool-timeout-{}-{}",
            std::process::id(),
            wxlike_core::types::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("hang.sh");
        // 子进程 sleep 在同一个进程组；只 kill 直接子进程会留下它。
        std::fs::write(&script, "#!/bin/sh\nsleep 30 &\necho $! > \"$1\"\nwait\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let pidfile = dir.join("child.pid");

        let mut cmd = Command::new(&script);
        cmd.arg(&pidfile);
        let started = Instant::now();
        let err = run_limited(cmd, Duration::from_millis(120), "fake-ffmpeg", false).unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "超时必须及时返回: {err:#}"
        );
        assert!(format!("{err:#}").contains("timed out"), "{err:#}");

        // 等脚本把 sleep 的 pid 写出来，再确认整组都被 SIGKILL。
        for _ in 0..50 {
            if pidfile.is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let pid: i32 = std::fs::read_to_string(&pidfile)
            .expect("pid file")
            .trim()
            .parse()
            .expect("pid");
        std::thread::sleep(Duration::from_millis(100));
        let alive = unsafe { libc::kill(pid, 0) == 0 };
        assert!(!alive, "sleep 子进程仍活着（pid {pid}）");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn temp_dir_budget_rejects_oversize_output() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-budget-{}-{}",
            std::process::id(),
            wxlike_core::types::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("artifact.bin");
        let file = std::fs::File::create(&f).unwrap();
        file.set_len(2 * 1024 * 1024).unwrap();
        let err = ensure_dir_budget_at(&dir, 1024 * 1024).unwrap_err();
        assert!(format!("{err:#}").contains("budget"), "{err:#}");
        ensure_dir_budget_at(&dir, 4 * 1024 * 1024).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }
}
