//! G09-05 直播/观看的服务端裁决。
//!
//! 直播与通话共享媒体栈与 SFU，但**权限面必须分开**：主播、观众、连麦者
//! 拿的是三种 `MediaScope` 的短时令牌（`LivePublish` / `LiveWatch` /
//! `LiveCohost`），call scope 的令牌进不了直播间，观众令牌也永远不含上行
//! 麦克风权限。
//!
//! 关键行为：
//!
//! * 观众计数按**用户**去重，多设备只增加连接数，不虚增人气；
//! * 主播断网有 `RECONNECT_GRACE_MS` 宽限期，重连后令牌代次前滚，
//!   超时则结束并释放全部观看连接；
//! * 停播是同步动作：先撤 G05 Feed 的源，再结束归档任务并踢掉观看者；
//! * 弱网恢复是显式状态机（Buffering / Playing / Stalled / AwaitingGesture），
//!   浏览器自动播放被拦截时宁可停在 `AwaitingGesture`，也不假装在播。
//!
//! 拆分说明：会话生命周期（`lifecycle`）、观众与连麦互动（`viewers`）、
//! 令牌校验与续期（`tokens`）分在子模块里，共用 [`LiveStream`] 的字段与
//! [`LiveServer`] 的内部原语。公开面仍由 `crate::live_session` 暴露——
//! `lib.rs` 的 `pub mod live_session` 不变，外部调用点不需要改。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::token::{MediaScope, MediaTokenInput, TokenError, TokenSigner};

mod lifecycle;
mod tokens;
mod viewers;

