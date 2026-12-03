//! 直播会话生命周期：开播、主播断网宽限 / 重连、停播与超时收尾。
//!
//! 这些方法都是 [`LiveServer`] 的固有方法，按"会话生命周期"职责从原
//! `live_session.rs` 原样搬来；幂等、宽限期与撤源顺序等行为不变。

use super::*;

impl<S: LiveSideEffects> LiveServer<S> {
    /// 开播。同一主播重复调用是幂等的（不重复写 Feed），但会换发新令牌。
    pub fn start(
        &mut self,
        host: &str,
        stream_id: &str,
        conv_id: &str,
        now_ms: u64,
    ) -> Result<LiveStart, LiveError> {
        if self.streams.contains_key(stream_id) {
            return self.start_existing(host, stream_id, now_ms);
        }
        let stream = LiveStream {
            id: stream_id.to_string(),
            conv_id: conv_id.to_string(),
            host: host.to_string(),
            state: LiveState::Live,
            generation: 1,
            started_at_ms: now_ms,
            ended_at_ms: None,
            viewers: BTreeMap::new(),
            cohosts: BTreeSet::new(),
            pending_cohosts: BTreeSet::new(),
            banned: BTreeSet::new(),
            reports: Vec::new(),
            reported_by: BTreeSet::new(),
            archive: false,
        };
        self.effects.feed_live(stream_id, host, now_ms);
        self.streams.insert(stream_id.to_string(), stream);
        self.publish_ticket(stream_id, host, now_ms, false)
    }

    /// 已存在的直播间：别人开不了，主播自己重复开是幂等/续接。
    fn start_existing(
        &mut self,
        host: &str,
        stream_id: &str,
        now_ms: u64,
    ) -> Result<LiveStart, LiveError> {
        let existing = self.streams.get(stream_id).ok_or(LiveError::NotFound)?;
        if existing.host != host {
            return Err(LiveError::Forbidden);
        }
        match existing.state {
            LiveState::Ended(_) => Err(LiveError::Ended),
            LiveState::Reconnecting { .. } => self.resume(host, stream_id, now_ms),
            LiveState::Live => self.publish_ticket(stream_id, host, now_ms, true),
        }
    }

    fn publish_ticket(
        &self,
        stream_id: &str,
        host: &str,
        now_ms: u64,
        already_live: bool,
    ) -> Result<LiveStart, LiveError> {
        let stream = self.streams.get(stream_id).ok_or(LiveError::NotFound)?;
        let token = self.issue(
            stream_id,
            host,
            "host",
            MediaScope::LivePublish,
            stream.generation,
            now_ms,
        )?;
        Ok(LiveStart {
            stream_id: stream_id.to_string(),
            publish_token: token,
            already_live,
        })
    }

    /// 观看：观众加入（同人同设备重复调用幂等）。
    ///
    /// `require_gesture = true` 时初始状态是 `AwaitingGesture`——浏览器没有
    /// 用户手势就不能自动播放，服务端不会把它算成"正在播放"。
    pub fn watch(
        &mut self,
        stream_id: &str,
        user: &str,
        device: &str,
        require_gesture: bool,
        now_ms: u64,
    ) -> Result<WatchTicket, LiveError> {
        let (generation, count, connections) = {
            let stream = self.live_mut(stream_id)?;
            if user == stream.host {
                return Err(LiveError::Forbidden);
            }
            if stream.banned.contains(user) {
                return Err(LiveError::Banned);
            }
            let playback = if require_gesture {
                PlaybackState::AwaitingGesture
            } else {
                PlaybackState::Buffering
            };
            let entry = stream.viewers.entry(user.to_string()).or_insert(Viewer {
                devices: BTreeMap::new(),
                joined_at_ms: now_ms,
            });
            entry
                .devices
                .entry(device.to_string())
                .or_insert(DeviceView {
                    playback,
                    joined_at_ms: now_ms,
                });
            (
                stream.generation,
                stream.viewer_count(),
                stream.connections(),
            )
        };
        let token = self.issue(
            stream_id,
            user,
            device,
            MediaScope::LiveWatch,
            generation,
            now_ms,
        )?;
        Ok(WatchTicket {
            token,
            stream_id: stream_id.to_string(),
            viewer_count: count,
            connections,
        })
    }

    /// 观众退房（或多设备中的一台退出）。返回剩余连接数；未知连接返回 `None`。
    pub fn leave(&mut self, stream_id: &str, user: &str, device: &str) -> Option<usize> {
        let stream = self.streams.get_mut(stream_id)?;
        let viewer = stream.viewers.get_mut(user)?;
        viewer.devices.remove(device)?;
        if viewer.devices.is_empty() {
            stream.viewers.remove(user);
            stream.cohosts.remove(user);
            stream.pending_cohosts.remove(user);
        }
        Some(stream.connections())
    }

