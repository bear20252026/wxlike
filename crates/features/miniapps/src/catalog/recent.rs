//! Recent apps and optional cross-device sync.
//!
//! Recents are personal data: the catalog stores only app id, last-used
//! timestamp and a launch counter. Sync is optional; a failed pull degrades
//! to the local list instead of blocking the bundle screen.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

/// "最近使用"列表的默认条数。
///
/// **刻意不复用 [`wxlike_limits::DEFAULT_SEARCH_LIMIT`] 或 `catalog::source` 的同名
/// 常量**：那是"搜索"的默认，这是"最近使用"的默认——含义不同，只是当前取值碰巧
/// 都是 20。`crates/limits` 的口径是"按含义命名，不按值命名"，所以这里保留独立
/// 定义；哪天最近列表想显示更多，改这一处就够了，不会连带改掉搜索。
pub const DEFAULT_RECENT_LIMIT: usize = 20;
/// 最近使用列表自己的上限（上限按资源定，不进共享 crate）。
pub const MAX_RECENT_LIMIT: usize = 50;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RecentEntry {
    pub app_id: String,
    pub last_used: u64,
    pub launches: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    #[error("recent-sync request is not authorized")]
    Unauthorized,
    #[error("recent-sync request timed out")]
    Timeout,
    #[error("recent-sync is offline")]
    Offline,
    #[error("recent store failed: {0}")]
    Store(String),
}

impl SyncError {
    pub fn as_str(&self) -> &'static str {
        match self {
            SyncError::Unauthorized => "unauthorized",
            SyncError::Timeout => "timeout",
            SyncError::Offline => "offline",
            SyncError::Store(_) => "store",
        }
    }
}

pub trait RecentStore {
    fn touch(&mut self, app_id: &str, now: u64) -> Result<RecentEntry, SyncError>;
    fn upsert(&mut self, entry: RecentEntry) -> Result<(), SyncError>;
    fn list(&mut self, limit: usize) -> Result<Vec<RecentEntry>, SyncError>;
    fn remove(&mut self, app_id: &str) -> Result<(), SyncError>;
}

