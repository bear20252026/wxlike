//! **仓储层**（`relations`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::domain::relations::StrangerRequest;
use crate::error::Result;
use crate::storage::StorageConnection;

pub(in crate::domain) use crate::domain::repo::users::user_exists;

/// 幂等写入一条拉黑关系（`INSERT OR IGNORE`，重复拉黑影响 0 行但不报错）。
///
/// SQL 收敛到 [`wxlike_relations::friend::insert_block_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成 `StorageSqlExec`，
/// 并把关系域错误映射到平台错误。平台编排（id 校验、自拉黑、`user_exists`）
/// 仍在 `Platform::block_user`，本函数只负责执行；影响行数按既有语义忽略。
pub(in crate::domain) fn insert_block(
    c: &StorageConnection<'_>,
    user: &str,
    target: &str,
    now: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    // 显式指定错误转换目标：本函数返回 `Result<()>`，若用 `map_err(Into::into)?`
    // 作语句，`Into` 的目标类型会在 `?` 上下文里因多个 `From<_>` 实现而歧义。
    wxlike_relations::friend::insert_block_via(&exec, user, target, now)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

/// 按方向删除一条拉黑关系，返回受影响行数（未拉黑为 0，由 `ensure_updated`
/// 决定是否转成 NotFound）。
///
/// SQL 收敛到 [`wxlike_relations::friend::delete_block_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；这里只做 `StorageSqlExec` 适配与错误映射，编排与
/// `ensure_updated` 仍在 `Platform::unblock_user`。
pub(in crate::domain) fn delete_block(
    c: &StorageConnection<'_>,
    user: &str,
    target: &str,
) -> Result<usize> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::delete_block_via(&exec, user, target).map_err(Into::into)
}

/// 某用户拉黑的全部 id（按拉黑时间升序）。
///
/// 规则与 SQL 收敛到 [`wxlike_relations::friend::blocked_ids_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成
/// `StorageSqlExec`，并把关系域错误映射到平台错误，返回值与排序语义不变。
pub(in crate::domain) fn blocked_ids(c: &StorageConnection<'_>, user: &str) -> Result<Vec<String>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::blocked_ids_via(&exec, user).map_err(Into::into)
}

/// 单方向拉黑判定：`user` 是否被 `by` 拉黑（方向敏感）。
///
/// 规则与 SQL 收敛到 [`wxlike_relations::friend::is_blocked_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成
/// `StorageSqlExec`，并把关系域错误映射到平台错误，返回值语义不变。
/// 平台侧参数顺序为 `(user, by)`（「`user` 被 `by` 拉黑」），映射到 relations
/// 的 `(by, target)`。
pub(in crate::domain) fn blocked(c: &StorageConnection<'_>, user: &str, by: &str) -> Result<bool> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::is_blocked_via(&exec, by, user).map_err(Into::into)
}

/// 同 from→to 已有 pending 则更新文本与时间；其余请求行不动。
///
/// SQL 与幂等/状态机谓词收敛到
/// [`wxlike_relations::stranger::upsert_message_request_via`]（经 `RelExec`
/// 端口，SQLite/PG 同一份）；这里只做 `StorageSqlExec` 适配与错误映射，编排
/// （id 生成、长度校验、拉黑/开关前置闸门）仍在 `Platform::send_stranger_message`。
pub(in crate::domain) fn upsert_request(
    c: &StorageConnection<'_>,
    id: &str,
    from: &str,
    to: &str,
    text: &str,
    now: i64,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::stranger::upsert_message_request_via(&exec, id, from, to, text, now)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

/// 收件箱：发给 `user` 的 pending 请求（创建时间倒序）。
/// SQL 与行映射收敛到 [`wxlike_relations::stranger::incoming_message_requests_via`]；
/// 这里把 relations 中立行搬运回平台 [`StrangerRequest`]，字段与顺序不变。
pub(in crate::domain) fn requests_in(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Vec<StrangerRequest>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let rows = wxlike_relations::stranger::incoming_message_requests_via(&exec, user)
        .map_err(crate::error::PlatformError::from)?;
    Ok(rows.into_iter().map(stranger_request_from).collect())
}

/// 发件箱：`user` 发出的全部状态请求（倒序、LIMIT 50）。
/// SQL 收敛到 [`wxlike_relations::stranger::outgoing_message_requests_via`]。
pub(in crate::domain) fn requests_out(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Vec<StrangerRequest>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    let rows = wxlike_relations::stranger::outgoing_message_requests_via(&exec, user)
        .map_err(crate::error::PlatformError::from)?;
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
/// `(user, id, status)`，端口为 `(status, id, user)`，此处显式重排。
pub(in crate::domain) fn decide_request(
    c: &StorageConnection<'_>,
    user: &str,
    id: &str,
    status: &str,
) -> Result<usize> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::stranger::decide_message_request_via(&exec, status, id, user)
        .map_err(Into::into)
}

/// 直发许可：存在 `from → to` 的 accepted 请求（单向）。SQL 收敛到
/// [`wxlike_relations::stranger::accepted_message_request_via`]。
pub(in crate::domain) fn accepted_request(
    c: &StorageConnection<'_>,
    from: &str,
    to: &str,
) -> Result<bool> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::stranger::accepted_message_request_via(&exec, from, to).map_err(Into::into)
}

