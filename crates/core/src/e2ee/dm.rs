//! 1:1 会话：`DmState` 记账（链位置、在途停放、重放窗口）与 `Crypto` 的
//! 单聊加密/解密、乱序停放恢复及会话查询。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use vodozemac::olm::{Message, OlmMessage, PreKeyMessage, Session, SessionConfig};

use super::bundle::{parse_pub, PreKeyBundle};
use super::{Crypto, CryptoError, Result, Sealed, PENDING_WINDOW, SEEN_WINDOW};

/// Per-peer 1:1 session plus the bookkeeping vodozemac leaves to us:
/// where each receiving chain stands, what is parked, what already decrypted.
pub(super) struct DmState {
    pub(super) session: Session,
    /// ratchet key (b64) -> highest chain index successfully delivered.
    pub(super) chain_pos: HashMap<String, u64>,
    /// Ahead-of-turn messages, keyed by (ratchet key, chain index).
    pub(super) parked: BTreeMap<(String, u64), Sealed>,
    /// Plaintexts recovered from `parked` by later arrivals, in order.
    recovered: Vec<Vec<u8>>,
    /// Recently decrypted bodies (replay guard) + insertion order for eviction.
    seen: HashSet<String>,
    seen_order: VecDeque<String>,
}

impl DmState {
    pub(super) fn new(session: Session) -> Self {
        Self {
            session,
            chain_pos: HashMap::new(),
            parked: BTreeMap::new(),
            recovered: Vec::new(),
            seen: HashSet::new(),
            seen_order: VecDeque::new(),
        }
    }

    /// Records a decrypted body; `false` means we saw it before (replay).
    fn mark_seen(&mut self, body: &str) -> bool {
        if self.seen.contains(body) {
            return false;
        }
        if self.seen_order.len() >= SEEN_WINDOW {
            if let Some(oldest) = self.seen_order.pop_front() {
                self.seen.remove(&oldest);
            }
        }
        self.seen.insert(body.to_string());
        self.seen_order.push_back(body.to_string());
        true
    }
}

impl Crypto {
    /// Encrypts to a peer, establishing a session on the first message.
    ///
    /// Only the opening message is a pre-key message. vodozemac would keep
    /// wrapping every send in a pre-key until it hears back — each referencing
    /// the same one-time key the receiver consumed on the first — so we unwrap
    /// repeats to the inner normal message. Callers must make sure the opening
    /// message actually arrives (retry it) or the peer can never establish.
    pub fn encrypt_dm(
        &mut self,
        peer_user_id: &str,
        peer_bundle: &PreKeyBundle,
        plaintext: &[u8],
    ) -> Result<Sealed> {
        let had_session = self.dm.contains_key(peer_user_id);
        if !had_session {
            // Zero-trust key directory (docs/threat-model.md): the bundle came
            // from the server, which may have swapped the identity key. Only
            // a signature by the owner's Ed25519 key makes it usable. This
            // fails closed — an unsigned or tampered bundle never starts a
            // session, mirroring `encrypt_dm_existing`'s no-plaintext rule.
            peer_bundle.verify_signature()?;
            let identity = parse_pub(&peer_bundle.identity)?;
            let otk = peer_bundle
                .one_time_keys
                .first()
                .map(|k| parse_pub(k))
                .transpose()?
                .ok_or(CryptoError::NoPreKey)?;
            let session = self
                .device
                .account
                .create_outbound_session(SessionConfig::default(), identity, otk)
                .map_err(|e| CryptoError::BadKey(e.to_string()))?;
            self.dm
                .insert(peer_user_id.to_string(), DmState::new(session));
        }

        let state = self
            .dm
            .get_mut(peer_user_id)
            .ok_or(CryptoError::NoSession)?;
        let message = state
            .session
            .encrypt(plaintext)
            .map_err(|_| CryptoError::DecryptFailed)?;
        Ok(match message {
            OlmMessage::PreKey(pre_key) if had_session => Sealed {
                pre_key: false,
                body: pre_key.message().to_base64(),
            },
            OlmMessage::PreKey(pre_key) => Sealed {
                pre_key: true,
                body: pre_key.to_base64(),
            },
            OlmMessage::Normal(m) => Sealed {
                pre_key: false,
                body: m.to_base64(),
            },
        })
    }

