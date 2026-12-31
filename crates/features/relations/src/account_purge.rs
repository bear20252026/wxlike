//! 账号注销级联：关系域规范表与 relations 标签表的方向 DELETE 薄端口（#571 方向 3）。
//!
//! 平台 `repo::account::purge_rows` 原本用一张 `("relations", "DELETE FROM ...")`
//! 列表循环执行注销清理。其中两类 relations 属表已收敛到本模块，经 [`RelExec`]
//! 同时服务 SQLite 直连测试与平台 平台异步 RelExec 适配器（SQLite/PG 双后端）：
//!
//! 1. **规范关系表**（[`purge_account_relations_via`]）：`friends` / `blocks` /
//!    `friend_requests` 的 6 条方向删除，外加 `group_members` 按 `group_id`
//!    升序逐群删除（#652 HIGH 6，规避触发器并发死锁）；
//! 2. **relations 标签表**（[`purge_account_relations_labels_via`]）：平台
//!    `PURGE_DELETES_AFTER_RELATIONS` 开头 14 条 `"relations"` 语句面向的 13 张表
//!    （`video_follows` 有 user_id / creator 两个方向）。
//!
//! # 等价性锚点（逐字保持平台原 SQL 语义）
//!
//! * 语句文本、`?1` 单参数（被注销用户 id）与执行顺序与平台原列表一致：
//!   规范 6 条（friends 两方向 → blocks 两方向 → friend_requests 两方向）之后，
//!   group_members 本人成员行按 `group_id` 升序逐群删除（#652：旧单条多行
//!   DELETE 触发 `trg_group_members_ad` 按无序顺序锁 `groups` 行，并发注销
//!   共享群时 PG 40P01 死锁；逐群升序删除统一加锁顺序，删除总数不变），
//!   紧接着标签 14 条（group_mutes →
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

/// 注销时物理删除的关系域规范表语句（group_members 除外，见函数内有序循环）。
///
/// 顺序有意义：子行先于父行（平台外键不是 DEFERRABLE）；与平台
/// `repo::account` 原内联列表中被下沉的 6 条逐字对应，勿调整顺序。
const ACCOUNT_PURGE_RELATIONS_SQL: &[&str] = &[
    "DELETE FROM friends WHERE user_id = ?1",
    "DELETE FROM friends WHERE friend_id = ?1",
    "DELETE FROM blocks WHERE user_id = ?1",
    "DELETE FROM blocks WHERE blocked_id = ?1",
    "DELETE FROM friend_requests WHERE from_uid = ?1",
    "DELETE FROM friend_requests WHERE to_uid = ?1",
];

