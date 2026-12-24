//! discovery 临时态的 Redis 实现（#684 3B-3f，`redis` feature）。
//!
//! 介质分工（inventory §2.2）：短 TTL、可重建的共享态走 Redis：
//! - [`RedisPresenceStore`]：nearby presence 网格 + 查询滑动窗口限流；
//! - [`RedisShakeStore`]：摇一摇 ticket/proposal/冷却；
//! - [`RedisLocationShareStore`]：位置共享活跃会话与成员最新位置；
//! - [`RedisNonceStore`]：扫码一次性 nonce（同步客户端，供 `spawn_blocking` 扫码器使用）。
//!
//! 持久事实（opt-in/blocklist/reports/contact cards）不在此模块，走 [`super::pg`]。
//! 所有键统一 `disc:` 前缀，JSON 载荷，写操作带 TTL；Redis 故障统一映射为
//! [`DiscoveryError::DependencyUnavailable`]（fail-closed，不静默回退内存）。

use async_trait::async_trait;
use redis::aio::MultiplexedConnection;
use redis::{AsyncCommands, Client};

use crate::crypto::NonceStore;
use crate::error::{DiscoveryError, Result};
use crate::geo::{PresenceStore, PresenceView};
use crate::location_share::{LocationShareStore, PositionRecord, SessionRecord};
use crate::matching::{ShakeProposalRecord, ShakeStore, ShakeTicketRecord};

const KEY_PREFIX: &str = "disc:";
const NONCE_MAX_LEN: usize = 64;

fn redis_err(_e: redis::RedisError) -> DiscoveryError {
    DiscoveryError::DependencyUnavailable
}

fn ttl_secs(ttl_ms: i64) -> u64 {
    // 至少 1 秒，避免 0 秒 EX 被 Redis 直接判为立即过期/报错。
    ((ttl_ms.clamp(1, 24 * 60 * 60 * 1000) as u64) / 1000).max(1)
}

fn encode<T: serde::Serialize>(value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|_| DiscoveryError::DependencyUnavailable)
}

fn decode<T: serde::de::DeserializeOwned>(raw: &str) -> Result<T> {
    serde_json::from_str(raw).map_err(|_| DiscoveryError::DependencyUnavailable)
}

/// 异步 Redis 连接句柄（`MultiplexedConnection` 可 Clone 共享，复用 tokio-comp）。
#[derive(Clone)]
struct AsyncRedis {
    conn: MultiplexedConnection,
}

impl AsyncRedis {
    async fn open(url: &str) -> Result<Self> {
        let client = Client::open(url).map_err(redis_err)?;
        let conn = client
            .get_multiplexed_async_connection()
            .await
            .map_err(redis_err)?;
        Ok(Self { conn })
    }

    async fn set_json<T: serde::Serialize>(
        &mut self,
        key: &str,
        value: &T,
        ttl_ms: i64,
    ) -> Result<()> {
        let raw = encode(value)?;
        self.conn
            .set_ex(key, raw, ttl_secs(ttl_ms))
            .await
            .map_err(redis_err)
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&mut self, key: &str) -> Result<Option<T>> {
        let raw: Option<String> = self.conn.get(key).await.map_err(redis_err)?;
        match raw {
            Some(raw) => Ok(Some(decode(&raw)?)),
            None => Ok(None),
        }
    }

    async fn del(&mut self, key: &str) -> Result<()> {
        self.conn.del(key).await.map_err(redis_err)
    }

    async fn keys(&mut self, pattern: &str) -> Result<Vec<String>> {
        self.conn.keys(pattern).await.map_err(redis_err)
    }
}

// ---------- presence / 限流 ----------

/// nearby presence + 查询限流的 Redis 实现。
#[derive(Clone)]
pub struct RedisPresenceStore {
    redis: AsyncRedis,
}

impl RedisPresenceStore {
    pub async fn open(url: &str) -> Result<Self> {
        Ok(Self {
            redis: AsyncRedis::open(url).await?,
        })
    }
}

#[async_trait]
impl PresenceStore for RedisPresenceStore {
    async fn put(&self, user: &str, presence: PresenceView, ttl_ms: i64) -> Result<()> {
        let mut redis = self.redis.clone();
        let key = format!("{KEY_PREFIX}presence:{user}");
        redis.set_json(&key, &presence, ttl_ms).await
    }

    async fn get(&self, user: &str) -> Result<Option<PresenceView>> {
        let mut redis = self.redis.clone();
        redis
            .get_json(&format!("{KEY_PREFIX}presence:{user}"))
            .await
    }

    async fn remove(&self, user: &str) -> Result<()> {
        let mut redis = self.redis.clone();
        redis.del(&format!("{KEY_PREFIX}presence:{user}")).await
    }

