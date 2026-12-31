use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::clock::Clock;
use crate::error::{DiscoveryError, Result};

const CELL_DEG: f64 = 0.01;
const METERS_PER_DEG_LAT: f64 = 111_320.0;
const MAX_RADIUS_M: f64 = 10_000.0;
const DEFAULT_TTL_MS: i64 = 30 * 60 * 1000;
const MAX_TTL_MS: i64 = 24 * 60 * 60 * 1000;
const QUERY_WINDOW_MS: i64 = 60 * 1000;
const DEFAULT_QUERIES_PER_MINUTE: u32 = 30;
const MAX_RESULTS: usize = 50;
const BAND_500_M: f64 = 500.0;
const BAND_1_KM: f64 = 1_000.0;
const BAND_3_KM: f64 = 3_000.0;
const BAND_10_KM: f64 = 10_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Cell {
    pub lat_idx: i32,
    pub lng_idx: i32,
}

impl Cell {
    pub fn quantize(lat: f64, lng: f64) -> Result<Self> {
        validate_coords(lat, lng)?;
        Ok(Self {
            lat_idx: (lat / CELL_DEG).floor() as i32,
            lng_idx: (lng / CELL_DEG).floor() as i32,
        })
    }

    pub fn center(self) -> (f64, f64) {
        (
            (f64::from(self.lat_idx) + 0.5) * CELL_DEG,
            (f64::from(self.lng_idx) + 0.5) * CELL_DEG,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Visibility {
    Friends,
    Everyone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DistanceBand {
    Under500m,
    Under1Km,
    Under3Km,
    Under10Km,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PresenceView {
    pub cell: Cell,
    pub visibility: Visibility,
    pub expires_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NearbyPeer {
    pub user_id: String,
    pub cell: Cell,
    pub distance_band: DistanceBand,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportRecord {
    pub reporter: String,
    pub target: String,
    pub reason: String,
    pub reported_at_ms: i64,
}

#[derive(Clone, Debug)]
pub struct GeoConfig {
    pub default_ttl_ms: i64,
    pub max_ttl_ms: i64,
    pub queries_per_minute: u32,
    pub max_results: usize,
}

impl Default for GeoConfig {
    fn default() -> Self {
        Self {
            default_ttl_ms: DEFAULT_TTL_MS,
            max_ttl_ms: MAX_TTL_MS,
            queries_per_minute: DEFAULT_QUERIES_PER_MINUTE,
            max_results: MAX_RESULTS,
        }
    }
}

/// 附近可见性的关系端口：由服务端组合根注入平台 friends/blocks 只读适配。
///
/// 域内不直接依赖平台 crate。未注入端口时（纯内存单测/演示），[`GeoService::nearby`]
/// 对 `Friends` 可见性采取 fail-closed：无法证实好友关系就不返回；`Everyone` 仍受
/// 域内 blocklist 过滤。生产装配必须经 [`GeoService::with_stores_and_relations`]
/// 注入真实关系图。
#[async_trait]
pub trait NearbyRelation: Send + Sync {
    /// `a` 与 `b` 是否为双向好友。
    async fn is_friend(&self, a: &str, b: &str) -> bool;
    /// 任一方向是否存在拉黑（查询失败也必须由适配器 fail-closed 返回 `true`）。
    async fn blocked_either(&self, a: &str, b: &str) -> bool;
}

/// 临时 presence / 限流端口（Redis 实现；内存实现仅用于测试与显式 dev fallback）。
///
/// presence 是短 TTL、可重建的共享态；限流计数同样是易失窗口态。域规则（网格量化、
/// 距离档、可见性过滤、滑动窗口阈值）留在 [`GeoService`]，本端口只负责存取与原子计数。
#[async_trait]
pub trait PresenceStore: Send + Sync {
    /// 写入/刷新某用户的 presence；`ttl_ms` 供后端设置键 TTL（内存实现忽略，
    /// 过期时间已落在 `presence.expires_at_ms`）。
    async fn put(&self, user: &str, presence: PresenceView, ttl_ms: i64) -> Result<()>;
    async fn get(&self, user: &str) -> Result<Option<PresenceView>>;
    async fn remove(&self, user: &str) -> Result<()>;
    /// 返回所有未过期 presence 的 `(user_id, record)`（后端可按 TTL 自然淘汰，
    /// 调用方仍做一次过期防御）。
    async fn list_active(&self, now_ms: i64) -> Result<Vec<(String, PresenceView)>>;
    /// 滑动窗口限流：窗口内计数达到 `max` 返回 [`DiscoveryError::RateLimited`]，
    /// 否则记录本次命中并返回 `Ok(())`。
    async fn check_rate(&self, user: &str, now_ms: i64, window_ms: i64, max: u32) -> Result<()>;
}

/// 持久事实端口（PG 实现；内存实现仅用于测试与显式 dev fallback）。
///
/// opt-in 授权、附近拉黑、骚扰举报是跨重启一致的事实，落 PG（M038）。
#[async_trait]
pub trait DiscoveryFactStore: Send + Sync {
    async fn set_opt_in(&self, user: &str, enabled: bool, updated_at_ms: i64) -> Result<()>;
    async fn is_opted_in(&self, user: &str) -> Result<bool>;
    async fn block_add(&self, actor: &str, target: &str, created_at_ms: i64) -> Result<()>;
    async fn block_remove(&self, actor: &str, target: &str) -> Result<()>;
    async fn block_list(&self) -> Result<Vec<(String, String)>>;
    async fn report_add(&self, record: ReportRecord) -> Result<ReportRecord>;
    async fn reports_for(&self, target: &str) -> Result<Vec<ReportRecord>>;
}

/// 内存 presence/限流实现：仅用于单测与显式 dev/test fallback，禁止作为生产 PG
/// 全栈默认（多实例下会静默丢失共享态）。
#[derive(Default)]
pub struct MemoryPresenceStore {
    presences: Mutex<HashMap<String, PresenceView>>,
    query_log: Mutex<HashMap<String, VecDeque<i64>>>,
}

#[async_trait]
impl PresenceStore for MemoryPresenceStore {
    async fn put(&self, user: &str, presence: PresenceView, _ttl_ms: i64) -> Result<()> {
        let Ok(mut presences) = self.presences.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        presences.insert(user.to_owned(), presence);
        Ok(())
    }

    async fn get(&self, user: &str) -> Result<Option<PresenceView>> {
        let Ok(presences) = self.presences.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(presences.get(user).cloned())
    }

    async fn remove(&self, user: &str) -> Result<()> {
        let Ok(mut presences) = self.presences.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        presences.remove(user);
        Ok(())
    }

    async fn list_active(&self, now_ms: i64) -> Result<Vec<(String, PresenceView)>> {
        let Ok(presences) = self.presences.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(presences
            .iter()
            .filter(|(_, p)| p.expires_at_ms > now_ms)
            .map(|(u, p)| (u.clone(), p.clone()))
            .collect())
    }

    async fn check_rate(&self, user: &str, now_ms: i64, window_ms: i64, max: u32) -> Result<()> {
        let Ok(mut log) = self.query_log.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        let entries = log.entry(user.to_owned()).or_default();
        while entries.front().is_some_and(|ts| now_ms - ts >= window_ms) {
            entries.pop_front();
        }
        if entries.len() >= max as usize {
            return Err(DiscoveryError::RateLimited);
        }
        entries.push_back(now_ms);
        Ok(())
    }
}

/// 内存持久事实实现：仅用于单测与显式 dev/test fallback。
#[derive(Default)]
pub struct MemoryDiscoveryFactStore {
    opted_in: Mutex<HashSet<String>>,
    blocklist: Mutex<HashSet<(String, String)>>,
    reports: Mutex<Vec<ReportRecord>>,
}

#[async_trait]
impl DiscoveryFactStore for MemoryDiscoveryFactStore {
    async fn set_opt_in(&self, user: &str, enabled: bool, _updated_at_ms: i64) -> Result<()> {
        let Ok(mut opted_in) = self.opted_in.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        if enabled {
            opted_in.insert(user.to_owned());
        } else {
            opted_in.remove(user);
        }
        Ok(())
    }

    async fn is_opted_in(&self, user: &str) -> Result<bool> {
        let Ok(opted_in) = self.opted_in.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(opted_in.contains(user))
    }

    async fn block_add(&self, actor: &str, target: &str, _created_at_ms: i64) -> Result<()> {
        let Ok(mut blocklist) = self.blocklist.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        blocklist.insert((actor.to_owned(), target.to_owned()));
        Ok(())
    }

    async fn block_remove(&self, actor: &str, target: &str) -> Result<()> {
        let Ok(mut blocklist) = self.blocklist.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        blocklist.remove(&(actor.to_owned(), target.to_owned()));
        Ok(())
    }

    async fn block_list(&self) -> Result<Vec<(String, String)>> {
        let Ok(blocklist) = self.blocklist.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(blocklist.iter().cloned().collect())
    }

    async fn report_add(&self, record: ReportRecord) -> Result<ReportRecord> {
        let Ok(mut reports) = self.reports.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        reports.push(record.clone());
        Ok(record)
    }

    async fn reports_for(&self, target: &str) -> Result<Vec<ReportRecord>> {
        let Ok(reports) = self.reports.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(reports
            .iter()
            .filter(|r| r.target == target)
            .cloned()
            .collect())
    }
}

pub struct GeoService<C: Clock> {
    clock: C,
    config: GeoConfig,
    presence: Arc<dyn PresenceStore>,
    facts: Arc<dyn DiscoveryFactStore>,
    relations: Option<Arc<dyn NearbyRelation>>,
}

impl<C: Clock> GeoService<C> {
    /// 纯内存装配（单测/演示/显式 dev fallback）。
    pub fn new(clock: C, config: GeoConfig) -> Self {
        Self::with_stores(
            clock,
            config,
            Arc::new(MemoryPresenceStore::default()),
            Arc::new(MemoryDiscoveryFactStore::default()),
        )
    }

    /// 内存存储 + 平台关系端口（历史测试/本地装配兼容入口）。
    pub fn new_with_relations(
        clock: C,
        config: GeoConfig,
        relations: Arc<dyn NearbyRelation>,
    ) -> Self {
        let mut service = Self::new(clock, config);
        service.relations = Some(relations);
        service
    }

    /// 注入后端存储（生产组合根：Redis presence + PG facts），不注入关系端口。
    pub fn with_stores(
        clock: C,
        config: GeoConfig,
        presence: Arc<dyn PresenceStore>,
        facts: Arc<dyn DiscoveryFactStore>,
    ) -> Self {
        Self {
            clock,
            config,
            presence,
            facts,
            relations: None,
        }
    }

    /// 生产装配：Redis/PG 存储 + 平台 friends/blocks 只读关系适配。
    pub fn with_stores_and_relations(
        clock: C,
        config: GeoConfig,
        presence: Arc<dyn PresenceStore>,
        facts: Arc<dyn DiscoveryFactStore>,
        relations: Arc<dyn NearbyRelation>,
    ) -> Self {
        let mut service = Self::with_stores(clock, config, presence, facts);
        service.relations = Some(relations);
        service
    }

    /// 位置默认关闭；只有显式授权后才允许发布。
    pub async fn set_opt_in(&self, actor: &str, enabled: bool) -> Result<()> {
        if actor.is_empty() {
            return Err(DiscoveryError::Unauthorized);
        }
        let now_ms = self.clock.now_ms();
        self.facts.set_opt_in(actor, enabled, now_ms).await?;
        if !enabled {
            // 撤回授权：立即删除可发现 presence，后续 nearby 不再返回该用户。
            self.presence.remove(actor).await?;
        }
        Ok(())
    }

    pub async fn publish(
        &self,
        actor: &str,
        lat: f64,
        lng: f64,
        visibility: Visibility,
        ttl_ms: Option<i64>,
    ) -> Result<PresenceView> {
        let cell = Cell::quantize(lat, lng)?;
        if !self.facts.is_opted_in(actor).await? {
            return Err(DiscoveryError::Unauthorized);
        }
        let now_ms = self.clock.now_ms();
        let ttl_ms = ttl_ms
            .unwrap_or(self.config.default_ttl_ms)
            .clamp(1, self.config.max_ttl_ms);
        let expires_at_ms = now_ms + ttl_ms;
        let view = PresenceView {
            cell,
            visibility,
            expires_at_ms,
            updated_at_ms: now_ms,
        };
        self.presence.put(actor, view.clone(), ttl_ms).await?;
        Ok(view)
    }

    /// 撤回授权：立即删除可发现状态，后续 `nearby` 不再返回该用户。
    pub async fn revoke(&self, actor: &str) -> Result<()> {
        self.presence.remove(actor).await?;
        self.facts
            .set_opt_in(actor, false, self.clock.now_ms())
            .await?;
        Ok(())
    }

    pub async fn presence(&self, actor: &str) -> Option<PresenceView> {
        let now_ms = self.clock.now_ms();
        self.presence
            .get(actor)
            .await
            .ok()
            .flatten()
            .filter(|p| p.expires_at_ms > now_ms)
    }

    /// 只返回粗网格与距离档，永远不回精确坐标或精确距离。
    pub async fn nearby(
        &self,
        actor: &str,
        lat: f64,
        lng: f64,
        radius_m: f64,
    ) -> Result<Vec<NearbyPeer>> {
        let origin = Cell::quantize(lat, lng)?;
        if !(radius_m > 0.0 && radius_m <= MAX_RADIUS_M) {
            return Err(DiscoveryError::InvalidArgument("radius"));
        }
        let now_ms = self.clock.now_ms();
        self.presence
            .check_rate(
                actor,
                now_ms,
                QUERY_WINDOW_MS,
                self.config.queries_per_minute,
            )
            .await?;
        let presences = self.presence.list_active(now_ms).await?;
        let blocked = self.facts.block_list().await?;
        let mut peers = Vec::new();
        for (user_id, presence) in presences {
            if user_id == actor || presence.expires_at_ms <= now_ms {
                continue;
            }
            if is_blocked(&blocked, actor, &user_id) {
                continue;
            }
            // 平台关系端口：双向拉黑对所有可见性生效；Friends 可见性必须是好友。
            // 未注入端口时 Friends 无法证实，fail-closed 隐藏（#654 HIGH discovery）。
            match &self.relations {
                Some(rel) => {
                    if rel.blocked_either(actor, &user_id).await {
                        continue;
                    }
                    if presence.visibility == Visibility::Friends
                        && !rel.is_friend(actor, &user_id).await
                    {
                        continue;
                    }
                }
                None if presence.visibility == Visibility::Friends => continue,
                None => {}
            }
            let Some(band) = band_between(origin, presence.cell, radius_m) else {
                continue;
            };
            peers.push(NearbyPeer {
                user_id: user_id.clone(),
                cell: presence.cell,
                distance_band: band,
            });
        }
        peers.sort_by(|a, b| {
            band_rank(a.distance_band)
                .cmp(&band_rank(b.distance_band))
                .then_with(|| a.user_id.cmp(&b.user_id))
        });
        peers.truncate(self.config.max_results);
        Ok(peers)
    }

    pub async fn block(&self, actor: &str, target: &str) -> Result<()> {
        if actor.is_empty() || target.is_empty() || actor == target {
            return Err(DiscoveryError::InvalidArgument("block target"));
        }
        self.facts
            .block_add(actor, target, self.clock.now_ms())
            .await
    }

    pub async fn unblock(&self, actor: &str, target: &str) -> Result<()> {
        self.facts.block_remove(actor, target).await
    }

    pub async fn report(&self, actor: &str, target: &str, reason: &str) -> Result<ReportRecord> {
        if actor.is_empty() || target.is_empty() || reason.is_empty() || reason.len() > 200 {
            return Err(DiscoveryError::InvalidArgument("report"));
        }
        let record = ReportRecord {
            reporter: actor.to_owned(),
            target: target.to_owned(),
            reason: reason.to_owned(),
            reported_at_ms: self.clock.now_ms(),
        };
        self.facts.report_add(record).await
    }

    pub async fn reports_for(&self, target: &str) -> Vec<ReportRecord> {
        self.facts.reports_for(target).await.unwrap_or_default()
    }
}

fn validate_coords(lat: f64, lng: f64) -> Result<()> {
    if !lat.is_finite()
        || !lng.is_finite()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lng)
    {
        return Err(DiscoveryError::InvalidArgument("coordinates"));
    }
    Ok(())
}

fn band_between(origin: Cell, peer: Cell, radius_m: f64) -> Option<DistanceBand> {
    let (lat0, lng0) = origin.center();
    let (lat1, lng1) = peer.center();
    let dlat = (lat1 - lat0) * METERS_PER_DEG_LAT;
    let dlng = (lng1 - lng0) * METERS_PER_DEG_LAT * lat0.to_radians().cos().abs();
    let distance = (dlat * dlat + dlng * dlng).sqrt();
    if distance > radius_m {
        return None;
    }
    Some(if distance <= BAND_500_M {
        DistanceBand::Under500m
    } else if distance <= BAND_1_KM {
        DistanceBand::Under1Km
    } else if distance <= BAND_3_KM {
        DistanceBand::Under3Km
    } else if distance <= BAND_10_KM {
        DistanceBand::Under10Km
    } else {
        return None;
    })
}

fn band_rank(band: DistanceBand) -> u8 {
    match band {
        DistanceBand::Under500m => 0,
        DistanceBand::Under1Km => 1,
        DistanceBand::Under3Km => 2,
        DistanceBand::Under10Km => 3,
    }
}

fn is_blocked(blocked: &[(String, String)], actor: &str, other: &str) -> bool {
    blocked
        .iter()
        .any(|(a, b)| (a == actor && b == other) || (a == other && b == actor))
}
