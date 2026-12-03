//! `Crypto` 状态持久化：WXSC2 快照序列化/恢复、版本兼容与口令密封入口。

use vodozemac::megolm::{GroupSession, InboundGroupSession};
use vodozemac::olm::{Account, Session};

use super::device::Device;
use super::dm::DmState;
use super::group::GroupState;
use super::snapshot::{open_snapshot, seal_snapshot};
use super::{
    Crypto, CryptoError, DmSnapshot, GroupSeenSnapshot, GroupSnapshot, Result, Snapshot,
    GROUP_SEEN_CAP, MIN_SNAPSHOT_VERSION, SNAPSHOT_VERSION,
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
                        },
                    )
                })
                .collect(),
            groups: self
                .groups
                .iter()
                .map(|(id, state)| {
                    (
                        id.clone(),
                        GroupSnapshot {
                            outbound: state.outbound.as_ref().map(GroupSession::pickle),
                            inbound: state
                                .inbound
                                .iter()
                                .map(|(sender, s)| (sender.clone(), s.pickle()))
                                .collect(),
                        },
                    )
                })
                .collect(),
            group_seen: self
                .group_seen_order
                .iter()
                .filter_map(|(group, sender, session)| {
                    self.group_seen
                        .get(&(group.clone(), sender.clone(), session.clone()))
                        .map(|index| GroupSeenSnapshot {
                            group: group.clone(),
                            sender: sender.clone(),
                            session: session.clone(),
                            index: *index,
                        })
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
            crypto.dm.insert(peer, dm);
        }
        for (id, state) in snap.groups {
            crypto.groups.insert(
                id,
                GroupState {
                    outbound: state.outbound.map(GroupSession::from_pickle),
                    inbound: state
                        .inbound
                        .into_iter()
                        .map(|(sender, s)| (sender, InboundGroupSession::from_pickle(s)))
                        .collect(),
                },
            );
        }
        // The snapshot is ordered; keep only cap-sized tail, then rebuild the
        // map and the FIFO in the same order. Duplicate keys are ignored so a
        // hand-edited snapshot cannot inflate the order queue.
        let start = snap.group_seen.len().saturating_sub(GROUP_SEEN_CAP);
        for entry in snap.group_seen.into_iter().skip(start) {
            let key = (entry.group, entry.sender, entry.session);
            if crypto.group_seen.insert(key.clone(), entry.index).is_none() {
                crypto.group_seen_order.push_back(key);
            }
        }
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
