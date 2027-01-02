//! 红包：金额由服务端预分配，领取同事务校验群成员与唯一份额。

use rusqlite::{named_params, params, Connection, OptionalExtension, TransactionBehavior};
use wxlike_ledger::{Currency, Money, PostingLine, PostingRequest};

use crate::error::{CommerceError, Result};
use crate::store;
use crate::Commerce;

/// 红包状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedPacketStatus {
    Active,
    Depleted,
    Expired,
}

impl RedPacketStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Depleted => "depleted",
            Self::Expired => "expired",
        }
    }

    pub(crate) fn parse(raw: &str) -> Result<Self> {
        match raw {
            "active" => Ok(Self::Active),
            "depleted" => Ok(Self::Depleted),
            "expired" => Ok(Self::Expired),
            _ => Err(CommerceError::BadInput("stored red packet status".into())),
        }
    }
}

/// 红包。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedPacket {
    pub id: String,
    pub sender_id: String,
    pub conversation_id: String,
    pub total: Money,
    pub count: u32,
    pub status: RedPacketStatus,
    pub memo: String,
    /// 服务端白名单内的封面 id；空串表示默认无封面。绝不存任意图片 URL。
    pub cover_id: String,
    pub created_at: i64,
    pub expires_at: i64,
}

/// 一次领取。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedPacketClaim {
    pub packet_id: String,
    pub user_id: String,
    pub amount: Money,
    pub claimed_at: i64,
}

/// 红包详情（含已领取记录）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedPacketView {
    pub packet: RedPacket,
    pub claims: Vec<RedPacketClaim>,
}

/// 钱包 → escrow 的一笔平衡分录。
fn fund_wallet_into_escrow(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    wallet: &str,
    escrow: &str,
    total: Money,
    now: i64,
) -> Result<()> {
    let funding = PostingRequest::new(
        format!("redpacket:{id}:fund"),
        "redpacket.funded",
        total.currency(),
        vec![
            PostingLine::debit(wallet, total.minor()),
            PostingLine::credit(escrow, total.minor()),
        ],
    )
    .with_memo("red packet funded");
    wxlike_ledger::post_in(tx, &funding, now).map_err(store::map_ledger)?;
    Ok(())
}

/// 幂等摘要：把发红包的全部业务入参（含币种、份数、备注、封面）归一化后哈希，
/// 同一 `business_key` 重放时据此判定是否为同一笔请求。
fn red_packet_digest(
    sender: &str,
    conversation: &str,
    total: Money,
    count: u32,
    memo: &str,
    cover_id: &str,
) -> String {
    store::digest_hex(&[
        sender,
        conversation,
        &total.minor().to_string(),
        total.currency().as_str(),
        &count.to_string(),
        memo,
        cover_id,
    ])
}

/// 建红包托管所需的全部字段。
struct FundEscrowInput<'a> {
    sender: &'a str,
    conversation: &'a str,
    total: Money,
    count: u32,
    memo: &'a str,
    cover_id: &'a str,
    scoped_key: &'a str,
    expires_at: i64,
    now: i64,
}

