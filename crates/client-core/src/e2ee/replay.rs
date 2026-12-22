//! 纯策略：Megolm 群消息重放水位与有界精确去重窗口。
//!
//! 与 `crates/core/src/e2ee/group.rs` 旧实现语义一致（#634 P2-7 / #653 问题 5）：
//! * 键为 `(group, sender, session)`，session id 参与键以区分 sender key 轮换代；
//! * 最近成功投递索引在 [`GROUP_REPLAY_WINDOW`] 窗口内精确去重；
//! * 低于水位但在 [`GROUP_REPLAY_SPAN`] 回溯跨度内的乱序索引允许投递；
//! * 远低于水位的旧索引按重放/过期拒绝；
//! * 水位表按 LRU 有界（[`GROUP_SEEN_CAP`]），淘汰时连带删除精确窗口；
//! * 快照恢复 fail-closed：只恢复仍有水位的键、窗口有界截断、重复键忽略；
//!   旧快照缺精确窗口（或窗口未含水位自身）时把水位补进窗口，绝不因缺少
//!   历史字段而放行水位自身的精确重放。
//!
//! 本模块不依赖 vodozemac / rusqlite / tokio / `std::time`，可在 wasm32 编译。

use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

/// 群消息乱序回溯跨度（索引差）：低于水位但在此跨度内的延迟消息允许投递。
pub const GROUP_REPLAY_SPAN: u32 = 128;
/// 每个 `(group, sender, session)` 保留的最近已投递索引数（精确去重窗口）。
pub const GROUP_REPLAY_WINDOW: usize = 256;
/// 群水位表 `(group, sender, session)` 键数上限（LRU 淘汰）。
pub const GROUP_SEEN_CAP: usize = 4096;

/// 群重放键：`(group_id, sender_identity, session_id)`。
pub type GroupMessageKey = (String, String, String);

/// 水位快照条目（持久化 DTO）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupWatermark {
    /// 群 id。
    pub group: String,
    /// 发送者身份标识。
    pub sender: String,
    /// Megolm 入站会话 id（区分密钥轮换代）。
    pub session: String,
    /// 已成功投递的最高消息索引。
    pub index: u32,
}

/// 精确去重窗口快照条目（持久化 DTO）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupRecentWindow {
    /// 群 id。
    pub group: String,
    /// 发送者身份标识。
    pub sender: String,
    /// Megolm 入站会话 id。
    pub session: String,
    /// 最近成功投递的索引（有序、有界）。
    pub indices: Vec<u32>,
}

/// 恢复快照失败：结构畸形（空键分量等），调用方必须 fail-closed。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReplayRestoreError {
    /// 快照条目缺少非空的 group/sender/session 键分量。
    #[error("群重放快照含空的 group/sender/session 键分量")]
    EmptyKeyComponent,
}

/// 群消息重放守卫：水位 + LRU 顺序 + 每键精确去重窗口。
///
/// 状态全部可经 [`GroupReplayGuard::watermark_entries`] /
/// [`GroupReplayGuard::recent_entries`] 导出，并由 [`GroupReplayGuard::restore`]
/// 恢复；本身不做任何 IO 或时间调用。
#[derive(Debug, Clone, Default)]
pub struct GroupReplayGuard {
    /// `(group, sender, session)` -> 最高已投递索引。
    watermarks: HashMap<GroupMessageKey, u32>,
    /// 水位 LRU 顺序（队首最久未更新，容量淘汰时先出队）。
    order: VecDeque<GroupMessageKey>,
    /// 每键最近成功投递索引窗口（精确去重 + 乱序准入）。
    recent: HashMap<GroupMessageKey, VecDeque<u32>>,
}

impl GroupReplayGuard {
    /// 构造空守卫。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 乱序/重放准入判定（纯函数，不修改状态）：
    /// * 精确窗口内的重复索引 → `false`；
    /// * 低于水位且超出 [`GROUP_REPLAY_SPAN`] 回溯跨度 → `false`；
    /// * 其余（含高于水位的新索引、跨度内的延迟索引）→ `true`。
    #[must_use]
    pub fn admit(&self, key: &GroupMessageKey, index: u32) -> bool {
        if self
            .recent
            .get(key)
            .is_some_and(|seen| seen.contains(&index))
        {
            return false;
        }
        if let Some(watermark) = self.watermarks.get(key).copied() {
            if index <= watermark && watermark.saturating_sub(index) > GROUP_REPLAY_SPAN {
                return false;
            }
        }
        true
    }

