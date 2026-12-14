//! 通话引擎：把 `wxlike_rtc::host::CallHost` 接到真实网络与 UI 上。
//!
//! 分工：
//! * `CallHost`（rtc crate）——纯逻辑，返回"该发什么、发到哪"；
//! * 本模块——唯一碰 socket / HTTP / 事件的地方，跑在一个专用 OS 线程上。
//!
//! 为什么用阻塞线程而不是 tokio 任务：`ureq` 是同步客户端，`MediaSession`
//! 需要 10ms 量级的固定节拍。混进 async 运行时要不停 `spawn_blocking`，
//! 反而更容易把节拍拖歪。一个线程 + `UdpSocket::set_nonblocking` + 10ms
//! 睡眠，节奏稳定且代码只有一屏。
//!
//! 打开 `audio` feature 时还会接上真实声卡：麦克风 → Opus → `write_audio`，
//! `Effect::Audio` → Opus 解码 → 扬声器。没有声卡（CI / 无头）时这一步静默
//! 跳过，引擎照常跑，只是听不见声音。
//!
//! 线程里的循环每轮做四件事：
//! 1. 收 UI 命令（接听 / 挂断）；
//! 2. `host.tick` 推进状态机与媒体，把 `Transmit` 真发出去；
//! 3. 非阻塞收 UDP 包喂回 `host`；
//! 4. 每 300ms 拉一次信令中继，同时把要发的信令 POST 上去。
//!
//! 拆分说明：TURN 凭据（[`turn`]）、声卡腿（[`audio`]）、媒体传输（[`transport`]）、
//! 信令连接（[`connection`]）与主循环副作用（[`event_loop`]）分在兄弟子模块；公开面仍由
//! `callrtc` 根模块暴露（[`CallEngine`]、[`Cmd`]、[`EngineStatus`]、[`RelayCfg`]），
//! `ui/src-tauri/src/commands.rs` 与 `lib.rs` 的调用点不需要改。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use tauri::AppHandle;
use wxlike_rtc::host::CallHost;

mod audio;
mod connection;
mod event_loop;
mod transport;
mod turn;

use event_loop::run;
use transport::Transport;

/// UI 引擎句柄的锁只保护短临界区；中毒时继续使用内部值，
/// 避免一次线程失败把整个通话引擎变成不可用。
fn lock_or_recover<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// UI → 引擎的命令。
pub enum Cmd {
    Accept,
    Hangup,
    Stop,
}

/// 引擎对外的状态快照（UI 直接渲染）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct EngineStatus {
    pub active: bool,
    pub conv: String,
    pub call_id: String,
    /// 是否还有一通"响铃中"的来电（决定 UI 要不要显示接听按钮）。
    pub ringing: bool,
    pub connected: bool,
    pub phase: String,
    /// 收到的音频帧计数（没有声卡时也能证明媒体面在流动）。
    pub audio_frames: u64,
    /// 本端麦克风编码后送出的帧数（`audio` feature 关闭时恒为 0）。
    pub mic_frames: u64,
    /// 本通通话的对端总数（1 = 一对一直聊，>1 = 多方 mesh）。
    pub peers: usize,
    /// 其中已连通的对端数。
    pub connected_peers: usize,
}

/// 引擎句柄，挂在 Tauri 的 managed state 里。
#[derive(Default)]
pub struct CallEngine {
    stop: Arc<AtomicBool>,
    tx: Mutex<Option<Sender<Cmd>>>,
    status: Arc<Mutex<EngineStatus>>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
}

/// 连服务端中继所需的最小上下文。
#[derive(Clone)]
pub struct RelayCfg {
    pub base: String,
    pub token: String,
}

impl CallEngine {
    pub fn status(&self) -> EngineStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// 发起通话：每个对端一条媒体会话，返回各自的本地 call_id。
    ///
    /// 0.6.0 范围冻结：WebRTC 媒体面延后，`app` 不再用于发射 `call://rtc` 死事件
    /// （前端无订阅方）；保留参数以维持命令层调用签名，媒体面解冻时再恢复事件发射。
    pub fn start(
        &self,
        _app: AppHandle,
        cfg: RelayCfg,
        me: String,
        conv: String,
        peers: Vec<String>,
        video: bool,
    ) -> Result<Vec<String>, String> {
        self.shutdown();
        if peers.is_empty() {
            return Err("没有可呼叫的对端".into());
        }

        let transport = Transport::open(&cfg)?;
        let mut host = CallHost::new(me, conv.clone(), transport.local());
        let (call_ids, effects) = host.start_many(&peers, video);
        let call_id = call_ids.first().cloned().unwrap_or_default();

        let (tx, rx) = channel();
        *lock_or_recover(&self.tx) = Some(tx);
        self.stop.store(false, Ordering::SeqCst);
        *lock_or_recover(&self.status) = EngineStatus {
            active: true,
            conv: conv.clone(),
            call_id: call_id.clone(),
            ringing: false,
            connected: false,
            phase: "calling".into(),
            audio_frames: 0,
            mic_frames: 0,
            peers: peers.len(),
            connected_peers: 0,
        };

        let stop = self.stop.clone();
        let status = self.status.clone();
        let handle = std::thread::Builder::new()
            .name("wxlike-call".into())
            .spawn(move || {
                run(cfg, host, transport, rx, stop, status, effects);
            })
            .map_err(|e| format!("启动通话线程失败: {e}"))?;
        *lock_or_recover(&self.join) = Some(handle);
        Ok(call_ids)
    }

    pub fn send(&self, cmd: Cmd) {
        if let Some(tx) = lock_or_recover(&self.tx).as_ref() {
            let _ = tx.send(cmd);
        }
    }

    pub fn accept(&self) {
        self.send(Cmd::Accept);
    }

    pub fn hangup(&self) {
        self.send(Cmd::Hangup);
    }

    /// 停线程（幂等）。挂断后调用，避免线程泄漏。
    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.send(Cmd::Stop);
        if let Some(handle) = lock_or_recover(&self.join).take() {
            let _ = handle.join();
        }
        if let Ok(mut s) = self.status.lock() {
            *s = EngineStatus::default();
        }
    }
}

impl Drop for CallEngine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}