pub trait RecentSync {
    fn push(&mut self, account: &str, entry: &RecentEntry) -> Result<(), SyncError>;
    fn pull(&mut self, account: &str) -> Result<Vec<RecentEntry>, SyncError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncState {
    LocalOnly,
    Synced,
    Degraded(&'static str),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentView {
    pub entries: Vec<RecentEntry>,
    pub sync: SyncState,
}

/// 最近使用条目的纯内存状态机：touch/upsert 的单调合并、统一排序与截断。
///
/// [`MemoryRecents`]（纯内存）与 [`super::persistence::FileRecentStore`]（JSON 持久化）
/// 共用这一份权威实现，避免两套合并/排序逻辑各自漂移；持久化差异只留在外层适配器。
#[derive(Default)]
pub(crate) struct RecentTable {
    rows: BTreeMap<String, RecentEntry>,
}

impl RecentTable {
    /// 从已反序列化的条目构造；重复 app_id 以后者为准（与旧 BTreeMap collect 一致）。
    pub(crate) fn from_entries(entries: Vec<RecentEntry>) -> Self {
        let mut table = Self::default();
        for entry in entries {
            table.rows.insert(entry.app_id.clone(), entry);
        }
        table
    }

    /// 单调 touch：`last_used` 只增不减，`launches` 每次饱和 +1，返回更新后的条目。
    pub(crate) fn touch(&mut self, app_id: &str, now: u64) -> RecentEntry {
        let entry = self
            .rows
            .entry(app_id.to_string())
            .or_insert_with(|| RecentEntry {
                app_id: app_id.to_string(),
                last_used: 0,
                launches: 0,
            });
        entry.last_used = entry.last_used.max(now);
        entry.launches = entry.launches.saturating_add(1);
        entry.clone()
    }

    /// 合并外部 upsert：`last_used`/`launches` 取 max（不回退），新 app 直接插入。
    pub(crate) fn upsert(&mut self, incoming: RecentEntry) {
        let entry = self
            .rows
            .entry(incoming.app_id.clone())
            .or_insert_with(|| incoming.clone());
        entry.last_used = entry.last_used.max(incoming.last_used);
        entry.launches = entry.launches.max(incoming.launches);
    }

    /// 按 `last_used` 降序、`app_id` 升序排序后取前 `limit` 条。
    pub(crate) fn list(&self, limit: usize) -> Vec<RecentEntry> {
        let mut entries = self.sorted_entries();
        entries.truncate(limit);
        entries
    }

    /// 排序后的全部条目（持久化序列化复用同一比较器）。
    pub(crate) fn sorted_entries(&self) -> Vec<RecentEntry> {
        let mut entries: Vec<_> = self.rows.values().cloned().collect();
        entries.sort_by(Self::compare);
        entries
    }

    pub(crate) fn remove(&mut self, app_id: &str) {
        self.rows.remove(app_id);
    }

    fn compare(a: &RecentEntry, b: &RecentEntry) -> Ordering {
        b.last_used
            .cmp(&a.last_used)
            .then_with(|| a.app_id.cmp(&b.app_id))
    }
}

#[derive(Default)]
pub struct MemoryRecents {
    table: RecentTable,
}

impl RecentStore for MemoryRecents {
    fn touch(&mut self, app_id: &str, now: u64) -> Result<RecentEntry, SyncError> {
        Ok(self.table.touch(app_id, now))
    }

    fn upsert(&mut self, entry: RecentEntry) -> Result<(), SyncError> {
        self.table.upsert(entry);
        Ok(())
    }

    fn list(&mut self, limit: usize) -> Result<Vec<RecentEntry>, SyncError> {
        Ok(self.table.list(limit))
    }

    fn remove(&mut self, app_id: &str) -> Result<(), SyncError> {
        self.table.remove(app_id);
        Ok(())
    }
}

/// Shared in-memory sync service. Two catalog instances in one test can
/// clone the same handle and observe each other's pushes.
#[derive(Clone, Default)]
pub struct SharedRecents {
    rows: Arc<Mutex<BTreeMap<String, BTreeMap<String, RecentEntry>>>>,
    failure: Option<SyncError>,
}

impl SharedRecents {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_failure(failure: SyncError) -> Self {
        Self {
            rows: Arc::default(),
            failure: Some(failure),
        }
    }

    fn healthy(&self) -> Result<(), SyncError> {
        match &self.failure {
            Some(err) => Err(err.clone()),
            None => Ok(()),
        }
    }
}

impl RecentSync for SharedRecents {
    fn push(&mut self, account: &str, entry: &RecentEntry) -> Result<(), SyncError> {
        self.healthy()?;
        let mut rows = super::lock_or_recover(&self.rows);
        let slot = rows
            .entry(account.to_string())
            .or_default()
            .entry(entry.app_id.clone())
            .or_insert_with(|| entry.clone());
        slot.last_used = slot.last_used.max(entry.last_used);
        slot.launches = slot.launches.max(entry.launches);
        Ok(())
    }

    fn pull(&mut self, account: &str) -> Result<Vec<RecentEntry>, SyncError> {
        self.healthy()?;
        let rows = super::lock_or_recover(&self.rows);
        let mut entries: Vec<_> = rows
            .get(account)
            .map(|apps| apps.values().cloned().collect())
            .unwrap_or_default();
        entries.sort_by(|a, b| {
            b.last_used
                .cmp(&a.last_used)
                .then_with(|| a.app_id.cmp(&b.app_id))
        });
        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_is_monotonic_and_counted() {
        let mut store = MemoryRecents::default();
        let first = store.touch("com.demo.app", 100).unwrap();
        assert_eq!(first.launches, 1);
        let second = store.touch("com.demo.app", 50).unwrap();
        assert_eq!(second.launches, 2);
        assert_eq!(
            second.last_used, 100,
            "clock skew must not move recency back"
        );
    }

    #[test]
    fn table_touch_is_monotonic_and_counts_each_launch() {
        let mut table = RecentTable::default();
        let first = table.touch("com.demo", 100);
        assert_eq!(first.last_used, 100);
        assert_eq!(first.launches, 1);
        // 时钟回拨不得把 last_used 拉低；每次 touch 都 +1。
        let second = table.touch("com.demo", 50);
        assert_eq!(second.last_used, 100);
        assert_eq!(second.launches, 2);
        let third = table.touch("com.demo", 200);
        assert_eq!(third.last_used, 200);
        assert_eq!(third.launches, 3);
    }

    #[test]
    fn table_upsert_takes_max_and_does_not_overwrite() {
        let mut table = RecentTable::default();
        table.touch("com.a", 100); // launches = 1
        table.upsert(RecentEntry {
            app_id: "com.a".into(),
            last_used: 50,
            launches: 5,
        });
        let merged = table.list(10).remove(0);
        assert_eq!(
            merged.last_used, 100,
            "older upsert must not regress timestamp"
        );
        assert_eq!(
            merged.launches, 5,
            "launch count is max-merged, not overwritten"
        );
        table.upsert(RecentEntry {
            app_id: "com.a".into(),
            last_used: 200,
            launches: 2,
        });
        let merged = table.list(10).remove(0);
        assert_eq!(merged.last_used, 200);
        assert_eq!(
            merged.launches, 5,
            "newer timestamp but smaller count keeps max"
        );
        // 新 app 直接插入。
        table.upsert(RecentEntry {
            app_id: "com.b".into(),
            last_used: 10,
            launches: 1,
        });
        assert_eq!(table.list(10).len(), 2);
    }

    #[test]
    fn table_list_sorts_desc_then_appid_and_truncates() {
        let mut table = RecentTable::default();
        table.upsert(RecentEntry {
            app_id: "com.b".into(),
            last_used: 100,
            launches: 1,
        });
        table.upsert(RecentEntry {
            app_id: "com.a".into(),
            last_used: 100,
            launches: 1,
        });
        table.upsert(RecentEntry {
            app_id: "com.c".into(),
            last_used: 200,
            launches: 1,
        });
        let top2 = table.list(2);
        assert_eq!(
            top2.iter().map(|e| e.app_id.as_str()).collect::<Vec<_>>(),
            vec!["com.c", "com.a"]
        );
        // 截断到 1 只留最新；limit=0 返回空。
        assert_eq!(table.list(1)[0].app_id, "com.c");
        assert!(table.list(0).is_empty());
    }

    #[test]
    fn table_remove_is_idempotent() {
        let mut table = RecentTable::default();
        table.touch("com.a", 1);
        table.remove("com.a");
        assert!(table.list(10).is_empty());
        table.remove("com.a"); // 重复删除不 panic
        assert!(table.list(10).is_empty());
    }

    #[test]
    fn table_from_entries_duplicate_appid_keeps_last() {
        let entries = vec![
            RecentEntry {
                app_id: "com.a".into(),
                last_used: 100,
                launches: 1,
            },
            RecentEntry {
                app_id: "com.a".into(),
                last_used: 200,
                launches: 3,
            },
        ];
        let table = RecentTable::from_entries(entries);
        let only = table.list(10);
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].last_used, 200);
        assert_eq!(only[0].launches, 3);
    }
}