    /// 主播断网：进入宽限期，观看端不会立即被踢。
    pub fn host_offline(
        &mut self,
        host: &str,
        stream_id: &str,
        now_ms: u64,
    ) -> Result<(), LiveError> {
        let stream = self.live_mut(stream_id)?;
        if stream.host != host {
            return Err(LiveError::Forbidden);
        }
        if let LiveState::Live = stream.state {
            stream.state = LiveState::Reconnecting {
                since_ms: now_ms,
                deadline_ms: now_ms.saturating_add(RECONNECT_GRACE_MS),
            };
        }
        Ok(())
    }

    /// 主播在宽限期内回来：代次前滚，旧推流令牌全部失效，换发新令牌。
    pub fn host_reconnect(
        &mut self,
        host: &str,
        stream_id: &str,
        now_ms: u64,
    ) -> Result<LiveStart, LiveError> {
        self.resume(host, stream_id, now_ms)
    }

    fn resume(&mut self, host: &str, stream_id: &str, now_ms: u64) -> Result<LiveStart, LiveError> {
        let (generation, resumed) = {
            let stream = self.live_mut(stream_id)?;
            if stream.host != host {
                return Err(LiveError::Forbidden);
            }
            stream.resume_generation(now_ms).ok_or(LiveError::Ended)?
        };
        if resumed {
            self.effects.feed_live(stream_id, host, now_ms);
        }
        let token = self.issue(
            stream_id,
            host,
            "host",
            MediaScope::LivePublish,
            generation,
            now_ms,
        )?;
        Ok(LiveStart {
            stream_id: stream_id.to_string(),
            publish_token: token,
            already_live: false,
        })
    }

    /// 宽限期到点仍未回来：结束直播、撤源、断开所有观看者。
    pub fn tick(&mut self, now_ms: u64) -> Vec<String> {
        let expired: Vec<String> = self
            .streams
            .iter()
            .filter(|(_, s)| match s.state {
                LiveState::Reconnecting { deadline_ms, .. } => now_ms >= deadline_ms,
                _ => false,
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in &expired {
            self.end_stream(id, LiveEndReason::HostLost, now_ms);
        }
        expired
    }

    /// 主播下播。重复调用幂等；`forced` 供治理侧强制停播。
    pub fn stop(
        &mut self,
        host: &str,
        stream_id: &str,
        now_ms: u64,
    ) -> Result<StopOutcome, LiveError> {
        let stream = self.streams.get(stream_id).ok_or(LiveError::NotFound)?;
        if stream.host != host {
            return Err(LiveError::Forbidden);
        }
        if stream.state.is_ended() {
            return Ok(StopOutcome {
                ended: true,
                already_ended: true,
                disconnected: Vec::new(),
            });
        }
        Ok(self.end_stream(stream_id, LiveEndReason::HostStopped, now_ms))
    }

    /// 运营/治理强制停播：不要求主播本人。
    pub fn force_stop(&mut self, stream_id: &str, now_ms: u64) -> Result<StopOutcome, LiveError> {
        let stream = self.streams.get(stream_id).ok_or(LiveError::NotFound)?;
        if stream.state.is_ended() {
            return Ok(StopOutcome {
                ended: true,
                already_ended: true,
                disconnected: Vec::new(),
            });
        }
        Ok(self.end_stream(stream_id, LiveEndReason::Forced, now_ms))
    }

    fn end_stream(&mut self, stream_id: &str, reason: LiveEndReason, now_ms: u64) -> StopOutcome {
        let Some(stream) = self.streams.get_mut(stream_id) else {
            return StopOutcome {
                ended: false,
                already_ended: true,
                disconnected: Vec::new(),
            };
        };
        if stream.state.is_ended() {
            return StopOutcome {
                ended: true,
                already_ended: true,
                disconnected: Vec::new(),
            };
        }
        // 第一动作是撤源：Feed 不能继续挂着一个不会再出帧的房间。
        self.effects.source_revoked(stream_id, now_ms);
        self.effects.feed_ended(stream_id, now_ms);
        if stream.archive {
            self.effects.archive_stopped(stream_id, now_ms);
        }
        stream.state = LiveState::Ended(reason);
        stream.ended_at_ms = Some(now_ms);
        stream.generation = stream.generation.saturating_add(1);
        let disconnected: Vec<String> = stream.viewers.keys().cloned().collect();
        stream.viewers.clear();
        stream.cohosts.clear();
        stream.pending_cohosts.clear();
        StopOutcome {
            ended: true,
            already_ended: false,
            disconnected,
        }
    }
}
