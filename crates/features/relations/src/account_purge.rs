//! 账号注销级联：关系域规范表与 relations 标签表的方向 DELETE 薄端口（#571 方向 3）。
//!
//! 平台 `repo::account::purge_rows` 原本用一张 `("relations", "DELETE FROM ...")`
//! 列表循环执行注销清理。其中两类 relations 属表已收敛到本模块，经 [`RelExec`]
//! 同时服务 SQLite 直连测试与平台 `StorageSqlExec`（SQLite/PG 双后端）：
//!
//! 1. **规范关系表**（[`purge_account_relations_via`]）：`friends` / `blocks` /
//!    `friend_requests` / `group_members` 的 7 条方向删除；
//! 2. **relations 标签表**（[`purge_account_relations_labels_via`]）：平台
//!    `PURGE_DELETES_AFTER_RELATIONS` 开头 14 条 `"relations"` 语句面向的 13 张表
//!    （`video_follows` 有 user_id / creator 两个方向）。
//!
//! # 等价性锚点（逐字保持平台原 SQL 语义）
//!
//! * 语句文本、`?1` 单参数（被注销用户 id）与执行顺序与平台原列表完全一致：
//!   规范 7 条（friends 两方向 → blocks 两方向 → friend_requests 两方向 →
//!   group_members 本人成员行）之后，紧接着标签 14 条（group_mutes →
//!   group_join_requests → group_invites → community_members → channel_role →
//!   publisher_follows → article_reads → article_reactions → video_follows 两方向 →
//!   video_likes → moment_likes → status_reactions → user_stickers）；
//! * 只做物理 `DELETE`，不做状态机/审计/事务——这些编排仍在平台注销事务
//!   （`Platform::run_delete_job` 的 `with_tx`）内；
//! * 两个端口分别返回各自语句的合计受影响行数，平台都并入 `"relations"` 域摘要桶，
//!   作业 artifact 的 `Vec<(domain, n)>` 形状与合计不变；
//! * 其余 `PURGE_DELETES_AFTER_RELATIONS` 项（commerce/content/search_index/
//!   preferences 等）与前后事务、执行顺序不变，仍由平台仓储逐字执行。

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

/// 注销时物理删除的 relations 标签表语句（平台
/// `PURGE_DELETES_AFTER_RELATIONS` 开头 14 条 `"relations"` 项）。
///
/// 顺序有意义：与平台原内联列表逐字对应，勿调整顺序；`video_follows` 两条分别
/// 覆盖 `user_id`（本人关注）与 `creator`（被关注者）两个方向。SQL 文本、`?1`
/// 单参数与平台原语句保持一致。
const ACCOUNT_PURGE_RELATIONS_LABELS_SQL: &[&str] = &[
    "DELETE FROM group_mutes WHERE user_id = ?1",
    "DELETE FROM group_join_requests WHERE user_id = ?1",
    "DELETE FROM group_invites WHERE created_by = ?1",
    "DELETE FROM community_members WHERE user_id = ?1",
    "DELETE FROM channel_role WHERE user_id = ?1",
    "DELETE FROM publisher_follows WHERE user_id = ?1",
    "DELETE FROM article_reads WHERE user_id = ?1",
    "DELETE FROM article_reactions WHERE user_id = ?1",
    "DELETE FROM video_follows WHERE user_id = ?1",
    "DELETE FROM video_follows WHERE creator = ?1",
    "DELETE FROM video_likes WHERE user_id = ?1",
    "DELETE FROM moment_likes WHERE user_id = ?1",
    "DELETE FROM status_reactions WHERE user_id = ?1",
    "DELETE FROM user_stickers WHERE user_id = ?1",
];