    /// 用**已有会话**加密；没有会话就是错误（`NoSession`）。
    ///
    /// 与 [`Crypto::encrypt_dm`] 的区别只有一点，但很关键：**它不会新建会话，
    /// 也不需要 bundle**。秘密聊天里"第二次及以后的消息"必须走这条——
    /// 以前调用层自己判断 `has_session_with` 然后传 `bundle = None`，
    /// 结果落进了"没有 bundle 就发明文"的分支（issue #4）。
    ///
    /// fail closed：会话不存在时报错，绝不退化成明文。
    pub fn encrypt_dm_existing(&mut self, peer_user_id: &str, plaintext: &[u8]) -> Result<Sealed> {
        let state = self
            .dm
            .get_mut(peer_user_id)
            .ok_or(CryptoError::NoSession)?;
        let message = state
            .session
            .encrypt(plaintext)
            .map_err(|_| CryptoError::DecryptFailed)?;
        Ok(match message {
            // 已有会话却产生 PreKey 消息是 olm 的正常行为（对方还没回），
            // 但**不能**标成 `pre_key: true`：那会让接收方以为要新建会话。
            OlmMessage::PreKey(pre_key) => Sealed {
                pre_key: false,
                body: pre_key.message().to_base64(),
            },
            OlmMessage::Normal(m) => Sealed {
                pre_key: false,
                body: m.to_base64(),
            },
        })
    }

    /// Opens a message from `peer_user_id`, creating the inbound session when
    /// the message carries a pre-key.
    ///
    /// An ahead-of-turn message returns [`CryptoError::NotNext`] and is parked
    /// (up to [`PENDING_WINDOW`] per peer); it decrypts automatically once the
    /// gap fills — collect it with [`Crypto::take_recovered`].
    pub fn decrypt_dm(&mut self, peer_user_id: &str, sealed: &Sealed) -> Result<Vec<u8>> {
        if sealed.pre_key {
            return self.decrypt_pre_key(peer_user_id, sealed);
        }
        let message = Message::from_base64(&sealed.body).map_err(|_| CryptoError::Malformed)?;
        self.deliver_normal(peer_user_id, message, sealed.body.clone())
    }

    fn decrypt_pre_key(&mut self, peer_user_id: &str, sealed: &Sealed) -> Result<Vec<u8>> {
        let pre_key =
            PreKeyMessage::from_base64(&sealed.body).map_err(|_| CryptoError::Malformed)?;

        // A repeated pre-key from a libolm-style peer: if we already hold the
        // session it establishes, ride the existing chain instead of trying to
        // consume the one-time key a second time (which cannot work).
        if let Some(state) = self.dm.get(peer_user_id) {
            if state.seen.contains(&sealed.body) {
                return Err(CryptoError::Replay);
            }
            if state.session.session_keys() == pre_key.session_keys() {
                let inner = pre_key.message().clone();
                let body = sealed.body.clone();
                return self.deliver_normal(peer_user_id, inner, body);
            }
        }

        let result = self
            .device
            .account
            .create_inbound_session(SessionConfig::default(), pre_key.identity_key(), &pre_key)
            .map_err(|_| CryptoError::DecryptFailed)?;
        let rk = pre_key.message().ratchet_key().to_base64();
        let idx = pre_key.message().chain_index();
        let mut state = DmState::new(result.session);
        // Anything parked for the previous session can never decrypt now.
        state.chain_pos.insert(rk, idx);
        if !state.mark_seen(&sealed.body) {
            return Err(CryptoError::Replay);
        }
        let plaintext = result.plaintext;
        self.dm.insert(peer_user_id.to_string(), state);
        self.drain_parked(peer_user_id);
        Ok(plaintext)
    }

    /// Delivers a normal message, enforcing turn order per ratchet chain.
    fn deliver_normal(
        &mut self,
        peer_user_id: &str,
        message: Message,
        body: String,
    ) -> Result<Vec<u8>> {
        let rk = message.ratchet_key().to_base64();
        let idx = message.chain_index();

        let ahead = {
            let Some(state) = self.dm.get(peer_user_id) else {
                return Err(CryptoError::NoSession);
            };
            match state.chain_pos.get(&rk) {
                Some(&last) => idx > last + 1,
                // A ratchet key we have not seen is a new chain (the peer
                // replied); its first message is accepted at any index.
                None => false,
            }
        };
        if ahead {
            self.park(peer_user_id, rk, idx, body);
            return Err(CryptoError::NotNext);
        }

        let state = self
            .dm
            .get_mut(peer_user_id)
            .ok_or(CryptoError::NoSession)?;
        if state.seen.contains(&body) {
            return Err(CryptoError::Replay);
        }
        match state.session.decrypt(&OlmMessage::Normal(message)) {
            Ok(plaintext) => {
                if !state.mark_seen(&body) {
                    return Err(CryptoError::Replay);
                }
                let next = state.chain_pos.get(&rk).map_or(idx, |&last| last.max(idx));
                state.chain_pos.insert(rk, next);
                self.drain_parked(peer_user_id);
                Ok(plaintext)
            }
            Err(_) => {
                // Either tampering (will never decrypt) or a chain we cannot
                // place yet; parking separates the two: a legit reorder
                // decrypts when its turn comes, garbage sits until evicted.
                self.park(peer_user_id, rk, idx, body);
                Err(CryptoError::DecryptFailed)
            }
        }
    }

