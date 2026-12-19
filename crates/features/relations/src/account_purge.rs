//! 账号注销级联：关系域规范表的方向 DELETE 薄端口（#571 方向 3 剩余项）。
//!
//! 平台 `repo::account::purge_rows` 原本用一张 `("relations", "DELETE FROM ...")`
//! 列表循环执行注销清理。其中**关系域规范 schema 已建模**的四张表——
//! `friends` / `blocks` / `friend_requests` / `group_members`——的 7 条方向删除
//! 收敛到本模块，经 [`RelExec`] 同时服务 SQLite 直连测试与平台 `StorageSqlExec`
//! （SQLite/PG 双后端）。
//!
//! # 等价性锚点（逐字保持平台原 SQL 语义）
//!
//! * 语句文本、`?1` 单参数（被注销用户 id）与执行顺序与平台原 `PURGE_DELETES`
//!   relations 段完全一致：friends 两个方向 → blocks 两个方向 →
//!   friend_requests 两个方向 → group_members 本人成员行；
//! * 只做物理 `DELETE`，不做状态机/审计/事务——这些编排仍在平台注销事务
//!   （`Platform::run_delete_job` 的 `with_tx`）内；
//! * 返回 7 条语句的合计受影响行数，平台据此并入 `"relations"` 域摘要桶，
//!   作业 artifact 的 `Vec<(domain, n)>` 形状与合计不变；
//! * 其余 relations 标签表（`group_mutes`、`group_join_requests`、
//!   `group_invites`、`community_members`、`channel_role` 及内容互动表等）不在
//!   relations 规范 schema 内，属平台专属/跨特性读模型，**不**在本端口收敛，
//!   仍由平台仓储逐字执行。

use crate::exec::{RelExec, RelParam};
use crate::Result;

/// 注销时物理删除的关系域规范表语句。
///
/// 顺序有意义：子行先于父行（平台外键不是 DEFERRABLE）；与平台
/// `repo::account` 原内联列表中被下沉的 7 条逐字对应，勿调整顺序。
const ACCOUNT_PURGE_RELATIONS_SQL: &[&str] = &[
    "DELETE FROM friends WHERE user_id = ?1",
    "DELETE FROM friends WHERE friend_id = ?1",
    "DELETE FROM blocks WHERE user_id = ?1",
    "DELETE FROM blocks WHERE blocked_id = ?1",
    "DELETE FROM friend_requests WHERE from_uid = ?1",
    "DELETE FROM friend_requests WHERE to_uid = ?1",
    "DELETE FROM group_members WHERE user_id = ?1",
];