/// 注销清理：删除被注销用户在 relations 标签表中的全部方向行，返回合计受影响行数。
///
/// 每条语句只绑定一个 `user_id` 文本参数；`DELETE` 未命中返回 0 且 `Ok`
/// （重复清理/注销重试安全）。调用方负责事务边界、错误映射与域摘要聚合；
/// 平台把返回值并入 `"relations"` 域桶，与规范 7 条的合计相加。
pub fn purge_account_relations_labels_via<E: RelExec + ?Sized>(
    exec: &E,
    user_id: &str,
) -> Result<usize> {
    let mut removed = 0usize;
    for sql in ACCOUNT_PURGE_RELATIONS_LABELS_SQL {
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

    #[test]
    fn purge_labels_deletes_each_table_direction_and_isolates_other_users() {
        let conn = db();

        // 14 条语句各对应一行 u1 数据；video_follows 覆盖 user_id 与 creator 两个方向。
        let seeds: &[&str] = &[
            "INSERT INTO group_mutes(group_id,user_id,until_ms) VALUES('g1','u1',1000)",
            "INSERT INTO group_join_requests(group_id,user_id,status,requested_at) \
             VALUES('g1','u1','pending',1000)",
            "INSERT INTO group_invites(token,group_id,created_by,expires_at) \
             VALUES('tok1','g1','u1',2000)",
            "INSERT INTO community_members(community_id,user_id,role,joined_at) \
             VALUES('c1','u1',0,1000)",
            "INSERT INTO channel_role(channel_id,user_id,role,granted_by,created_at) \
             VALUES('ch1','u1','member','',1000)",
            "INSERT INTO publisher_follows(user_id,publisher_id,read_cursor,created_at) \
             VALUES('u1','p1',0,1000)",
            "INSERT INTO article_reads(user_id,article_id,read_at) VALUES('u1','a1',1000)",
            "INSERT INTO article_reactions(article_id,user_id,kind,created_at) \
             VALUES('a1','u1','like',1000)",
            "INSERT INTO video_follows(user_id,creator,created_at) VALUES('u1','creator1',1000)",
            "INSERT INTO video_follows(user_id,creator,created_at) VALUES('fan1','u1',1000)",
            "INSERT INTO video_likes(video_id,user_id,created_at) VALUES('v1','u1',1000)",
            "INSERT INTO moment_likes(moment_id,user_id,created_at) VALUES('m1','u1',1000)",
            "INSERT INTO status_reactions(status_id,user_id,created_at) VALUES('s1','u1',1000)",
            "INSERT INTO user_stickers(user_id,sticker_id,sort_order,installed_at) \
             VALUES('u1','st1',0,1000)",
        ];
        for sql in seeds {
            conn.execute(sql, []).unwrap();
        }

        // 第三方 u2 行：必须原样保留（用户隔离），含 video_follows 两个方向。
        conn.execute(
            "INSERT INTO group_mutes(group_id,user_id,until_ms) VALUES('g1','u2',1000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO video_follows(user_id,creator,created_at) VALUES('u2','u3',1000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO video_follows(user_id,creator,created_at) VALUES('u3','u2',1000)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO article_reads(user_id,article_id,read_at) VALUES('u2','a2',1000)",
            [],
        )
        .unwrap();

        let removed = purge_account_relations_labels_via(&conn, "u1").unwrap();
        assert_eq!(removed, 14, "14 条 DELETE 各命中 1 行，合计 14");

        // 每张表的 u1 行都被清掉（方向列按平台原 WHERE 谓词）。
        let u1_checks: &[(&str, &str)] = &[
            (
                "group_mutes",
                "SELECT COUNT(*) FROM group_mutes WHERE user_id = ?1",
            ),
            (
                "group_join_requests",
                "SELECT COUNT(*) FROM group_join_requests WHERE user_id = ?1",
            ),
            (
                "group_invites",
                "SELECT COUNT(*) FROM group_invites WHERE created_by = ?1",
            ),
            (
                "community_members",
                "SELECT COUNT(*) FROM community_members WHERE user_id = ?1",
            ),
            (
                "channel_role",
                "SELECT COUNT(*) FROM channel_role WHERE user_id = ?1",
            ),
            (
                "publisher_follows",
                "SELECT COUNT(*) FROM publisher_follows WHERE user_id = ?1",
            ),
            (
                "article_reads",
                "SELECT COUNT(*) FROM article_reads WHERE user_id = ?1",
            ),
            (
                "article_reactions",
                "SELECT COUNT(*) FROM article_reactions WHERE user_id = ?1",
            ),
            (
                "video_follows",
                "SELECT COUNT(*) FROM video_follows WHERE user_id = ?1 OR creator = ?1",
            ),
            (
                "video_likes",
                "SELECT COUNT(*) FROM video_likes WHERE user_id = ?1",
            ),
            (
                "moment_likes",
                "SELECT COUNT(*) FROM moment_likes WHERE user_id = ?1",
            ),
            (
                "status_reactions",
                "SELECT COUNT(*) FROM status_reactions WHERE user_id = ?1",
            ),
            (
                "user_stickers",
                "SELECT COUNT(*) FROM user_stickers WHERE user_id = ?1",
            ),
        ];
        for (table, sql) in u1_checks {
            assert_eq!(count(&conn, sql, &["u1"]), 0, "{table} 的 u1 行应被清空");
        }

        // 第三方行不受影响。
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM group_mutes WHERE user_id = 'u2'",
                &[]
            ),
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM video_follows WHERE user_id = 'u2' OR creator = 'u2'",
                &[]
            ),
            2
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM article_reads WHERE user_id = 'u2'",
                &[]
            ),
            1
        );

        // 幂等：第二次清理全部 0 行，Ok 而非报错（注销重试安全）。
        assert_eq!(purge_account_relations_labels_via(&conn, "u1").unwrap(), 0);
    }

    #[test]
    fn purge_labels_is_zero_on_empty_and_idempotent() {
        let conn = db();
        // 空库/不存在用户：14 条 DELETE 全部 0 行，Ok。
        assert_eq!(
            purge_account_relations_labels_via(&conn, "nobody").unwrap(),
            0
        );

        conn.execute(
            "INSERT INTO user_stickers(user_id,sticker_id,sort_order,installed_at) \
             VALUES('u1','st1',0,1000)",
            [],
        )
        .unwrap();
        assert_eq!(purge_account_relations_labels_via(&conn, "u1").unwrap(), 1);
        assert_eq!(purge_account_relations_labels_via(&conn, "u1").unwrap(), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM user_stickers", &[]), 0);
    }
}