/// 读取陌生人开关原始值（无设置行返回 `None`，平台域层据此默认允许）。
/// SQL 收敛到 [`wxlike_relations::stranger::allow_strangers_via`]。
pub(in crate::domain) fn allow_strangers(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Option<i64>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::stranger::allow_strangers_via(&exec, user).map_err(Into::into)
}

/// UPSERT 陌生人开关。SQL 收敛到
/// [`wxlike_relations::stranger::set_allow_strangers_via`]。
pub(in crate::domain) fn set_allow_strangers(
    c: &StorageConnection<'_>,
    user: &str,
    allow: bool,
) -> Result<()> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::stranger::set_allow_strangers_via(&exec, user, allow)
        .map_err(crate::error::PlatformError::from)
        .map(|_| ())
}

/// 局部更新好友私有元数据（星标 / 标签 JSON / 分组），返回受影响行数。
///
/// SQL 与 `COALESCE` 部分更新语义收敛到
/// [`wxlike_relations::friend::patch_friend_meta_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成 `StorageSqlExec`
/// 并映射错误。`None` 绑定 NULL，由 `COALESCE` 保留原值；编排（id 校验、
/// 标签/分组长度校验、JSON 序列化、`ensure_updated`）仍在
/// `Platform::patch_friend_meta`，签名与返回值不变。
pub(in crate::domain) fn patch_friend_meta(
    c: &StorageConnection<'_>,
    user: &str,
    friend: &str,
    starred: Option<i64>,
    tags_json: Option<String>,
    group: Option<String>,
) -> Result<usize> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::friend::patch_friend_meta_via(
        &exec,
        user,
        friend,
        starred,
        tags_json.as_deref(),
        group.as_deref(),
    )
    .map_err(Into::into)
}

// ---------------------------------------------------------------------------
// 跨域只读闸门（G02-02）：聊天/搜索读 friends / blocks / group_members 的唯一入口。
// 规则与 `wxlike_relations` 的同名判定逐条一致；放在端口上是为了 PG 也能用。
// ---------------------------------------------------------------------------

/// 消息发送闸门决策：规则、查询顺序与 `MessageGate` 输出收敛到
/// [`wxlike_relations::port::message_gate_via`]（经 `RelExec` 端口，
/// SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成 `StorageSqlExec`，
/// 并把关系域错误映射到平台错误，返回值语义不变。
pub(in crate::domain) fn message_gate(
    c: &StorageConnection<'_>,
    from: &str,
    to: &str,
) -> Result<wxlike_relations::port::MessageGate> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::port::message_gate_via(&exec, from, to).map_err(Into::into)
}

/// 两人共同的、未解散的群 id（按建群时间升序，非成员拿不到任何行）。
///
/// 规则与 SQL 收敛到 [`wxlike_relations::group::common_group_ids_via`]（经
/// `RelExec` 端口，SQLite/PG 同一份）；这里只把 `StorageConnection` 适配成
/// `StorageSqlExec`，并把关系域错误映射到平台错误，返回值语义不变。
pub(in crate::domain) fn shared_group_ids(
    c: &StorageConnection<'_>,
    a: &str,
    b: &str,
) -> Result<Vec<String>> {
    let exec = crate::storage::sql_port::StorageSqlExec(c);
    wxlike_relations::group::common_group_ids_via(&exec, a, b).map_err(Into::into)
}
