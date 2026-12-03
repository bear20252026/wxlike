//! 观众与连麦互动：观看 / 退房、连麦申请与审批、举报、封禁、归档与播放状态机。
//!
//! 这些方法都是 [`LiveServer`] 的固有方法，按"观众与连麦管理"职责从原
//! `live_session.rs` 原样搬来；观众去重、连麦名单与播放迁移规则不变。

use super::*;

impl<S: LiveSideEffects> LiveServer<S> {
    /// 连麦申请（观众发起，主播审批）。
    pub fn request_cohost(
        &mut self,
        stream_id: &str,
        user: &str,
        _now_ms: u64,
    ) -> Result<bool, LiveError> {
        let stream = self.live_mut(stream_id)?;
        if stream.banned.contains(user) {
            return Err(LiveError::Banned);
        }
        if user == stream.host {
            return Err(LiveError::Forbidden);
        }
        if !stream.viewers.contains_key(user) {
            return Err(LiveError::NotWatching);
        }
        if stream.cohosts.contains(user) {
            return Ok(false);
        }
        Ok(stream.pending_cohosts.insert(user.to_string()))
    }

    /// 主播批准连麦：换发 `LiveCohost` 令牌（允许上行，但只能用于这路直播）。
    pub fn approve_cohost(
        &mut self,
        host: &str,
        stream_id: &str,
        user: &str,
        device: &str,
        now_ms: u64,
    ) -> Result<String, LiveError> {
        let generation = {
            let stream = self.live_mut(stream_id)?;
            if stream.host != host {
                return Err(LiveError::Forbidden);
            }
            if stream.banned.contains(user) {
                return Err(LiveError::Banned);
            }
            if !stream.pending_cohosts.remove(user) && !stream.cohosts.contains(user) {
                return Err(LiveError::Forbidden);
            }
            if !stream.is_watching(user, device) {
                return Err(LiveError::NotWatching);
            }
            stream.cohosts.insert(user.to_string());
            stream.generation
        };
        self.issue(
            stream_id,
            user,
            device,
            MediaScope::LiveCohost,
            generation,
            now_ms,
        )
        .map_err(LiveError::from)
    }

    /// 取消连麦。令牌不需要逐个吊销：校验时会查当前连麦名单。
    pub fn revoke_cohost(
        &mut self,
        host: &str,
        stream_id: &str,
        user: &str,
    ) -> Result<bool, LiveError> {
        let stream = self.live_mut(stream_id)?;
        if stream.host != host {
            return Err(LiveError::Forbidden);
        }
        stream.pending_cohosts.remove(user);
        Ok(stream.cohosts.remove(user))
    }

    /// 举报。同一举报人对同一路直播只计一次，避免刷量。
    pub fn report(
        &mut self,
        stream_id: &str,
        reporter: &str,
        reason: &str,
        now_ms: u64,
    ) -> Result<usize, LiveError> {
        let stream = self.live_mut(stream_id)?;
        if stream.banned.contains(reporter) || !stream.viewers.contains_key(reporter) {
            return Err(LiveError::NotWatching);
        }
        if stream.reported_by.insert(reporter.to_string()) {
            stream.reports.push(LiveReport {
                reporter: reporter.to_string(),
                reason: reason.to_string(),
                at_ms: now_ms,
            });
        }
        Ok(stream.reports.len())
    }

    /// 主播封禁观众：立即断开其全部设备并移出连麦名单。
    pub fn ban(
        &mut self,
        host: &str,
        stream_id: &str,
        user: &str,
        _now_ms: u64,
    ) -> Result<usize, LiveError> {
        let stream = self.live_mut(stream_id)?;
        if stream.host != host {
            return Err(LiveError::Forbidden);
        }
        if user == stream.host {
            return Err(LiveError::Forbidden);
        }
        stream.banned.insert(user.to_string());
        stream.cohosts.remove(user);
        stream.pending_cohosts.remove(user);
        Ok(stream.viewers.remove(user).map_or(0, |v| v.devices.len()))
    }

    /// 开场/停用归档（G04）。重复设置返回当前状态且不重复调用端口。
    pub fn set_archive(
        &mut self,
        host: &str,
        stream_id: &str,
        enabled: bool,
        now_ms: u64,
    ) -> Result<bool, LiveError> {
        let stream = self.live_mut(stream_id)?;
        if stream.host != host {
            return Err(LiveError::Forbidden);
        }
        if stream.archive == enabled {
            return Ok(enabled);
        }
        stream.archive = enabled;
        if enabled {
            self.effects.archive_started(stream_id, now_ms);
        } else {
            self.effects.archive_stopped(stream_id, now_ms);
        }
        Ok(enabled)
    }

    /// 播放状态机。只接受有意义的迁移，其余显式报错。
    pub fn set_playback(
        &mut self,
        stream_id: &str,
        user: &str,
        device: &str,
        next: PlaybackState,
        now_ms: u64,
    ) -> Result<PlaybackState, LiveError> {
        let stream = self.live_mut(stream_id)?;
        let view = stream
            .viewers
            .get_mut(user)
            .and_then(|v| v.devices.get_mut(device))
            .ok_or(LiveError::NotWatching)?;
        let current = view.playback;
        let allowed = match (current, next) {
            (a, b) if a == b => true,
            (_, PlaybackState::AwaitingGesture) => true,
            (PlaybackState::AwaitingGesture, PlaybackState::Buffering) => true,
            (PlaybackState::Buffering | PlaybackState::Stalled { .. }, PlaybackState::Playing) => {
                true
            }
            (PlaybackState::Playing, PlaybackState::Stalled { .. }) => true,
            (PlaybackState::Playing | PlaybackState::Stalled { .. }, PlaybackState::Buffering) => {
                true
            }
            _ => false,
        };
        if !allowed {
            return Err(LiveError::BadPlayback(current));
        }
        view.playback = match next {
            PlaybackState::Stalled { since_ms: 0 } => PlaybackState::Stalled { since_ms: now_ms },
            other => other,
        };
        Ok(view.playback)
    }

    pub fn playback(
        &self,
        stream_id: &str,
        user: &str,
        device: &str,
    ) -> Result<PlaybackState, LiveError> {
        self.stream(stream_id)
            .ok_or(LiveError::NotFound)?
            .playback(user, device)
            .ok_or(LiveError::NotWatching)
    }
}
