//! 群聊（Megolm）：`GroupState`、发送密钥轮换/导入、群消息加解密与重放水位。

use std::collections::HashMap;

use vodozemac::megolm::{GroupSession, InboundGroupSession, MegolmMessage, SessionKey};

use super::{
    Crypto, CryptoError, Result, Sealed, GROUP_INBOUND_GENERATIONS, GROUP_REPLAY_SPAN,
    GROUP_REPLAY_WINDOW, GROUP_SEEN_CAP,
};

/// Per-group crypto state. A member who speaks holds an outbound sender key
/// *and* inbound sessions per remote sender — speaking and listening are
/// independent, so every member can do both.
pub(super) struct GroupState {
    /// Our outbound sender key, if we speak in this group.
    pub(super) outbound: Option<GroupSession>,
    /// 每个远端发送者身份保留**多代**入站会话（轮换 sender key 后，旧
    /// session_id 的在途延迟消息仍可解密）；最旧一代先淘汰，上限
    /// [`GROUP_INBOUND_GENERATIONS`]（issue #634 P2-7）。
    pub(super) inbound: HashMap<String, Vec<InboundGroupSession>>,
}

impl Crypto {
    // -------------------------------------------------------------------------
    // groups (Megolm sender keys)
    // -------------------------------------------------------------------------

    /// Starts speaking in a group; returns our shareable sender key.
    pub fn start_group(&mut self, group_id: &str) -> String {
        let session = GroupSession::new(Default::default());
        let key = session.session_key().to_base64();
        let entry = self
            .groups
            .entry(group_id.to_string())
            .or_insert_with(|| GroupState {
                outbound: None,
                inbound: HashMap::new(),
            });
        entry.outbound = Some(session);
        key
    }

    /// Membership changed: rotate so a newly added member cannot read history.
    pub fn rotate_group(&mut self, group_id: &str) -> Result<String> {
        let Some(state) = self.groups.get_mut(group_id) else {
            return Err(CryptoError::UnknownGroup);
        };
        if state.outbound.is_none() {
            return Err(CryptoError::ReadOnlyGroup);
        }
        let fresh = GroupSession::new(Default::default());
        let key = fresh.session_key().to_base64();
        state.outbound = Some(fresh);
        Ok(key)
    }

    /// Records a peer's sender key. Sharing happens over the recipient's 1:1
    /// session with that peer — never through the server.
    pub fn import_group_key(
        &mut self,
        group_id: &str,
        sender_identity: &str,
        key_b64: &str,
    ) -> Result<()> {
        let key =
            SessionKey::from_base64(key_b64).map_err(|e| CryptoError::BadKey(e.to_string()))?;
        let inbound = InboundGroupSession::new(&key, Default::default());
        let session_id = inbound.session_id();
        let state = self
            .groups
            .entry(group_id.to_string())
            .or_insert_with(|| GroupState {
                outbound: None,
                inbound: HashMap::new(),
            });
        let sessions = state
            .inbound
            .entry(sender_identity.to_string())
            .or_default();
        // 同一 session_id 重复导入（重发/重试）就地替换，不重复堆积。
        if let Some(pos) = sessions.iter().position(|s| s.session_id() == session_id) {
            sessions[pos] = inbound;
        } else {
            sessions.push(inbound);
            // 有界保留多代：超出上限淘汰最旧一代（Vec 按导入时间有序）。
            while sessions.len() > GROUP_INBOUND_GENERATIONS {
                sessions.remove(0);
            }
        }
        Ok(())
    }

    pub fn encrypt_group(&mut self, group_id: &str, plaintext: &[u8]) -> Result<Sealed> {
        let state = self
            .groups
            .get_mut(group_id)
            .ok_or(CryptoError::UnknownGroup)?;
        match state.outbound.as_mut() {
            Some(session) => Ok(Sealed {
                pre_key: false,
                body: session.encrypt(plaintext).to_base64(),
            }),
            None => Err(CryptoError::ReadOnlyGroup),
        }
    }

