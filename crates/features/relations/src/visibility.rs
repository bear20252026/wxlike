//! 内容读模型（朋友圈 / 状态 / 视频流）共用的 relations 可见性规范层。
//!
//! # 为什么单独成模块
//!
//! `repo/moments.rs`、`repo/status.rs`、`repo/video_feed.rs` 的列表查询原先各自
//! 内嵌一份 `friends` / `blocks` / `friend_group` 子查询，与 relations 域规范 SQL
//! 重复，且 SQLite/PG 要分别保证语义。这里集中提供两类切口：
//!
//! 1. **后端中立的 SQL 谓词片段构造器**（[`blocked_either_not_exists`] 等）：
//!    只产出文本，占位符 token（如 `?1`）与列表达式（如 `m.author`）由调用方传入，
//!    参数仍由调用方按原顺序 `params!` 绑定。平台 `StorageConnection` 会词法感知地
//!    把 `?N` 改写成 PG 的 `$N`，rusqlite 直连原生支持 `?N`，因此片段不写死任何方言。
//!    片段直接嵌进原 SELECT，**不增加往返、不引入 N+1**，排序 / 分页 / 计数 /
//!    `my_reaction` 投影全部留在原查询里，逐字保持。
//! 2. **经 [`RelExec`] 的标量判定函数**（[`friend_in_group_via`]）：用于单条详情路径
//!    上的好友分组归属查询，与 2b 阶段的 `*_via` 薄端口同一形状。
//!
//! # 边界：哪些规则不在这里
//!
//! 内容专属的受众 / 状态规则绑定平台内容表列与状态机，刻意留在各 repo，不强行抽离：
//!
//! * 朋友圈 `moments.visibility` 的 `private` / `groups` 受众谓词与
//!   `moments.audience_group` 列；
//! * 状态 `statuses.audience`（`friends` / `public` / `private`）与过期 / 清除位；
//! * 视频 `video_posts.state`（`published` / `pending`）、`video_follows` 关注关系、
//!   热门窗口与推荐评分（`video_likes` 加权）。
//!
//! 这些是内容域规则，不是 relations 域规则；本模块只收敛跨特性重复的关系事实
//! （双向拉黑、好友关系方向、好友分组标签方向）。
//!
//! # 方向约定
//!
//! * `viewer` 始终是“正在看的人”，`other` / `friend` / `author` 是内容作者或候选
//!   好友；好友关系在平台是**单向两行**，片段按调用点原方向生成，不擅自改成双向。
//! * 拉黑是**双向失效**：任一方存在 `blocks` 行即不可见，片段用相关 `NOT EXISTS`
//!   表达，不区分是哪一侧拉黑（与 `friend::blocked_either_via` 同一语义）。

use crate::exec::{RelExec, RelKind, RelParam};
use crate::Result;

/// 双向拉黑的相关 `NOT EXISTS` 片段：`viewer` 与 `other` 任一方向存在拉黑行即排除。
///
/// `viewer` / `other` 是 SQL 表达式：通常一个是占位符 token（`"?1"`），另一个是
/// 外层列表达式（`"m.author"`、`"s.owner"`、`"v.author"`、`"f.friend_id"`）。
/// 子查询固定使用别名 `rel_block`，避免与外层查询的 `b` 等别名冲突。
///
/// 与 `friend::BLOCKED_EITHER_SQL`（`SELECT COUNT(*)` 标量判定）同一条方向规则，
/// 这里服务于列表查询的相关子查询形态；两者都覆盖 `(viewer→other)` 与
/// `(other→viewer)` 两个方向。
pub fn blocked_either_not_exists(viewer: &str, other: &str) -> String {
    format!(
        "NOT EXISTS (SELECT 1 FROM blocks rel_block \
         WHERE (rel_block.user_id = {viewer} AND rel_block.blocked_id = {other}) \
            OR (rel_block.user_id = {other} AND rel_block.blocked_id = {viewer}))"
    )
}

/// 好友关系存在片段：`viewer` 视角的好友行指向 `friend`（`viewer → friend` 方向）。
///
/// 用于相册页“本人或 viewer 是作者好友”的 `EXISTS` 分支。方向必须与原查询一致：
/// 朋友圈相册用 `f.user_id = viewer AND f.friend_id = m.author`。
pub fn friend_exists(viewer: &str, friend: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM friends rel_friend \
         WHERE rel_friend.user_id = {viewer} AND rel_friend.friend_id = {friend})"
    )
}

/// `viewer` 的好友 id 集合子查询（`viewer → friend_id` 方向），供 `IN (...)` 使用。
///
/// 用于朋友圈 feed / 状态 feed 的“作者在我的好友列表里”分支，等价于原
/// `author IN (SELECT friend_id FROM friends WHERE user_id = ?N)`。
pub fn friends_of_subquery(viewer: &str) -> String {
    format!(
        "(SELECT rel_friend.friend_id FROM friends rel_friend \
         WHERE rel_friend.user_id = {viewer})"
    )
}