/// 主播断网后保留直播间的宽限期。
pub const RECONNECT_GRACE_MS: u64 = 60_000;
/// 观看/推流令牌的默认寿命；长直播由客户端续签。
pub const LIVE_TOKEN_TTL_MS: u64 = 120_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveEndReason {
    /// 主播主动下播。
    HostStopped,
    /// 断网宽限期结束仍未回来。
    HostLost,
    /// 房间被运营/治理强制停播。
    Forced,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum LiveState {
    Live,
    Reconnecting { since_ms: u64, deadline_ms: u64 },
    Ended(LiveEndReason),
}

impl LiveState {
    pub fn is_live(&self) -> bool {
        matches!(self, Self::Live)
    }

    pub fn is_ended(&self) -> bool {
        matches!(self, Self::Ended(_))
    }

    pub fn end_reason(&self) -> Option<LiveEndReason> {
        match self {
            Self::Ended(reason) => Some(*reason),
            _ => None,
        }
    }
}

/// 播放状态。只把 `Playing` 当"在播"，其余都是需要 UI 明说的恢复态。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case", tag = "playback")]
pub enum PlaybackState {
    Buffering,
    Playing,
    Stalled {
        since_ms: u64,
    },
    /// 浏览器要求用户手势后才能出声/播放。
    AwaitingGesture,
}

impl PlaybackState {
    pub fn is_playing(self) -> bool {
        self == Self::Playing
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LiveReport {
    pub reporter: String,
    pub reason: String,
    pub at_ms: u64,
}

#[derive(Clone, Debug)]
struct DeviceView {
    playback: PlaybackState,
    joined_at_ms: u64,
}

#[derive(Clone, Debug)]
pub(super) struct Viewer {
    devices: BTreeMap<String, DeviceView>,
    joined_at_ms: u64,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LiveError {
    #[error("stream not found")]
    NotFound,
    #[error("not permitted for this live stream")]
    Forbidden,
    #[error("live stream already ended")]
    Ended,
    #[error("user is banned from this live stream")]
    Banned,
    #[error("live stream is not live")]
    NotLive,
    #[error("user is not watching this stream")]
    NotWatching,
    #[error("invalid playback transition from {0:?}")]
    BadPlayback(PlaybackState),
    #[error("token rejected: {0}")]
    Token(#[from] TokenError),
}

/// G05 Feed / G04 录播的端口。实现方负责真正写 Feed、起停归档任务；
/// 本模块只保证调用顺序与幂等。
pub trait LiveSideEffects {
    fn feed_live(&mut self, stream_id: &str, host: &str, now_ms: u64);
    fn feed_ended(&mut self, stream_id: &str, now_ms: u64);
    /// 停播/超时的第一动作：立刻撤掉媒体源，避免 Feed 还挂着死流。
    fn source_revoked(&mut self, stream_id: &str, now_ms: u64);
    fn archive_started(&mut self, _stream_id: &str, _now_ms: u64) {}
    fn archive_stopped(&mut self, _stream_id: &str, _now_ms: u64) {}
}

/// 没有接 Feed/G04 时的空实现（例如只做媒体转发的单元测试环境）。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopSideEffects;

impl LiveSideEffects for NoopSideEffects {
    fn feed_live(&mut self, _stream_id: &str, _host: &str, _now_ms: u64) {}
    fn feed_ended(&mut self, _stream_id: &str, _now_ms: u64) {}
    fn source_revoked(&mut self, _stream_id: &str, _now_ms: u64) {}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveStart {
    pub stream_id: String,
    pub publish_token: String,
    pub already_live: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchTicket {
    pub token: String,
    pub stream_id: String,
    /// 去重后的观众人数。
    pub viewer_count: usize,
    /// 实际观看连接数（同人多设备会 > viewer_count）。
    pub connections: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StopOutcome {
    pub ended: bool,
    pub already_ended: bool,
    /// 被断开的观看用户（去重）。
    pub disconnected: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct LiveStream {
    pub(super) id: String,
    pub(super) conv_id: String,
    pub(super) host: String,
    pub(super) state: LiveState,
    pub(super) generation: u64,
    pub(super) started_at_ms: u64,
    pub(super) ended_at_ms: Option<u64>,
    pub(super) viewers: BTreeMap<String, Viewer>,
    pub(super) cohosts: BTreeSet<String>,
    pub(super) pending_cohosts: BTreeSet<String>,
    pub(super) banned: BTreeSet<String>,
    pub(super) reports: Vec<LiveReport>,
    pub(super) reported_by: BTreeSet<String>,
    pub(super) archive: bool,
}

impl LiveStream {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn conv_id(&self) -> &str {
        &self.conv_id
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn state(&self) -> &LiveState {
        &self.state
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn started_at_ms(&self) -> u64 {
        self.started_at_ms
    }

    pub fn ended_at_ms(&self) -> Option<u64> {
        self.ended_at_ms
    }

    /// 观众去重人数。
    pub fn viewer_count(&self) -> usize {
        self.viewers.len()
    }

    /// 观看连接数（同一用户多设备分别计数）。
    pub fn connections(&self) -> usize {
        self.viewers.values().map(|v| v.devices.len()).sum()
    }

    pub fn viewers(&self) -> Vec<&str> {
        self.viewers.keys().map(String::as_str).collect()
    }

    pub fn is_watching(&self, user: &str, device: &str) -> bool {
        self.viewers
            .get(user)
            .is_some_and(|v| v.devices.contains_key(device))
    }

    pub fn playback(&self, user: &str, device: &str) -> Option<PlaybackState> {
        self.viewers
            .get(user)
            .and_then(|v| v.devices.get(device))
            .map(|d| d.playback)
    }

    /// 该观众首次进入的时间（多设备时取最早）。
    pub fn viewer_since(&self, user: &str) -> Option<u64> {
        self.viewers.get(user).map(|v| v.joined_at_ms)
    }

    /// 某台设备开始观看的时间。
    pub fn device_since(&self, user: &str, device: &str) -> Option<u64> {
        self.viewers
            .get(user)
            .and_then(|v| v.devices.get(device))
            .map(|d| d.joined_at_ms)
    }

    pub fn cohosts(&self) -> Vec<&str> {
        self.cohosts.iter().map(String::as_str).collect()
    }

    pub fn is_cohost(&self, user: &str) -> bool {
        self.cohosts.contains(user)
    }

    pub fn pending_cohosts(&self) -> Vec<&str> {
        self.pending_cohosts.iter().map(String::as_str).collect()
    }

    pub fn is_banned(&self, user: &str) -> bool {
        self.banned.contains(user)
    }

    pub fn reports(&self) -> &[LiveReport] {
        &self.reports
    }

    pub fn is_archiving(&self) -> bool {
        self.archive
    }

    /// 宽限期内恢复推流：代次前滚，正在播的观看端回落到 Buffering。
    /// 宽限期已过或已结束返回 `None`。
    pub(super) fn resume_generation(&mut self, now_ms: u64) -> Option<(u64, bool)> {
        match self.state {
            LiveState::Live => Some((self.generation, false)),
            LiveState::Reconnecting { deadline_ms, .. } if now_ms <= deadline_ms => {
                self.generation = self.generation.saturating_add(1);
                self.state = LiveState::Live;
                self.soften_playback();
                Some((self.generation, true))
            }
            _ => None,
        }
    }

    /// 主播回来意味着流可能已经换路：不能假装画面还在播。
    fn soften_playback(&mut self) {
        for viewer in self.viewers.values_mut() {
            for d in viewer.devices.values_mut() {
                if d.playback == PlaybackState::Playing {
                    d.playback = PlaybackState::Buffering;
                }
            }
        }
    }
}

/// 直播服务：一进程内可同时有多个直播间。
pub struct LiveServer<S: LiveSideEffects> {
    pub(super) signer: TokenSigner,
    pub(super) effects: S,
    pub(super) streams: HashMap<String, LiveStream>,
}

impl<S: LiveSideEffects> LiveServer<S> {
    pub fn new(signer: TokenSigner, effects: S) -> Self {
        Self {
            signer,
            effects,
            streams: HashMap::new(),
        }
    }

    pub fn stream(&self, stream_id: &str) -> Option<&LiveStream> {
        self.streams.get(stream_id)
    }

    pub fn effects(&self) -> &S {
        &self.effects
    }

    pub fn effects_mut(&mut self) -> &mut S {
        &mut self.effects
    }

    pub(super) fn stream_mut(&mut self, stream_id: &str) -> Result<&mut LiveStream, LiveError> {
        self.streams.get_mut(stream_id).ok_or(LiveError::NotFound)
    }

    pub(super) fn live_mut(&mut self, stream_id: &str) -> Result<&mut LiveStream, LiveError> {
        let s = self.stream_mut(stream_id)?;
        if s.state.is_ended() {
            return Err(LiveError::Ended);
        }
        Ok(s)
    }
    pub(super) fn issue(
        &self,
        stream_id: &str,
        user: &str,
        device: &str,
        scope: MediaScope,
        generation: u64,
        now_ms: u64,
    ) -> Result<String, TokenError> {
        self.signer.issue_for(&MediaTokenInput {
            call: stream_id,
            user,
            device,
            scope,
            generation,
            now_ms,
            ttl_ms: LIVE_TOKEN_TTL_MS,
        })
    }
}
