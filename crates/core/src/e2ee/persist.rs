//! `Crypto` 状态持久化：WXSC2 快照序列化/恢复、版本兼容与口令密封入口。

use vodozemac::megolm::{GroupSession, InboundGroupSession};
use vodozemac::olm::{Account, Session};
use wxlike_client_core::e2ee::{
    GroupRecentWindow, GroupReplayGuard, GroupWatermark, PeerIdentityPin,
};

use super::device::Device;
use super::dm::DmState;
use super::group::GroupState;
use super::snapshot::{open_snapshot, seal_snapshot};
use super::{
    Crypto, CryptoError, DmSnapshot, GroupSeenRecentSnapshot, GroupSeenSnapshot, GroupSnapshot,
    Result, Snapshot, MIN_SNAPSHOT_VERSION, SNAPSHOT_VERSION,
};

impl Crypto {
    // -------------------------------------------------------------------------
    // persistence
    // -------------------------------------------------------------------------

    /// Everything that must survive a restart: the account (identity + unused
    /// one-time keys) and every 1:1 ratchet.
    ///
    /// Ratchet state is *not* a cache. If it is lost the peer's next message
    /// arrives at an index our chain never saw, so a restart without this
    /// snapshot silently turns every running conversation into "cannot
    /// decrypt". That is why the desktop layer persists after **every** send
    /// and every successful receive, not just at shutdown.
    ///
    /// Not included, on purpose: the parked-ahead buffer and the replay window.
    /// Both are rebuilt from traffic we are about to receive again, and
    /// persisting them would mean writing a few megabytes per message.
    pub fn snapshot(&self) -> Result<Vec<u8>> {
        let snap = Snapshot {
            version: SNAPSHOT_VERSION,
            account: self.device.account.pickle(),
            dm: self
                .dm
                .iter()
                .map(|(peer, state)| {
                    (
                        peer.clone(),
                        DmSnapshot {
                            session: state.session.pickle(),
                            chain_pos: state.chain_pos.clone(),
                            // #685：内核钉扎状态序列化为旧线格式 Option<String>。
                            peer_identity: state.peer_identity.pinned().map(str::to_string),
                        },
                    )
                })
                .collect(),
            groups: self
                .groups
                .iter()
                .map(|(id, state)| {
                    // 每个发送者的会话 Vec 按导入时间有序（最旧→最新）：
                    // 最后一代写入旧格式 `inbound`，其余写入 `inbound_history`。
                    let mut inbound = std::collections::HashMap::new();
                    let mut inbound_history = std::collections::HashMap::new();
                    for (sender, sessions) in &state.inbound {
                        if let Some(latest) = sessions.last() {
                            inbound.insert(sender.clone(), latest.pickle());
                            let history: Vec<_> = sessions
                                .iter()
                                .take(sessions.len().saturating_sub(1))
                                .map(InboundGroupSession::pickle)
                                .collect();
                            if !history.is_empty() {
                                inbound_history.insert(sender.clone(), history);
                            }
                        }
                    }
                    (
                        id.clone(),
                        GroupSnapshot {
                            outbound: state.outbound.as_ref().map(GroupSession::pickle),
                            inbound,
                            inbound_history,
                        },
                    )
                })
                .collect(),
            // #685：水位与精确窗口由共享内核按 LRU 顺序导出，恢复时再做有界截断。
            group_seen: self
                .group_guard
                .watermark_entries()
                .into_iter()
                .map(|entry| GroupSeenSnapshot {
                    group: entry.group,
                    sender: entry.sender,
                    session: entry.session,
                    index: entry.index,
                })
                .collect(),
            group_seen_recent: self
                .group_guard
                .recent_entries()
                .into_iter()
                .map(|entry| GroupSeenRecentSnapshot {
                    group: entry.group,
                    sender: entry.sender,
                    session: entry.session,
                    indices: entry.indices,
                })
                .collect(),
        };
        serde_json::to_vec(&snap).map_err(|e| CryptoError::Snapshot(e.to_string()))
    }