impl Commerce {
    /// 发红包：先扣款进托管账户，再预分配份额。
    ///
    /// # Errors
    /// 参数非法、非群成员、余额不足、幂等键冲突或存储失败。
    pub async fn create_red_packet(
        &self,
        sender: &str,
        conversation: &str,
        total: Money,
        count: u32,
        memo: &str,
        cover_id: &str,
        business_key: &str,
    ) -> Result<RedPacket> {
        self.validate_create_inputs(
            sender,
            conversation,
            business_key,
            total,
            count,
            memo,
            cover_id,
        )
        .await?;
        let digest = red_packet_digest(sender, conversation, total, count, memo, cover_id);
        let scoped_key = format!("redpacket:{business_key}");
        let now = self.now();
        if let Some(pg) = &self.pg {
            return pg
                .redpacket_create(
                    self,
                    crate::pg::RedPacketCreate {
                        sender,
                        conversation,
                        total,
                        count,
                        memo,
                        cover_id,
                        business_key,
                        digest: &digest,
                    },
                    now,
                )
                .await;
        }
        let sender = sender.to_string();
        let conversation = conversation.to_string();
        let memo = memo.to_string();
        let cover_id = cover_id.to_string();
        let scoped_key = scoped_key.clone();
        let digest = digest.clone();
        let expires_at = now + self.config.redpacket_ttl_ms;
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let id = match store::replay(load_by_key(&tx, &scoped_key)?, &digest)? {
                Some(existing) => existing.id,
                None => fund_escrow(
                    &tx,
                    &ctx,
                    &FundEscrowInput {
                        sender: &sender,
                        conversation: &conversation,
                        total,
                        count,
                        memo: &memo,
                        cover_id: &cover_id,
                        scoped_key: &scoped_key,
                        expires_at,
                        now,
                    },
                )?,
            };
            let packet = load(&tx, &id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok(packet)
        })
        .await
    }

    /// 发红包前的全部入参/权限校验：id、幂等键、备注、金额上限、份数、
    /// 封面白名单与群成员身份。任一不通过即返回对应 [`CommerceError`]。
    async fn validate_create_inputs(
        &self,
        sender: &str,
        conversation: &str,
        business_key: &str,
        total: Money,
        count: u32,
        memo: &str,
        cover_id: &str,
    ) -> Result<()> {
        store::validate_id("sender", sender)?;
        store::validate_id("conversation", conversation)?;
        store::validate_key(business_key)?;
        store::validate_note(memo)?;
        store::check_limit(total, self.config.max_transfer_minor)?;
        if count == 0 || count > 100 {
            return Err(CommerceError::BadInput(
                "red packet count must be between 1 and 100".into(),
            ));
        }
        if total.minor() < i64::from(count) {
            return Err(CommerceError::BadInput(
                "total must cover at least one minor unit per share".into(),
            ));
        }
        // 封面只接受服务端白名单 id；空串=默认封面。任意 URL/外链一律拒绝，
        // 避免用户上传图片地址被直接跨端展示（素材托管/审核是独立能力）。
        if !cover_id.is_empty()
            && (cover_id.len() > 64
                || !cover_id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                || !self.config.redpacket_cover_allowed(cover_id))
        {
            return Err(CommerceError::BadInput("unknown red packet cover".into()));
        }
        if !self.is_conversation_member(conversation, sender).await? {
            return Err(CommerceError::Forbidden);
        }
        Ok(())
    }
}

/// 建托管、预拆份额、落红包单并记账（钱包 → escrow）。
fn fund_escrow(
    tx: &rusqlite::Transaction<'_>,
    ctx: &store::SqliteCtx,
    input: &FundEscrowInput<'_>,
) -> Result<String> {
    let FundEscrowInput {
        sender,
        conversation,
        total,
        count,
        memo,
        cover_id,
        scoped_key,
        expires_at,
        now,
    } = *input;
    let id = store::new_id(ctx.entropy());
    let wallet = store::ensure_wallet(tx, sender, total.currency(), ctx.fund_class, now)?;
    let escrow = store::ensure_escrow(tx, "redpacket", &id, total.currency(), ctx.fund_class, now)?;
    fund_wallet_into_escrow(tx, &id, &wallet, &escrow, total, now)?;
    let shares = split_shares(total.minor(), count, ctx.entropy());
    insert_packet_and_shares(
        tx,
        &InsertPacketAndSharesInput {
            id: &id,
            scoped_key,
            sender,
            conversation,
            total,
            count,
            memo,
            cover_id,
            shares: &shares,
            expires_at,
            now,
        },
    )?;
    store::emit(
        tx,
        ctx.entropy(),
        "redpacket.created",
        &id,
        &serde_json::json!({
            "packet_id": id,
            "conversation_id": conversation,
            "count": count,
        }),
        now,
    )?;
    Ok(id)
}

