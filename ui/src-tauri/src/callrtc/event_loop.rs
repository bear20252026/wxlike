//! 通话主循环与副作用落地：UI 命令、媒体节拍、信令轮询、状态同步与收尾。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wxlike_rtc::host::{CallHost, Effect};

use super::audio::AudioSlot;
use super::connection::Connection;
use super::transport::Transport;
use super::{Cmd, EngineStatus, RelayCfg};

/// 一个副作用的落地结果：是否需要退出循环，以及要不要播放这帧音频。
#[derive(Default)]
struct Applied {
    ended: bool,
    audio: Option<Vec<u8>>,
}

/// 落地一个副作用。状态锁/发信令/媒体发送都在这里，主循环只负责串起来。
fn apply_effect(
    effect: Effect,
    conv: &str,
    conn: &Connection,
    transport: &mut Transport,
    status: &Arc<Mutex<EngineStatus>>,
) -> Applied {
    match effect {
        Effect::Signal(sig) => {
            if let Err(err) = conn.post(conv, &sig) {
                eprintln!("[call] 发送信令失败: {err}");
            }
        }
        Effect::Transmit { to, bytes } => transport.send(to, &bytes),
        Effect::Audio { payload, .. } => {
            return Applied {
                audio: Some(payload),
                ended: false,
            }
        }
        Effect::Connected { call_id } => {
            if let Ok(mut s) = status.lock() {
                s.connected = true;
                s.phase = "connected".into();
                s.call_id = call_id;
            }
            // 0.6.0 冻结：不再发射无订阅方的 call://rtc（见 finish_status 注释）。
        }
        Effect::Ended { call_id, .. } => {
            if let Ok(mut s) = status.lock() {
                s.connected = false;
                s.phase = "ended".into();
                s.call_id = call_id;
            }
            return Applied {
                ended: true,
                audio: None,
            };
        }
    }
    Applied::default()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run(
    cfg: RelayCfg,
    mut host: CallHost,
    mut transport: Transport,
    rx: Receiver<Cmd>,
    stop: Arc<AtomicBool>,
    status: Arc<Mutex<EngineStatus>>,
    first: Vec<Effect>,
) {
    let mut last_poll = Instant::now() - Duration::from_secs(1);
    let conn = Connection::new(&cfg);
    let conv = host.conv().to_string();
    let mut audio_frames = 0u64;
    let mut audio = AudioSlot::start();

    let mut pending: Vec<Effect> = first;
    while !stop.load(Ordering::SeqCst) {
        // 1. UI 命令
        drain_commands(&rx, &mut host, &status, &mut pending);

        // 2. 麦克风 → 编码 → 媒体（先喂再泵，编码帧能赶在同一轮发出去）
        audio.feed(&mut host);

        // 3. 推进时钟 + 媒体
        pending.extend(host.tick(Instant::now()));

        // 4. 收包（直连 socket 或 TURN 中继）
        pending.extend(transport.poll(&mut host));

        // 5. 信令：每 300ms 拉一次
        poll_signals(&conn, &mut host, &mut pending, &mut last_poll);

        // 6. 落地所有副作用
        let (ended, played) = apply_and_play(
            &mut pending,
            &conv,
            &conn,
            &mut transport,
            &status,
            &mut audio,
            audio_frames,
        );
        audio_frames = played;

        // 有新来电时把 call_id / ringing 同步进引擎内部状态（0.6.0 不发射事件）。
        sync_status(&host, &status, audio_frames, audio.sent());

        if ended {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    finish_status(&status);
}

fn drain_commands(
    rx: &Receiver<Cmd>,
    host: &mut CallHost,
    status: &Arc<Mutex<EngineStatus>>,
    pending: &mut Vec<Effect>,
) {
    while let Ok(cmd) = rx.try_recv() {
        pending.extend(handle_command(cmd, host, status));
    }
}

/// 落地副作用并播放音频；返回（是否挂断，已播放帧数）。
#[allow(clippy::too_many_arguments)]
fn apply_and_play(
    pending: &mut Vec<Effect>,
    conv: &str,
    conn: &Connection,
    transport: &mut Transport,
    status: &Arc<Mutex<EngineStatus>>,
    audio: &mut AudioSlot,
    frames: u64,
) -> (bool, u64) {
    let (ended, payloads) = apply_all(pending, conv, conn, transport, status);
    (ended, frames + audio.play_all(&payloads))
}

/// 把这一轮攒下的副作用全部落地；返回是否挂断与要播放的音频帧。
#[allow(clippy::too_many_arguments)]
fn apply_all(
    pending: &mut Vec<Effect>,
    conv: &str,
    conn: &Connection,
    transport: &mut Transport,
    status: &Arc<Mutex<EngineStatus>>,
) -> (bool, Vec<Vec<u8>>) {
    let mut ended = false;
    let mut played = Vec::new();
    for effect in pending.drain(..) {
        let applied = apply_effect(effect, conv, conn, transport, status);
        if let Some(payload) = applied.audio {
            played.push(payload);
        }
        ended |= applied.ended;
    }
    (ended, played)
}

/// 收一条 UI 命令，返回需要落地的副作用。
fn handle_command(cmd: Cmd, host: &mut CallHost, status: &Arc<Mutex<EngineStatus>>) -> Vec<Effect> {
    match cmd {
        Cmd::Accept => {
            let id = status.lock().map(|s| s.call_id.clone()).unwrap_or_default();
            host.accept(&id, None)
        }
        Cmd::Hangup | Cmd::Stop => {
            let mut all = Vec::new();
            for id in host.manager().live_calls() {
                all.extend(host.hangup(&id));
            }
            all
        }
    }
}

/// 每 300ms 拉一次信令中继，把新信令喂回 host。
fn poll_signals(
    conn: &Connection,
    host: &mut CallHost,
    pending: &mut Vec<Effect>,
    last_poll: &mut Instant,
) {
    if last_poll.elapsed() < Duration::from_millis(300) {
        return;
    }
    *last_poll = Instant::now();
    match conn.take(host.conv()) {
        Ok(signals) => {
            for sig in signals {
                pending.extend(host.handle_signal(sig));
            }
        }
        Err(err) => eprintln!("[call] 拉取信令失败: {err}"),
    }
}

/// 收尾：把引擎内部状态标成结束。
///
/// 0.6.0 范围冻结：WebRTC 媒体面延后、服务端通话保持 501 `Unavailable`，
/// `call://rtc` 在前端没有任何订阅方（死事件），因此这里**显式不再发射**。
/// 内部状态仍供 `CallEngine::status()` 快照命令读取；媒体面解冻时必须先接好订阅端
/// 再恢复发射（回归守卫见 `tests/store_orphan_events.rs`）。
fn finish_status(status: &Arc<Mutex<EngineStatus>>) {
    if let Ok(mut s) = status.lock() {
        s.active = false;
        s.connected = false;
        s.phase = "ended".into();
    }
}

/// 把 host 里"有没有响铃中的来电"同步进引擎内部状态。
///
/// 0.6.0 冻结：不再向 webview 发射无订阅方的 `call://rtc`（见 [`finish_status`]）；
/// 状态仅由 `CallEngine::status()` 快照命令读取。
fn sync_status(
    host: &CallHost,
    status: &Arc<Mutex<EngineStatus>>,
    audio_frames: u64,
    mic_frames: u64,
) {
    let live = host.manager().live_calls();
    if let Ok(mut s) = status.lock() {
        let ringing = live.iter().any(|id| host.manager().phase_of(id).is_some());
        let call_id = live.first().cloned().unwrap_or_default();
        if s.ringing != ringing || (s.call_id.is_empty() && !call_id.is_empty()) {
            s.ringing = ringing;
            if !call_id.is_empty() {
                s.call_id = call_id;
            }
        }
        let connected_peers = host.connected_count();
        if s.audio_frames != audio_frames
            || s.mic_frames != mic_frames
            || s.connected_peers != connected_peers
        {
            s.audio_frames = audio_frames;
            s.mic_frames = mic_frames;
            s.connected_peers = connected_peers;
        }
    }
}
