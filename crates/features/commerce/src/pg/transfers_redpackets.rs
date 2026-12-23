//! PG 域实现（#684 3B-1d）：转账与红包。
//!
//! 与 SQLite 实现（[`crate::transfers`]、[`crate::redpackets::core`]）逐句等价：
//! `commerce_*` 业务表与 `wxlike_ledger::pg_tx` 账本写入共用同一个
//! `sqlx::Transaction`，保证业务记录与复式分录原子提交；成员校验等网络端口
//! 调用留在事务外。红包领取的 CAS 抢份额、过期 sweep 的逐条复核/失败跳过
//! 语义均与 SQLite 保持一致。

use sqlx::Row;
use wxlike_ledger::Money;

use crate::redpackets::{RedPacket, RedPacketClaim, RedPacketStatus, RedPacketView};
use crate::transfers::{Transfer, TransferDraft, TransferStatus};
use crate::Commerce;

use super::*;

/// `redpacket_create` 的输入包，避免 PG 入口参数超出 clippy 上限。
pub(crate) struct RedPacketCreate<'a> {
    pub sender: &'a str,
    pub conversation: &'a str,
    pub total: Money,
    pub count: u32,
    pub memo: &'a str,
    pub cover_id: &'a str,
    pub business_key: &'a str,
    pub digest: &'a str,
}

struct RedPacketDraft<'a> {
    id: &'a str,
    scoped_key: &'a str,
    sender: &'a str,
    conversation: &'a str,
    total: Money,
    count: u32,
    memo: &'a str,
    cover_id: &'a str,
}

impl PgBackend {
    /// 准备转账（纯计算，不触库；PG 下与 SQLite 同口径）。
    pub(crate) fn prepare_transfer(
        &self,
        commerce: &Commerce,
        sender: &str,
        payee: &str,
        amount: Money,
        memo: &str,
    ) -> Result<TransferDraft> {
        crate::transfers::build_transfer_draft(commerce, sender, payee, amount, memo)
    }

