//! G09-02 会话快照持久化接口。
//!
//! 桌面端通话状态机（[`crate::call_state::CallSessionMachine`]）的快照需要在
//! 进程重启/页面刷新后恢复"最近一通"的真实状态（呼入/通话中/被拒/超时）。
//! 本模块只定义**接口与内存实现**：
//!
//! * [`CallSnapshotStore`] 是持久化端口，宿主（G00/G10 接线）可提供 SQLite/文件实现；
//! * [`InMemoryCallSnapshotStore`] 供测试与无持久化环境使用，重启即丢，**不冒充已落库**；
//! * [`UnavailableSnapshotStore`] 显式返回 `NOT_IMPLEMENTED`，原因是桌面端 SQLite
//!   适配器尚未在本 crate 接线（不得返回空快照假装持久化成功）。
//!
//! 通话记录（审计/最近通话列表）的服务端权威落库在 `wxlike-rtc::call_store`，
//! 与本端快照不是同一份数据：快照是"本端会话投影"，记录是"服务端通话事实"。

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::call_state::{CallPhase, CallRole, CallSessionMachine, EndReason, Member};

/// 可序列化的通话会话快照。字段全部来自状态机，UI 不得自行编造。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallSessionSnapshot {
    pub call_id: Option<String>,
    pub conv_id: Option<String>,
    pub role: Option<CallRole>,
    pub phase: CallPhase,
    pub generation: u64,
    pub members: Vec<Member>,
    pub end_reason: Option<EndReason>,
    pub started_at_ms: Option<u64>,
    pub connected_at_ms: Option<u64>,
    pub ended_at_ms: Option<u64>,
    pub updated_at_ms: u64,
}

impl From<&CallSessionMachine> for CallSessionSnapshot {
    fn from(m: &CallSessionMachine) -> Self {
        Self {
            call_id: m.call_id.clone(),
            conv_id: m.conv_id.clone(),
            role: m.role,
            phase: m.phase,
            generation: m.generation,
            members: m.members.values().cloned().collect(),
            end_reason: m.end_reason,
            started_at_ms: m.started_at_ms,
            connected_at_ms: m.connected_at_ms,
            ended_at_ms: m.ended_at_ms,
            updated_at_ms: m
                .ended_at_ms
                .unwrap_or_else(|| m.connected_at_ms.unwrap_or(m.started_at_ms.unwrap_or(0))),
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum SnapshotError {
    #[error("快照持久化 IO 失败：{0}")]
    Io(String),
    #[error("快照持久化尚未实现：{0}")]
    NotImplemented(&'static str),
    #[error("快照数据损坏：{0}")]
    Corrupt(String),
}

/// 会话快照持久化端口。实现必须保证：`save` 成功后 `load` 能读回同一份；
/// 不存在的 call_id 返回 `Ok(None)` 而不是报错或空快照。
pub trait CallSnapshotStore: Send + Sync {
    fn save(&self, snapshot: &CallSessionSnapshot) -> Result<(), SnapshotError>;
    fn load(&self, call_id: &str) -> Result<Option<CallSessionSnapshot>, SnapshotError>;
    fn list_recent(&self, limit: usize) -> Result<Vec<CallSessionSnapshot>, SnapshotError>;
}

/// 内存快照存储：按 call_id upsert，`list_recent` 按更新时间倒序。
/// 仅用于测试/临时会话；进程退出后数据消失，调用方不得把它当作持久化证据。
#[derive(Default)]
pub struct InMemoryCallSnapshotStore {
    inner: Mutex<BTreeMap<String, CallSessionSnapshot>>,
}

impl InMemoryCallSnapshotStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl CallSnapshotStore for InMemoryCallSnapshotStore {
    fn save(&self, snapshot: &CallSessionSnapshot) -> Result<(), SnapshotError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| SnapshotError::Io("快照锁中毒".into()))?;
        if let Some(id) = &snapshot.call_id {
            guard.insert(id.clone(), snapshot.clone());
        }
        Ok(())
    }

    fn load(&self, call_id: &str) -> Result<Option<CallSessionSnapshot>, SnapshotError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| SnapshotError::Io("快照锁中毒".into()))?;
        Ok(guard.get(call_id).cloned())
    }

    fn list_recent(&self, limit: usize) -> Result<Vec<CallSessionSnapshot>, SnapshotError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| SnapshotError::Io("快照锁中毒".into()))?;
        let mut items: Vec<_> = guard.values().cloned().collect();
        items.sort_by_key(|s| std::cmp::Reverse(s.updated_at_ms));
        items.truncate(limit);
        Ok(items)
    }
}

/// 显式未实现的持久化适配器：桌面端 SQLite 快照表尚未由 G00/G10 接线。
/// 所有方法都返回 [`SnapshotError::NotImplemented`]，绝不写假数据。
#[derive(Debug, Default)]
pub struct UnavailableSnapshotStore;

impl CallSnapshotStore for UnavailableSnapshotStore {
    fn save(&self, _snapshot: &CallSessionSnapshot) -> Result<(), SnapshotError> {
        Err(SnapshotError::NotImplemented(
            "桌面端通话快照 SQLite 适配器未接线（G00 持久化/G10 本地存储）；当前仅内存存储可用",
        ))
    }

    fn load(&self, _call_id: &str) -> Result<Option<CallSessionSnapshot>, SnapshotError> {
        Err(SnapshotError::NotImplemented(
            "桌面端通话快照 SQLite 适配器未接线，无法从磁盘恢复会话",
        ))
    }

    fn list_recent(&self, _limit: usize) -> Result<Vec<CallSessionSnapshot>, SnapshotError> {
        Err(SnapshotError::NotImplemented(
            "桌面端通话快照 SQLite 适配器未接线，无法列出历史会话",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call_state::CallSessionMachine;

    #[test]
    fn memory_store_roundtrip_and_recent_order() {
        let store = InMemoryCallSnapshotStore::new();
        let mut m1 = CallSessionMachine::new();
        m1.start_outgoing("c1", "conv", "bob", 1000, 30_000)
            .unwrap();
        let mut s1 = CallSessionSnapshot::from(&m1);
        s1.updated_at_ms = 1000;
        store.save(&s1).unwrap();

        let mut m2 = CallSessionMachine::new();
        m2.start_incoming("c2", "conv", "alice", 2000, 30_000)
            .unwrap();
        let mut s2 = CallSessionSnapshot::from(&m2);
        s2.updated_at_ms = 2000;
        store.save(&s2).unwrap();

        assert_eq!(
            store.load("c1").unwrap().unwrap().call_id.as_deref(),
            Some("c1")
        );
        assert!(store.load("missing").unwrap().is_none());
        let recent = store.list_recent(10).unwrap();
        assert_eq!(recent[0].call_id.as_deref(), Some("c2"));
    }

    #[test]
    fn unavailable_store_never_fakes() {
        let store = UnavailableSnapshotStore;
        assert!(matches!(
            store.save(&CallSessionSnapshot::from(&CallSessionMachine::new())),
            Err(SnapshotError::NotImplemented(_))
        ));
        assert!(matches!(
            store.load("c"),
            Err(SnapshotError::NotImplemented(_))
        ));
        assert!(matches!(
            store.list_recent(10),
            Err(SnapshotError::NotImplemented(_))
        ));
    }
}