    /// Opens a group message and reports which sender's key did it.
    ///
    /// Megolm indices must be monotonic per sender session; vodozemac checks the
    /// MAC but leaves replay accounting to us. 精确重复在有界窗口内拒绝；低于水位
    /// 但落在回溯跨度内的合法乱序消息允许投递（issue #634 P2-7）。
    pub fn decrypt_group(&mut self, group_id: &str, sealed: &Sealed) -> Result<(String, Vec<u8>)> {
        let message =
            MegolmMessage::from_base64(&sealed.body).map_err(|_| CryptoError::Malformed)?;
        // 先在 groups 借用内完成解密并取出 owned 结果，再碰水位表，避免跨字段借用冲突。
        let found = {
            let Some(state) = self.groups.get_mut(group_id) else {
                return Err(CryptoError::UnknownGroup);
            };
            let mut found = None;
            for (sender, sessions) in state.inbound.iter_mut() {
                for session in sessions.iter_mut() {
                    if let Ok(plain) = session.decrypt(&message) {
                        // The session id separates sender-key generations.
                        found = Some((sender.clone(), session.session_id(), plain));
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            match found {
                Some(x) => x,
                None if state.inbound.is_empty() && state.outbound.is_some() => {
                    // We only hold our own sender key; we cannot read our own traffic.
                    return Err(CryptoError::ReadOnlyGroup);
                }
                None => return Err(CryptoError::DecryptFailed),
            }
        };
        let (sender, session_id, plain) = found;

        let key = (group_id.to_string(), sender.clone(), session_id.clone());
        if !self.admit_group_index(&key, plain.message_index) {
            return Err(CryptoError::Replay);
        }
        self.mark_group_seen(key.clone(), plain.message_index);
        self.record_group_index(&key, plain.message_index);
        Ok((sender, plain.plaintext))
    }

    /// 乱序/重放准入（issue #634 P2-7）：
    /// * 最近已投递窗口内的精确重复 → 拒绝；
    /// * 低于水位但在 [`GROUP_REPLAY_SPAN`] 回溯跨度内的索引 → 允许（合法延迟乱序）；
    /// * 远低于水位的旧索引 → 拒绝（重放/过期）。
    pub(super) fn admit_group_index(&self, key: &(String, String, String), idx: u32) -> bool {
        if self
            .group_seen_recent
            .get(key)
            .is_some_and(|seen| seen.contains(&idx))
        {
            return false;
        }
        if let Some(wm) = self.group_seen.get(key).copied() {
            if idx <= wm && wm.saturating_sub(idx) > GROUP_REPLAY_SPAN {
                return false;
            }
        }
        true
    }

    /// 记录一次成功投递的索引，供精确去重窗口使用（有界 LRU）。
    pub(super) fn record_group_index(&mut self, key: &(String, String, String), idx: u32) {
        let seen = self.group_seen_recent.entry(key.clone()).or_default();
        if !seen.contains(&idx) {
            seen.push_back(idx);
        }
        while seen.len() > GROUP_REPLAY_WINDOW {
            seen.pop_front();
        }
    }

    /// M-6：水位写入带容量上限，长驻进程内存不再随会话数单调增长。
    /// H-30：更新已存在键只推进水位、不追加重复 order 项。
    /// P2-7：更新同时把键移到队尾（LRU），活跃会话在容量淘汰时存活；水位只增不减，
    /// 乱序到达的旧索引不会把水位往下拉。
    pub(super) fn mark_group_seen(&mut self, key: (String, String, String), idx: u32) {
        if let Some(current) = self.group_seen.get_mut(&key) {
            if idx > *current {
                *current = idx;
            }
            if let Some(pos) = self.group_seen_order.iter().position(|k| k == &key) {
                self.group_seen_order.remove(pos);
            }
            self.group_seen_order.push_back(key);
            return;
        }
        if self.group_seen.len() >= GROUP_SEEN_CAP {
            if let Some(oldest) = self.group_seen_order.pop_front() {
                self.group_seen.remove(&oldest);
                self.group_seen_recent.remove(&oldest);
            }
        }
        self.group_seen_order.push_back(key.clone());
        self.group_seen.insert(key, idx);
    }

    pub fn group_session_id(&self, group_id: &str) -> Option<String> {
        let state = self.groups.get(group_id)?;
        if let Some(out) = state.outbound.as_ref() {
            return Some(out.session_id());
        }
        state
            .inbound
            .values()
            .find_map(|sessions| sessions.last())
            .map(|s| s.session_id())
    }

    /// Whether we can read this group at all (i.e. we hold someone's sender key).
    pub fn can_read_group(&self, group_id: &str) -> bool {
        self.groups
            .get(group_id)
            .is_some_and(|s| s.inbound.values().any(|v| !v.is_empty()))
    }
}
