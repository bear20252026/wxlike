//! 1:1 会话：`DmState` 记账（链位置、在途停放、重放窗口）与 `Crypto` 的
//! 单聊加密/解密、乱序停放恢复及会话查询。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use vodozemac::olm::{Message, OlmMessage, PreKeyMessage, Session, SessionConfig};

use wxlike_client_core::e2ee::{IdentityPinError, PeerIdentityPin};

use super::bundle::{parse_pub, PreKeyBundle};
use super::{Crypto, CryptoError, Result, Sealed, PENDING_WINDOW, SEEN_WINDOW};

/// 设备标识长度上限（字节）。Curve25519 指纹/base64 身份钥为 44 字符，
/// 128 足以覆盖真实设备 id，同时阻止中继注入超长字符串制造无界 `DmState`。
pub const DEVICE_ID_MAX_LEN: usize = 128;

/// 严格校验外层未鉴权的 `sender_device` / 设备路由字段（issue #653 问题 5）。
///
/// 该字段在 AEAD 之外、可被中继任意改写，因此不能只做非空检查：
/// * 空或超长 → [`CryptoError::Malformed`]（防无界内存膨胀）；
/// * 含复合键分隔符 `\u{1f}`、任何控制字符、空白或非 ASCII → 拒绝，
///   防止注入分隔符伪造 `(user, device)` 复合键、绕过身份钉扎；
/// * 仅允许 ASCII 可打印字符（base64 字母表 `A-Za-z0-9+/=` 与常见设备
///   id 字符 `-_.~` 等）。
///
/// 校验失败一律 fail-closed，调用方不得回退到旧裸 user 键或猜测设备。
pub fn validate_device_id(device: &str) -> Result<()> {
    if device.is_empty() || device.len() > DEVICE_ID_MAX_LEN {
        return Err(CryptoError::Malformed);
    }
    if device.chars().any(|c| !c.is_ascii_graphic()) {
        return Err(CryptoError::Malformed);
    }
    Ok(())
}