    async fn list_active(&self, now_ms: i64) -> Result<Vec<(String, PresenceView)>> {
        let mut redis = self.redis.clone();
        let keys = redis.keys(&format!("{KEY_PREFIX}presence:*")).await?;
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(presence) = redis.get_json::<PresenceView>(&key).await? {
                if presence.expires_at_ms > now_ms {
                    let user = key
                        .strip_prefix(&format!("{KEY_PREFIX}presence:"))
                        .unwrap_or_default()
                        .to_owned();
                    out.push((user, presence));
                }
            }
        }
        Ok(out)
    }

    async fn check_rate(&self, user: &str, _now_ms: i64, window_ms: i64, max: u32) -> Result<()> {
        let mut redis = self.redis.clone();
        let key = format!("{KEY_PREFIX}rate:{user}");
        let count: i64 = redis.conn.incr(&key, 1_i64).await.map_err(redis_err)?;
        if count == 1 {
            redis
                .conn
                .expire::<_, ()>(&key, ttl_secs(window_ms) as i64)
                .await
                .map_err(redis_err)?;
        }
        if count > max as i64 {
            return Err(DiscoveryError::RateLimited);
        }
        Ok(())
    }
}

// ---------- 摇一摇 ----------

/// 摇一摇 ticket/proposal/冷却的 Redis 实现。
#[derive(Clone)]
pub struct RedisShakeStore {
    redis: AsyncRedis,
}

impl RedisShakeStore {
    pub async fn open(url: &str) -> Result<Self> {
        Ok(Self {
            redis: AsyncRedis::open(url).await?,
        })
    }
}

#[async_trait]
impl ShakeStore for RedisShakeStore {
    async fn ticket_put(&self, id: &str, ticket: ShakeTicketRecord, ttl_ms: i64) -> Result<()> {
        let mut redis = self.redis.clone();
        redis
            .set_json(&format!("{KEY_PREFIX}shake:ticket:{id}"), &ticket, ttl_ms)
            .await
    }

    async fn ticket_get(&self, id: &str) -> Result<Option<ShakeTicketRecord>> {
        let mut redis = self.redis.clone();
        redis
            .get_json(&format!("{KEY_PREFIX}shake:ticket:{id}"))
            .await
    }

    async fn ticket_remove(&self, id: &str) -> Result<()> {
        let mut redis = self.redis.clone();
        redis.del(&format!("{KEY_PREFIX}shake:ticket:{id}")).await
    }

    async fn ticket_find_active_by_user(
        &self,
        user: &str,
        now_ms: i64,
    ) -> Result<Option<ShakeTicketRecord>> {
        let mut redis = self.redis.clone();
        let keys = redis.keys(&format!("{KEY_PREFIX}shake:ticket:*")).await?;
        for key in keys {
            if let Some(ticket) = redis.get_json::<ShakeTicketRecord>(&key).await? {
                if ticket.user_id == user && ticket.expires_at_ms > now_ms {
                    return Ok(Some(ticket));
                }
            }
        }
        Ok(None)
    }

    async fn proposal_put(
        &self,
        id: &str,
        proposal: ShakeProposalRecord,
        ttl_ms: i64,
    ) -> Result<()> {
        let mut redis = self.redis.clone();
        redis
            .set_json(
                &format!("{KEY_PREFIX}shake:proposal:{id}"),
                &proposal,
                ttl_ms,
            )
            .await
    }

    async fn proposal_get(&self, id: &str) -> Result<Option<ShakeProposalRecord>> {
        let mut redis = self.redis.clone();
        redis
            .get_json(&format!("{KEY_PREFIX}shake:proposal:{id}"))
            .await
    }

    async fn proposal_remove(&self, id: &str) -> Result<()> {
        let mut redis = self.redis.clone();
        redis.del(&format!("{KEY_PREFIX}shake:proposal:{id}")).await
    }

    async fn cooldown_get(&self, user: &str) -> Result<Option<i64>> {
        let mut redis = self.redis.clone();
        let raw: Option<String> = redis
            .conn
            .get(format!("{KEY_PREFIX}shake:cd:{user}"))
            .await
            .map_err(redis_err)?;
        match raw {
            Some(raw) => raw
                .parse::<i64>()
                .map(Some)
                .map_err(|_| DiscoveryError::DependencyUnavailable),
            None => Ok(None),
        }
    }

    async fn cooldown_set(&self, users: &[String], until_ms: i64, ttl_ms: i64) -> Result<()> {
        let mut redis = self.redis.clone();
        for user in users {
            redis
                .conn
                .set_ex::<_, _, ()>(
                    format!("{KEY_PREFIX}shake:cd:{user}"),
                    until_ms.to_string(),
                    ttl_secs(ttl_ms),
                )
                .await
                .map_err(redis_err)?;
        }
        Ok(())
    }
}

// ---------- 位置共享 ----------