/// 好友分组存在片段：**作者 → 查看者**方向的好友行带有指定分组标签。
///
/// 朋友圈 `groups` 受众的口径是“作者把 viewer 标在 `audience_group` 分组里”，
/// 因此方向是 `author` 作为 `friends.user_id`、`viewer` 作为 `friends.friend_id`，
/// 并匹配 `friend_group = group`。`group` 通常是外层列表达式
/// （`"m.audience_group"`），也可以是占位符 token。
pub fn friend_group_exists(author: &str, viewer: &str, group: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM friends rel_group \
         WHERE rel_group.user_id = {author} AND rel_group.friend_id = {viewer} \
           AND rel_group.friend_group = {group})"
    )
}

/// 好友分组可选过滤片段：`group_param` 为空串时不过滤，否则要求好友行分组相等。
///
/// 用于发布扇出收件人查询：`groups` 可见性把 `audience_group` 作为 `?2` 传入，
/// 其余可见性传空串（空串 = 不过滤分组）。`group_column` 是外层 `friends` 行的
/// 分组列表达式（如 `"f.friend_group"`）。
pub fn friend_group_optional_filter(group_param: &str, group_column: &str) -> String {
    format!("({group_param} = '' OR {group_column} = {group_param})")
}

/// 好友方向匹配条件片段，用于 `JOIN friends ... ON`：`viewer` 视角的好友行
/// `rel_friend` 指向 `friend_expr`。
///
/// 视频推荐评分里“朋友赞过”的 `JOIN friends f ON f.user_id = ?1 AND f.friend_id =
/// l.user_id` 用它收敛方向谓词；`friend_expr` 通常是点赞行的用户列（`"l.user_id"`）。
pub fn friend_direction_match(viewer: &str, friend_expr: &str) -> String {
    format!("rel_friend.user_id = {viewer} AND rel_friend.friend_id = {friend_expr}")
}

/// 作者把查看者标在指定好友分组里的唯一查询文本（方向敏感，`author → viewer`）。
const FRIEND_IN_GROUP_SQL: &str =
    "SELECT 1 FROM friends WHERE user_id = ?1 AND friend_id = ?2 AND friend_group = ?3";

