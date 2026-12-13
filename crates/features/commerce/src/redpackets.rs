//! 薄入口：`redpackets` 的实现已迁入 `redpackets/core.rs`；本文件声明子模块、
//! 再导出，并原位承载被门禁盯住的 `claim_red_packet`（保持
//! `redpackets.rs::claim_red_packet` 键与 origin/main 对齐）。
mod core;

use rusqlite::{params, TransactionBehavior};
use wxlike_ledger::Money;

use crate::error::{CommerceError, Result};
use crate::store;
use crate::Commerce;

use core::{expire_locked, grab_share, load, load_claim};

pub use core::*;

impl Commerce {
    pub fn claim_red_packet(&self, user: &str, packet_id: &str) -> Result<RedPacketClaim> {
        store::validate_id("user", user)?;
        let packet = {
            let conn = self.lock();
            load(&conn, packet_id)?.ok_or(CommerceError::NotFound)?
        };
        if !self.is_conversation_member(&packet.conversation_id, user)? {
            return Err(CommerceError::Forbidden);
        }
        let now = self.now();
        let mut guard = self.lock();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(existing) = load_claim(&tx, packet_id, user)? {
            return Ok(existing);
        }
        let packet = load(&tx, packet_id)?.ok_or(CommerceError::NotFound)?;
        if packet.status == RedPacketStatus::Expired {
            return Err(CommerceError::Expired);
        }
        if packet.status == RedPacketStatus::Depleted {
            return Err(CommerceError::Conflict("red packet is empty".into()));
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
        self.post_claim(&tx, packet_id, user, amount, packet.total.currency(), now)?;
        tx.commit()?;
        Ok(RedPacketClaim {
            packet_id: packet_id.to_string(),
            user_id: user.to_string(),
            amount: Money::from_minor(amount, packet.total.currency()),
            claimed_at: now,
        })
    }
}