impl Commerce {
    /// 过期未领份额退回发送者。
    ///
    /// # Errors
    /// 不存在、无权操作、尚未到期或状态不允许。
    pub async fn expire_red_packet(&self, actor: &str, packet_id: &str) -> Result<RedPacket> {
        store::validate_id("actor", actor)?;
        let now = self.now();
        if let Some(pg) = &self.pg {
            return pg.redpacket_expire(actor, packet_id, now).await;
        }
        let actor = actor.to_string();
        let packet_id = packet_id.to_string();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let packet = load(&tx, &packet_id)?.ok_or(CommerceError::NotFound)?;
            if packet.sender_id != actor {
                return Err(CommerceError::Forbidden);
            }
            match packet.status {
                RedPacketStatus::Expired => return Ok(packet),
                RedPacketStatus::Depleted => {
                    return Err(CommerceError::IllegalTransition(
                        "red packet is fully claimed".into(),
                    ))
                }
                RedPacketStatus::Active => {}
            }
            if now < packet.expires_at {
                return Err(CommerceError::Conflict("red packet is not expired".into()));
            }
            expire_locked(&tx, &packet, now)?;
            let updated = load(&tx, &packet_id)?.ok_or(CommerceError::NotFound)?;
            tx.commit()?;
            Ok(updated)
        })
        .await
    }

    /// 查看红包：发送者或已领取者可见。
    ///
    /// # Errors
    /// 不存在或无权查看。
    pub async fn red_packet(&self, viewer: &str, packet_id: &str) -> Result<RedPacketView> {
        store::validate_id("viewer", viewer)?;
        if let Some(pg) = &self.pg {
            return pg.redpacket_get(viewer, packet_id).await;
        }
        let viewer = viewer.to_string();
        let packet_id = packet_id.to_string();
        self.with_sqlite(move |conn| {
            let packet = load(conn, &packet_id)?.ok_or(CommerceError::NotFound)?;
            let mut claims = Vec::new();
            let mut stmt = conn.prepare(
                "SELECT user_id, amount_minor, claimed_at FROM commerce_redpacket_claims WHERE packet_id = ?1 ORDER BY claimed_at ASC, user_id ASC",
            )?;
            let rows = stmt.query_map(params![&packet_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            for row in rows {
                let (user, amount, claimed_at) = row?;
                claims.push(RedPacketClaim {
                    packet_id: packet_id.clone(),
                    user_id: user,
                    amount: Money::from_minor(amount, packet.total.currency()),
                    claimed_at,
                });
            }
            if packet.sender_id != viewer && !claims.iter().any(|claim| claim.user_id == viewer) {
                return Err(CommerceError::Forbidden);
            }
            Ok(RedPacketView { packet, claims })
        })
        .await
    }

    /// 到期红包批量退回未领份额（后台作业 `commerce.redpacket.expire`）。
    ///
    /// 每笔都走与 [`Self::expire_red_packet`] 完全相同的 `expire_locked`：
    /// 只退未领取份额给发送者，已领取份额不回滚；状态只从 active 前进为
    /// expired。单笔失败只跳过该笔（事务随 drop 回滚，下一轮再试），
    /// 失败的可观测性由作业层负责。返回本轮成功退回的红包数。
    ///
    /// # Errors
    /// 选取到期清单时存储失败。
    pub async fn expire_due_red_packets(&self) -> Result<usize> {
        let now = self.now();
        if let Some(pg) = &self.pg {
            return pg.expire_due_red_packets(now).await;
        }
        self.with_sqlite(move |conn| {
            let due = crate::sweep::due_ids(conn, "commerce_redpackets", "active", now)?;
            Ok(crate::sweep::expire_due(
                conn,
                due,
                now,
                load,
                |p: &RedPacket, now| p.status == RedPacketStatus::Active && now >= p.expires_at,
                expire_locked,
            ))
        })
        .await
    }

    async fn is_member(&self, conversation: &str, user: &str) -> Result<bool> {
        self.ports
            .membership
            .is_member(conversation, user)
            .await
            .map_err(|_| CommerceError::MembershipUnavailable)
    }

    /// 会话参与者校验：1v1 直聊（`d-<a>~<b>`）按双方 id 判定，不查群成员表；
    /// 其余会话（群/频道）走注入的成员端口（生产=平台 `group_members`）。
    ///
    /// 直聊形态但 user 不是双方之一时直接返回 `false`（不回退群端口），避免
    /// 把 `d-` 前缀的会话 id 误当群 id 去查群表而给出错误的"成员"结论。
    pub(crate) async fn is_conversation_member(
        &self,
        conversation: &str,
        user: &str,
    ) -> Result<bool> {
        if let Some(direct) = direct_participant(conversation, user) {
            return Ok(direct);
        }
        self.is_member(conversation, user).await
    }
}

/// `claim_red_packet` 的事务体：幂等命中直接返回；否则在同一 `IMMEDIATE`
/// 事务内复核状态、处理过期/抢空、抢占份额、写领取记录并入账，最后提交。
///
/// 过期与"抢空"会先把状态落库再以领域错误返回（与历史行为一致）；发送方
/// 拦截在进入本事务前由 `claim_red_packet` 完成（`sender_id` 不可变）。
pub(super) fn claim_in_tx(
    ctx: &store::SqliteCtx,
    tx: rusqlite::Transaction<'_>,
    packet_id: &str,
    user: &str,
    now: i64,
) -> Result<RedPacketClaim> {
    if let Some(existing) = load_claim(&tx, packet_id, user)? {
        return Ok(existing);
    }
    let packet = load(&tx, packet_id)?.ok_or(CommerceError::NotFound)?;
    // 状态表驱动：过期/领完直接拒绝，active 才继续走时间与份额校验。
    match packet.status {
        RedPacketStatus::Expired => return Err(CommerceError::Expired),
        RedPacketStatus::Depleted => {
            return Err(CommerceError::Conflict("red packet is empty".into()));
        }
        RedPacketStatus::Active => {}
    }
    if now >= packet.expires_at {
        expire_locked(&tx, &packet, now)?;
        tx.commit()?;
        return Err(CommerceError::Expired);
    }
    let Some((_slot, amount)) = grab_share(&tx, packet_id, user, now)? else {
        // 空红包的 depleted 标记也要落库，再以业务冲突告终。
        tx.commit()?;
        return Err(CommerceError::Conflict("red packet is empty".into()));
    };
    tx.execute(
        "INSERT INTO commerce_redpacket_claims(packet_id, user_id, amount_minor, claimed_at) VALUES(?1, ?2, ?3, ?4)",
        params![packet_id, user, amount, now],
    )?;
    post_claim(
        &tx,
        ctx,
        packet_id,
        user,
        amount,
        packet.total.currency(),
        now,
    )?;
    tx.commit()?;
    Ok(RedPacketClaim {
        packet_id: packet_id.to_string(),
        user_id: user.to_string(),
        amount: Money::from_minor(amount, packet.total.currency()),
        claimed_at: now,
    })
}

/// 领取入账：escrow → 钱包，随后把最后一次领取标成 depleted 并发事件。
fn post_claim(
    tx: &rusqlite::Transaction<'_>,
    ctx: &store::SqliteCtx,
    packet_id: &str,
    user: &str,
    amount: i64,
    currency: Currency,
    now: i64,
) -> Result<()> {
    let escrow = store::escrow_account("redpacket", packet_id, currency);
    let wallet = store::ensure_wallet(tx, user, currency, ctx.fund_class, now)?;
    let posting = PostingRequest::new(
        format!("redpacket:{packet_id}:claim:{user}"),
        "redpacket.claimed",
        currency,
        vec![
            PostingLine::debit(escrow, amount),
            PostingLine::credit(wallet, amount),
        ],
    )
    .with_memo("red packet claim");
    wxlike_ledger::post_in(tx, &posting, now)?;
    let remaining: i64 = tx.query_row(
        "SELECT COUNT(*) FROM commerce_redpacket_shares WHERE packet_id = ?1 AND claimed_by IS NULL",
        params![packet_id],
        |r| r.get(0),
    )?;
    if remaining == 0 {
        tx.execute(
            "UPDATE commerce_redpackets SET status = 'depleted' WHERE id = ?1 AND status = 'active'",
            params![packet_id],
        )?;
    }
    store::emit(
        tx,
        ctx.entropy(),
        "redpacket.claimed",
        packet_id,
        &serde_json::json!({
            "packet_id": packet_id,
            "user_id": user,
            "amount_minor": amount.to_string(),
        }),
        now,
    )?;
    Ok(())
}

/// 落红包单并预写全部份额（份额金额已由服务端拆好）。
struct InsertPacketAndSharesInput<'a> {
    id: &'a str,
    scoped_key: &'a str,
    sender: &'a str,
    conversation: &'a str,
    total: Money,
    count: u32,
    memo: &'a str,
    cover_id: &'a str,
    shares: &'a [i64],
    expires_at: i64,
    now: i64,
}