    /// 用确认令牌创建转账并冻结资金（幂等落单 → nonce 防重 → 冻结 → 插单 → 事件）。
    pub(crate) fn transfer_create(
        &self,
        commerce: &Commerce,
        draft: &TransferDraft,
        confirmation_token: &str,
        now: i64,
        nonce_hash: &str,
        digest: &str,
        scoped_key: &str,
    ) -> Result<Transfer> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let confirmation_hash = store::digest_hex(&["confirmation", confirmation_token]);
            let id = insert_transfer_pg(
                &mut tx,
                commerce,
                scoped_key,
                digest,
                draft,
                &confirmation_hash,
                nonce_hash,
                now,
            )
            .await?;
            let transfer = load_transfer_pg(&mut tx, &id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(transfer)
        })
    }

    /// 收款人确认收款：捕获冻结、状态 pending→accepted、发事件。
    pub(crate) fn transfer_accept(
        &self,
        commerce: &Commerce,
        payee: &str,
        transfer_id: &str,
        now: i64,
    ) -> Result<Transfer> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let transfer = load_transfer_pg(&mut tx, transfer_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if transfer.payee_id != payee {
                return Err(CommerceError::Forbidden);
            }
            match transfer.status {
                TransferStatus::Accepted => return Ok(transfer),
                TransferStatus::Pending => {}
                TransferStatus::Rejected | TransferStatus::Expired => {
                    return Err(CommerceError::IllegalTransition(
                        "transfer is already closed".into(),
                    ));
                }
            }
            if now >= transfer.expires_at {
                expire_transfer_locked_pg(&mut tx, &transfer, now).await?;
                tx.commit().await?;
                return Err(CommerceError::Expired);
            }
            let payee_wallet = ensure_wallet(
                &mut tx,
                payee,
                transfer.amount.currency(),
                commerce.config.fund_class,
                now,
            )
            .await?;
            let sender_wallet =
                store::wallet_account(&transfer.sender_id, transfer.amount.currency());
            let request = PostingRequest::new(
                format!("transfer:{transfer_id}:accept"),
                "transfer.accepted",
                transfer.amount.currency(),
                vec![
                    PostingLine::debit(sender_wallet, transfer.amount.minor()),
                    PostingLine::credit(payee_wallet, transfer.amount.minor()),
                ],
            )
            .with_memo("transfer accepted");
            let input = posting_input(&request);
            let digest = wxlike_ledger::request_digest(&request)?;
            wxlike_ledger::pg_tx::capture_hold(
                &mut tx,
                &format!("transfer:{transfer_id}:hold"),
                &input,
                now,
                &digest,
            )
            .await
            .map_err(store::map_ledger)?;
            sqlx::query(
                "UPDATE commerce_transfers SET status = 'accepted', updated_at = $1
                 WHERE id = $2 AND status = 'pending'",
            )
            .bind(now)
            .bind(transfer_id)
            .execute(&mut *tx)
            .await?;
            emit_pg(
                &mut tx,
                commerce,
                "transfer.accepted",
                transfer_id,
                &serde_json::json!({ "transfer_id": transfer_id }),
                now,
            )
            .await?;
            let updated = load_transfer_pg(&mut tx, transfer_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }

    /// 收款人拒收：解冻退回，状态 pending→rejected。
    pub(crate) fn transfer_reject(
        &self,
        payee: &str,
        transfer_id: &str,
        now: i64,
    ) -> Result<Transfer> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let transfer = load_transfer_pg(&mut tx, transfer_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if transfer.payee_id != payee {
                return Err(CommerceError::Forbidden);
            }
            match transfer.status {
                TransferStatus::Rejected => return Ok(transfer),
                TransferStatus::Pending => {}
                TransferStatus::Accepted | TransferStatus::Expired => {
                    return Err(CommerceError::IllegalTransition(
                        "transfer is already closed".into(),
                    ));
                }
            }
            wxlike_ledger::pg_tx::release_hold(
                &mut tx,
                &format!("transfer:{transfer_id}:hold"),
                now,
            )
            .await?;
            sqlx::query(
                "UPDATE commerce_transfers SET status = 'rejected', updated_at = $1
                 WHERE id = $2 AND status = 'pending'",
            )
            .bind(now)
            .bind(transfer_id)
            .execute(&mut *tx)
            .await?;
            let updated = load_transfer_pg(&mut tx, transfer_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }

    /// 过期转账由任一方触发退回。
    pub(crate) fn transfer_expire(
        &self,
        actor: &str,
        transfer_id: &str,
        now: i64,
    ) -> Result<Transfer> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let transfer = load_transfer_pg(&mut tx, transfer_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if transfer.sender_id != actor && transfer.payee_id != actor {
                return Err(CommerceError::Forbidden);
            }
            match transfer.status {
                TransferStatus::Expired => return Ok(transfer),
                TransferStatus::Pending => {}
                TransferStatus::Accepted | TransferStatus::Rejected => {
                    return Err(CommerceError::IllegalTransition(
                        "transfer is already closed".into(),
                    ));
                }
            }
            if now < transfer.expires_at {
                return Err(CommerceError::Conflict("transfer is not expired".into()));
            }
            expire_transfer_locked_pg(&mut tx, &transfer, now).await?;
            let updated = load_transfer_pg(&mut tx, transfer_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }

    /// 查询转账（收付双方可见）。
    pub(crate) fn transfer_get(&self, actor: &str, transfer_id: &str) -> Result<Transfer> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let transfer = load_transfer_pg(&mut conn, transfer_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if transfer.sender_id != actor && transfer.payee_id != actor {
                return Err(CommerceError::Forbidden);
            }
            Ok(transfer)
        })
    }

    /// 到期未确认转账批量退回（后台作业 `commerce.transfer.expire`）。
    ///
    /// 每笔独立事务：选取清单不持事务，事务内复核状态与到期时间，单笔失败
    /// 只跳过该笔（事务随 drop 回滚），不影响其它笔。
    pub(crate) fn expire_due_transfers(&self, now: i64) -> Result<usize> {
        self.block_on(async {
            let due = due_transfer_ids_pg(&self.pool, now).await?;
            let mut expired = 0usize;
            for id in due {
                // 单笔失败只跳过该笔，不影响本轮其它到期项；事务随 drop 回滚。
                if let Ok(true) = self.expire_transfer_in_tx(&id, now).await {
                    expired += 1;
                }
            }
            Ok(expired)
        })
    }

    async fn expire_transfer_in_tx(&self, id: &str, now: i64) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let Some(transfer) = load_transfer_pg(&mut tx, id).await? else {
            return Ok(false);
        };
        if !(transfer.status == TransferStatus::Pending && now >= transfer.expires_at) {
            return Ok(false);
        }
        expire_transfer_locked_pg(&mut tx, &transfer, now).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// 发红包：先扣款进托管账户，再预分配份额（幂等重放直接回既有红包）。
    pub(crate) fn redpacket_create(
        &self,
        commerce: &Commerce,
        create: RedPacketCreate<'_>,
        now: i64,
    ) -> Result<RedPacket> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let scoped_key = format!("redpacket:{}", create.business_key);
            let id = match store::replay(
                load_redpacket_by_key_pg(&mut tx, &scoped_key).await?,
                create.digest,
            )? {
                Some(existing) => existing.id,
                None => {
                    let draft = RedPacketDraft {
                        id: &store::new_id(commerce.entropy()),
                        scoped_key: &scoped_key,
                        sender: create.sender,
                        conversation: create.conversation,
                        total: create.total,
                        count: create.count,
                        memo: create.memo,
                        cover_id: create.cover_id,
                    };
                    fund_redpacket_escrow_pg(&mut tx, commerce, &draft, now).await?
                }
            };
            let packet = load_redpacket_pg(&mut tx, &id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(packet)
        })
    }

    /// 领取红包：事务外首次读做发送方权威拦截与成员校验，事务内幂等/状态/
    /// 过期/抢空/CAS 份额/入账。
    pub(crate) fn redpacket_claim(
        &self,
        commerce: &Commerce,
        user: &str,
        packet_id: &str,
    ) -> Result<RedPacketClaim> {
        self.block_on(async {
            // 事务外首次读：sender_id 不可变，发送方拦截权威落点。
            let packet = {
                let mut conn = self.pool.acquire().await?;
                load_redpacket_pg(&mut conn, packet_id)
                    .await?
                    .ok_or(CommerceError::NotFound)?
            };
            if packet.sender_id == user {
                return Err(CommerceError::Forbidden);
            }
            // 成员校验是网络端口调用，留在事务外（与 SQLite 一致）。
            if !commerce.is_conversation_member(&packet.conversation_id, user)? {
                return Err(CommerceError::Forbidden);
            }
            let now = commerce.now();
            self.redpacket_claim_in_tx(commerce, user, packet_id, now)
                .await
        })
    }

    async fn redpacket_claim_in_tx(
        &self,
        commerce: &Commerce,
        user: &str,
        packet_id: &str,
        now: i64,
    ) -> Result<RedPacketClaim> {
        let mut tx = self.pool.begin().await?;
        // 幂等命中直接返回（无写入，事务随 drop 回滚）。
        if let Some(existing) = load_claim_pg(&mut tx, packet_id, user).await? {
            return Ok(existing);
        }
        // 与过期退款路径串行化：claim 必须先锁 packet 行，避免过期退款与
        // 份额领取在 READ COMMITTED 下各提交一半形成双付。
        lock_redpacket_row_pg(&mut tx, packet_id).await?;
        let packet = load_redpacket_pg(&mut tx, packet_id)
            .await?
            .ok_or(CommerceError::NotFound)?;
        match packet.status {
            RedPacketStatus::Expired => return Err(CommerceError::Expired),
            RedPacketStatus::Depleted => {
                return Err(CommerceError::Conflict("red packet is empty".into()));
            }
            RedPacketStatus::Active => {}
        }
        if now >= packet.expires_at {
            expire_redpacket_locked_pg(&mut tx, &packet, now).await?;
            // 与 SQLite 一致：过期退回状态先提交，再以领域错误返回。
            tx.commit().await?;
            return Err(CommerceError::Expired);
        }
        let Some((_slot, amount)) = grab_share_pg(&mut tx, packet_id, user, now).await? else {
            // 抢空的 depleted 标记也要落库，再以业务冲突告终。
            tx.commit().await?;
            return Err(CommerceError::Conflict("red packet is empty".into()));
        };
        sqlx::query(
            "INSERT INTO commerce_redpacket_claims(packet_id, user_id, amount_minor, claimed_at)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(packet_id)
        .bind(user)
        .bind(amount)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        post_redpacket_claim_pg(
            &mut tx,
            commerce,
            packet_id,
            user,
            amount,
            packet.total.currency(),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(RedPacketClaim {
            packet_id: packet_id.to_string(),
            user_id: user.to_string(),
            amount: Money::from_minor(amount, packet.total.currency()),
            claimed_at: now,
        })
    }

    /// 过期红包由发送者触发退回未领份额。
    pub(crate) fn redpacket_expire(
        &self,
        actor: &str,
        packet_id: &str,
        now: i64,
    ) -> Result<RedPacket> {
        self.block_on(async {
            let mut tx = self.pool.begin().await?;
            let packet = load_redpacket_pg(&mut tx, packet_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            if packet.sender_id != actor {
                return Err(CommerceError::Forbidden);
            }
            match packet.status {
                RedPacketStatus::Expired => return Ok(packet),
                RedPacketStatus::Depleted => {
                    return Err(CommerceError::IllegalTransition(
                        "red packet is fully claimed".into(),
                    ));
                }
                RedPacketStatus::Active => {}
            }
            if now < packet.expires_at {
                return Err(CommerceError::Conflict("red packet is not expired".into()));
            }
            expire_redpacket_locked_pg(&mut tx, &packet, now).await?;
            let updated = load_redpacket_pg(&mut tx, packet_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            tx.commit().await?;
            Ok(updated)
        })
    }

    /// 查看红包：发送者或已领取者可见。
    pub(crate) fn redpacket_get(&self, viewer: &str, packet_id: &str) -> Result<RedPacketView> {
        self.block_on(async {
            let mut conn = self.pool.acquire().await?;
            let packet = load_redpacket_pg(&mut conn, packet_id)
                .await?
                .ok_or(CommerceError::NotFound)?;
            let rows = sqlx::query(
                "SELECT user_id, amount_minor, claimed_at FROM commerce_redpacket_claims
                 WHERE packet_id = $1 ORDER BY claimed_at ASC, user_id ASC",
            )
            .bind(packet_id)
            .fetch_all(&mut *conn)
            .await?;
            let mut claims = Vec::with_capacity(rows.len());
            for row in &rows {
                claims.push(RedPacketClaim {
                    packet_id: packet_id.to_string(),
                    user_id: row.get::<String, _>(0),
                    amount: Money::from_minor(row.get::<i64, _>(1), packet.total.currency()),
                    claimed_at: row.get::<i64, _>(2),
                });
            }
            if packet.sender_id != viewer && !claims.iter().any(|claim| claim.user_id == viewer) {
                return Err(CommerceError::Forbidden);
            }
            Ok(RedPacketView { packet, claims })
        })
    }

    /// 到期红包批量退回未领份额（后台作业 `commerce.redpacket.expire`）。
    pub(crate) fn expire_due_red_packets(&self, now: i64) -> Result<usize> {
        self.block_on(async {
            let due = due_redpacket_ids_pg(&self.pool, now).await?;
            let mut expired = 0usize;
            for id in due {
                // 单笔失败只跳过该笔，不影响本轮其它到期项；事务随 drop 回滚。
                if let Ok(true) = self.expire_redpacket_in_tx(&id, now).await {
                    expired += 1;
                }
            }
            Ok(expired)
        })
    }

    async fn expire_redpacket_in_tx(&self, id: &str, now: i64) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let Some(packet) = load_redpacket_pg(&mut tx, id).await? else {
            return Ok(false);
        };
        if !(packet.status == RedPacketStatus::Active && now >= packet.expires_at) {
            return Ok(false);
        }
        expire_redpacket_locked_pg(&mut tx, &packet, now).await?;
        tx.commit().await?;
        Ok(true)
    }
}

// ---------------------------------------------------------------------------
// 转账 PG 辅助
// ---------------------------------------------------------------------------

/// 幂等落转账单：nonce 防重放 → 冻结 → 插单 → 发事件；重放返回既有 id。
async fn insert_transfer_pg(
    conn: &mut PgConnection,
    commerce: &Commerce,
    scoped_key: &str,
    digest: &str,
    draft: &TransferDraft,
    confirmation_hash: &str,
    nonce_hash: &str,
    now: i64,
) -> Result<String> {
    if let Some(existing) = store::replay(load_transfer_by_key_pg(conn, scoped_key).await?, digest)?
    {
        return Ok(existing.id);
    }
    reserve_nonce_pg(conn, nonce_hash, now).await?;
    let id = store::new_id(commerce.entropy());
    let hold_key = format!("transfer:{id}:hold");
    let wallet = ensure_wallet(
        conn,
        &draft.sender_id,
        draft.amount.currency(),
        commerce.config.fund_class,
        now,
    )
    .await?;
    // hold 摘要与 SQLite `wxlike_ledger::hold_in` 同口径：
    // ["hold", account, currency, amount_minor]。
    let hold_digest = wxlike_ledger::request_digest_hex(&[
        "hold",
        &wallet,
        draft.amount.currency().as_str(),
        &draft.amount.minor().to_string(),
    ]);
    wxlike_ledger::pg_tx::hold(
        conn,
        &hold_key,
        &wallet,
        draft.amount.minor(),
        draft.amount.currency().as_str(),
        now,
        &hold_digest,
    )
    .await
    .map_err(store::map_ledger)?;
    sqlx::query(
        "INSERT INTO commerce_transfers
            (id, business_key, sender_id, payee_id, amount_minor, currency, memo, status,
             confirmation_hash, nonce_hash, hold_key, expires_at, created_at, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'pending', $8, $9, $10, $11, $12, $12)",
    )
    .bind(&id)
    .bind(scoped_key)
    .bind(&draft.sender_id)
    .bind(&draft.payee_id)
    .bind(draft.amount.minor())
    .bind(draft.amount.currency().as_str())
    .bind(&draft.memo)
    .bind(confirmation_hash)
    .bind(nonce_hash)
    .bind(&hold_key)
    .bind(draft.expires_at)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    emit_pg(
        conn,
        commerce,
        "transfer.created",
        &id,
        &serde_json::json!({
            "transfer_id": id,
            "amount_minor": draft.amount.minor().to_string(),
            "currency": draft.amount.currency().as_str(),
        }),
        now,
    )
    .await?;
    Ok(id)
}

/// 一次性 nonce：用过即拒，先占坑再动钱。
async fn reserve_nonce_pg(conn: &mut PgConnection, nonce_hash: &str, now: i64) -> Result<()> {
    let reused: Option<String> =
        sqlx::query_scalar("SELECT nonce_hash FROM commerce_nonces WHERE nonce_hash = $1")
            .bind(nonce_hash)
            .fetch_optional(&mut *conn)
            .await?;
    if reused.is_some() {
        return Err(CommerceError::Conflict(
            "confirmation nonce was already used".into(),
        ));
    }
    sqlx::query(
        "INSERT INTO commerce_nonces(nonce_hash, purpose, used_at) VALUES ($1, 'transfer', $2)",
    )
    .bind(nonce_hash)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// 解冻退回并把状态从 pending 前进为 expired（与 SQLite `expire_locked` 一致）。
async fn expire_transfer_locked_pg(
    conn: &mut PgConnection,
    transfer: &Transfer,
    now: i64,
) -> Result<()> {
    wxlike_ledger::pg_tx::release_hold(conn, &format!("transfer:{}:hold", transfer.id), now)
        .await?;
    sqlx::query(
        "UPDATE commerce_transfers SET status = 'expired', updated_at = $1
         WHERE id = $2 AND status = 'pending'",
    )
    .bind(now)
    .bind(&transfer.id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn load_transfer_pg(conn: &mut PgConnection, id: &str) -> Result<Option<Transfer>> {
    let row = sqlx::query(
        "SELECT id, sender_id, payee_id, amount_minor, currency, memo, status, expires_at,
                created_at, updated_at
         FROM commerce_transfers WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(build_transfer_pg(&row)?))
}

async fn load_transfer_by_key_pg(
    conn: &mut PgConnection,
    key: &str,
) -> Result<Option<(String, Transfer)>> {
    let row = sqlx::query(
        "SELECT id, sender_id, payee_id, amount_minor, currency, memo, status, expires_at,
                created_at, updated_at, nonce_hash
         FROM commerce_transfers WHERE business_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let transfer = build_transfer_pg(&row)?;
    let currency: String = row.get(4);
    let nonce_hash: String = row.get(10);
    let digest = store::digest_hex(&[
        &transfer.sender_id,
        &transfer.payee_id,
        &transfer.amount.minor().to_string(),
        &currency,
        &transfer.memo,
        &nonce_hash,
    ]);
    Ok(Some((digest, transfer)))
}

fn build_transfer_pg(row: &sqlx::postgres::PgRow) -> Result<Transfer> {
    let status: String = row.get(6);
    Ok(Transfer {
        id: row.get(0),
        sender_id: row.get(1),
        payee_id: row.get(2),
        amount: Money::from_minor(
            row.get::<i64, _>(3),
            Currency::parse(&row.get::<String, _>(4))?,
        ),
        memo: row.get(5),
        status: TransferStatus::parse(&status)?,
        expires_at: row.get(7),
        created_at: row.get(8),
        updated_at: row.get(9),
    })
}

/// 到期转账 id 清单（短查询，不起事务；与 `sweep::due_ids` 同 SQL 口径）。
async fn due_transfer_ids_pg(conn: &PgPool, now: i64) -> Result<Vec<String>> {
    let rows = sqlx::query(
        "SELECT id FROM commerce_transfers
         WHERE status = $1 AND expires_at <= $2
         ORDER BY expires_at ASC, id ASC LIMIT $3",
    )
    .bind("pending")
    .bind(now)
    .bind(crate::sweep::SWEEP_BATCH)
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(|row| row.get::<String, _>(0)).collect())
}

// ---------------------------------------------------------------------------
// 红包 PG 辅助
// ---------------------------------------------------------------------------

/// 建托管、预拆份额、落红包单并记账（钱包 → escrow）。
async fn fund_redpacket_escrow_pg(
    conn: &mut PgConnection,
    commerce: &Commerce,
    draft: &RedPacketDraft<'_>,
    now: i64,
) -> Result<String> {
    let id = draft.id;
    let total = draft.total;
    let wallet = ensure_wallet(
        conn,
        draft.sender,
        total.currency(),
        commerce.config.fund_class,
        now,
    )
    .await?;
    let escrow = store::escrow_account("redpacket", id, total.currency());
    wxlike_ledger::pg_tx::create_account(
        conn,
        &escrow,
        wxlike_ledger::AccountType::Escrow.as_str(),
        total.currency().as_str(),
        commerce.config.fund_class.as_str(),
        "",
        now,
    )
    .await?;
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
    let input = posting_input(&funding);
    let digest = wxlike_ledger::request_digest(&funding)?;
    wxlike_ledger::pg_tx::post_checked(conn, &input, now, &digest)
        .await
        .map_err(store::map_ledger)?;
    let shares = crate::redpackets::split_shares(total.minor(), draft.count, commerce.entropy());
    let expires_at = now + commerce.config.redpacket_ttl_ms;
    insert_packet_and_shares_pg(conn, draft, &shares, expires_at, now).await?;
    emit_pg(
        conn,
        commerce,
        "redpacket.created",
        id,
        &serde_json::json!({
            "packet_id": id,
            "conversation_id": draft.conversation,
            "count": draft.count,
        }),
        now,
    )
    .await?;
    Ok(id.to_string())
}

/// 落红包单并预写全部份额（份额金额已由服务端拆好）；INSERT 含 cover_id。
async fn insert_packet_and_shares_pg(
    conn: &mut PgConnection,
    draft: &RedPacketDraft<'_>,
    shares: &[i64],
    expires_at: i64,
    now: i64,
) -> Result<()> {
    let id = draft.id;
    sqlx::query(
        "INSERT INTO commerce_redpackets
            (id, business_key, sender_id, conv_id, total_minor, count, currency, status,
             memo, cover_id, created_at, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'active', $8, $9, $10, $11)",
    )
    .bind(id)
    .bind(draft.scoped_key)
    .bind(draft.sender)
    .bind(draft.conversation)
    .bind(draft.total.minor())
    .bind(draft.count as i32)
    .bind(draft.total.currency().as_str())
    .bind(draft.memo)
    .bind(draft.cover_id)
    .bind(now)
    .bind(expires_at)
    .execute(&mut *conn)
    .await?;
    for (slot, amount) in shares.iter().enumerate() {
        sqlx::query(
            "INSERT INTO commerce_redpacket_shares(packet_id, slot, amount_minor)
             VALUES ($1, $2, $3)",
        )
        .bind(id)
        .bind(slot as i32)
        .bind(*amount)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// 原子抢占一个空份额：并发撞车时以冲突回滚，份额被抢光时标 depleted。
async fn grab_share_pg(
    conn: &mut PgConnection,
    packet_id: &str,
    user: &str,
    now: i64,
) -> Result<Option<(i64, i64)>> {
    let row = sqlx::query(
        "SELECT slot, amount_minor FROM commerce_redpacket_shares
         WHERE packet_id = $1 AND claimed_by IS NULL ORDER BY slot ASC LIMIT 1",
    )
    .bind(packet_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        sqlx::query(
            "UPDATE commerce_redpackets SET status = 'depleted'
             WHERE id = $1 AND status = 'active'",
        )
        .bind(packet_id)
        .execute(&mut *conn)
        .await?;
        return Ok(None);
    };
    let slot: i32 = row.get(0);
    let amount: i64 = row.get(1);
    let changed = sqlx::query(
        "UPDATE commerce_redpacket_shares SET claimed_by = $1, claimed_at = $2
         WHERE packet_id = $3 AND slot = $4 AND claimed_by IS NULL",
    )
    .bind(user)
    .bind(now)
    .bind(packet_id)
    .bind(slot)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(CommerceError::Conflict(
            "red packet share was taken concurrently".into(),
        ));
    }
    Ok(Some((i64::from(slot), amount)))
}

/// 领取入账：escrow → 钱包，最后一次领取标 depleted 并发事件。
async fn post_redpacket_claim_pg(
    conn: &mut PgConnection,
    commerce: &Commerce,
    packet_id: &str,
    user: &str,
    amount: i64,
    currency: Currency,
    now: i64,
) -> Result<()> {
    let escrow = store::escrow_account("redpacket", packet_id, currency);
    let wallet = ensure_wallet(conn, user, currency, commerce.config.fund_class, now).await?;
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
    let input = posting_input(&posting);
    let digest = wxlike_ledger::request_digest(&posting)?;
    wxlike_ledger::pg_tx::post_checked(conn, &input, now, &digest).await?;
    let remaining: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM commerce_redpacket_shares
         WHERE packet_id = $1 AND claimed_by IS NULL",
    )
    .bind(packet_id)
    .fetch_one(&mut *conn)
    .await?;
    if remaining == 0 {
        sqlx::query(
            "UPDATE commerce_redpackets SET status = 'depleted'
             WHERE id = $1 AND status = 'active'",
        )
        .bind(packet_id)
        .execute(&mut *conn)
        .await?;
    }
    emit_pg(
        conn,
        commerce,
        "redpacket.claimed",
        packet_id,
        &serde_json::json!({
            "packet_id": packet_id,
            "user_id": user,
            "amount_minor": amount.to_string(),
        }),
        now,
    )
    .await?;
    Ok(())
}

/// 过期未领份额退回发送者；只退未领取份额，状态只从 active 前进为 expired。
async fn expire_redpacket_locked_pg(
    conn: &mut PgConnection,
    packet: &RedPacket,
    now: i64,
) -> Result<()> {
    // 锁 packet 行并与 claim 共用同一把锁：拿到锁后重新确认 active，
    // 再读取未领份额并退款，避免并发 claim 双付。
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM commerce_redpackets WHERE id = $1 FOR UPDATE")
            .bind(&packet.id)
            .fetch_optional(&mut *conn)
            .await?;
    if status.as_deref() != Some("active") {
        return Ok(());
    }
    let unclaimed: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0) FROM commerce_redpacket_shares
         WHERE packet_id = $1 AND claimed_by IS NULL",
    )
    .bind(&packet.id)
    .fetch_one(&mut *conn)
    .await?;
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
        let input = posting_input(&posting);
        let digest = wxlike_ledger::request_digest(&posting)?;
        wxlike_ledger::pg_tx::post_checked(conn, &input, now, &digest)
            .await
            .map_err(store::map_ledger)?;
    }
    let changed = sqlx::query(
        "UPDATE commerce_redpackets SET status = 'expired'
         WHERE id = $1 AND status = 'active'",
    )
    .bind(&packet.id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(CommerceError::Conflict(
            "red packet expired concurrently".into(),
        ));
    }
    Ok(())
}

async fn lock_redpacket_row_pg(conn: &mut PgConnection, id: &str) -> Result<()> {
    let _ = sqlx::query("SELECT id FROM commerce_redpackets WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(())
}

async fn load_redpacket_pg(conn: &mut PgConnection, id: &str) -> Result<Option<RedPacket>> {
    let row = sqlx::query(
        "SELECT id, sender_id, conv_id, total_minor, count, currency, status, memo, cover_id,
                created_at, expires_at
         FROM commerce_redpackets WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(build_redpacket_pg(&row)?))
}

async fn load_redpacket_by_key_pg(
    conn: &mut PgConnection,
    key: &str,
) -> Result<Option<(String, RedPacket)>> {
    let row = sqlx::query(
        "SELECT id, sender_id, conv_id, total_minor, count, currency, status, memo, cover_id,
                created_at, expires_at
         FROM commerce_redpackets WHERE business_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let packet = build_redpacket_pg(&row)?;
    let digest = store::digest_hex(&[
        &packet.sender_id,
        &packet.conversation_id,
        &packet.total.minor().to_string(),
        packet.total.currency().as_str(),
        &packet.count.to_string(),
        &packet.memo,
        &packet.cover_id,
    ]);
    Ok(Some((digest, packet)))
}

fn build_redpacket_pg(row: &sqlx::postgres::PgRow) -> Result<RedPacket> {
    let status: String = row.get(6);
    let count: i32 = row.get(4);
    Ok(RedPacket {
        id: row.get(0),
        sender_id: row.get(1),
        conversation_id: row.get(2),
        total: Money::from_minor(
            row.get::<i64, _>(3),
            Currency::parse(&row.get::<String, _>(5))?,
        ),
        count: count as u32,
        status: RedPacketStatus::parse(&status)?,
        memo: row.get(7),
        cover_id: row.get(8),
        created_at: row.get(9),
        expires_at: row.get(10),
    })
}

async fn load_claim_pg(
    conn: &mut PgConnection,
    packet_id: &str,
    user: &str,
) -> Result<Option<RedPacketClaim>> {
    let row = sqlx::query(
        "SELECT amount_minor, claimed_at FROM commerce_redpacket_claims
         WHERE packet_id = $1 AND user_id = $2",
    )
    .bind(packet_id)
    .bind(user)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let amount: i64 = row.get(0);
    let claimed_at: i64 = row.get(1);
    let packet = load_redpacket_pg(conn, packet_id)
        .await?
        .ok_or(CommerceError::NotFound)?;
    Ok(Some(RedPacketClaim {
        packet_id: packet_id.to_string(),
        user_id: user.to_string(),
        amount: Money::from_minor(amount, packet.total.currency()),
        claimed_at,
    }))
}

/// 到期红包 id 清单（短查询，不起事务；与 `sweep::due_ids` 同 SQL 口径）。
async fn due_redpacket_ids_pg(conn: &PgPool, now: i64) -> Result<Vec<String>> {
    let rows = sqlx::query(
        "SELECT id FROM commerce_redpackets
         WHERE status = $1 AND expires_at <= $2
         ORDER BY expires_at ASC, id ASC LIMIT $3",
    )
    .bind("active")
    .bind(now)
    .bind(crate::sweep::SWEEP_BATCH)
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(|row| row.get::<String, _>(0)).collect())
}

// ---------------------------------------------------------------------------
// 共享 outbox 事件
// ---------------------------------------------------------------------------

/// 写 outbox 事件（与 SQLite `store::emit` 同列同语义）。
async fn emit_pg(
    conn: &mut PgConnection,
    commerce: &Commerce,
    event_type: &str,
    aggregate_id: &str,
    payload: &serde_json::Value,
    now: i64,
) -> Result<String> {
    let event_id = store::new_id(commerce.entropy());
    sqlx::query(
        "INSERT INTO commerce_outbox
            (event_id, aggregate_id, event_type, payload_json, created_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&event_id)
    .bind(aggregate_id)
    .bind(event_type)
    .bind(payload.to_string())
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(event_id)
}
