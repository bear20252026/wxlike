//! **仓储层**（`relations`）：只干 SQL。可见性 `pub(crate)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::relations_mount::domain::relations::StrangerRequest;
use wxlike_platform::error::Result;
use wxlike_platform::storage::StorageConnection;

pub(crate) use wxlike_platform::domain::repo::users::user_exists;

/// 幂等写入一条拉黑关系（`INSERT OR IGNORE`，重复拉黑影响 0 行但不报错）。
///
/// SQL 收敛到 [`wxlike_relations::friend::insert_block_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成 `RelExecAdapter`，
/// 并把关系域错误映射到平台错误。平台编排（id 校验、自拉黑、`user_exists`）
/// 仍在 `Platform::block_user`，本函数只负责执行；影响行数按既有语义忽略。
pub(crate) async fn insert_block(
    c: &StorageConnection,
    user: &str,
    target: &str,
    now: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    // 显式指定错误转换目标：本函数返回 `Result<()>`，若用 `map_err(Into::into)?`
    // 作语句，`Into` 的目标类型会在 `?` 上下文里因多个 `From<_>` 实现而歧义。
    wxlike_relations::friend::insert_block_via(&exec, user, target, now)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

/// 按方向删除一条拉黑关系，返回受影响行数（未拉黑为 0，由 `ensure_updated`
/// 决定是否转成 NotFound）。
///
/// SQL 收敛到 [`wxlike_relations::friend::delete_block_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；这里只做 `RelExecAdapter` 适配与错误映射，编排与
/// `ensure_updated` 仍在 `Platform::unblock_user`。
pub(crate) async fn delete_block(c: &StorageConnection, user: &str, target: &str) -> Result<usize> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend::delete_block_via(&exec, user, target)
        .await
        .map_err(Into::into)
}

/// 某用户拉黑的全部 id（按拉黑时间升序）。
///
/// 规则与 SQL 收敛到 [`wxlike_relations::friend::blocked_ids_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成
/// `RelExecAdapter`，并把关系域错误映射到平台错误，返回值与排序语义不变。
pub(crate) async fn blocked_ids(c: &StorageConnection, user: &str) -> Result<Vec<String>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend::blocked_ids_via(&exec, user)
        .await
        .map_err(Into::into)
}

/// 单方向拉黑判定：`user` 是否被 `by` 拉黑（方向敏感）。
///
/// 规则与 SQL 收敛到 [`wxlike_relations::friend::is_blocked_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成
/// `RelExecAdapter`，并把关系域错误映射到平台错误，返回值语义不变。
/// 平台侧参数顺序为 `(user, by)`（「`user` 被 `by` 拉黑」），映射到 relations
/// 的 `(by, target)`。
pub(crate) async fn blocked(c: &StorageConnection, user: &str, by: &str) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend::is_blocked_via(&exec, by, user)
        .await
        .map_err(Into::into)
}

/// 同 from→to 已有 pending 则更新文本与时间；其余请求行不动。
///
/// SQL 与幂等/状态机谓词收敛到
/// [`wxlike_relations::stranger::upsert_message_request_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只做 `RelExecAdapter` 适配与错误映射，编排
/// （id 生成、长度校验、拉黑/开关前置闸门）仍在 `Platform::send_stranger_message`。
pub(crate) async fn upsert_request(
    c: &StorageConnection,
    id: &str,
    from: &str,
    to: &str,
    text: &str,
    now: i64,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::stranger::upsert_message_request_via(&exec, id, from, to, text, now)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

/// 收件箱：发给 `user` 的 pending 请求（创建时间倒序）。
/// SQL 与行映射收敛到 [`wxlike_relations::stranger::incoming_message_requests_via`]；
/// 这里把 relations 中立行搬运回平台 [`StrangerRequest`]，字段与顺序不变。
pub(crate) async fn requests_in(c: &StorageConnection, user: &str) -> Result<Vec<StrangerRequest>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let rows = wxlike_relations::stranger::incoming_message_requests_via(&exec, user)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(rows.into_iter().map(stranger_request_from).collect())
}

