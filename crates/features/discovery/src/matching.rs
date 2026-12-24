use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::clock::Clock;
use crate::error::{DiscoveryError, Result};
use crate::id::new_id;

const WINDOW_MS: i64 = 30_000;
const MIN_SHAKE_G: f64 = 2.5;
const MAX_SAMPLE_AGE_MS: i64 = 2_000;
const COOLDOWN_MS: i64 = 60_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionSample {
    pub magnitude_g: f64,
    pub sampled_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShakeTicket {
    pub id: String,
    pub user_id: String,
    pub expires_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchRecord {
    pub id: String,
    pub users: [String; 2],
    pub matched_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MatchOutcome {
    Pending { needs_host: bool, needs_guest: bool },
    Matched(MatchRecord),
}

/// 摇一摇票据的持久/缓存记录（Redis JSON 或内存）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShakeTicketRecord {
    pub user_id: String,
    pub expires_at_ms: i64,
    pub proposal_id: Option<String>,
}

/// 摇一摇匹配提案记录（双方确认状态机）。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShakeProposalRecord {
    pub ticket_id: String,
    pub host: String,
    pub guest: String,
    pub host_confirmed: bool,
    pub guest_confirmed: bool,
    pub expires_at_ms: i64,
}

/// 摇一摇临时态端口（Redis 实现；内存实现仅用于测试与显式 dev fallback）。
///
/// 票据/提案/冷却都是短 TTL、可重建的易失共享态；状态机规则（手势校验、
/// 同一窗口单对方、双方确认、参与者鉴权、冷却）留在 [`ShakeMatcher`]。
#[async_trait]
pub trait ShakeStore: Send + Sync {
    async fn ticket_put(&self, id: &str, ticket: ShakeTicketRecord, ttl_ms: i64) -> Result<()>;
    async fn ticket_get(&self, id: &str) -> Result<Option<ShakeTicketRecord>>;
    async fn ticket_remove(&self, id: &str) -> Result<()>;
    async fn ticket_find_active_by_user(
        &self,
        user: &str,
        now_ms: i64,
    ) -> Result<Option<ShakeTicketRecord>>;

    async fn proposal_put(
        &self,
        id: &str,
        proposal: ShakeProposalRecord,
        ttl_ms: i64,
    ) -> Result<()>;
    async fn proposal_get(&self, id: &str) -> Result<Option<ShakeProposalRecord>>;
    async fn proposal_remove(&self, id: &str) -> Result<()>;

    async fn cooldown_get(&self, user: &str) -> Result<Option<i64>>;
    async fn cooldown_set(&self, users: &[String], until_ms: i64, ttl_ms: i64) -> Result<()>;
}

/// 内存摇一摇存储：仅用于单测与显式 dev/test fallback。
#[derive(Default)]
pub struct MemoryShakeStore {
    tickets: Mutex<HashMap<String, ShakeTicketRecord>>,
    proposals: Mutex<HashMap<String, ShakeProposalRecord>>,
    cooldown_until: Mutex<HashMap<String, i64>>,
}

#[async_trait]
impl ShakeStore for MemoryShakeStore {
    async fn ticket_put(&self, id: &str, ticket: ShakeTicketRecord, _ttl_ms: i64) -> Result<()> {
        let Ok(mut tickets) = self.tickets.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        tickets.insert(id.to_owned(), ticket);
        Ok(())
    }

    async fn ticket_get(&self, id: &str) -> Result<Option<ShakeTicketRecord>> {
        let Ok(tickets) = self.tickets.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(tickets.get(id).cloned())
    }

    async fn ticket_remove(&self, id: &str) -> Result<()> {
        let Ok(mut tickets) = self.tickets.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        tickets.remove(id);
        Ok(())
    }

    async fn ticket_find_active_by_user(
        &self,
        user: &str,
        now_ms: i64,
    ) -> Result<Option<ShakeTicketRecord>> {
        let Ok(tickets) = self.tickets.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(tickets
            .values()
            .find(|t| t.user_id == user && t.expires_at_ms > now_ms)
            .cloned())
    }

    async fn proposal_put(
        &self,
        id: &str,
        proposal: ShakeProposalRecord,
        _ttl_ms: i64,
    ) -> Result<()> {
        let Ok(mut proposals) = self.proposals.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        proposals.insert(id.to_owned(), proposal);
        Ok(())
    }

    async fn proposal_get(&self, id: &str) -> Result<Option<ShakeProposalRecord>> {
        let Ok(proposals) = self.proposals.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(proposals.get(id).cloned())
    }

    async fn proposal_remove(&self, id: &str) -> Result<()> {
        let Ok(mut proposals) = self.proposals.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        proposals.remove(id);
        Ok(())
    }

    async fn cooldown_get(&self, user: &str) -> Result<Option<i64>> {
        let Ok(cooldown) = self.cooldown_until.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        Ok(cooldown.get(user).copied())
    }

    async fn cooldown_set(&self, users: &[String], until_ms: i64, _ttl_ms: i64) -> Result<()> {
        let Ok(mut cooldown) = self.cooldown_until.lock() else {
            return Err(DiscoveryError::DependencyUnavailable);
        };
        for user in users {
            cooldown.insert(user.clone(), until_ms);
        }
        Ok(())
    }
}

pub struct ShakeMatcher<C: Clock> {
    clock: C,
    store: Arc<dyn ShakeStore>,
}

impl<C: Clock> ShakeMatcher<C> {
    /// 纯内存装配（单测/演示/显式 dev fallback）。
    pub fn new(clock: C) -> Self {
        Self::with_store(clock, Arc::new(MemoryShakeStore::default()))
    }

    /// 注入后端存储（生产组合根：Redis）。
    pub fn with_store(clock: C, store: Arc<dyn ShakeStore>) -> Self {
        Self { clock, store }
    }

    pub async fn start(&self, actor: &str, sample: MotionSample) -> Result<ShakeTicket> {
        let now_ms = self.clock.now_ms();
        if !sample.magnitude_g.is_finite()
            || sample.magnitude_g < MIN_SHAKE_G
            || sample.sampled_at_ms > now_ms
            || now_ms - sample.sampled_at_ms > MAX_SAMPLE_AGE_MS
        {
            return Err(DiscoveryError::InvalidArgument("shake gesture"));
        }
        self.ensure_not_cooling(actor, now_ms).await?;
        if self
            .store
            .ticket_find_active_by_user(actor, now_ms)
            .await?
            .is_some()
        {
            return Err(DiscoveryError::Conflict("active shake window"));
        }
        let id = new_id("shake");
        let expires_at_ms = now_ms + WINDOW_MS;
        self.store
            .ticket_put(
                &id,
                ShakeTicketRecord {
                    user_id: actor.to_owned(),
                    expires_at_ms,
                    proposal_id: None,
                },
                WINDOW_MS,
            )
            .await?;
        Ok(ShakeTicket {
            id,
            user_id: actor.to_owned(),
            expires_at_ms,
        })
    }

    /// 加入一个仍在时限内的摇一摇窗口；同一窗口只接待一个对方，
    /// 防止广播式骚扰。
    pub async fn join(&self, actor: &str, ticket_id: &str) -> Result<String> {
        let now_ms = self.clock.now_ms();
        self.ensure_not_cooling(actor, now_ms).await?;
        let mut ticket = self
            .store
            .ticket_get(ticket_id)
            .await?
            .ok_or(DiscoveryError::NotFound)?;
        if ticket.expires_at_ms <= now_ms {
            return Err(DiscoveryError::Expired);
        }
        if ticket.user_id == actor {
            return Err(DiscoveryError::InvalidArgument("self join"));
        }
        if ticket.proposal_id.is_some() {
            return Err(DiscoveryError::Conflict("shake window busy"));
        }
        let proposal_id = new_id("match");
        let proposal = ShakeProposalRecord {
            ticket_id: ticket_id.to_owned(),
            host: ticket.user_id.clone(),
            guest: actor.to_owned(),
            host_confirmed: false,
            guest_confirmed: false,
            expires_at_ms: ticket.expires_at_ms,
        };
        let proposal_ttl = (ticket.expires_at_ms - now_ms).max(1);
        self.store
            .proposal_put(&proposal_id, proposal, proposal_ttl)
            .await?;
        ticket.proposal_id = Some(proposal_id.clone());
        self.store.ticket_put(ticket_id, ticket, WINDOW_MS).await?;
        Ok(proposal_id)
    }

    /// 双方各自确认后才产生匹配关系；单方确认只停在 Pending。
    pub async fn confirm(&self, actor: &str, proposal_id: &str) -> Result<MatchOutcome> {
        let now_ms = self.clock.now_ms();
        let mut proposal = self
            .store
            .proposal_get(proposal_id)
            .await?
            .ok_or(DiscoveryError::NotFound)?;
        if proposal.expires_at_ms <= now_ms {
            return Err(DiscoveryError::Expired);
        }
        if actor == proposal.host {
            proposal.host_confirmed = true;
        } else if actor == proposal.guest {
            proposal.guest_confirmed = true;
        } else {
            return Err(DiscoveryError::Forbidden);
        }
        if proposal.host_confirmed && proposal.guest_confirmed {
            let record = MatchRecord {
                id: proposal_id.to_owned(),
                users: [proposal.host.clone(), proposal.guest.clone()],
                matched_at_ms: now_ms,
            };
            let ticket_id = proposal.ticket_id.clone();
            let host = proposal.host.clone();
            let guest = proposal.guest.clone();
            self.store.proposal_remove(proposal_id).await?;
            self.close_ticket(&ticket_id, &host, &guest, now_ms).await?;
            return Ok(MatchOutcome::Matched(record));
        }
        let ttl = (proposal.expires_at_ms - now_ms).max(1);
        self.store
            .proposal_put(proposal_id, proposal.clone(), ttl)
            .await?;
        Ok(MatchOutcome::Pending {
            needs_host: !proposal.host_confirmed,
            needs_guest: !proposal.guest_confirmed,
        })
    }

    pub async fn cancel(&self, actor: &str, ticket_id: &str) -> Result<()> {
        let now_ms = self.clock.now_ms();
        // 先读出 ticket 宿主与 proposal 引用，再读 proposal guest；鉴权必须先于
        // 任何删除副作用：非参与者直接 403，不得先把 proposal 删掉
        // （#654 HIGH discovery：旧实现先 proposals.remove 再判参与者）。
        let ticket = self
            .store
            .ticket_get(ticket_id)
            .await?
            .ok_or(DiscoveryError::NotFound)?;
        let host = ticket.user_id.clone();
        let proposal_id = ticket.proposal_id.clone();
        let guest = match &proposal_id {
            Some(pid) => self.store.proposal_get(pid).await?.map(|p| p.guest),
            None => None,
        };
        let mut participants = vec![host.clone()];
        if let Some(guest) = &guest {
            participants.push(guest.clone());
        }
        if !participants.iter().any(|user| user == actor) {
            return Err(DiscoveryError::Forbidden);
        }
        if let Some(pid) = &proposal_id {
            self.store.proposal_remove(pid).await?;
        }
        self.store.ticket_remove(ticket_id).await?;
        self.set_cooldown(&participants, now_ms).await?;
        Ok(())
    }

    pub async fn ticket(&self, ticket_id: &str) -> Option<ShakeTicket> {
        let now_ms = self.clock.now_ms();
        self.store
            .ticket_get(ticket_id)
            .await
            .ok()
            .flatten()
            .filter(|t| t.expires_at_ms > now_ms)
            .map(|t| ShakeTicket {
                id: ticket_id.to_owned(),
                user_id: t.user_id,
                expires_at_ms: t.expires_at_ms,
            })
    }

    /// 参与者限定的票据读取：仅 ticket 宿主或已加入的 proposal guest 可查；
    /// 过期/不存在返回 `Ok(None)`，非参与者返回 [`DiscoveryError::Forbidden`]。
    pub async fn ticket_for(&self, actor: &str, ticket_id: &str) -> Result<Option<ShakeTicket>> {
        let now_ms = self.clock.now_ms();
        let Some(ticket) = self.store.ticket_get(ticket_id).await? else {
            return Ok(None);
        };
        if ticket.expires_at_ms <= now_ms {
            return Ok(None);
        }
        let host = ticket.user_id.clone();
        if actor == host {
            return Ok(Some(ShakeTicket {
                id: ticket_id.to_owned(),
                user_id: host,
                expires_at_ms: ticket.expires_at_ms,
            }));
        }
        if let Some(pid) = &ticket.proposal_id {
            if let Some(proposal) = self.store.proposal_get(pid).await? {
                if proposal.guest == actor {
                    return Ok(Some(ShakeTicket {
                        id: ticket_id.to_owned(),
                        user_id: host,
                        expires_at_ms: ticket.expires_at_ms,
                    }));
                }
            }
        }
        Err(DiscoveryError::Forbidden)
    }

    async fn ensure_not_cooling(&self, actor: &str, now_ms: i64) -> Result<()> {
        match self.store.cooldown_get(actor).await? {
            Some(until) if until > now_ms => Err(DiscoveryError::RateLimited),
            _ => Ok(()),
        }
    }

    async fn close_ticket(
        &self,
        ticket_id: &str,
        host: &str,
        guest: &str,
        now_ms: i64,
    ) -> Result<()> {
        self.store.ticket_remove(ticket_id).await?;
        self.set_cooldown(&[host.to_owned(), guest.to_owned()], now_ms)
            .await
    }

    async fn set_cooldown(&self, users: &[String], now_ms: i64) -> Result<()> {
        self.store
            .cooldown_set(users, now_ms + COOLDOWN_MS, COOLDOWN_MS)
            .await
    }
}