/// 注销清理：删除被注销用户在关系域规范表中的全部方向行，返回合计受影响行数。
///
/// 每条语句只绑定一个 `user_id` 文本参数；`DELETE` 未命中返回 0 且 `Ok`
/// （重复清理/注销重试安全）。调用方负责事务边界、错误映射与域摘要聚合。
pub fn purge_account_relations_via<E: RelExec + ?Sized>(exec: &E, user_id: &str) -> Result<usize> {
    let mut removed = 0usize;
    for sql in ACCOUNT_PURGE_RELATIONS_SQL {
        removed += exec.exec(sql, &[RelParam::Text(user_id.to_string())])?;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;
    use rusqlite::{params, Connection};

    fn count(conn: &Connection, sql: &str, args: &[&str]) -> i64 {
        conn.query_row(sql, rusqlite::params_from_iter(args.iter().copied()), |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    }

    #[test]
    fn purge_deletes_both_directions_and_isolates_other_users() {
        let conn = db();

        // u1 作为 owner 与作为 friend 的两个方向好友行。
        conn.execute(
            "INSERT INTO friends(user_id, friend_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u1", "u2", 1_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO friends(user_id, friend_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u3", "u1", 2_i64],
        )
        .unwrap();
        // 拉黑两个方向。
        conn.execute(
            "INSERT INTO blocks(user_id, blocked_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u1", "u4", 3_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO blocks(user_id, blocked_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u5", "u1", 4_i64],
        )
        .unwrap();
        // 好友申请 from / to 两个方向。
        conn.execute(
            "INSERT INTO friend_requests(id, from_uid, to_uid, created_at) \
             VALUES(?1, ?2, ?3, ?4)",
            params!["r1", "u1", "u6", 5_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO friend_requests(id, from_uid, to_uid, created_at) \
             VALUES(?1, ?2, ?3, ?4)",
            params!["r2", "u7", "u1", 6_i64],
        )
        .unwrap();
        // 群成员：u1 在两个群。
        conn.execute(
            "INSERT INTO group_members(group_id, user_id, joined_at) VALUES(?1, ?2, ?3)",
            params!["g1", "u1", 7_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO group_members(group_id, user_id, joined_at) VALUES(?1, ?2, ?3)",
            params!["g2", "u1", 8_i64],
        )
        .unwrap();

        // 无关第三方行：必须原样保留（用户隔离）。
        conn.execute(
            "INSERT INTO friends(user_id, friend_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u2", "u3", 9_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO blocks(user_id, blocked_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u2", "u3", 10_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO friend_requests(id, from_uid, to_uid, created_at) \
             VALUES(?1, ?2, ?3, ?4)",
            params!["r3", "u2", "u3", 11_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO group_members(group_id, user_id, joined_at) VALUES(?1, ?2, ?3)",
            params!["g1", "u2", 12_i64],
        )
        .unwrap();

        let removed = purge_account_relations_via(&conn, "u1").unwrap();
        assert_eq!(
            removed, 8,
            "friends/blocks/friend_requests 各 2 行 + group_members 2 行，合计 8"
        );

        // u1 在四张表的两个方向都被清掉。
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM friends WHERE user_id = ?1 OR friend_id = ?1",
                &["u1"]
            ),
            0
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM blocks WHERE user_id = ?1 OR blocked_id = ?1",
                &["u1"]
            ),
            0
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM friend_requests WHERE from_uid = ?1 OR to_uid = ?1",
                &["u1"]
            ),
            0
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM group_members WHERE user_id = ?1",
                &["u1"]
            ),
            0
        );

        // 第三方行不受影响。
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM friends WHERE user_id = 'u2' AND friend_id = 'u3'",
                &[]
            ),
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM blocks WHERE user_id = 'u2' AND blocked_id = 'u3'",
                &[]
            ),
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM friend_requests WHERE id = 'r3'",
                &[]
            ),
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM group_members WHERE group_id = 'g1' AND user_id = 'u2'",
                &[]
            ),
            1
        );
    }

    #[test]
    fn purge_is_idempotent_and_zero_on_empty() {
        let conn = db();

        // 空库/不存在用户：7 条 DELETE 全部 0 行，Ok 而非报错。
        assert_eq!(purge_account_relations_via(&conn, "nobody").unwrap(), 0);

        conn.execute(
            "INSERT INTO friends(user_id, friend_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u1", "u2", 1_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO friends(user_id, friend_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u3", "u1", 2_i64],
        )
        .unwrap();

        assert_eq!(purge_account_relations_via(&conn, "u1").unwrap(), 2);
        // 第二次清理：DELETE 未命中返回 0，不报错（注销重试/重复清理安全）。
        assert_eq!(purge_account_relations_via(&conn, "u1").unwrap(), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM friends", &[]), 0);
    }

    #[test]
    fn purge_removes_incoming_directional_rows_even_without_outgoing() {
        let conn = db();

        // 只有“别人指向 u1”的行：friend_id / blocked_id / to_uid / user_id
        // 谓词必须覆盖入向，不能只删 owner 方向。
        conn.execute(
            "INSERT INTO friends(user_id, friend_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u2", "u1", 1_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO blocks(user_id, blocked_id, created_at) VALUES(?1, ?2, ?3)",
            params!["u2", "u1", 2_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO friend_requests(id, from_uid, to_uid, created_at) \
             VALUES(?1, ?2, ?3, ?4)",
            params!["r1", "u2", "u1", 3_i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO group_members(group_id, user_id, joined_at) VALUES(?1, ?2, ?3)",
            params!["g1", "u1", 4_i64],
        )
        .unwrap();

        assert_eq!(purge_account_relations_via(&conn, "u1").unwrap(), 4);
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM friends WHERE friend_id = 'u1'",
                &[]
            ),
            0
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM blocks WHERE blocked_id = 'u1'",
                &[]
            ),
            0
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM friend_requests WHERE to_uid = 'u1'",
                &[]
            ),
            0
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM group_members WHERE user_id = 'u1'",
                &[]
            ),
            0
        );
    }
}