/// 注销清理：删除被注销用户在关系域规范表中的全部方向行，返回合计受影响行数。
///
/// 每条语句只绑定一个 `user_id` 文本参数；`DELETE` 未命中返回 0 且 `Ok`
/// （重复清理/注销重试安全）。调用方负责事务边界、错误映射与域摘要聚合。
///
/// `group_members` 不放进常量数组：`trg_group_members_ad` 触发器在每行删除后
/// 更新 `groups` 行（行锁），单条多行 DELETE 的行序无序，两个并发注销共享多个群
/// 时可能以相反顺序锁 `groups` 行触发 PG 40P01 死锁（#652 HIGH 6）。这里先
/// `ORDER BY group_id` 取群 id，再按升序逐群 `DELETE ... WHERE user_id=?1 AND
/// group_id=?2`，保证所有并发注销的加锁顺序一致；删除总行数与旧单条 DELETE 相同。
///
/// 残余锁序窗口（#652 评审）：升序逐群删除消除的是**两个并发注销之间**的加锁反转
/// （旧单条多行 DELETE 经 `trg_group_members_ad` 触发器无序锁 `groups` 行）。它不覆盖
/// 注销与 `add_members`/`decide_join_request` 的跨操作锁序：后者先 `SELECT ... FOR
/// UPDATE` 锁 `groups` 行再插/删 `group_members`，而本函数删成员行时经外键可能取
/// `groups` 行的 KEY SHARE 锁，理论上仍可能与后者形成等待环。PostgreSQL 死锁检测器
/// 会中止其中一个事务并报 SQLSTATE 40P01，平台将其作为 Storage 错误上抛（不会静默产生
/// 半截删除）；本函数每条 DELETE 未命中返回 0、幂等可安全重跑。该环依赖精确时序，本地
/// 无 PG 无法稳定复现，故不新增易 flaky 的 PG 死锁测试；CI 以 `--test-threads=1` 加
/// env-gated `postgres_*` 用例覆盖串行化后的正常路径。
pub async fn purge_account_relations_via<E: RelExec + ?Sized>(
    exec: &E,
    user_id: &str,
) -> Result<usize> {
    let mut removed = 0usize;
    for sql in ACCOUNT_PURGE_RELATIONS_SQL {
        removed += exec
            .exec(sql, &[RelParam::Text(user_id.to_string())])
            .await?;
    }
    // 先取该用户所属群并按 group_id 升序（同一事务内，快照一致）。
    let group_ids = exec
        .query_many(
            "SELECT group_id FROM group_members WHERE user_id = ?1 ORDER BY group_id",
            &[RelParam::Text(user_id.to_string())],
            &[crate::exec::RelKind::Text],
        )
        .await?;
    for row in &group_ids {
        let group_id = row
            .first()
            .ok_or_else(|| crate::RelError::Corrupt("group_id column missing"))?
            .clone()
            .into_text()?;
        removed += exec
            .exec(
                "DELETE FROM group_members WHERE user_id = ?1 AND group_id = ?2",
                &[
                    RelParam::Text(user_id.to_string()),
                    RelParam::Text(group_id),
                ],
            )
            .await?;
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
pub async fn purge_account_relations_labels_via<E: RelExec + ?Sized>(
    exec: &E,
    user_id: &str,
) -> Result<usize> {
    let mut removed = 0usize;
    for sql in ACCOUNT_PURGE_RELATIONS_LABELS_SQL {
        removed += exec
            .exec(sql, &[RelParam::Text(user_id.to_string())])
            .await?;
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

    #[tokio::test]
    async fn purge_deletes_both_directions_and_isolates_other_users() {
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

        let removed = purge_account_relations_via(&conn, "u1").await.unwrap();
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

    #[tokio::test]
    async fn purge_is_idempotent_and_zero_on_empty() {
        let conn = db();

        // 空库/不存在用户：6 条方向 DELETE 与群成员查询/删除全部 0 行，Ok 而非报错。
        assert_eq!(
            purge_account_relations_via(&conn, "nobody").await.unwrap(),
            0
        );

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

        assert_eq!(purge_account_relations_via(&conn, "u1").await.unwrap(), 2);
        // 第二次清理：DELETE 未命中返回 0，不报错（注销重试/重复清理安全）。
        assert_eq!(purge_account_relations_via(&conn, "u1").await.unwrap(), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM friends", &[]), 0);
    }

    #[tokio::test]
    async fn purge_removes_incoming_directional_rows_even_without_outgoing() {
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

        assert_eq!(purge_account_relations_via(&conn, "u1").await.unwrap(), 4);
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

    #[tokio::test]
    async fn purge_labels_deletes_each_table_direction_and_isolates_other_users() {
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

        let removed = purge_account_relations_labels_via(&conn, "u1")
            .await
            .unwrap();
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
        assert_eq!(
            purge_account_relations_labels_via(&conn, "u1")
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn purge_labels_is_zero_on_empty_and_idempotent() {
        let conn = db();
        // 空库/不存在用户：14 条 DELETE 全部 0 行，Ok。
        assert_eq!(
            purge_account_relations_labels_via(&conn, "nobody")
                .await
                .unwrap(),
            0
        );

        conn.execute(
            "INSERT INTO user_stickers(user_id,sticker_id,sort_order,installed_at) \
             VALUES('u1','st1',0,1000)",
            [],
        )
        .unwrap();
        assert_eq!(
            purge_account_relations_labels_via(&conn, "u1")
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            purge_account_relations_labels_via(&conn, "u1")
                .await
                .unwrap(),
            0
        );
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM user_stickers", &[]), 0);
    }

    /// 记录 `group_members` 定向 DELETE 的参数，用于断言逐群删除顺序（#652 HIGH 6）。
    struct RecordingExec<'a> {
        conn: &'a Connection,
        group_deletes: std::cell::RefCell<Vec<Vec<String>>>,
    }

    fn ready<T>(
        fut: std::pin::Pin<Box<dyn std::future::Future<Output = Result<T>> + Send + '_>>,
    ) -> Result<T> {
        use std::task::{Context, Poll};
        let waker = std::task::Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut fut = fut;
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => v,
            Poll::Pending => panic!("SQLite RelExec future 应同步 ready"),
        }
    }

    impl<'a> RelExec for RecordingExec<'a> {
        fn exec<'b>(
            &'b self,
            sql: &'b str,
            params: &'b [RelParam],
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<usize>> + Send + 'b>>
        {
            if sql.contains("DELETE FROM group_members") {
                let texts: Vec<String> = params
                    .iter()
                    .filter_map(|p| match p {
                        RelParam::Text(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect();
                self.group_deletes.borrow_mut().push(texts);
            }
            let res = ready(self.conn.exec(sql, params));
            Box::pin(std::future::ready(res))
        }

        fn query<'b>(
            &'b self,
            sql: &'b str,
            params: &'b [RelParam],
            kinds: &'b [crate::exec::RelKind],
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<Option<Vec<crate::exec::RelValue>>>>
                    + Send
                    + 'b,
            >,
        > {
            let res = ready(self.conn.query(sql, params, kinds));
            Box::pin(std::future::ready(res))
        }

        fn query_many<'b>(
            &'b self,
            sql: &'b str,
            params: &'b [RelParam],
            kinds: &'b [crate::exec::RelKind],
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<Vec<Vec<crate::exec::RelValue>>>>
                    + Send
                    + 'b,
            >,
        > {
            let res = ready(self.conn.query_many(sql, params, kinds));
            Box::pin(std::future::ready(res))
        }

        fn insert_returning<'b>(
            &'b self,
            sql: &'b str,
            params: &'b [RelParam],
            returning_col: &'b str,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<i64>> + Send + 'b>> {
            let res = ready(self.conn.insert_returning(sql, params, returning_col));
            Box::pin(std::future::ready(res))
        }
    }

    #[tokio::test]
    async fn purge_deletes_group_members_in_ascending_group_id_order() {
        let conn = db();
        // 故意按乱序插入 g2/g10/g1，验证删除顺序由 ORDER BY group_id 决定。
        for (gid, ts) in [("g2", 3_i64), ("g10", 2), ("g1", 1)] {
            conn.execute(
                "INSERT INTO group_members(group_id, user_id, joined_at) VALUES(?1, ?2, ?3)",
                params![gid, "u1", ts],
            )
            .unwrap();
        }
        // 第三方 u2 行必须保留（用户隔离）。
        conn.execute(
            "INSERT INTO group_members(group_id, user_id, joined_at) VALUES('g1','u2',9)",
            [],
        )
        .unwrap();

        let recorder = RecordingExec {
            conn: &conn,
            group_deletes: std::cell::RefCell::new(Vec::new()),
        };
        let removed = purge_account_relations_via(&recorder, "u1").await.unwrap();
        assert_eq!(removed, 3, "三个群成员行各删 1 行，合计 3");

        {
            let deletes = recorder.group_deletes.borrow();
            assert_eq!(deletes.len(), 3, "每个群一条定向 DELETE");
            let order: Vec<&str> = deletes.iter().map(|p| p[1].as_str()).collect();
            assert_eq!(
                order,
                vec!["g1", "g10", "g2"],
                "必须按 group_id 字典序升序，统一并发注销的 groups 行加锁顺序"
            );
            for params in deletes.iter() {
                assert_eq!(params[0], "u1", "每条定向删除都绑定被注销用户");
                assert_eq!(params.len(), 2, "user_id + group_id 两个参数");
            }
        }

        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM group_members WHERE user_id = 'u1'",
                &[]
            ),
            0
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM group_members WHERE user_id = 'u2'",
                &[]
            ),
            1
        );

        // 幂等：第二次清理不再发 group_members DELETE，返回 0。
        let recorder2 = RecordingExec {
            conn: &conn,
            group_deletes: std::cell::RefCell::new(Vec::new()),
        };
        assert_eq!(
            purge_account_relations_via(&recorder2, "u1").await.unwrap(),
            0
        );
        assert!(recorder2.group_deletes.borrow().is_empty());
    }
}