/// 发件箱：`user` 发出的全部状态请求（倒序、LIMIT 50）。
/// SQL 收敛到 [`wxlike_relations::stranger::outgoing_message_requests_via`]。
pub(crate) async fn requests_out(
    c: &StorageConnection,
    user: &str,
) -> Result<Vec<StrangerRequest>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    let rows = wxlike_relations::stranger::outgoing_message_requests_via(&exec, user)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)?;
    Ok(rows.into_iter().map(stranger_request_from).collect())
}

/// relations 中立请求行 → 平台领域 [`StrangerRequest`]（逐字段搬运，序列化形状不变）。
fn stranger_request_from(r: wxlike_relations::stranger::MessageRequest) -> StrangerRequest {
    StrangerRequest {
        id: r.id,
        from_uid: r.from_uid,
        to_uid: r.to_uid,
        text: r.text,
        status: r.status,
        created_at: r.created_at,
    }
}

/// 条件决定请求：仅 pending 且收件人为 `user` 的行被置为 `status`，返回命中行数
/// （平台 `ensure_updated` 把 0 行转 NotFound）。SQL 收敛到
/// [`wxlike_relations::stranger::decide_message_request_via`]；注意平台参数顺序为
/// `(user, id, status).await`，端口为 `(status, id, user)`，此处显式重排。
pub(crate) async fn decide_request(
    c: &StorageConnection,
    user: &str,
    id: &str,
    status: &str,
) -> Result<usize> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::stranger::decide_message_request_via(&exec, status, id, user)
        .await
        .map_err(Into::into)
}

/// 直发许可：存在 `from → to` 的 accepted 请求（单向）。SQL 收敛到
/// [`wxlike_relations::stranger::accepted_message_request_via`]。
pub(crate) async fn accepted_request(c: &StorageConnection, from: &str, to: &str) -> Result<bool> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::stranger::accepted_message_request_via(&exec, from, to)
        .await
        .map_err(Into::into)
}

/// 读取陌生人开关原始值（无设置行返回 `None`，平台域层据此默认允许）。
/// SQL 收敛到 [`wxlike_relations::stranger::allow_strangers_via`]。
pub(crate) async fn allow_strangers(c: &StorageConnection, user: &str) -> Result<Option<i64>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::stranger::allow_strangers_via(&exec, user)
        .await
        .map_err(Into::into)
}

/// UPSERT 陌生人开关。SQL 收敛到
/// [`wxlike_relations::stranger::set_allow_strangers_via`]。
pub(crate) async fn set_allow_strangers(
    c: &StorageConnection,
    user: &str,
    allow: bool,
) -> Result<()> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::stranger::set_allow_strangers_via(&exec, user, allow)
        .await
        .map_err(wxlike_platform::error::PlatformError::from)
        .map(|_| ())
}

/// 局部更新好友私有元数据（星标 / 标签 JSON / 分组），返回受影响行数。
///
/// SQL 与 `COALESCE` 部分更新语义收敛到
/// [`wxlike_relations::friend::patch_friend_meta_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成 `RelExecAdapter`
/// 并映射错误。`None` 绑定 NULL，由 `COALESCE` 保留原值；编排（id 校验、
/// 标签/分组长度校验、JSON 序列化、`ensure_updated`）仍在
/// `Platform::patch_friend_meta`，签名与返回值不变。
pub(crate) async fn patch_friend_meta(
    c: &StorageConnection,
    user: &str,
    friend: &str,
    starred: Option<i64>,
    tags_json: Option<String>,
    group: Option<String>,
) -> Result<usize> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::friend::patch_friend_meta_via(
        &exec,
        user,
        friend,
        starred,
        tags_json.as_deref(),
        group.as_deref(),
    )
    .await
    .map_err(Into::into)
}

// ---------------------------------------------------------------------------
// 跨域只读闸门（G02-02）：聊天/搜索读 friends / blocks / group_members 的唯一入口。
// 规则与 `wxlike_relations` 的同名判定逐条一致；放在端口上是为了 PG 也能用。
// ---------------------------------------------------------------------------

