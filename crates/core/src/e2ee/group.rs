//! 群聊（Megolm）：`GroupState`、发送密钥轮换/导入、群消息加解密与重放水位。

use std::collections::HashMap;

use vodozemac::megolm::{GroupSession, InboundGroupSession, MegolmMessage, SessionKey};

use super::{Crypto, CryptoError, Result, Sealed, GROUP_SEEN_CAP};

/// Per-group crypto state. A member who speaks holds an outbound sender key
/// *and* one inbound session per remote sender — speaking and listening are
/// independent, so every member can do both.
pub(super) struct GroupState {
    /// Our outbound sender key, if we speak in this group.
    pub(super) outbound: Option<GroupSession>,
    /// One inbound session per remote sender identity.
    pub(super) inbound: HashMap<String, InboundGroupSession>,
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
        self.groups
            .entry(group_id.to_string())
            .or_insert_with(|| GroupState {
                outbound: None,
                inbound: HashMap::new(),
            })
            .inbound
            .insert(sender_identity.to_string(), inbound);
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
    /// Megolm indices must be monotonic per sender; vodozemac checks the MAC
    /// but leaves replay accounting to us, so a re-delivered index is refused.
    pub fn decrypt_group(&mut self, group_id: &str, sealed: &Sealed) -> Result<(String, Vec<u8>)> {
        let message =
            MegolmMessage::from_base64(&sealed.body).map_err(|_| CryptoError::Malformed)?;
        let state = self
            .groups
            .get_mut(group_id)
            .ok_or(CryptoError::UnknownGroup)?;
        let mut found = None;
        for (sender, session) in state.inbound.iter_mut() {
            if let Ok(plain) = session.decrypt(&message) {
                // The session id separates sender-key generations.
                found = Some((sender.clone(), session.session_id(), plain));
                break;
            }
        }
        let (sender, session_id, plain) = match found {
            Some(x) => x,
            None if state.inbound.is_empty() && state.outbound.is_some() => {
                // We only hold our own sender key; we cannot read our own traffic.
                return Err(CryptoError::ReadOnlyGroup);
            }
            None => return Err(CryptoError::DecryptFailed),
        };

        let watermark = self
            .group_seen
            .get(&(group_id.to_string(), sender.clone(), session_id.clone()))
            .copied();
        if watermark.is_some_and(|wm| plain.message_index <= wm) {
            return Err(CryptoError::Replay);
        }
        self.mark_group_seen(
            (group_id.to_string(), sender.clone(), session_id),
            plain.message_index,
        );
        Ok((sender, plain.plaintext))
    }

    /// M-6：水位写入带 FIFO 上限，长驻进程内存不再随会话数单调增长。
    /// H-30: updating an existing key only advances its watermark; it must not
    /// evict an unrelated key or append a second order entry (the old
    /// `len >= cap` branch did both once the same session sent a newer index).
    pub(super) fn mark_group_seen(&mut self, key: (String, String, String), idx: u32) {
        if let Some(current) = self.group_seen.get_mut(&key) {
            *current = idx;
            return;
        }
        if self.group_seen.len() >= GROUP_SEEN_CAP {
            if let Some(oldest) = self.group_seen_order.pop_front() {
                self.group_seen.remove(&oldest);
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
        state.inbound.values().next().map(|s| s.session_id())
    }

    /// Whether we can read this group at all (i.e. we hold someone's sender key).
    pub fn can_read_group(&self, group_id: &str) -> bool {
        self.groups
            .get(group_id)
            .is_some_and(|s| !s.inbound.is_empty())
    }
}