fn insert_packet_and_shares(
    tx: &rusqlite::Transaction<'_>,
    input: &InsertPacketAndSharesInput<'_>,
) -> Result<()> {
    let InsertPacketAndSharesInput {
        id,
        scoped_key,
        sender,
        conversation,
        total,
        count,
        memo,
        cover_id,
        shares,
        expires_at,
        now,
    } = *input;
    tx.execute(
        "INSERT INTO commerce_redpackets (id, business_key, sender_id, conv_id, total_minor, count, currency, status, memo, cover_id, created_at, expires_at) VALUES(:id, :business_key, :sender_id, :conv_id, :total_minor, :count, :currency, 'active', :memo, :cover_id, :now, :expires_at)",
        named_params! {
            ":id": id,
            ":business_key": scoped_key,
            ":sender_id": sender,
            ":conv_id": conversation,
            ":total_minor": total.minor(),
            ":count": i64::from(count),
            ":currency": total.currency().as_str(),
            ":memo": memo,
            ":cover_id": cover_id,
            ":now": now,
            ":expires_at": expires_at,
        },
    )?;
    for (slot, amount) in shares.iter().enumerate() {
        tx.execute(
            "INSERT INTO commerce_redpacket_shares(packet_id, slot, amount_minor) VALUES(?1, ?2, ?3)",
            params![id, slot as i64, amount],
        )?;
    }
    Ok(())
}