    /// Rebuilds a `Crypto` from [`Crypto::snapshot`]. Rejects a snapshot
    /// written by a different (incompatible) version instead of guessing.
    pub fn restore(bytes: &[u8]) -> Result<Self> {
        let snap: Snapshot =
            serde_json::from_slice(bytes).map_err(|e| CryptoError::Snapshot(e.to_string()))?;
        if !(MIN_SNAPSHOT_VERSION..=SNAPSHOT_VERSION).contains(&snap.version) {
            return Err(CryptoError::Snapshot(format!(
                "unsupported snapshot version {} (supported {MIN_SNAPSHOT_VERSION}..={SNAPSHOT_VERSION})",
                snap.version
            )));
        }
        let mut crypto = Self::new(Device::from_account(Account::from_pickle(snap.account)));
        for (peer, state) in snap.dm {
            let mut dm = DmState::new(Session::from_pickle(state.session));
            dm.chain_pos = state.chain_pos;
            // #685：旧快照缺字段时为 None（未钉扎，首次入站后补钉）；Some 值经
            // 共享内核严格校验，畸形快照 fail-closed。
            dm.peer_identity = PeerIdentityPin::restore(state.peer_identity)
                .map_err(|e| CryptoError::Snapshot(e.to_string()))?;
            crypto.dm.insert(peer, dm);
        }
        for (id, mut state) in snap.groups {
            // 旧格式 `inbound`（最新一代）+ 新字段 `inbound_history`（旧代）重组为
            // 按导入时间有序的 Vec；旧快照缺 history 时只有最新一代。
            let mut inbound = std::collections::HashMap::new();
            for (sender, latest) in state.inbound {
                // 消费该发送者的旧代 pickle（旧快照缺 history 时为空），再追加最新一代。
                let mut sessions: Vec<InboundGroupSession> = state
                    .inbound_history
                    .remove(&sender)
                    .unwrap_or_default()
                    .into_iter()
                    .map(InboundGroupSession::from_pickle)
                    .collect();
                sessions.push(InboundGroupSession::from_pickle(latest));
                inbound.insert(sender, sessions);
            }
            crypto.groups.insert(
                id,
                GroupState {
                    outbound: state.outbound.map(GroupSession::from_pickle),
                    inbound,
                },
            );
        }
        // 重放水位与精确窗口委托共享内核恢复（#685）：容量尾部截断、重复键忽略、
        // 窗口有界截断、只恢复仍有水位的键；旧快照缺 group_seen_recent 时内核
        // 会把水位自身补钉进窗口，恢复后水位重放仍被 fail-closed 拒绝。
        let guard = GroupReplayGuard::restore(
            snap.group_seen
                .into_iter()
                .map(|entry| GroupWatermark {
                    group: entry.group,
                    sender: entry.sender,
                    session: entry.session,
                    index: entry.index,
                })
                .collect(),
            snap.group_seen_recent
                .into_iter()
                .map(|entry| GroupRecentWindow {
                    group: entry.group,
                    sender: entry.sender,
                    session: entry.session,
                    indices: entry.indices,
                })
                .collect(),
        )
        .map_err(|e| CryptoError::Snapshot(e.to_string()))?;
        crypto.group_guard = guard;
        Ok(crypto)
    }

    /// 用口令派生密钥密封**整份状态**（账户 + 所有棘轮），落盘格式 WXSC2。
    ///
    /// 这是桌面端应该用的入口：只封 `Device` 不够——棘轮状态不在账户里，
    /// 丢了它重启后老会话全部解不开。
    pub fn seal_with_passphrase(&self, passphrase: &str) -> Result<Vec<u8>> {
        seal_snapshot(passphrase, &self.snapshot()?)
    }

    /// [`Crypto::seal_with_passphrase`] 的逆操作；错误语义同
    /// [`Device::open_with_passphrase`]。
    pub fn open_with_passphrase(passphrase: &str, blob: &[u8]) -> Result<Self> {
        Self::restore(&open_snapshot(passphrase, blob)?)
    }
}
