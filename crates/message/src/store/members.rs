//! 成员同步方法：成员变更入账、日志/快照分页、五层同步决策与全量名单。

use rusqlite::params;

use wxlike_core::tx::ConnectionTx as _;

use crate::model::{DELTA_MAX, MemberChange, OwnerType, Result, SyncDirective};
use super::tx::bump_change;
use super::MessageStore;

impl MessageStore {
    /// 成员变更入账（join/leave/role_change/mute…），version 单点原子。
    pub fn append_member_change(
        &self,
        owner: (OwnerType, &str),
        kind: &str,
        user_id: &str,
        payload: &str,
    ) -> Result<u64> {
        let (ot, oid) = self.owner_pair(owner)?;
        let mut c = self.c();
        c.with_tx(|tx| -> Result<u64> {
            let version = bump_change(tx, ot, oid, user_id, kind, "system")? as u64;
            // 复用 mailbox_change 的 version 序列，但成员日志单独成表
            tx.execute(
                "INSERT INTO member_log(owner_type, owner_id, version, kind, user_id, payload, at_ms)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    ot,
                    oid,
                    version as i64,
                    kind,
                    user_id,
                    payload,
                    wxlike_core::types::now_ms() as i64
                ],
            )?;
            Ok(version)
        })
    }

    /// 成员日志头版本（摘要判断的基准）。
    pub fn member_head_version(&self, owner: (OwnerType, &str)) -> Result<u64> {
        let (ot, oid) = self.owner_pair(owner)?;
        let c = self.c();
        Ok(c.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM member_log
             WHERE owner_type = ?1 AND owner_id = ?2",
            params![ot, oid],
            |r| r.get::<_, i64>(0).map(|v| v as u64),
        )?)
    }

    /// 增量拉取（第 2 层）。
    pub fn member_changes_since(
        &self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> Result<Vec<MemberChange>> {
        let (ot, oid) = self.owner_pair(owner)?;
        let limit = limit.clamp(1, 1000) as i64;
        let c = self.c();
        let mut stmt = c.prepare(
            "SELECT version, kind, user_id, payload FROM member_log
             WHERE owner_type = ?1 AND owner_id = ?2 AND version > ?3 ORDER BY version LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(params![ot, oid, since_version as i64, limit], |r| {
                Ok(MemberChange {
                    version: r.get::<_, i64>(0)? as u64,
                    kind: r.get(1)?,
                    user_id: r.get(2)?,
                    payload: r.get(3)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 五层契约的第 1/3/4 层：给定客户端摘要，决定下一步。
    pub fn sync_plan(
        &self,
        owner: (OwnerType, &str),
        client_version: u64,
    ) -> Result<SyncDirective> {
        let head = self.member_head_version(owner)?;
        if client_version > head {
            // 版本链断裂：客户端比服务端还新（换库/清库/伪造）→ 全量兜底
            return Ok(SyncDirective::FullResync);
        }
        if client_version == head {
            return Ok(SyncDirective::UpToDate);
        }
        if head - client_version > DELTA_MAX {
            return Ok(SyncDirective::BatchCollapse);
        }
        Ok(SyncDirective::Delta {
            since_version: client_version,
        })
    }

    /// 成员快照（第 3 层兜底 / 第 5 层懒加载的分页源）：按 user_id 排序分页，
    /// 页大小受控，万人群不做全量拉取。
    pub fn member_snapshot(
        &self,
        owner: (OwnerType, &str),
        after_user: &str,
        limit: usize,
    ) -> Result<(Vec<String>, Option<String>)> {
        let (ot, oid) = self.owner_pair(owner)?;
        let limit = limit.clamp(1, 1000) as i64;
        let c = self.c();
        let mut stmt = c.prepare(
            "SELECT user_id FROM member_snapshot
             WHERE owner_type = ?1 AND owner_id = ?2 AND user_id > ?3
             ORDER BY user_id LIMIT ?4",
        )?;
        let rows = stmt
            .query_map(params![ot, oid, after_user, limit], |r| {
                r.get::<_, String>(0)
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if rows.len() < limit as usize {
            return Ok((rows, None));
        }
        let next = rows.last().cloned();
        Ok((rows, next))
    }

    /// 全量重建成员快照（member log 重放的责任在 community 层；这里只存真相）。
    /// 属主的**全部**成员（扇出用）。
    ///
    /// 与 `member_snapshot` 的区别：那个是给客户端"万人群懒加载"用的分页接口，
    /// 这里是服务端投递要的完整名单。名字分开是为了防止有人拿分页接口去扇出
    /// ——那会静默丢掉第 1000 人之后的所有成员。
    pub fn members(&self, owner: (OwnerType, &str)) -> Result<Vec<String>> {
        let (ot, oid) = self.owner_pair(owner)?;
        let c = self.c();
        let mut stmt = c.prepare(
            "SELECT user_id FROM member_snapshot
              WHERE owner_type = ?1 AND owner_id = ?2 ORDER BY user_id",
        )?;
        let rows = stmt
            .query_map(params![ot, oid], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn reset_member_snapshot(
        &self,
        owner: (OwnerType, &str),
        members: &[String],
    ) -> Result<()> {
        let (ot, oid) = self.owner_pair(owner)?;
        let mut c = self.c();
        c.with_tx(|tx| -> Result<()> {
            tx.execute(
                "DELETE FROM member_snapshot WHERE owner_type = ?1 AND owner_id = ?2",
                params![ot, oid],
            )?;
            for user in members {
                tx.execute(
                    "INSERT OR IGNORE INTO member_snapshot(owner_type, owner_id, user_id)
                     VALUES(?1, ?2, ?3)",
                    params![ot, oid, user],
                )?;
            }
            Ok(())
        })
    }
}
