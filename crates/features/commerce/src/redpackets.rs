//! 薄入口：`redpackets` 的实现已迁入 `redpackets/core.rs`；本文件声明子模块、
//! 再导出，并原位承载被门禁盯住的 `claim_red_packet`（保持
//! `redpackets.rs::claim_red_packet` 键与 origin/main 对齐）。
mod core;

pub(crate) use core::split_shares;

use rusqlite::TransactionBehavior;

use crate::error::{CommerceError, Result};
use crate::store;
use crate::Commerce;

use core::load;

pub use core::*;

impl Commerce {
    /// 领取红包。
    ///
    /// # 权威规则（服务端硬拦截，不是客户端提示）
    ///
    /// **发送方不能领取自己发出的红包**：命中 `packet.sender_id == user` 时直接返回
    /// [`CommerceError::Forbidden`]，绝不静默成功。客户端即便保留同类判断，也只作
    /// UX 提示（提前置灰/文案），真正的拒绝以本函数经 `redpacket.claim` 动作面返回
    /// 的领域错误为准。`sender_id` 落库后没有任何 UPDATE 路径（不可变），因此事务外
    /// 的首次读即可作为权威判定；事务内的状态/份额校验在 `Commerce::claim_in_tx`
    /// 中完成。
    ///
    /// # Errors
    ///
    /// id 非法、红包不存在、非会话成员、发送方自领、重复领取幂等命中之外的
    /// 状态冲突/过期/份额抢空，或存储/记账失败。
    pub async fn claim_red_packet(&self, user: &str, packet_id: &str) -> Result<RedPacketClaim> {
        store::validate_id("user", user)?;
        if let Some(pg) = &self.pg {
            return pg.redpacket_claim(self, user, packet_id).await;
        }
        let packet_id = packet_id.to_string();
        let packet_id_read = packet_id.clone();
        let packet = self
            .with_sqlite(move |conn| load(conn, &packet_id_read)?.ok_or(CommerceError::NotFound))
            .await?;
        // 发送方权威拦截（guard clause，早返回）：规则唯一落点在服务端。
        if packet.sender_id == user {
            return Err(CommerceError::Forbidden);
        }
        if !self
            .is_conversation_member(&packet.conversation_id, user)
            .await?
        {
            return Err(CommerceError::Forbidden);
        }
        let now = self.now();
        let user = user.to_string();
        let ctx = self.sqlite_ctx();
        self.with_sqlite(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            claim_in_tx(&ctx, tx, &packet_id, &user, now)
        })
        .await
    }
}