    /// M-5（第四轮审计）：按**链进度距离**选驱逐对象。单个棘轮键下，字典序
    /// 恰好等于 idx 序，`pop_last` 碰巧正确；棘轮轮换后各键是不相关的 base64，
    /// 字典序与进度无关——可能把"距可投递只差 1"的消息挤掉而留下没救的。
    pub(super) fn evict_furthest_ahead(
        parked: &BTreeMap<(String, u64), Sealed>,
        chain_pos: &HashMap<String, u64>,
    ) -> Option<(String, u64)> {
        parked
            .keys()
            .max_by_key(|(rk, idx)| idx.saturating_sub(chain_pos.get(rk).copied().unwrap_or(0)))
            .cloned()
    }

    fn park(&mut self, peer_user_id: &str, rk: String, idx: u64, body: String) {
        let Some(state) = self.dm.get_mut(peer_user_id) else {
            return;
        };
        if state.parked.len() >= PENDING_WINDOW {
            if let Some(victim) = Self::evict_furthest_ahead(&state.parked, &state.chain_pos) {
                state.parked.remove(&victim);
            }
        }
        state.parked.insert(
            (rk, idx),
            Sealed {
                pre_key: false,
                body,
            },
        );
    }

    /// Feeds parked messages whose turn has come, cascading in order.
    fn drain_parked(&mut self, peer_user_id: &str) {
        loop {
            let Some(state) = self.dm.get_mut(peer_user_id) else {
                return;
            };
            let Some((key, sealed)) = Self::next_due(state) else {
                return;
            };
            Self::deliver_parked(state, key, sealed);
        }
    }

    /// 下一件到点的在途消息：同一 chain 里紧跟在 `chain_pos` 之后的那条。
    fn next_due(state: &DmState) -> Option<((String, u64), Sealed)> {
        state
            .parked
            .iter()
            .find(|((rk, idx), _)| {
                state
                    .chain_pos
                    .get(rk)
                    .is_some_and(|last| *idx == *last + 1)
            })
            .map(|(k, v)| (k.clone(), v.clone()))
    }

    /// 解密一条到点消息并推进 chain；失败（被篡改）就丢掉，防止堵住队列。
    pub(super) fn deliver_parked(state: &mut DmState, key: (String, u64), sealed: Sealed) {
        let Ok(message) = Message::from_base64(&sealed.body) else {
            state.parked.remove(&key);
            return;
        };
        match state.session.decrypt(&OlmMessage::Normal(message)) {
            Ok(plaintext) => {
                if state.mark_seen(&sealed.body) {
                    state.recovered.push(plaintext);
                }
                let (rk, idx) = &key;
                let next = state.chain_pos.get(rk).map_or(*idx, |l| (*l).max(*idx));
                state.chain_pos.insert(rk.clone(), next);
                state.parked.remove(&key);
            }
            Err(_) => {
                state.parked.remove(&key);
            }
        }
    }

    /// Plaintexts recovered from reordering, oldest first; takes them out.
    pub fn take_recovered(&mut self, peer_user_id: &str) -> Vec<Vec<u8>> {
        self.dm
            .get_mut(peer_user_id)
            .map_or_else(Vec::new, |s| std::mem::take(&mut s.recovered))
    }

    /// How many messages are parked for this peer (diagnostics/tests).
    pub fn parked_for(&self, peer_user_id: &str) -> usize {
        self.dm.get(peer_user_id).map_or(0, |s| s.parked.len())
    }

    pub fn has_session_with(&self, peer: &str) -> bool {
        self.dm.contains_key(peer)
    }

    pub fn session_id_with(&self, peer: &str) -> Option<String> {
        self.dm.get(peer).map(|s| s.session.session_id())
    }
}