/// Per-peer 1:1 session plus the bookkeeping vodozemac leaves to us:
/// where each receiving chain stands, what is parked, what already decrypted.
pub(super) struct DmState {
    pub(super) session: Session,
    /// 钉扎的对端 Curve25519 身份钥（入站 pre-key 携带）。首次建立会话时记录，
    /// 之后新 pre-key 的身份钥必须一致；不一致即换钥/MITM，fail-closed 拒绝，
    /// 绝不无条件覆盖已有会话（issue #634 P1-5）。
    ///
    /// #685：状态机与严格校验委托 `wxlike-client-core::e2ee::PeerIdentityPin`，
    /// 快照线格式仍为 `Option<String>`（见 `DmSnapshot`）。
    pub(super) peer_identity: PeerIdentityPin,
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
            peer_identity: PeerIdentityPin::new(),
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
        self.encrypt_dm_keyed(peer_user_id, peer_user_id, peer_bundle, plaintext)
    }

    /// 同 [`Crypto::encrypt_dm`]，但会话在 `self.dm` 中的存储键可与身份
    /// `peer_user_id` 不同：envelope 多设备路径用 `(user_id, device_id)`
    /// 复合键隔离不同设备的 Olm 会话，而 bundle 身份绑定仍校验真实 user_id
    /// （issue #634 P1-5，向 `(user_id, device_id)` 维度收敛的第一步）。
    ///
    /// 对 UI 宿主公开：桌面端旧秘密聊天路径同样按 `(peer_user, peer_device)`
    /// 复合键取会话，不再走 user 维度的 [`Crypto::encrypt_dm`]。
    pub fn encrypt_dm_keyed(
        &mut self,
        map_key: &str,
        peer_user_id: &str,
        peer_bundle: &PreKeyBundle,
        plaintext: &[u8],
    ) -> Result<Sealed> {
        let had_session = self.dm.contains_key(map_key);
        if !had_session {
            // Zero-trust key directory (docs/threat-model.md): the bundle came
            // from the server, which may have swapped the identity key or
            // returned another user's validly-signed bundle (issue #634 P0-1).
            // `verify_for_user` checks the signature AND binds `user_id` to
            // the requested peer. This fails closed — an unsigned, tampered,
            // or wrong-target bundle never starts a session, mirroring
            // `encrypt_dm_existing`'s no-plaintext rule.
            peer_bundle.verify_for_user(peer_user_id)?;
            let identity = parse_pub(&peer_bundle.identity)?;
            // 钉扎用规范 base64 编码（与入站 pre_key 的 identity_key().to_base64()
            // 同一编码），避免原始字符串大小写/填充差异导致误判。
            let identity_b64 = identity.to_base64();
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
            let mut state = DmState::new(session);
            // #653 问题 5【HIGH】：创建会话即钉扎已验证的对方身份。旧实现留
            // `peer_identity: None`，后续入站 pre_key 的钉扎检查被跳过，中继
            // 可注入另一身份的 pre_key 绕过钉扎。此后入站身份不一致必须拒绝。
            // #685：pin 状态机委托共享 `PeerIdentityPin`（严格相等、fail-closed）。
            state
                .peer_identity
                .pin(&identity_b64)
                .map_err(|e| CryptoError::BadKey(e.to_string()))?;
            self.dm.insert(map_key.to_string(), state);
        }

        let state = self.dm.get_mut(map_key).ok_or(CryptoError::NoSession)?;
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
        self.encrypt_dm_existing_keyed(peer_user_id, plaintext)
    }

    /// 同 [`Crypto::encrypt_dm_existing`]，但按复合存储键取会话（envelope
    /// 多设备路径与桌面 UI 复合键路径）。
    pub fn encrypt_dm_existing_keyed(&mut self, map_key: &str, plaintext: &[u8]) -> Result<Sealed> {
        let state = self.dm.get_mut(map_key).ok_or(CryptoError::NoSession)?;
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
        self.decrypt_dm_keyed(peer_user_id, sealed)
    }

    /// 同 [`Crypto::decrypt_dm`]，但按显式复合存储键 `map_key` 取/建会话。
    ///
    /// envelope 多设备路径与桌面 UI 复合键路径都用它：`map_key` 通常是
    /// [`device_session_key`] 产出的 `(peer_user, peer_device)` 键，而不是裸
    /// user_id。解密、乱序停放、重放去重、身份钉扎与棘轮落盘行为与
    /// [`Crypto::decrypt_dm`] 完全一致（内部本就把该字符串当作 `dm` 表键）。
    pub fn decrypt_dm_keyed(&mut self, map_key: &str, sealed: &Sealed) -> Result<Vec<u8>> {
        if sealed.pre_key {
            return self.decrypt_pre_key(map_key, sealed);
        }
        let message = Message::from_base64(&sealed.body).map_err(|_| CryptoError::Malformed)?;
        self.deliver_normal(map_key, message, sealed.body.clone())
    }

    fn decrypt_pre_key(&mut self, peer_user_id: &str, sealed: &Sealed) -> Result<Vec<u8>> {
        let pre_key =
            PreKeyMessage::from_base64(&sealed.body).map_err(|_| CryptoError::Malformed)?;

        // 身份钉扎（issue #634 P1-5）：新 pre-key 携带的对端 Curve25519 身份钥
        // 必须与既有会话记录的一致。不一致说明目录被换钥/中间人，fail-closed
        // 拒绝，绝不无条件覆盖已有 DmState。#685：严格相等校验委托共享内核
        // `PeerIdentityPin::verify`；未钉扎（旧快照）时放行，由下方建会话时首 pin。
        let incoming_identity = pre_key.identity_key().to_base64();
        if let Some(state) = self.dm.get(peer_user_id) {
            state
                .peer_identity
                .verify(&incoming_identity)
                .map_err(|e| match e {
                    IdentityPinError::Mismatch => CryptoError::UnverifiedBundle,
                    IdentityPinError::InvalidKey(_) => CryptoError::Malformed,
                })?;
        }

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
        // 记录本次入站会话的对端身份钥，供后续 pre-key 比对（共享内核 pin）。
        state
            .peer_identity
            .pin(&incoming_identity)
            .map_err(|e| CryptoError::BadKey(e.to_string()))?;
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
                // 只暂存"明显超前且受限"的乱序帧：低索引/未知链的验密失败帧
                // （伪造、重放、错误会话）直接拒绝，绝不写入暂存窗挤占合法
                // 消息（issue #634 P1-5）。真正的超前乱序在上面的 `ahead`
                // 分支已停放；这里兜底的是 idx==last+1 但解密失败的下一帧。
                let admissible = state.chain_pos.get(&rk).is_some_and(|last| {
                    idx > *last && idx.saturating_sub(*last) <= PENDING_WINDOW as u64
                });
                if admissible {
                    self.park(peer_user_id, rk, idx, body);
                }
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

    /// 多设备信封路径：查询 `(peer_user, peer_device)` 复合键下的会话 id。
    pub fn session_id_for_device(&self, peer_user: &str, peer_device: &str) -> Option<String> {
        self.session_id_with(&device_session_key(peer_user, peer_device))
    }

    /// 旧桌面单设备秘密聊天路径的会话键解析器：按 `peer_user` 在本端 `dm`
    /// 表中找到唯一可用的会话存储键。
    ///
    /// 解析顺序（**不猜设备**，歧义即 `None`，由调用方 fail-closed）：
    /// 1. 裸 `peer_user` 键——旧版本快照/旧载荷遗留的 user 维度会话，优先沿用，
    ///    保证重启后老棘轮状态继续可用；
    /// 2. 唯一的 `peer_user\u{1f}*` 复合键——新复合键路径；
    /// 3. 同一 user 下存在多台设备的复合键（多设备并存）时返回 `None`：
    ///    调用方必须改用显式 `(user, device)` 键，不能替用户挑一台。
    ///
    /// 新代码应优先直接使用 [`device_session_key`] 与消息携带的设备标识；
    /// 本方法只服务尚未拿到显式对端 device_id 的旧 UI 发送续链与历史回退。
    pub fn dm_session_key_for_user(&self, peer_user: &str) -> Option<String> {
        if self.dm.contains_key(peer_user) {
            return Some(peer_user.to_string());
        }
        let prefix = format!("{peer_user}\u{1f}");
        let mut found: Option<String> = None;
        for key in self.dm.keys() {
            let Some(device) = key.strip_prefix(&prefix) else {
                continue;
            };
            if device.is_empty() {
                continue;
            }
            if found.is_some() {
                // 同一 user 多台设备的复合会话并存：无法无歧义选择。
                return None;
            }
            found = Some(key.clone());
        }
        found
    }
}

/// 多设备 Olm 会话的存储键：同一用户的不同设备各自独立会话，避免互发破坏
/// （issue #634 P1-5，向 `(user_id, device_id)` 维度收敛）。分隔符使用不会出现在
/// 已校验 id 字符集（`[A-Za-z0-9_-]`）中的单元分隔符 `\u{1f}`。
///
/// 对 UI 宿主公开：桌面端用它把 `(peer_user_id, peer_device_id)` 拼成
/// `Crypto::encrypt_dm_keyed` / `decrypt_dm_keyed` 的会话键。
pub fn device_session_key(peer_user: &str, peer_device: &str) -> String {
    format!("{peer_user}\u{1f}{peer_device}")
}