/// 消息发送闸门决策：规则、查询顺序与 `MessageGate` 输出收敛到
/// [`wxlike_relations::port::message_gate_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成 `RelExecAdapter`，
/// 并把关系域错误映射到平台错误，返回值语义不变。
pub(crate) async fn message_gate(
    c: &StorageConnection,
    from: &str,
    to: &str,
) -> Result<wxlike_relations::port::MessageGate> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::port::message_gate_via(&exec, from, to)
        .await
        .map_err(Into::into)
}

/// 两人共同的、未解散的群 id（按建群时间升序，非成员拿不到任何行）。
///
/// 规则与 SQL 收敛到 [`wxlike_relations::group::common_group_ids_via`]（经
/// `RelExec` 端口，SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成
/// `RelExecAdapter`，并把关系域错误映射到平台错误，返回值语义不变。
pub(crate) async fn shared_group_ids(
    c: &StorageConnection,
    a: &str,
    b: &str,
) -> Result<Vec<String>> {
    let exec = wxlike_platform::storage::sql_port::RelExecAdapter(c);
    wxlike_relations::group::common_group_ids_via(&exec, a, b)
        .await
        .map_err(Into::into)
}

#[cfg(test)]
mod pg_tests {
    use super::{
        accepted_request, allow_strangers, blocked, blocked_ids, decide_request, delete_block,
        insert_block, message_gate, requests_in, requests_out, set_allow_strangers,
        shared_group_ids, upsert_request,
    };
    use wxlike_platform::storage::{params, StorageConnection, StorageProfile};
    use wxlike_platform::Db;
    use wxlike_relations::port::MessageGate;

    const PREFIX: &str = "pgtest-rel-";