    /// 记录一次成功投递的索引到精确去重窗口（有界 LRU，重复索引不重复入队）。
    pub fn record_recent(&mut self, key: GroupMessageKey, index: u32) {
        let seen = self.recent.entry(key).or_default();
        if !seen.contains(&index) {
            seen.push_back(index);
        }
        while seen.len() > GROUP_REPLAY_WINDOW {
            seen.pop_front();
        }
    }

    /// 推进水位并维护 LRU：已存在键只单调推进水位并移到队尾；新键在容量
    /// 上限时淘汰队首（连带删除其精确窗口）。
    pub fn mark_watermark(&mut self, key: GroupMessageKey, index: u32) {
        if let Some(current) = self.watermarks.get_mut(&key) {
            if index > *current {
                *current = index;
            }
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
            self.order.push_back(key);
            return;
        }
        if self.watermarks.len() >= GROUP_SEEN_CAP {
            if let Some(oldest) = self.order.pop_front() {
                self.watermarks.remove(&oldest);
                self.recent.remove(&oldest);
            }
        }
        self.order.push_back(key.clone());
        self.watermarks.insert(key, index);
    }

    /// 读取某键当前水位（未记录为 `None`）。
    #[must_use]
    pub fn watermark(&self, key: &GroupMessageKey) -> Option<u32> {
        self.watermarks.get(key).copied()
    }

    /// 读取某键精确去重窗口的快照（有序副本；无窗口为 `None`）。
    #[must_use]
    pub fn recent_indices(&self, key: &GroupMessageKey) -> Option<Vec<u32>> {
        self.recent.get(key).map(|d| d.iter().copied().collect())
    }

    /// 导出全部水位条目（按 LRU 顺序，供快照序列化）。
    #[must_use]
    pub fn watermark_entries(&self) -> Vec<GroupWatermark> {
        self.order
            .iter()
            .filter_map(|key| {
                self.watermarks.get(key).map(|&index| GroupWatermark {
                    group: key.0.clone(),
                    sender: key.1.clone(),
                    session: key.2.clone(),
                    index,
                })
            })
            .collect()
    }

    /// 导出全部非空精确窗口条目（按 LRU 顺序，供快照序列化）。
    #[must_use]
    pub fn recent_entries(&self) -> Vec<GroupRecentWindow> {
        self.order
            .iter()
            .filter_map(|key| {
                let indices = self.recent.get(key)?;
                if indices.is_empty() {
                    return None;
                }
                Some(GroupRecentWindow {
                    group: key.0.clone(),
                    sender: key.1.clone(),
                    session: key.2.clone(),
                    indices: indices.iter().copied().collect(),
                })
            })
            .collect()
    }

    /// 恢复快照：水位与精确窗口分别有界截断，重复键忽略，畸形键分量报错。
    ///
    /// 恢复规则（fail-closed）：
    /// * 水位只保留序列化顺序的尾部 [`GROUP_SEEN_CAP`] 条，重复键首条胜出；
    /// * 精确窗口只恢复仍有水位的键，每窗截断到 [`GROUP_REPLAY_WINDOW`]，
    ///   总键数截断到 [`GROUP_SEEN_CAP`]，重复键忽略；
    /// * 每个恢复出的水位键都保证其窗口包含水位自身：旧快照缺 `group_seen_recent`
    ///   时补钉 `[wm]`，窗口缺水位索引时补入，确保重启后水位自身的精确重放被拒。
    ///
    /// # Errors
    /// 任一快照条目含空的 group/sender/session 分量时返回
    /// [`ReplayRestoreError::EmptyKeyComponent`]。
    pub fn restore(
        watermarks: Vec<GroupWatermark>,
        recent: Vec<GroupRecentWindow>,
    ) -> Result<Self, ReplayRestoreError> {
        let mut guard = Self::new();

        // 水位：快照按 LRU 顺序序列化，只保留容量尾部；重复键首条胜出。
        let start = watermarks.len().saturating_sub(GROUP_SEEN_CAP);
        for entry in watermarks.into_iter().skip(start) {
            let key = Self::validate_key(entry.group, entry.sender, entry.session)?;
            if !guard.watermarks.contains_key(&key) {
                guard.watermarks.insert(key.clone(), entry.index);
                guard.order.push_back(key);
            }
        }

        // 精确窗口：只恢复仍有水位的键；重复键忽略；每窗有界截断。
        for entry in recent {
            if guard.recent.len() >= GROUP_SEEN_CAP {
                break;
            }
            let key = Self::validate_key(entry.group, entry.sender, entry.session)?;
            if !guard.watermarks.contains_key(&key) || guard.recent.contains_key(&key) {
                continue;
            }
            let mut deque: VecDeque<u32> = entry.indices.into_iter().collect();
            while deque.len() > GROUP_REPLAY_WINDOW {
                deque.pop_front();
            }
            if !deque.is_empty() {
                guard.recent.insert(key, deque);
            }
        }

        // fail-closed 补钉：水位自身必须在精确窗口内，缺历史字段也不放行重放。
        let watermark_keys: Vec<(GroupMessageKey, u32)> = guard
            .watermarks
            .iter()
            .map(|(key, index)| (key.clone(), *index))
            .collect();
        for (key, watermark) in watermark_keys {
            let deque = guard.recent.entry(key).or_default();
            if !deque.contains(&watermark) {
                deque.push_back(watermark);
                while deque.len() > GROUP_REPLAY_WINDOW {
                    deque.pop_front();
                }
            }
        }
        Ok(guard)
    }

