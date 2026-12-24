use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::clock::Clock;
use crate::error::{DiscoveryError, Result};
use crate::id::new_id;

const DEFAULT_TTL_MS: i64 = 60 * 60 * 1000;
const MAX_TTL_MS: i64 = 24 * 60 * 60 * 1000;
const MIN_INTERVAL_MS: i64 = 1_000;
const DEFAULT_INTERVAL_MS: i64 = 5_000;
const MAX_MEMBERS: usize = 50;
const STALE_INTERVALS: i64 = 3;
const MAX_ACCURACY_M: f32 = 10_000.0;
const APPROX_DECIMALS: f64 = 1_000.0;
const POI_MAX_RESULTS: u32 = 50;
const MAX_NAME_BYTES: usize = 128;

/// 坐标系必须随坐标一起传递；不同坐标系不得静默混用。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CoordSystem {
    Wgs84,
    Gcj02,
    Bd09,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Coord {
    pub lat: f64,
    pub lng: f64,
    pub system: CoordSystem,
}

impl Coord {
    pub fn new(lat: f64, lng: f64, system: CoordSystem) -> Result<Self> {
        if !lat.is_finite()
            || !lng.is_finite()
            || !(-90.0..=90.0).contains(&lat)
            || !(-180.0..=180.0).contains(&lng)
        {
            return Err(DiscoveryError::InvalidArgument("coordinates"));
        }
        Ok(Self { lat, lng, system })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SharePrecision {
    Exact,
    Approx100m,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundMode {
    WhileInUse,
    Always,
    Denied,
}

#[async_trait]
pub trait PlatformLocationPort: Send + Sync {
    fn background_mode(&self) -> BackgroundMode;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareSession {
    pub id: String,
    pub conversation_id: String,
    pub host: String,
    pub members: BTreeSet<String>,
    pub expires_at_ms: i64,
    pub interval_ms: i64,
    pub precision: SharePrecision,
    pub background_limited: bool,
    pub state: ShareState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ShareState {
    Active,
    Stopped,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PositionView {
    pub user_id: String,
    pub coord: Coord,
    pub accuracy_m: f32,
    pub seq: u64,
    pub updated_at_ms: i64,
    pub stale: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Poi {
    pub id: String,
    pub name: String,
    pub address: String,
    pub coord: Coord,
    pub category: String,
}

#[async_trait]
pub trait PoiPort: Send + Sync {
    async fn search(&self, query: &str, near: Coord, limit: u32) -> Result<Vec<Poi>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapProvider {
    Amap,
    Baidu,
    Apple,
}

impl MapProvider {
    fn accepts(self, system: CoordSystem) -> bool {
        match self {
            Self::Amap => system == CoordSystem::Gcj02,
            Self::Baidu => system == CoordSystem::Bd09,
            Self::Apple => system == CoordSystem::Wgs84,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct NavigationTarget {
    pub provider: MapProvider,
    pub coord: Coord,
    pub name: String,
}

impl NavigationTarget {
    pub fn new(provider: MapProvider, coord: Coord, name: &str) -> Result<Self> {
        if name.is_empty() || name.len() > MAX_NAME_BYTES {
            return Err(DiscoveryError::InvalidArgument("navigation name"));
        }
        if !provider.accepts(coord.system) {
            return Err(DiscoveryError::InvalidArgument("coordinate system"));
        }
        Ok(Self {
            provider,
            coord,
            name: name.to_owned(),
        })
    }
}

#[async_trait]
pub trait NavigationPort: Send + Sync {
    async fn open(&self, target: &NavigationTarget) -> Result<()>;
}

/// 会话持久/缓存记录（Redis JSON 或内存）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionRecord {
    pub conversation_id: String,
    pub host: String,
    pub members: BTreeSet<String>,
    pub joined: BTreeSet<String>,
    pub expires_at_ms: i64,
    pub interval_ms: i64,
    pub precision: SharePrecision,
    pub background_limited: bool,
    pub state: ShareState,
    pub seq: u64,
}

/// 单个成员的最新位置记录。
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PositionRecord {
    pub coord: Coord,
    pub accuracy_m: f32,
    pub seq: u64,
    pub updated_at_ms: i64,
}

/// 位置共享活跃会话与位置的临时态端口（Redis 实现；内存实现仅用于测试/dev fallback）。
#[async_trait]
pub trait LocationShareStore: Send + Sync {
    async fn session_put(&self, id: &str, session: SessionRecord, ttl_ms: i64) -> Result<()>;
    async fn session_get(&self, id: &str) -> Result<Option<SessionRecord>>;
    async fn session_remove(&self, id: &str) -> Result<()>;
    async fn session_find_active_by_host(
        &self,
        host: &str,
        now_ms: i64,
    ) -> Result<Option<SessionRecord>>;

    async fn position_put(
        &self,
        session_id: &str,
        user: &str,
        position: PositionRecord,
        ttl_ms: i64,
    ) -> Result<()>;
    async fn position_get(&self, session_id: &str, user: &str) -> Result<Option<PositionRecord>>;
    async fn positions_list(&self, session_id: &str) -> Result<Vec<(String, PositionRecord)>>;
    async fn position_remove(&self, session_id: &str, user: &str) -> Result<()>;
    async fn positions_remove(&self, session_id: &str) -> Result<()>;
}

/// 内存位置共享存储：仅用于单测与显式 dev/test fallback。
#[derive(Default)]
pub struct MemoryLocationShareStore {
    sessions: Mutex<HashMap<String, SessionRecord>>,
    positions: Mutex<HashMap<String, HashMap<String, PositionRecord>>>,
}

#[async_trait]
impl LocationShareStore for MemoryLocationShareStore {
    async fn session_put(&self, id: &str, session: SessionRecord, _ttl_ms: i64) -> Result<()> {
        let Ok(mut sessions) = self.sessions.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        sessions.insert(id.to_owned(), session);
        Ok(())
    }

    async fn session_get(&self, id: &str) -> Result<Option<SessionRecord>> {
        let Ok(sessions) = self.sessions.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(sessions.get(id).cloned())
    }

    async fn session_remove(&self, id: &str) -> Result<()> {
        let Ok(mut sessions) = self.sessions.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        sessions.remove(id);
        Ok(())
    }

    async fn session_find_active_by_host(
        &self,
        host: &str,
        now_ms: i64,
    ) -> Result<Option<SessionRecord>> {
        let Ok(sessions) = self.sessions.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(sessions
            .values()
            .find(|s| s.host == host && s.state == ShareState::Active && s.expires_at_ms > now_ms)
            .cloned())
    }

    async fn position_put(
        &self,
        session_id: &str,
        user: &str,
        position: PositionRecord,
        _ttl_ms: i64,
    ) -> Result<()> {
        let Ok(mut positions) = self.positions.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        positions
            .entry(session_id.to_owned())
            .or_default()
            .insert(user.to_owned(), position);
        Ok(())
    }

    async fn position_get(&self, session_id: &str, user: &str) -> Result<Option<PositionRecord>> {
        let Ok(positions) = self.positions.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(positions.get(session_id).and_then(|m| m.get(user)).cloned())
    }

    async fn positions_list(&self, session_id: &str) -> Result<Vec<(String, PositionRecord)>> {
        let Ok(positions) = self.positions.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(positions
            .get(session_id)
            .map(|m| m.iter().map(|(u, p)| (u.clone(), p.clone())).collect())
            .unwrap_or_default())
    }

    async fn position_remove(&self, session_id: &str, user: &str) -> Result<()> {
        let Ok(mut positions) = self.positions.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        if let Some(session_positions) = positions.get_mut(session_id) {
            session_positions.remove(user);
        }
        Ok(())
    }

    async fn positions_remove(&self, session_id: &str) -> Result<()> {
        let Ok(mut positions) = self.positions.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        positions.remove(session_id);
        Ok(())
    }
}

pub struct LocationShareService<C: Clock, L: PlatformLocationPort> {
    clock: C,
    platform: L,
    store: Arc<dyn LocationShareStore>,
}

/// [`LocationShareService::start`] 的全部入参：发起人、会话、成员、TTL、
/// 上报间隔与精度。
pub struct LocationShareStartInput<'a> {
    pub host: &'a str,
    pub conversation_id: &'a str,
    pub allowed_members: Vec<String>,
    pub ttl_ms: Option<i64>,
    pub interval_ms: Option<i64>,
    pub precision: SharePrecision,
}

impl<C: Clock, L: PlatformLocationPort> LocationShareService<C, L> {
    /// 纯内存装配（单测/演示/显式 dev fallback）。
    pub fn new(clock: C, platform: L) -> Self {
        Self::with_store(
            clock,
            platform,
            Arc::new(MemoryLocationShareStore::default()),
        )
    }

    /// 注入后端存储（生产组合根：Redis）。
    pub fn with_store(clock: C, platform: L, store: Arc<dyn LocationShareStore>) -> Self {
        Self {
            clock,
            platform,
            store,
        }
    }

    pub async fn start(&self, input: LocationShareStartInput<'_>) -> Result<ShareSession> {
        let LocationShareStartInput {
            host,
            conversation_id,
            mut allowed_members,
            ttl_ms,
            interval_ms,
            precision,
        } = input;
        if host.is_empty() || conversation_id.is_empty() || allowed_members.is_empty() {
            return Err(DiscoveryError::InvalidArgument("share start"));
        }
        let mode = self.platform.background_mode();
        if mode == BackgroundMode::Denied {
            return Err(DiscoveryError::Unauthorized);
        }
        allowed_members.sort();
        allowed_members.dedup();
        if allowed_members.len() > MAX_MEMBERS {
            return Err(DiscoveryError::InvalidArgument("session member cap"));
        }
        if !allowed_members.iter().any(|member| member == host) {
            allowed_members.push(host.to_owned());
        }
        let now_ms = self.clock.now_ms();
        let ttl_ms = ttl_ms.unwrap_or(DEFAULT_TTL_MS).clamp(1, MAX_TTL_MS);
        let interval_ms = interval_ms
            .unwrap_or(DEFAULT_INTERVAL_MS)
            .clamp(MIN_INTERVAL_MS, DEFAULT_TTL_MS);
        if self
            .store
            .session_find_active_by_host(host, now_ms)
            .await?
            .is_some()
        {
            return Err(DiscoveryError::Conflict("active share session"));
        }
        let id = new_id("share");
        let record = SessionRecord {
            conversation_id: conversation_id.to_owned(),
            host: host.to_owned(),
            members: allowed_members.iter().cloned().collect(),
            joined: [host.to_owned()].into_iter().collect(),
            expires_at_ms: now_ms + ttl_ms,
            interval_ms,
            precision,
            background_limited: mode == BackgroundMode::WhileInUse,
            state: ShareState::Active,
            seq: 0,
        };
        let view = session_view(&id, &record);
        self.store.session_put(&id, record, ttl_ms).await?;
        Ok(ShareSession { id, ..view })
    }

    /// 显式加入才可读位置；会话成员由 G03 的会话授权集传入。
    pub async fn join(&self, actor: &str, session_id: &str) -> Result<ShareSession> {
        let now_ms = self.clock.now_ms();
        let mut record = self
            .store
            .session_get(session_id)
            .await?
            .ok_or(DiscoveryError::NotFound)?;
        ensure_active(&record, now_ms)?;
        if !record.members.contains(actor) {
            return Err(DiscoveryError::Forbidden);
        }
        record.joined.insert(actor.to_owned());
        self.store
            .session_put(session_id, record.clone(), session_ttl(&record, now_ms))
            .await?;
        Ok(session_view(session_id, &record))
    }

    pub async fn update(
        &self,
        actor: &str,
        session_id: &str,
        coord: Coord,
        accuracy_m: f32,
        online: bool,
    ) -> Result<PositionView> {
        if !online {
            return Err(DiscoveryError::DependencyUnavailable);
        }
        if !accuracy_m.is_finite() || accuracy_m <= 0.0 || accuracy_m > MAX_ACCURACY_M {
            return Err(DiscoveryError::InvalidArgument("accuracy"));
        }
        let now_ms = self.clock.now_ms();
        let mut record = self
            .store
            .session_get(session_id)
            .await?
            .ok_or(DiscoveryError::NotFound)?;
        ensure_active(&record, now_ms)?;
        if !record.joined.contains(actor) {
            return Err(DiscoveryError::Forbidden);
        }
        if let Some(previous) = self.store.position_get(session_id, actor).await? {
            if now_ms - previous.updated_at_ms < record.interval_ms {
                return Err(DiscoveryError::RateLimited);
            }
        }
        record.seq += 1;
        let coord = round_coord(coord, record.precision);
        let view = PositionView {
            user_id: actor.to_owned(),
            coord,
            accuracy_m,
            seq: record.seq,
            updated_at_ms: now_ms,
            stale: false,
        };
        self.store
            .session_put(session_id, record.clone(), session_ttl(&record, now_ms))
            .await?;
        self.store
            .position_put(
                session_id,
                actor,
                PositionRecord {
                    coord,
                    accuracy_m,
                    seq: record.seq,
                    updated_at_ms: now_ms,
                },
                record.interval_ms * STALE_INTERVALS,
            )
            .await?;
        Ok(view)
    }

    pub async fn latest(&self, reader: &str, session_id: &str) -> Result<Vec<PositionView>> {
        let now_ms = self.clock.now_ms();
        let record = self
            .store
            .session_get(session_id)
            .await?
            .ok_or(DiscoveryError::NotFound)?;
        ensure_active(&record, now_ms)?;
        if !record.joined.contains(reader) {
            return Err(DiscoveryError::Forbidden);
        }
        let interval_ms = record.interval_ms;
        let members: BTreeSet<String> = record.joined.clone();
        let positions = self.store.positions_list(session_id).await?;
        Ok(positions
            .into_iter()
            .filter(|(user, _)| members.contains(user))
            .map(|(user, position)| PositionView {
                user_id: user,
                coord: position.coord,
                accuracy_m: position.accuracy_m,
                seq: position.seq,
                updated_at_ms: position.updated_at_ms,
                stale: now_ms - position.updated_at_ms > interval_ms * STALE_INTERVALS,
            })
            .collect())
    }

    pub async fn leave(&self, actor: &str, session_id: &str) -> Result<()> {
        if actor.is_empty() {
            return Err(DiscoveryError::Unauthorized);
        }
        let mut record = self
            .store
            .session_get(session_id)
            .await?
            .ok_or(DiscoveryError::NotFound)?;
        if actor == record.host {
            return Err(DiscoveryError::InvalidArgument("host must stop session"));
        }
        record.joined.remove(actor);
        let ttl_ms = session_ttl(&record, self.clock.now_ms());
        self.store.session_put(session_id, record, ttl_ms).await?;
        self.store.position_remove(session_id, actor).await?;
        Ok(())
    }

    /// 群成员被移除或权限撤销：立即清掉位置并禁止继续读写。
    pub async fn remove_member(&self, host: &str, session_id: &str, member: &str) -> Result<()> {
        let mut record = self
            .store
            .session_get(session_id)
            .await?
            .ok_or(DiscoveryError::NotFound)?;
        if record.host != host {
            return Err(DiscoveryError::Forbidden);
        }
        record.joined.remove(member);
        record.members.remove(member);
        let ttl_ms = session_ttl(&record, self.clock.now_ms());
        self.store.session_put(session_id, record, ttl_ms).await?;
        self.store.position_remove(session_id, member).await?;
        Ok(())
    }

    pub async fn stop(&self, host: &str, session_id: &str) -> Result<()> {
        let mut record = self
            .store
            .session_get(session_id)
            .await?
            .ok_or(DiscoveryError::NotFound)?;
        if record.host != host {
            return Err(DiscoveryError::Forbidden);
        }
        record.state = ShareState::Stopped;
        record.joined.clear();
        self.store.session_put(session_id, record, 0).await?;
        self.store.positions_remove(session_id).await?;
        Ok(())
    }

    pub async fn search_poi<P: PoiPort>(
        &self,
        port: &P,
        query: &str,
        near: Coord,
        limit: u32,
    ) -> Result<Vec<Poi>> {
        if query.is_empty() || query.len() > MAX_NAME_BYTES || limit == 0 || limit > POI_MAX_RESULTS
        {
            return Err(DiscoveryError::InvalidArgument("poi query"));
        }
        port.search(query, near, limit).await
    }

    pub async fn navigate<P: NavigationPort>(
        &self,
        port: &P,
        target: &NavigationTarget,
    ) -> Result<()> {
        port.open(target).await
    }
}

fn ensure_active(record: &SessionRecord, now_ms: i64) -> Result<()> {
    if record.state != ShareState::Active || record.expires_at_ms <= now_ms {
        return Err(DiscoveryError::Expired);
    }
    Ok(())
}

fn session_ttl(record: &SessionRecord, now_ms: i64) -> i64 {
    (record.expires_at_ms - now_ms).max(1)
}

fn session_view(id: &str, record: &SessionRecord) -> ShareSession {
    ShareSession {
        id: id.to_owned(),
        conversation_id: record.conversation_id.clone(),
        host: record.host.clone(),
        members: record.members.clone(),
        expires_at_ms: record.expires_at_ms,
        interval_ms: record.interval_ms,
        precision: record.precision,
        background_limited: record.background_limited,
        state: record.state,
    }
}

fn round_coord(coord: Coord, precision: SharePrecision) -> Coord {
    match precision {
        SharePrecision::Exact => coord,
        SharePrecision::Approx100m => Coord {
            lat: (coord.lat * APPROX_DECIMALS).round() / APPROX_DECIMALS,
            lng: (coord.lng * APPROX_DECIMALS).round() / APPROX_DECIMALS,
            system: coord.system,
        },
    }
}