    fn pg_db() -> Option<Db> {
        let url = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        Some(Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db"))
    }

    async fn cleanup(conn: &StorageConnection) {
        for sql in [
            "DELETE FROM group_members WHERE group_id LIKE ?1",
            "DELETE FROM group_meta WHERE group_id LIKE ?1",
            "DELETE FROM groups WHERE id LIKE ?1",
            "DELETE FROM blocks WHERE user_id LIKE ?1 OR blocked_id LIKE ?1",
            "DELETE FROM message_requests WHERE from_uid LIKE ?1 OR to_uid LIKE ?1",
            "DELETE FROM user_settings WHERE user_id LIKE ?1",
            "DELETE FROM friends WHERE user_id LIKE ?1 OR friend_id LIKE ?1",
        ] {
            conn.execute(sql, params![format!("{PREFIX}%")])
                .await
                .expect("cleanup relations");
        }
    }

    /// 原生 PG 读写：拉黑方向语义、陌生人请求 UPSERT/收件箱/决定/accepted、
    /// 陌生人开关、消息闸门（自己/好友/拉黑/陌生人）与共同群查询。
    #[tokio::test]
    async fn postgres_relations_blocks_stranger_gate_and_shared_groups() {
        let Some(db) = pg_db() else { return };
        let conn = db.acquire();
        cleanup(&conn).await;

        // 拉黑方向敏感：a 拉黑 b，blocked(b, a)=true，反向 false。
        let a = format!("{PREFIX}a");
        let b = format!("{PREFIX}b");
        let c = format!("{PREFIX}c");
        insert_block(&conn, &a, &b, 100).await.expect("block");
        assert!(blocked_ids(&conn, &a).await.expect("ids").contains(&b));
        assert!(blocked(&conn, &b, &a).await.expect("blocked b by a"));
        assert!(!blocked(&conn, &a, &b).await.expect("reverse not blocked"));
        assert_eq!(delete_block(&conn, &a, &b).await.expect("unblock"), 1);
        assert!(blocked_ids(&conn, &a).await.expect("ids empty").is_empty());
        assert_eq!(delete_block(&conn, &a, &b).await.expect("unblock again"), 0);

        // 陌生人请求：同 from→to pending 重复 UPSERT 覆盖文本。
        let req_id = format!("{PREFIX}req1");
        upsert_request(&conn, &req_id, &a, &b, "hi", 100)
            .await
            .expect("upsert req");
        let incoming = requests_in(&conn, &b).await.expect("incoming");
        assert_eq!(incoming.len(), 1);
        assert_eq!(incoming[0].text, "hi");
        assert_eq!(incoming[0].status, "pending");
        assert_eq!(requests_out(&conn, &a).await.expect("outgoing").len(), 1);
        upsert_request(&conn, &req_id, &a, &b, "hi2", 200)
            .await
            .expect("upsert req2");
        assert_eq!(
            requests_in(&conn, &b).await.expect("incoming2")[0].text,
            "hi2"
        );

        // 决定仅命中 pending；accepted 后直发许可为真，重复决定 0 行。
        assert_eq!(
            decide_request(&conn, &b, &req_id, "accepted")
                .await
                .expect("decide"),
            1
        );
        assert!(accepted_request(&conn, &a, &b).await.expect("accepted"));
        assert_eq!(
            decide_request(&conn, &b, &req_id, "accepted")
                .await
                .expect("decide again"),
            0
        );

        // 陌生人开关：无行 None → false 落 0 → true 落 1。
        let setting_user = format!("{PREFIX}set");
        assert_eq!(
            allow_strangers(&conn, &setting_user).await.expect("none"),
            None
        );
        set_allow_strangers(&conn, &setting_user, false)
            .await
            .expect("set false");
        assert_eq!(
            allow_strangers(&conn, &setting_user).await.expect("0"),
            Some(0)
        );
        set_allow_strangers(&conn, &setting_user, true)
            .await
            .expect("set true");
        assert_eq!(
            allow_strangers(&conn, &setting_user).await.expect("1"),
            Some(1)
        );

        // 消息闸门：自己放行；无关系为陌生人请求；双向好友放行；拉黑优先拒绝。
        assert!(matches!(
            message_gate(&conn, &a, &a).await.expect("self gate"),
            MessageGate::Allowed
        ));
        assert!(matches!(
            message_gate(&conn, &a, &c).await.expect("stranger gate"),
            MessageGate::StrangerRequest
        ));
        crate::relations_mount::repo::friends::ensure_friend(&conn, &a, &b, "manual", 100)
            .await
            .expect("friend a->b");
        crate::relations_mount::repo::friends::ensure_friend(&conn, &b, &a, "manual", 100)
            .await
            .expect("friend b->a");
        assert!(matches!(
            message_gate(&conn, &a, &b).await.expect("friend gate"),
            MessageGate::Allowed
        ));
        insert_block(&conn, &a, &c, 100).await.expect("block c");
        assert!(matches!(
            message_gate(&conn, &a, &c).await.expect("blocked gate"),
            MessageGate::Blocked
        ));

        // 共同群：a/b 同在未解散群 g；c 非成员拿不到。
        let g = format!("{PREFIX}g1");
        conn.execute(
            "INSERT INTO groups(id, name, owner_uid, created_at) VALUES(?1, ?2, ?3, ?4)",
            params![g, "PG 关系群", &a, 1_i64],
        )
        .await
        .expect("seed group");
        conn.execute(
            "INSERT INTO group_members(group_id, user_id, role, my_remark, joined_at) \
             VALUES(?1, ?2, 'member', '', ?3)",
            params![g, &a, 1_i64],
        )
        .await
        .expect("seed member a");
        conn.execute(
            "INSERT INTO group_members(group_id, user_id, role, my_remark, joined_at) \
             VALUES(?1, ?2, 'member', '', ?3)",
            params![g, &b, 2_i64],
        )
        .await
        .expect("seed member b");
        conn.execute(
            "INSERT INTO group_meta(group_id, visibility, dissolved_at) VALUES(?1, 'public', NULL)",
            params![g],
        )
        .await
        .expect("seed group_meta");
        let shared = shared_group_ids(&conn, &a, &b).await.expect("shared");
        assert!(shared.contains(&g));
        assert!(shared_group_ids(&conn, &a, &c)
            .await
            .expect("shared none")
            .is_empty());

        cleanup(&conn).await;
    }
}