/// 经 [`RelExec`] 判定 `author` 的好友行中 `viewer` 是否属于 `group` 分组。
///
/// 服务朋友圈单条详情的 `groups` 受众授权（原 `repo::moments::friend_group_contains`）。
/// 与列表片段 [`friend_group_exists`] 同一条方向规则；`exec` 由调用方提供
/// （rusqlite 直连或平台 平台异步 RelExec 适配器）。
pub async fn friend_in_group_via<E: RelExec + ?Sized>(
    exec: &E,
    author: &str,
    viewer: &str,
    group: &str,
) -> Result<bool> {
    let row = exec
        .query(
            FRIEND_IN_GROUP_SQL,
            &[
                RelParam::Text(author.to_string()),
                RelParam::Text(viewer.to_string()),
                RelParam::Text(group.to_string()),
            ],
            &[RelKind::Int],
        )
        .await?;
    Ok(row.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;

    /// 测试库的 `friends` 规范 DDL 不含 `friend_group`（平台表才有），按 friend.rs
    /// 既有测试形状补列，模拟平台 schema。
    fn seed_friend(conn: &rusqlite::Connection, user_id: &str, friend_id: &str, group: &str) {
        conn.execute(
            "INSERT INTO friends(user_id, friend_id, remark, source, starred, created_at, friend_group)
             VALUES(?1, ?2, '', '', 0, 1000, ?3)",
            rusqlite::params![user_id, friend_id, group],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn fragment_builders_emit_backend_neutral_text() {
        let blocked = blocked_either_not_exists("?1", "m.author");
        assert!(blocked.contains("NOT EXISTS"));
        assert!(blocked.contains("FROM blocks rel_block"));
        assert!(blocked.contains("rel_block.user_id = ?1"));
        assert!(blocked.contains("rel_block.blocked_id = m.author"));
        assert!(blocked.contains("rel_block.user_id = m.author"));
        assert!(blocked.contains("rel_block.blocked_id = ?1"));
        assert!(!blocked.contains('$'), "片段不得写死 PG 占位符");

        let exists = friend_exists("?1", "m.author");
        assert!(exists.contains("EXISTS (SELECT 1 FROM friends rel_friend"));
        assert!(exists.contains("rel_friend.user_id = ?1"));
        assert!(exists.contains("rel_friend.friend_id = m.author"));

        let sub = friends_of_subquery("?1");
        assert!(sub.starts_with("(SELECT rel_friend.friend_id"));
        assert!(sub.contains("rel_friend.user_id = ?1"));

        let group = friend_group_exists("m.author", "?1", "m.audience_group");
        assert!(group.contains("rel_group.user_id = m.author"));
        assert!(group.contains("rel_group.friend_id = ?1"));
        assert!(group.contains("rel_group.friend_group = m.audience_group"));

        let optional = friend_group_optional_filter("?2", "f.friend_group");
        assert_eq!(optional, "(?2 = '' OR f.friend_group = ?2)");

        let join = friend_direction_match("?1", "l.user_id");
        assert_eq!(
            join,
            "rel_friend.user_id = ?1 AND rel_friend.friend_id = l.user_id"
        );
    }

    #[tokio::test]
    async fn friend_in_group_via_matches_author_to_viewer_direction() {
        let conn = db();
        conn.execute_batch("ALTER TABLE friends ADD COLUMN friend_group TEXT NOT NULL DEFAULT '';")
            .unwrap();
        seed_friend(&conn, "a", "b", "close");
        seed_friend(&conn, "a", "c", "");
        seed_friend(&conn, "b", "a", "close");

        // 作者 a 把 b 标在 close：命中。
        assert!(friend_in_group_via(&conn, "a", "b", "close").await.unwrap());
        // 分组名不匹配：不命中。
        assert!(!friend_in_group_via(&conn, "a", "b", "work").await.unwrap());
        // a→c 存在但分组为空，查 close 不命中。
        assert!(!friend_in_group_via(&conn, "a", "c", "close").await.unwrap());
        // 方向隔离：c→a 没有好友行，即使 a→c 存在也不算。
        assert!(!friend_in_group_via(&conn, "c", "a", "close").await.unwrap());
        // 反向行 b→a 分组 close：b 作为 author、a 作为 viewer 命中。
        assert!(friend_in_group_via(&conn, "b", "a", "close").await.unwrap());
        // 空分组精确匹配空串行。
        assert!(friend_in_group_via(&conn, "a", "c", "").await.unwrap());
        // 完全不存在的好友方向。
        assert!(!friend_in_group_via(&conn, "a", "zzz", "close")
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn fragments_compose_into_correlated_feed_query() {
        let conn = db();
        conn.execute_batch("ALTER TABLE friends ADD COLUMN friend_group TEXT NOT NULL DEFAULT '';")
            .unwrap();
        // a 的好友：b=close、c=无分组；d 被 a 单向拉黑；e 反向拉黑 a。
        for (friend, group) in [("b", "close"), ("c", ""), ("d", ""), ("e", "")] {
            seed_friend(&conn, "a", friend, group);
        }
        conn.execute(
            "INSERT INTO blocks(user_id, blocked_id, created_at) VALUES('a','d',1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO blocks(user_id, blocked_id, created_at) VALUES('e','a',1)",
            [],
        )
        .unwrap();

        // fanout 形状：作者 a 的候选好友，分组可选 + 双向拉黑。
        let fanout_sql = format!(
            "SELECT f.friend_id FROM friends f WHERE f.user_id = ?1 AND {group} AND {blocked}",
            group = friend_group_optional_filter("?2", "f.friend_group"),
            blocked = blocked_either_not_exists("?1", "f.friend_id"),
        );
        let mut stmt = conn.prepare(&fanout_sql).unwrap();
        let mut all: Vec<String> = stmt
            .query_map(rusqlite::params!["a", ""], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        all.sort();
        assert_eq!(all, vec!["b", "c"], "d/e 被双向拉黑排除");

        let mut close: Vec<String> = stmt
            .query_map(rusqlite::params!["a", "close"], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        close.sort();
        assert_eq!(close, vec!["b"], "分组过滤只留 close 好友");

        // 分组 EXISTS 片段：作者→查看者方向且分组匹配。
        let group_sql = format!(
            "SELECT f.friend_id FROM friends f WHERE f.user_id = ?1 AND {g}",
            g = friend_group_exists("?1", "f.friend_id", "?2"),
        );
        let mut stmt = conn.prepare(&group_sql).unwrap();
        let mut grouped: Vec<String> = stmt
            .query_map(rusqlite::params!["a", "close"], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        grouped.sort();
        assert_eq!(grouped, vec!["b"]);

        // 好友 IN 子查询片段可执行（自关联同表仅验证语法与方向）。
        let sub_sql = format!(
            "SELECT f.friend_id FROM friends f WHERE f.user_id = ?1 AND f.friend_id IN {sub}",
            sub = friends_of_subquery("?1"),
        );
        let sub_rows: Vec<String> = conn
            .prepare(&sub_sql)
            .unwrap()
            .query_map(["a"], |r| r.get::<_, String>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(sub_rows.len(), 4);

        // 好友 EXISTS 片段可执行。
        let exists_sql = format!(
            "SELECT f.friend_id FROM friends f WHERE f.user_id = ?1 AND {fe}",
            fe = friend_exists("?1", "f.friend_id"),
        );
        let exists_count = conn
            .prepare(&exists_sql)
            .unwrap()
            .query_map(["a"], |r| r.get::<_, String>(0))
            .unwrap()
            .count();
        assert_eq!(exists_count, 4);

        // JOIN ON 方向匹配片段可执行。
        let join_sql = format!(
            "SELECT f.friend_id FROM friends f \
             JOIN friends rel_friend ON {m} WHERE f.user_id = ?1",
            m = friend_direction_match("?1", "f.friend_id"),
        );
        let join_count = conn
            .prepare(&join_sql)
            .unwrap()
            .query_map(["a"], |r| r.get::<_, String>(0))
            .unwrap()
            .count();
        assert_eq!(join_count, 4);
    }
}