/// 位置共享会话与成员位置的 Redis 实现。
#[derive(Clone)]
pub struct RedisLocationShareStore {
    redis: AsyncRedis,
}

impl RedisLocationShareStore {
    pub async fn open(url: &str) -> Result<Self> {
        Ok(Self {
            redis: AsyncRedis::open(url).await?,
        })
    }
}

#[async_trait]
impl LocationShareStore for RedisLocationShareStore {
    async fn session_put(&self, id: &str, session: SessionRecord, ttl_ms: i64) -> Result<()> {
        let mut redis = self.redis.clone();
        redis
            .set_json(&format!("{KEY_PREFIX}share:session:{id}"), &session, ttl_ms)
            .await
    }

    async fn session_get(&self, id: &str) -> Result<Option<SessionRecord>> {
        let mut redis = self.redis.clone();
        redis
            .get_json(&format!("{KEY_PREFIX}share:session:{id}"))
            .await
    }

    async fn session_remove(&self, id: &str) -> Result<()> {
        let mut redis = self.redis.clone();
        redis.del(&format!("{KEY_PREFIX}share:session:{id}")).await
    }

    async fn session_find_active_by_host(
        &self,
        host: &str,
        now_ms: i64,
    ) -> Result<Option<SessionRecord>> {
        let mut redis = self.redis.clone();
        let keys = redis.keys(&format!("{KEY_PREFIX}share:session:*")).await?;
        for key in keys {
            if let Some(session) = redis.get_json::<SessionRecord>(&key).await? {
                if session.host == host
                    && session.state == crate::location_share::ShareState::Active
                    && session.expires_at_ms > now_ms
                {
                    return Ok(Some(session));
                }
            }
        }
        Ok(None)
    }

    async fn position_put(
        &self,
        session_id: &str,
        user: &str,
        position: PositionRecord,
        ttl_ms: i64,
    ) -> Result<()> {
        let mut redis = self.redis.clone();
        redis
            .set_json(
                &format!("{KEY_PREFIX}share:pos:{session_id}:{user}"),
                &position,
                ttl_ms,
            )
            .await
    }

    async fn position_get(&self, session_id: &str, user: &str) -> Result<Option<PositionRecord>> {
        let mut redis = self.redis.clone();
        redis
            .get_json(&format!("{KEY_PREFIX}share:pos:{session_id}:{user}"))
            .await
    }

    async fn positions_list(&self, session_id: &str) -> Result<Vec<(String, PositionRecord)>> {
        let mut redis = self.redis.clone();
        let prefix = format!("{KEY_PREFIX}share:pos:{session_id}:");
        let keys = redis.keys(&format!("{prefix}*")).await?;
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(position) = redis.get_json::<PositionRecord>(&key).await? {
                let user = key.strip_prefix(&prefix).unwrap_or_default().to_owned();
                out.push((user, position));
            }
        }
        Ok(out)
    }

    async fn position_remove(&self, session_id: &str, user: &str) -> Result<()> {
        let mut redis = self.redis.clone();
        redis
            .del(&format!("{KEY_PREFIX}share:pos:{session_id}:{user}"))
            .await
    }

    async fn positions_remove(&self, session_id: &str) -> Result<()> {
        let mut redis = self.redis.clone();
        let prefix = format!("{KEY_PREFIX}share:pos:{session_id}:");
        let keys = redis.keys(&format!("{prefix}*")).await?;
        for key in keys {
            redis.del(&key).await?;
        }
        Ok(())
    }
}

// ---------- 扫码 nonce（同步） ----------

/// 扫码一次性 nonce 的同步 Redis 实现。
///
/// 扫码器在 `spawn_blocking` 内调用 [`NonceStore::consume`]，故用同步客户端；
/// `SET key 1 NX EX ttl` 由 Redis 单线程保证并发重放只成功一次。
pub struct RedisNonceStore {
    client: Client,
}

impl RedisNonceStore {
    pub fn open(url: &str) -> Result<Self> {
        let client = Client::open(url).map_err(redis_err)?;
        Ok(Self { client })
    }
}

impl NonceStore for RedisNonceStore {
    fn consume(&self, nonce: &str, expires_at_ms: i64, now_ms: i64) -> bool {
        if nonce.is_empty() || nonce.len() > NONCE_MAX_LEN || expires_at_ms <= now_ms {
            return false;
        }
        let ttl = ((expires_at_ms - now_ms) / 1000).max(1) as u64;
        let Ok(mut conn) = self.client.get_connection() else {
            return false;
        };
        let key = format!("{KEY_PREFIX}nonce:{nonce}");
        let result: redis::RedisResult<bool> = redis::cmd("SET")
            .arg(&key)
            .arg("1")
            .arg("NX")
            .arg("EX")
            .arg(ttl)
            .query(&mut conn);
        matches!(result, Ok(true))
    }
}