    /// 水位键数量（测试/诊断用）。
    #[must_use]
    pub fn watermark_count(&self) -> usize {
        self.watermarks.len()
    }

    /// 精确窗口键数量（测试/诊断用）。
    #[must_use]
    pub fn recent_count(&self) -> usize {
        self.recent.len()
    }

    /// 校验并组装三元组键；任一分量为空即 fail-closed。
    fn validate_key(
        group: String,
        sender: String,
        session: String,
    ) -> Result<GroupMessageKey, ReplayRestoreError> {
        if group.is_empty() || sender.is_empty() || session.is_empty() {
            return Err(ReplayRestoreError::EmptyKeyComponent);
        }
        Ok((group, sender, session))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(g: &str, s: &str, e: &str) -> GroupMessageKey {
        (g.to_string(), s.to_string(), e.to_string())
    }

    #[test]
    fn exact_duplicate_late_and_far_old_indices_follow_window_rules() {
        let mut guard = GroupReplayGuard::new();
        let k = key("g", "s", "sess");
        guard.mark_watermark(k.clone(), 200);
        guard.record_recent(k.clone(), 200);

        assert!(!guard.admit(&k, 200), "精确重复必须拒绝");
        assert!(guard.admit(&k, 199), "跨度内的延迟索引允许");
        assert!(guard.admit(&k, 100), "回溯跨度内允许");
        assert!(!guard.admit(&k, 50), "远超跨度的旧索引拒绝");
        assert!(guard.admit(&k, 201), "高于水位的新索引允许");
    }

    #[test]
    fn recent_window_is_bounded_and_deduped() {
        let mut guard = GroupReplayGuard::new();
        let k = key("g", "s", "e");
        for i in 0..(GROUP_REPLAY_WINDOW as u32 + 32) {
            guard.record_recent(k.clone(), i);
        }
        let recent = guard.recent_indices(&k).expect("窗口存在");
        assert_eq!(recent.len(), GROUP_REPLAY_WINDOW);
        assert_eq!(*recent.first().expect("非空"), 32);
        assert_eq!(
            *recent.last().expect("非空"),
            GROUP_REPLAY_WINDOW as u32 + 31
        );

        // 重复索引不重复入队。
        guard.record_recent(k.clone(), 200);
        let again = guard.recent_indices(&k).expect("窗口存在");
        assert_eq!(again.len(), GROUP_REPLAY_WINDOW);
    }

    #[test]
    fn watermark_table_is_capped_lru_and_monotonic() {
        let mut guard = GroupReplayGuard::new();
        for i in 0..(GROUP_SEEN_CAP + 64) {
            guard.mark_watermark(
                key(&format!("g{}", i % 3), &format!("s{i}"), &format!("e{i}")),
                1,
            );
        }
        assert!(guard.watermark_count() <= GROUP_SEEN_CAP);
        assert_eq!(guard.watermark_count(), guard.order.len());

        // 已存在键推进水位并移到队尾，不重复占槽。
        let first = key("g0", "s0", "e0");
        guard.mark_watermark(first.clone(), 9);
        assert_eq!(guard.watermark(&first), Some(9));
        assert_eq!(guard.watermark_count(), guard.order.len());
        assert_eq!(guard.order.back(), Some(&first));
    }

    #[test]
    fn mark_watermark_evicts_recent_window_together() {
        let mut guard = GroupReplayGuard::new();
        let old = key("g-old", "s", "e");
        guard.mark_watermark(old.clone(), 1);
        guard.record_recent(old.clone(), 1);
        for i in 0..GROUP_SEEN_CAP {
            guard.mark_watermark(key(&format!("g{i}"), "s", "e"), 1);
        }
        assert!(guard.watermark(&old).is_none(), "LRU 淘汰水位");
        assert!(guard.recent_indices(&old).is_none(), "连带淘汰精确窗口");
    }

    #[test]
    fn snapshot_restore_rejects_replay_after_restart() {
        let mut guard = GroupReplayGuard::new();
        let k = key("g1", "s1", "sess1");
        guard.mark_watermark(k.clone(), 128);
        guard.record_recent(k.clone(), 128);
        guard.record_recent(k.clone(), 127);

        let watermarks = guard.watermark_entries();
        let recent = guard.recent_entries();
        let restored = GroupReplayGuard::restore(watermarks, recent).expect("恢复");

        assert!(!restored.admit(&k, 128), "重启后水位自身重放必须拒绝");
        assert!(!restored.admit(&k, 127), "重启后窗口内索引重放必须拒绝");
        assert!(restored.admit(&k, 129), "高于水位的新索引正常放行");
        assert_eq!(restored.recent_indices(&k), Some(vec![128, 127]));
    }

    #[test]
    fn restore_without_recent_window_seeds_watermark_fail_closed() {
        let watermarks = vec![GroupWatermark {
            group: "g1".into(),
            sender: "s1".into(),
            session: "sess1".into(),
            index: 200,
        }];
        // 旧快照完全没有 group_seen_recent 字段：恢复不得放行水位自身重放。
        let restored = GroupReplayGuard::restore(watermarks, vec![]).expect("旧快照可恢复");
        let k = key("g1", "s1", "sess1");
        assert_eq!(restored.watermark(&k), Some(200));
        assert!(!restored.admit(&k, 200), "水位自身精确重放必须被补钉拦截");
        // 跨度内的合法延迟乱序仍允许（乱序窗口语义不变）。
        assert!(restored.admit(&k, 199));
        assert!(restored.admit(&k, 100));
        // 远超回溯跨度的旧索引仍按重放拒绝。
        assert!(!restored.admit(&k, 50));
    }

    #[test]
    fn restore_truncates_windows_and_ignores_duplicates_and_orphan_recent() {
        let watermarks = vec![
            GroupWatermark {
                group: "g".into(),
                sender: "s".into(),
                session: "e".into(),
                index: 10,
            },
            GroupWatermark {
                group: "g".into(),
                sender: "s".into(),
                session: "e".into(),
                index: 99,
            },
        ];
        let recent = vec![
            GroupRecentWindow {
                group: "g".into(),
                sender: "s".into(),
                session: "e".into(),
                indices: (0..(GROUP_REPLAY_WINDOW as u32 + 10)).collect(),
            },
            // 无水位的孤儿窗口必须忽略。
            GroupRecentWindow {
                group: "orphan".into(),
                sender: "s".into(),
                session: "e".into(),
                indices: vec![1],
            },
        ];
        let restored = GroupReplayGuard::restore(watermarks, recent).expect("恢复");
        // 重复水位键首条胜出（index=10），order 不重复。
        assert_eq!(restored.watermark(&key("g", "s", "e")), Some(10));
        assert_eq!(restored.watermark_count(), 1);
        let window = restored.recent_indices(&key("g", "s", "e")).expect("窗口");
        assert!(window.len() <= GROUP_REPLAY_WINDOW);
        assert!(restored.recent_indices(&key("orphan", "s", "e")).is_none());
    }

    #[test]
    fn restore_rejects_empty_key_components() {
        let bad = vec![GroupWatermark {
            group: String::new(),
            sender: "s".into(),
            session: "e".into(),
            index: 1,
        }];
        assert_eq!(
            GroupReplayGuard::restore(bad, vec![]).unwrap_err(),
            ReplayRestoreError::EmptyKeyComponent
        );
        let bad_recent = vec![GroupRecentWindow {
            group: "g".into(),
            sender: String::new(),
            session: "e".into(),
            indices: vec![1],
        }];
        assert_eq!(
            GroupReplayGuard::restore(vec![], bad_recent).unwrap_err(),
            ReplayRestoreError::EmptyKeyComponent
        );
    }
}