/// 原子抢占一个空份额：并发撞车时以冲突回滚，份额被抢光时标 depleted。
pub(super) fn grab_share(
    tx: &Connection,
    packet_id: &str,
    user: &str,
    now: i64,
) -> Result<Option<(i64, i64)>> {
    let slot: Option<(i64, i64)> = tx
        .query_row(
            "SELECT slot, amount_minor FROM commerce_redpacket_shares WHERE packet_id = ?1 AND claimed_by IS NULL ORDER BY slot ASC LIMIT 1",
            params![packet_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((slot, amount)) = slot else {
        tx.execute(
            "UPDATE commerce_redpackets SET status = 'depleted' WHERE id = ?1 AND status = 'active'",
            params![packet_id],
        )?;
        return Ok(None);
    };
    let changed = tx.execute(
        "UPDATE commerce_redpacket_shares SET claimed_by = ?1, claimed_at = ?2 WHERE packet_id = ?3 AND slot = ?4 AND claimed_by IS NULL",
        params![user, now, packet_id, slot],
    )?;
    if changed != 1 {
        return Err(CommerceError::Conflict(
            "red packet share was taken concurrently".into(),
        ));
    }
    Ok(Some((slot, amount)))
}

pub(crate) fn split_shares(total: i64, count: u32, entropy: &dyn crate::Entropy) -> Vec<i64> {
    let mut shares = Vec::with_capacity(count as usize);
    let mut remaining = total;
    let mut slots_left = i64::from(count);
    while slots_left > 1 {
        let max_now = remaining - (slots_left - 1);
        // 上限取"剩余均值两倍"，避免第一个份额吃掉大部分红包。
        let average = remaining / slots_left;
        let cap = max_now.min((average * 2).max(1)).max(1);
        let mut bytes = [0u8; 8];
        entropy.fill(&mut bytes);
        let draw = u64::from_be_bytes(bytes) % cap as u64;
        let amount = 1 + draw as i64;
        shares.push(amount);
        remaining -= amount;
        slots_left -= 1;
    }
    shares.push(remaining);
    shares
}

pub(super) fn expire_locked(conn: &Connection, packet: &RedPacket, now: i64) -> Result<()> {
    let unclaimed: i64 = conn.query_row(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM commerce_redpacket_shares WHERE packet_id = ?1 AND claimed_by IS NULL",
        params![packet.id],
        |r| r.get(0),
    )?;
    if unclaimed > 0 {
        let escrow = store::escrow_account("redpacket", &packet.id, packet.total.currency());
        let wallet = store::wallet_account(&packet.sender_id, packet.total.currency());
        let posting = PostingRequest::new(
            format!("redpacket:{}:refund", packet.id),
            "redpacket.expired",
            packet.total.currency(),
            vec![
                PostingLine::debit(escrow, unclaimed),
                PostingLine::credit(wallet, unclaimed),
            ],
        )
        .with_memo("red packet expired");
        wxlike_ledger::post_in(conn, &posting, now).map_err(store::map_ledger)?;
    }
    conn.execute(
        "UPDATE commerce_redpackets SET status = 'expired' WHERE id = ?1 AND status = 'active'",
        params![packet.id],
    )?;
    Ok(())
}

pub(super) fn load(conn: &Connection, id: &str) -> Result<Option<RedPacket>> {
    let raw = conn
        .query_row(
            "SELECT id, sender_id, conv_id, total_minor, count, currency, status, memo, cover_id, created_at, expires_at FROM commerce_redpackets WHERE id = ?1",
            params![id],
            scan,
        )
        .optional()?;
    raw.map(build).transpose()
}

fn load_by_key(conn: &Connection, key: &str) -> Result<Option<(String, RedPacket)>> {
    let raw = conn
        .query_row(
            "SELECT id, sender_id, conv_id, total_minor, count, currency, status, memo, cover_id, created_at, expires_at FROM commerce_redpackets WHERE business_key = ?1",
            params![key],
            scan,
        )
        .optional()?;
    raw.map(|raw| {
        let digest = store::digest_hex(&[
            &raw.sender_id,
            &raw.conversation_id,
            &raw.total_minor.to_string(),
            &raw.currency,
            &raw.count.to_string(),
            &raw.memo,
            &raw.cover_id,
        ]);
        Ok((digest, build(raw)?))
    })
    .transpose()
}

struct RawPacket {
    id: String,
    sender_id: String,
    conversation_id: String,
    total_minor: i64,
    count: i64,
    currency: String,
    status: String,
    memo: String,
    cover_id: String,
    created_at: i64,
    expires_at: i64,
}

fn scan(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawPacket> {
    Ok(RawPacket {
        id: r.get(0)?,
        sender_id: r.get(1)?,
        conversation_id: r.get(2)?,
        total_minor: r.get(3)?,
        count: r.get(4)?,
        currency: r.get(5)?,
        status: r.get(6)?,
        memo: r.get(7)?,
        cover_id: r.get(8)?,
        created_at: r.get(9)?,
        expires_at: r.get(10)?,
    })
}

fn build(raw: RawPacket) -> Result<RedPacket> {
    Ok(RedPacket {
        id: raw.id,
        sender_id: raw.sender_id,
        conversation_id: raw.conversation_id,
        total: Money::from_minor(raw.total_minor, Currency::parse(&raw.currency)?),
        count: raw.count as u32,
        status: RedPacketStatus::parse(&raw.status)?,
        memo: raw.memo,
        cover_id: raw.cover_id,
        created_at: raw.created_at,
        expires_at: raw.expires_at,
    })
}

/// 解析 1v1 直聊会话 id（`d-<uidA>~<uidB>`，与 `wxlike-types::conv`、平台
/// `conv_member_allowed` 同一约定）。
///
/// 返回 `Some(true/false)` 表示这是形态合法的直聊且 `user` 是否为双方之一；
/// `None` 表示不是直聊形态（无 `d-` 前缀、缺分隔符或多个 `~`），调用方应
/// 回退到群成员端口。
fn direct_participant(conv: &str, user: &str) -> Option<bool> {
    let rest = conv.strip_prefix("d-")?;
    let (a, b) = rest.split_once('~')?;
    if a.is_empty() || b.is_empty() || b.contains('~') {
        return None;
    }
    Some(a == user || b == user)
}

pub(super) fn load_claim(
    conn: &Connection,
    packet_id: &str,
    user: &str,
) -> Result<Option<RedPacketClaim>> {
    let raw = conn
        .query_row(
            "SELECT amount_minor, claimed_at FROM commerce_redpacket_claims WHERE packet_id = ?1 AND user_id = ?2",
            params![packet_id, user],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )
        .optional()?;
    let Some((amount, claimed_at)) = raw else {
        return Ok(None);
    };
    let packet = load(conn, packet_id)?.ok_or(CommerceError::NotFound)?;
    Ok(Some(RedPacketClaim {
        packet_id: packet_id.to_string(),
        user_id: user.to_string(),
        amount: Money::from_minor(amount, packet.total.currency()),
        claimed_at,
    }))
}

#[cfg(test)]
mod direct_conv_tests {
    use super::direct_participant;

    #[test]
    fn direct_conv_matches_both_parties_and_rejects_third_party() {
        assert_eq!(direct_participant("d-alice~bob", "alice"), Some(true));
        assert_eq!(direct_participant("d-alice~bob", "bob"), Some(true));
        assert_eq!(direct_participant("d-alice~bob", "carol"), Some(false));
    }

    #[test]
    fn non_direct_or_malformed_ids_fall_back_to_group_port() {
        // 群 id（裸 hex）、缺分隔符、多个 ~ 都不是直聊形态 → None（走群成员端口）。
        assert_eq!(direct_participant("0c0ffee01", "alice"), None);
        assert_eq!(direct_participant("d-nope", "alice"), None);
        assert_eq!(direct_participant("d-a~b~c", "a"), None);
        assert_eq!(direct_participant("d-~b", "b"), None);
    }
}
