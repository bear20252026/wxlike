//! Local directory persistence for the mini-app catalog (G08-04).
//!
//! The in-memory catalog is the test/embedded default; the desktop host
//! constructs [`super::Catalog::with_files`] against a per-user data directory and
//! gets two durable JSON files:
//!
//! * `recents.json` — [`FileRecentStore`] implementing [`RecentStore`], sorted
//!   by `last_used` descending; every touch/upsert/remove is atomically
//!   rewritten so a crash never leaves a half-written file.
//! * `catalog-state.json` — favorites plus the **withdrawal tombstones**
//!   (`withdrawn`). Persisting tombstones is what makes a revocation survive
//!   an app restart: [`super::Catalog::authorize_launch`] keeps refusing to
//!   launch a withdrawn app with an explicit reason instead of silently
//!   allowing it after the process restarts.
//!
//! This is a local file store, not a database and not a network service; it
//! works fully offline. Cross-device sync remains an optional [`super::recent::RecentSync`].

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::recent::{RecentEntry, RecentStore, SyncError};
use super::CatalogError;

/// Atomic JSON file write: temp file in the same directory, fsync, rename.
///
/// The fsync deliberately goes through a **write** handle: on Windows
/// `FlushFileBuffers` on a read-only handle fails with `ERROR_ACCESS_DENIED`
/// (`os error 5`), which used to make every catalog save fail there while the
/// same code passed on Unix. Writing through the same handle avoids the reopen.
pub(crate) fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_file_name(format!(
        ".{}.tmp-{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("catalog"),
        std::process::id()
    ));
    let mut file = fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)?;
    Ok(())
}

/// File-backed [`RecentStore`]. Rows are kept in a map for monotonic upsert
/// semantics and serialized as a sorted JSON array.
pub struct FileRecentStore {
    path: PathBuf,
    rows: BTreeMap<String, RecentEntry>,
}

impl FileRecentStore {
    pub fn open(path: PathBuf) -> Result<Self, SyncError> {
        let rows = if path.exists() {
            let bytes = fs::read(&path).map_err(|e| SyncError::Store(e.to_string()))?;
            if bytes.is_empty() {
                BTreeMap::new()
            } else {
                let entries: Vec<RecentEntry> =
                    serde_json::from_slice(&bytes).map_err(|e| SyncError::Store(e.to_string()))?;
                entries
                    .into_iter()
                    .map(|entry| (entry.app_id.clone(), entry))
                    .collect()
            }
        } else {
            BTreeMap::new()
        };
        Ok(Self { path, rows })
    }

    fn persist(&self) -> Result<(), SyncError> {
        let mut entries: Vec<RecentEntry> = self.rows.values().cloned().collect();
        entries.sort_by(|a, b| {
            b.last_used
                .cmp(&a.last_used)
                .then_with(|| a.app_id.cmp(&b.app_id))
        });
        let bytes =
            serde_json::to_vec_pretty(&entries).map_err(|e| SyncError::Store(e.to_string()))?;
        atomic_write(&self.path, &bytes).map_err(|e| SyncError::Store(e.to_string()))
    }
}

impl RecentStore for FileRecentStore {
    fn touch(&mut self, app_id: &str, now: u64) -> Result<RecentEntry, SyncError> {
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
        let cloned = entry.clone();
        self.persist()?;
        Ok(cloned)
    }

    fn upsert(&mut self, incoming: RecentEntry) -> Result<(), SyncError> {
        let entry = self
            .rows
            .entry(incoming.app_id.clone())
            .or_insert_with(|| incoming.clone());
        entry.last_used = entry.last_used.max(incoming.last_used);
        entry.launches = entry.launches.max(incoming.launches);
        self.persist()
    }

    fn list(&mut self, limit: usize) -> Result<Vec<RecentEntry>, SyncError> {
        let mut entries: Vec<_> = self.rows.values().cloned().collect();
        entries.sort_by(|a, b| {
            b.last_used
                .cmp(&a.last_used)
                .then_with(|| a.app_id.cmp(&b.app_id))
        });
        entries.truncate(limit);
        Ok(entries)
    }

    fn remove(&mut self, app_id: &str) -> Result<(), SyncError> {
        self.rows.remove(app_id);
        self.persist()
    }
}

/// On-disk snapshot of the catalog's durable personal/state data.
#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub(crate) struct CatalogSnapshot {
    #[serde(default)]
    pub(crate) favorites: Vec<String>,
    /// `None` value = every version withdrawn; `Some(set)` = those versions.
    #[serde(default)]
    pub(crate) withdrawn: BTreeMap<String, Option<BTreeSet<String>>>,
}

/// Persists favorites and withdrawal tombstones under one JSON file.
pub struct FileCatalogState {
    path: PathBuf,
}

impl FileCatalogState {
    pub fn open(path: PathBuf) -> Result<Self, CatalogError> {
        Ok(Self { path })
    }

    pub(crate) fn load(&self) -> Result<CatalogSnapshot, CatalogError> {
        if !self.path.exists() {
            return Ok(CatalogSnapshot::default());
        }
        let bytes = fs::read(&self.path).map_err(|e| CatalogError::Persistence(e.to_string()))?;
        if bytes.is_empty() {
            return Ok(CatalogSnapshot::default());
        }
        serde_json::from_slice(&bytes).map_err(|e| CatalogError::Persistence(e.to_string()))
    }

    pub fn save(
        &self,
        favorites: &BTreeSet<String>,
        withdrawn: &BTreeMap<String, Option<BTreeSet<String>>>,
    ) -> Result<(), CatalogError> {
        let snapshot = CatalogSnapshot {
            favorites: favorites.iter().cloned().collect(),
            withdrawn: withdrawn.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&snapshot)
            .map_err(|e| CatalogError::Persistence(e.to_string()))?;
        atomic_write(&self.path, &bytes).map_err(|e| CatalogError::Persistence(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_store_roundtrips_sorted_and_atomic() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-g08-persist-recent-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join("recents.json");
        let mut store = FileRecentStore::open(path.clone()).unwrap();
        store.touch("com.b", 100).unwrap();
        store.touch("com.a", 200).unwrap();
        store.touch("com.b", 150).unwrap();
        let list = store.list(10).unwrap();
        assert_eq!(list[0].app_id, "com.a");
        assert_eq!(list[1].app_id, "com.b");
        assert_eq!(list[1].launches, 2);
        drop(store);

        let mut reopened = FileRecentStore::open(path).unwrap();
        let list = reopened.list(10).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].app_id, "com.a");
    }

    #[test]
    fn withdrawal_tombstone_survives_reopen() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-g08-persist-state-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let path = dir.join("catalog-state.json");
        let state = FileCatalogState::open(path.clone()).unwrap();
        let mut favorites = BTreeSet::from(["com.a".to_string()]);
        let mut withdrawn = BTreeMap::new();
        withdrawn.insert("com.b".to_string(), None);
        state.save(&favorites, &withdrawn).unwrap();

        let reopened = FileCatalogState::open(path).unwrap();
        let snap = reopened.load().unwrap();
        assert_eq!(snap.favorites, vec!["com.a"]);
        assert_eq!(snap.withdrawn.get("com.b"), Some(&None));
        // Mutating the in-memory set after save does not change the file.
        favorites.insert("com.c".to_string());
        assert_eq!(reopened.load().unwrap().favorites, vec!["com.a"]);
    }
}
