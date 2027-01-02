//! 好友与新朋友：双向申请状态机。
//!
//! ```text
//! (无) --send--> pending --accept--> accepted --> 互为好友（两行）
//!                  |  \--reject--> rejected
//!                  \-----cancel--> cancelled
//! pending(A→B) + send(B→A)  ==> 直接 accepted（双方都表达过意愿）
//! ```
//!
//! 判定顺序是刻意的：**拉黑 → 已是好友 → 反向申请 → 同向去重 → 新建**。
//! 把拉黑放在最前面，是为了让被拉黑的一方拿不到"对方已经是你好友/已经申请过"
//! 这类线索。

use rusqlite::{params, Connection, OptionalExtension as _};

use crate::exec::{RelExec, RelKind, RelParam};
use crate::port::{Acs, DefaultAcs, RelationLevel};
use crate::{audit, check_text, random_hex, RelError, Result, MAX_MESSAGE_CHARS, REQUEST_ID_BYTES};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Accepted,
    Rejected,
    Cancelled,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Rejected => "rejected",
            Self::Cancelled => "cancelled",
        }
    }

    /// 原文 → 状态。**没有 `_ => Pending` 这种兜底**。
    ///
    /// 待处理列表本身是安全的（`incoming`/`outgoing` 的 SQL 写死了
    /// `status = 'pending'`，坏值选不出来）。会撒谎的是**按 id 取整行**的
    /// `load`/`find_between`：折成 `pending` 之后，`send()` 直接把一条读不懂的
    /// 行当作"你已经申请过了"返回 `Duplicate`，而这行既不是 pending、也不会
    /// 再被任何流程推进——用户卡死在一个永远发不出去的申请上。
    /// 坏行必须让调用方看见"这行坏了"，而不是看见一条假的好消息。
    fn parse(raw: &str) -> Result<Self> {
        match raw {
            "pending" => Ok(Self::Pending),
            "accepted" => Ok(Self::Accepted),
            "rejected" => Ok(Self::Rejected),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(RelError::Corrupt("friend_requests.status")),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub from_uid: String,
    pub to_uid: String,
    pub message: String,
    pub status: Status,
    pub created_at: i64,
}

/// 发申请的四种结局。全部是 `Ok`：**"已经是好友""已申请过"不是错误**，
/// 否则调用方会把它当失败重试，反而放大重复提交。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendOutcome {
    Created(Request),
    Duplicate(Request),
    AutoAccepted(Request),
    AlreadyFriends,
}

const COLS: &str = "id, from_uid, to_uid, message, status, created_at";

/// `SQLITE_CONSTRAINT_UNIQUE`（2067）。只有这一种约束冲突意味着"已经有一行了"，
/// 其它约束问题（非空、检查、外键）仍然要照原样报错，不许一起吞掉。
const CONSTRAINT_UNIQUE: i32 = rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE;

/// 一行的**原文**读法：`status` 先按字符串取，判定留到 [`decode`]。
///
/// 分两步是因为行闭包里只能返回 `rusqlite::Result`——在那里折默认值太顺手了，
/// 坏数据就此在类型层面假装成功（与 identity 的 `RawJob`/`decode_job` 同一套）。
struct RawRequest {
    id: String,
    from_uid: String,
    to_uid: String,
    message: String,
    status: String,
    created_at: i64,
}

fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawRequest> {
    Ok(RawRequest {
        id: r.get(0)?,
        from_uid: r.get(1)?,
        to_uid: r.get(2)?,
        message: r.get(3)?,
        status: r.get(4)?,
        created_at: r.get(5)?,
    })
}

/// 原文 → 领域对象。任何一种"看不懂"都是一条 [`RelError::Corrupt`]。
fn decode(raw: RawRequest) -> Result<Request> {
    Ok(Request {
        id: raw.id,
        from_uid: raw.from_uid,
        to_uid: raw.to_uid,
        message: raw.message,
        status: Status::parse(&raw.status)?,
        created_at: raw.created_at,
    })
}

fn load(conn: &Connection, id: &str) -> Result<Option<Request>> {
    let sql = format!("SELECT {COLS} FROM friend_requests WHERE id = ?1");
    conn.query_row(&sql, params![id], row_of)
        .optional()?
        .map(decode)
        .transpose()
}

fn find_between(conn: &Connection, from: &str, to: &str) -> Result<Option<Request>> {
    let sql = format!("SELECT {COLS} FROM friend_requests WHERE from_uid = ?1 AND to_uid = ?2");
    conn.query_row(&sql, params![from, to], row_of)
        .optional()?
        .map(decode)
        .transpose()
}

/// 任一侧拉黑的唯一 SQL：两个方向任一命中即可（不告诉调用方是哪一侧）。
///
/// 走 [`RelExec`] 执行端口：rusqlite 直连（本 crate 命令路径）与平台
/// `StorageConnection`（SQLite/PG 双后端 repo）共用同一份查询文本与谓词，
/// 避免两条路径各抄一遍 SQL。
pub const BLOCKED_EITHER_SQL: &str =
    "SELECT COUNT(*) FROM blocks WHERE (user_id = ?1 AND blocked_id = ?2) \
     OR (user_id = ?2 AND blocked_id = ?1)";

/// 经 [`RelExec`] 判定任一侧拉黑；`exec` 由调用方提供（rusqlite `Connection`
/// 或平台 平台异步 RelExec 适配器）。
pub async fn blocked_either_via<E: RelExec + ?Sized>(exec: &E, a: &str, b: &str) -> Result<bool> {
    let row = exec
        .query(
            BLOCKED_EITHER_SQL,
            &[RelParam::Text(a.to_string()), RelParam::Text(b.to_string())],
            &[RelKind::Int],
        )
        .await?
        .ok_or_else(|| RelError::Corrupt("blocks count missing"))?;
    let n = row
        .into_iter()
        .next()
        .ok_or_else(|| RelError::Corrupt("blocks count missing"))?
        .into_int()?;
    Ok(n > 0)
}

/// 是否有一方拉黑了另一方（任一方向都算；本 crate 富命令路径的 rusqlite 直连读取）。
pub fn blocked_either(conn: &Connection, a: &str, b: &str) -> Result<bool> {
    let n: i64 = conn.query_row(BLOCKED_EITHER_SQL, params![a, b], |r| r.get(0))?;
    Ok(n > 0)
}

/// 单方向拉黑判定的唯一 SQL：`by` 是否拉黑了 `target`（方向敏感，不做双向合并）。
///
/// 走 [`RelExec`] 执行端口：rusqlite 直连（本 crate 命令路径）与平台
/// `StorageConnection`（SQLite/PG 双后端 repo）共用同一份查询文本与 `COUNT > 0`
/// 谓词，避免两条路径各抄一遍 SQL。
const IS_BLOCKED_SQL: &str = "SELECT COUNT(*) FROM blocks WHERE user_id = ?1 AND blocked_id = ?2";

/// 经 [`RelExec`] 判定 `by` 是否拉黑了 `target`（方向敏感）；`exec` 由调用方
/// 提供（rusqlite `Connection` 或平台 平台异步 RelExec 适配器）。
pub async fn is_blocked_via<E: RelExec + ?Sized>(exec: &E, by: &str, target: &str) -> Result<bool> {
    let row = exec
        .query(
            IS_BLOCKED_SQL,
            &[
                RelParam::Text(by.to_string()),
                RelParam::Text(target.to_string()),
            ],
            &[RelKind::Int],
        )
        .await?
        .ok_or_else(|| RelError::Corrupt("blocks count missing"))?;
    let n = row
        .into_iter()
        .next()
        .ok_or_else(|| RelError::Corrupt("blocks count missing"))?
        .into_int()?;
    Ok(n > 0)
}

/// 单方向拉黑判定（`by` 拉黑了 `target` 吗；本 crate 富命令路径的 rusqlite 直连读取）。
pub fn is_blocked(conn: &Connection, by: &str, target: &str) -> Result<bool> {
    let n: i64 = conn.query_row(IS_BLOCKED_SQL, params![by, target], |r| r.get(0))?;
    Ok(n > 0)
}

/// 拉黑列表的唯一查询文本：某用户拉黑的全部 id，按拉黑时间升序。
///
/// 与平台原 `repo::blocked_ids` 的 SQL 逐字一致（`ORDER BY created_at`，
/// 不额外加 tiebreaker，避免同时间戳下改变既有顺序语义）。
const BLOCKED_IDS_SQL: &str =
    "SELECT blocked_id FROM blocks WHERE user_id = ?1 ORDER BY created_at";

/// 经 [`RelExec`] 列出 `user` 拉黑的全部 id（按 `created_at` 升序）；`exec`
/// 由调用方提供（rusqlite `Connection` 或平台 平台异步 RelExec 适配器）。
pub async fn blocked_ids_via<E: RelExec + ?Sized>(exec: &E, user: &str) -> Result<Vec<String>> {
    let rows = exec
        .query_many(
            BLOCKED_IDS_SQL,
            &[RelParam::Text(user.to_string())],
            &[RelKind::Text],
        )
        .await?;
    rows.into_iter()
        .map(|row| {
            row.into_iter()
                .next()
                .ok_or_else(|| RelError::Corrupt("blocked id missing"))?
                .into_text()
        })
        .collect()
}

/// 拉黑写入的唯一 SQL：幂等插入（主键冲突时忽略，重复拉黑不报错）。
const INSERT_BLOCK_SQL: &str =
    "INSERT OR IGNORE INTO blocks(user_id, blocked_id, created_at) VALUES(?1, ?2, ?3)";

/// 经 [`RelExec`] 幂等写入一条拉黑关系，返回受影响行数（重复拉黑为 0，
/// 调用方按幂等处理，不把 0 行当错误）。
pub async fn insert_block_via<E: RelExec + ?Sized>(
    exec: &E,
    user: &str,
    target: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        INSERT_BLOCK_SQL,
        &[
            RelParam::Text(user.to_string()),
            RelParam::Text(target.to_string()),
            RelParam::Int(now),
        ],
    )
    .await
}

/// 取消拉黑的唯一 SQL：按方向删除，返回受影响行数（未拉黑为 0）。
const DELETE_BLOCK_SQL: &str = "DELETE FROM blocks WHERE user_id = ?1 AND blocked_id = ?2";

/// 经 [`RelExec`] 删除一条拉黑关系，返回受影响行数（未拉黑为 0；是否把 0 行
/// 转成错误由调用方决定，平台侧由 `ensure_updated` 处理）。
pub async fn delete_block_via<E: RelExec + ?Sized>(
    exec: &E,
    user: &str,
    target: &str,
) -> Result<usize> {
    exec.exec(
        DELETE_BLOCK_SQL,
        &[
            RelParam::Text(user.to_string()),
            RelParam::Text(target.to_string()),
        ],
    )
    .await
}

// ───────────────────────────────────────────────────────────────────────────
// 平台 friends 仓储写路径的薄执行变体（2b-8）。
//
// 与本模块富命令 [`send`]/[`accept`]/[`reject`]/[`cancel`]/[`remove`] 不同：
// 富命令自带状态机、事务、审计与双向联动；平台 `repo::friends` 只执行单条 SQL，
// 编排（校验、`with_tx`、条件 UPDATE 抢占、双向落行、`ensure_updated`）留在平台
// 域层。这里逐字保留平台 SQL 与参数顺序，只把执行通道换成 [`RelExec`]，不做任何
// 额外判定/审计，避免两条路径语义漂移。
// ───────────────────────────────────────────────────────────────────────────

/// 新建一条 pending 好友申请（平台 `insert_request`，状态字面量 `'pending'`）。
const INSERT_FRIEND_REQUEST_SQL: &str =
    "INSERT INTO friend_requests(id, from_uid, to_uid, message, status, created_at) \
     VALUES(?1, ?2, ?3, ?4, 'pending', ?5)";

/// 经 [`RelExec`] 插入一条好友申请，返回受影响行数（正常为 1）。
pub async fn insert_friend_request_via<E: RelExec + ?Sized>(
    exec: &E,
    id: &str,
    from_uid: &str,
    to_uid: &str,
    message: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        INSERT_FRIEND_REQUEST_SQL,
        &[
            RelParam::Text(id.to_string()),
            RelParam::Text(from_uid.to_string()),
            RelParam::Text(to_uid.to_string()),
            RelParam::Text(message.to_string()),
            RelParam::Int(now),
        ],
    )
    .await
}

/// 重新打开一条申请：无条件把状态置回 `pending` 并更新附言/时间（平台
/// `reopen_request` 刻意不校验旧状态，与富命令 [`reopen`] 的 `IN ('rejected','cancelled')`
/// 守卫不同，这里逐字保留平台语义）。
const REOPEN_FRIEND_REQUEST_SQL: &str =
    "UPDATE friend_requests SET status = 'pending', message = ?2, created_at = ?3 WHERE id = ?1";

/// 经 [`RelExec`] 重开一条好友申请，返回受影响行数。
pub async fn reopen_friend_request_via<E: RelExec + ?Sized>(
    exec: &E,
    id: &str,
    message: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        REOPEN_FRIEND_REQUEST_SQL,
        &[
            RelParam::Text(id.to_string()),
            RelParam::Text(message.to_string()),
            RelParam::Int(now),
        ],
    )
    .await
}

/// 接受申请的条件 UPDATE：仅 `pending` 行被置为 `accepted`，返回命中行数
/// （平台据此 `changed == 1` 判定抢占成功，并发接受/拒绝时只有一方赢）。
const ACCEPT_FRIEND_REQUEST_SQL: &str =
    "UPDATE friend_requests SET status = 'accepted' WHERE id = ?1 AND status = 'pending'";

/// 经 [`RelExec`] 条件接受一条好友申请，返回受影响行数（0 = 已被决定）。
pub async fn accept_friend_request_via<E: RelExec + ?Sized>(
    exec: &E,
    req_id: &str,
) -> Result<usize> {
    exec.exec(
        ACCEPT_FRIEND_REQUEST_SQL,
        &[RelParam::Text(req_id.to_string())],
    )
    .await
}

/// 拒绝申请的条件 UPDATE：仅 `pending` 行被置为 `declined`。
///
/// 注意状态字面量是平台口径的 `'declined'`（富命令 [`reject`] 用 `'rejected'`），
/// 二者不可混用，这里逐字保留平台写法。
const DECLINE_FRIEND_REQUEST_SQL: &str =
    "UPDATE friend_requests SET status = 'declined' WHERE id = ?1 AND status = 'pending'";

/// 经 [`RelExec`] 条件拒绝一条好友申请，返回受影响行数（0 = 已被决定）。
pub async fn decline_friend_request_via<E: RelExec + ?Sized>(
    exec: &E,
    req_id: &str,
) -> Result<usize> {
    exec.exec(
        DECLINE_FRIEND_REQUEST_SQL,
        &[RelParam::Text(req_id.to_string())],
    )
    .await
}

/// 幂等写入一条好友关系行（`ON CONFLICT(user_id, friend_id) DO NOTHING`，
/// 平台 `ensure_friend`；单向写入，双向由平台接受流程调用两次）。
const ENSURE_FRIEND_SQL: &str =
    "INSERT INTO friends(user_id, friend_id, remark, source, created_at) \
     VALUES(?1, ?2, '', ?3, ?4) ON CONFLICT(user_id, friend_id) DO NOTHING";

/// 经 [`RelExec`] 幂等写入一条好友关系，返回受影响行数（重复为 0）。
pub async fn ensure_friend_via<E: RelExec + ?Sized>(
    exec: &E,
    user_id: &str,
    friend_id: &str,
    source: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        ENSURE_FRIEND_SQL,
        &[
            RelParam::Text(user_id.to_string()),
            RelParam::Text(friend_id.to_string()),
            RelParam::Text(source.to_string()),
            RelParam::Int(now),
        ],
    )
    .await
}

/// 更新好友备注（平台 `set_remark`；`?1` 为备注，`?2/?3` 为方向谓词）。
const SET_FRIEND_REMARK_SQL: &str =
    "UPDATE friends SET remark = ?1 WHERE user_id = ?2 AND friend_id = ?3";

/// 经 [`RelExec`] 更新某方向好友备注，返回受影响行数（平台据此 `changed == 1`
/// 判定好友关系存在，否则转 NotFound）。
pub async fn set_friend_remark_via<E: RelExec + ?Sized>(
    exec: &E,
    remark: &str,
    me: &str,
    friend_id: &str,
) -> Result<usize> {
    exec.exec(
        SET_FRIEND_REMARK_SQL,
        &[
            RelParam::Text(remark.to_string()),
            RelParam::Text(me.to_string()),
            RelParam::Text(friend_id.to_string()),
        ],
    )
    .await
}

/// 按方向删除一条好友关系（平台 `delete_friend`；单向删除，双向由平台移除流程
/// 调用两次，调用方忽略返回行数）。
const DELETE_FRIEND_SQL: &str = "DELETE FROM friends WHERE user_id = ?1 AND friend_id = ?2";

/// 经 [`RelExec`] 删除某方向好友关系，返回受影响行数（未命中为 0）。
pub async fn delete_friend_via<E: RelExec + ?Sized>(
    exec: &E,
    user_id: &str,
    friend_id: &str,
) -> Result<usize> {
    exec.exec(
        DELETE_FRIEND_SQL,
        &[
            RelParam::Text(user_id.to_string()),
            RelParam::Text(friend_id.to_string()),
        ],
    )
    .await
}

/// 好友私有元数据局部更新 SQL（平台 `patch_friend_meta`）：星标 / 标签 JSON /
/// 好友分组三列均为 `COALESCE(?n, 列)`，`None` 绑定 SQL NULL 时保留原值，
/// `Some` 覆盖；`?1/?2` 为方向谓词。
const PATCH_FRIEND_META_SQL: &str = "UPDATE friends SET \
     starred = COALESCE(?3, starred), \
     tags = COALESCE(?4, tags), \
     friend_group = COALESCE(?5, friend_group) \
   WHERE user_id = ?1 AND friend_id = ?2";

/// 经 [`RelExec`] 局部更新某方向好友的星标 / 标签 / 分组，返回受影响行数
/// （平台据此 `ensure_updated`，0 行转 NotFound）。`starred` 为 `Some(0/1)`，
/// `tags_json` 由平台序列化为 JSON 文本，`friend_group` 为分组名；三者传
/// `None` 表示本次不修改该列（COALESCE 保留）。薄 via 不做长度/数量校验与
/// JSON 序列化——这些编排仍在平台 `Platform::patch_friend_meta`。
pub async fn patch_friend_meta_via<E: RelExec + ?Sized>(
    exec: &E,
    user_id: &str,
    friend_id: &str,
    starred: Option<i64>,
    tags_json: Option<&str>,
    friend_group: Option<&str>,
) -> Result<usize> {
    exec.exec(
        PATCH_FRIEND_META_SQL,
        &[
            RelParam::Text(user_id.to_string()),
            RelParam::Text(friend_id.to_string()),
            match starred {
                Some(v) => RelParam::Int(v),
                None => RelParam::NullInt,
            },
            match tags_json {
                Some(v) => RelParam::Text(v.to_string()),
                None => RelParam::NullText,
            },
            match friend_group {
                Some(v) => RelParam::Text(v.to_string()),
                None => RelParam::NullText,
            },
        ],
    )
    .await
}

/// 互为好友的唯一 SQL：两个方向的好友行都在（COUNT == 2）。
///
/// 走 [`RelExec`] 执行端口：rusqlite 直连（本 crate 命令路径）与平台
/// `StorageConnection`（SQLite/PG 双后端 repo）共用同一份查询文本与谓词，
/// 避免两条路径各抄一遍 SQL 与 `n == 2` 判定。
pub const MUTUAL_FRIENDS_SQL: &str =
    "SELECT COUNT(*) FROM friends WHERE (user_id = ?1 AND friend_id = ?2) \
     OR (user_id = ?2 AND friend_id = ?1)";

/// 经 [`RelExec`] 判定互为好友；`exec` 由调用方提供（rusqlite `Connection`
/// 或平台 平台异步 RelExec 适配器）。
pub async fn mutual_friends_via<E: RelExec + ?Sized>(exec: &E, a: &str, b: &str) -> Result<bool> {
    let row = exec
        .query(
            MUTUAL_FRIENDS_SQL,
            &[RelParam::Text(a.to_string()), RelParam::Text(b.to_string())],
            &[RelKind::Int],
        )
        .await?
        .ok_or_else(|| RelError::Corrupt("friends count missing"))?;
    let n = row
        .into_iter()
        .next()
        .ok_or_else(|| RelError::Corrupt("friends count missing"))?
        .into_int()?;
    Ok(n == 2)
}

/// 是否互为好友（两行都在才算；本 crate 富命令路径的 rusqlite 直连读取）。
pub fn are_friends(conn: &Connection, a: &str, b: &str) -> Result<bool> {
    let n: i64 = conn.query_row(MUTUAL_FRIENDS_SQL, params![a, b], |r| r.get(0))?;
    Ok(n == 2)
}

/// 发好友申请。
pub fn send(
    conn: &Connection,
    from: &str,
    to: &str,
    message: &str,
    now: i64,
) -> Result<SendOutcome> {
    if from == to {
        return Err(RelError::BadInput("self request"));
    }
    let msg = check_text(message, MAX_MESSAGE_CHARS, "message")?;
    if blocked_either(conn, from, to)? {
        return Err(RelError::Forbidden("blocked"));
    }
    // 隐私规则（借源的 `S` 位）：能不能发申请由**被加方**手里的位决定，
    // 不是发起方。错误串与拉黑刻意同形——调用方分不清"对方拉黑了我"和
    // "对方关掉了加好友"，两者都不透露这个账号到底存不存在（防枚举）。
    if !may_add(conn, from, to)? {
        return Err(RelError::Forbidden("blocked"));
    }
    if are_friends(conn, from, to)? {
        return Ok(SendOutcome::AlreadyFriends);
    }
    if let Some(reverse) = find_between(conn, to, from)? {
        if reverse.status == Status::Pending {
            // 反向申请是 `to → from`，所以收件人是 `from`（本次发送者）。
            let accepted = accept(conn, from, &reverse.id, now)?;
            return Ok(SendOutcome::AutoAccepted(accepted));
        }
    }
    match find_between(conn, from, to)? {
        Some(existing) if existing.status == Status::Pending => {
            Ok(SendOutcome::Duplicate(existing))
        }
        Some(existing) => reopen(conn, &existing, &msg, now),
        None => create(conn, from, to, &msg, now),
    }
}

/// 落一条新申请。
///
/// `UNIQUE(from_uid, to_uid)` 撞车**不是失败**：那是同一对账号的两个请求同时
/// 走到这里（前端重试、双端同点、弱网重发），库里已经有一行了。先查再插在两个
/// 连接之间必然有窗口，所以这里把约束冲突解释成"已存在"，重读那一行按状态交出
/// `Duplicate`。原样抛 `Db(ConstraintViolation)` 会把一次无害的重复提交变成 500。
fn create(conn: &Connection, from: &str, to: &str, msg: &str, now: i64) -> Result<SendOutcome> {
    let id = random_hex(REQUEST_ID_BYTES);
    match conn.execute(
        "INSERT INTO friend_requests(id, from_uid, to_uid, message, status, created_at) \
         VALUES(?1, ?2, ?3, ?4, 'pending', ?5)",
        params![id, from, to, msg, now],
    ) {
        Ok(_) => {
            audit(conn, from, to, "friend.request", now)?;
            let req = load(conn, &id)?.ok_or(RelError::NotFound("request"))?;
            Ok(SendOutcome::Created(req))
        }
        Err(rusqlite::Error::SqliteFailure(code, _)) if code.extended_code == CONSTRAINT_UNIQUE => {
            let existing = find_between(conn, from, to)?.ok_or(RelError::NotFound("request"))?;
            if existing.status == Status::Pending {
                return Ok(SendOutcome::Duplicate(existing));
            }
            // 输掉插入的一方紧接着对方已经把它接受/拒掉了：按真实终态回答。
            Err(RelError::Conflict("request decided concurrently"))
        }
        Err(e) => Err(e.into()),
    }
}

/// 被拒/取消之后重新申请：复用同一行（`UNIQUE(from,to)` 不允许第二行）。
///
/// 条件 UPDATE 命中 0 行**必须报错**。旧写法忽略受影响行数，于是一条
/// `status='accepted'` 但好友两行残缺的行会走成"重新申请成功"——函数返回
/// `Created`，行里却仍是 `accepted`，收件人的待处理列表里永远不会出现这条申请，
/// 用户看到"已发送"而服务端什么都没写。这是最该拒绝的那类假装成功。
fn reopen(conn: &Connection, existing: &Request, msg: &str, now: i64) -> Result<SendOutcome> {
    let n = conn.execute(
        "UPDATE friend_requests SET status = 'pending', message = ?2, created_at = ?3 \
         WHERE id = ?1 AND status IN ('rejected','cancelled')",
        params![existing.id, msg, now],
    )?;
    if n != 1 {
        return Err(RelError::Conflict("request is not re-openable"));
    }
    audit(
        conn,
        &existing.from_uid,
        &existing.to_uid,
        "friend.request",
        now,
    )?;
    let req = load(conn, &existing.id)?.ok_or(RelError::NotFound("request"))?;
    if req.status != Status::Pending {
        return Err(RelError::Corrupt("friend_requests.status"));
    }
    Ok(SendOutcome::Created(req))
}

/// 接受申请：条件 UPDATE 抢占 + 两行关系（`INSERT OR IGNORE`）。
pub fn accept(conn: &Connection, me: &str, req_id: &str, now: i64) -> Result<Request> {
    let tx = conn.unchecked_transaction()?;
    let req = load(&tx, req_id)?.ok_or(RelError::NotFound("request"))?;
    if req.to_uid != me {
        return Err(RelError::Forbidden("not the addressee"));
    }
    if req.status != Status::Pending {
        return Err(RelError::Conflict("request already decided"));
    }
    if blocked_either(&tx, &req.from_uid, &req.to_uid)? {
        return Err(RelError::Forbidden("blocked"));
    }
    let n = tx.execute(
        "UPDATE friend_requests SET status = 'accepted' WHERE id = ?1 AND status = 'pending'",
        params![req.id],
    )?;
    if n != 1 {
        return Err(RelError::Conflict("request already decided"));
    }
    link(&tx, &req.from_uid, &req.to_uid, now)?;
    audit(&tx, &req.from_uid, &req.to_uid, "friend.accept", now)?;
    tx.commit()?;
    load(conn, req_id)?.ok_or(RelError::NotFound("request"))
}

/// 双向落两行；已存在就跳过（并发接受不会产生重复关系）。
fn link(conn: &Connection, a: &str, b: &str, now: i64) -> Result<()> {
    for (owner, peer) in [(a, b), (b, a)] {
        conn.execute(
            "INSERT OR IGNORE INTO friends(user_id, friend_id, remark, source, starred, created_at) \
             VALUES(?1, ?2, '', 'request', 0, ?3)",
            params![owner, peer, now],
        )?;
    }
    Ok(())
}

/// 拒绝申请（只有收件人能拒）。
pub fn reject(conn: &Connection, me: &str, req_id: &str, now: i64) -> Result<Request> {
    decide(conn, me, req_id, Status::Rejected, "friend.reject", now)
}

/// 撤回自己发出的申请。
///
/// 与 `accept`/`decide` 一样必须核对条件 UPDATE 的命中行数：撤回和接受是**真的
/// 会并发**的两个动作（发申请的人点"撤回"的同时，对方正在点"接受"）。忽略行数的
/// 话，`cancel` 会在对方已经接受之后返回"撤回成功"，前端就此显示"已撤回"，
/// 而库里两人其实已是好友。
pub fn cancel(conn: &Connection, me: &str, req_id: &str, now: i64) -> Result<Request> {
    let tx = conn.unchecked_transaction()?;
    let req = load(&tx, req_id)?.ok_or(RelError::NotFound("request"))?;
    if req.from_uid != me {
        return Err(RelError::Forbidden("not the sender"));
    }
    if req.status != Status::Pending {
        return Err(RelError::Conflict("request already decided"));
    }
    let n = tx.execute(
        "UPDATE friend_requests SET status = 'cancelled' WHERE id = ?1 AND status = 'pending'",
        params![req.id],
    )?;
    if n != 1 {
        return Err(RelError::Conflict("request already decided"));
    }
    audit(&tx, me, &req.to_uid, "friend.cancel", now)?;
    tx.commit()?;
    load(conn, req_id)?.ok_or(RelError::NotFound("request"))
}

fn decide(
    conn: &Connection,
    me: &str,
    req_id: &str,
    target: Status,
    kind: &str,
    now: i64,
) -> Result<Request> {
    let tx = conn.unchecked_transaction()?;
    let req = load(&tx, req_id)?.ok_or(RelError::NotFound("request"))?;
    if req.to_uid != me {
        return Err(RelError::Forbidden("not the addressee"));
    }
    let n = tx.execute(
        "UPDATE friend_requests SET status = ?2 WHERE id = ?1 AND status = 'pending'",
        params![req.id, target.as_str()],
    )?;
    if n != 1 {
        return Err(RelError::Conflict("request already decided"));
    }
    audit(&tx, me, &req.from_uid, kind, now)?;
    tx.commit()?;
    load(conn, req_id)?.ok_or(RelError::NotFound("request"))
}

/// 拉黑：落黑名单 + 拆掉双向好友 + 清掉双向待处理申请。
pub fn block(conn: &Connection, me: &str, target: &str, now: i64) -> Result<()> {
    if me == target {
        return Err(RelError::BadInput("self block"));
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT OR IGNORE INTO blocks(user_id, blocked_id, created_at) VALUES(?1, ?2, ?3)",
        params![me, target, now],
    )?;
    tx.execute(
        "DELETE FROM friends WHERE (user_id = ?1 AND friend_id = ?2) \
         OR (user_id = ?2 AND friend_id = ?1)",
        params![me, target],
    )?;
    tx.execute(
        "DELETE FROM friend_requests WHERE (from_uid = ?1 AND to_uid = ?2) \
         OR (from_uid = ?2 AND to_uid = ?1)",
        params![me, target],
    )?;
    audit(&tx, me, target, "block", now)?;
    tx.commit()?;
    Ok(())
}

/// 解除拉黑。**不恢复**好友关系（用户要重新申请）。
pub fn unblock(conn: &Connection, me: &str, target: &str, now: i64) -> Result<()> {
    let n = conn.execute(
        "DELETE FROM blocks WHERE user_id = ?1 AND blocked_id = ?2",
        params![me, target],
    )?;
    if n == 0 {
        return Err(RelError::NotFound("block"));
    }
    audit(conn, me, target, "unblock", now)?;
    Ok(())
}

/// 删除好友（单向发起，双向生效）。
pub fn remove(conn: &Connection, me: &str, other: &str, now: i64) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    let n = tx.execute(
        "DELETE FROM friends WHERE (user_id = ?1 AND friend_id = ?2) \
         OR (user_id = ?2 AND friend_id = ?1)",
        params![me, other],
    )?;
    if n == 0 {
        return Err(RelError::NotFound("friendship"));
    }
    audit(&tx, me, other, "friend.remove", now)?;
    tx.commit()?;
    Ok(())
}

fn list(conn: &Connection, column: &str, me: &str, limit: i64) -> Result<Vec<Request>> {
    let sql = format!(
        "SELECT {COLS} FROM friend_requests WHERE {column} = ?1 AND status = 'pending' \
         ORDER BY created_at DESC LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![me, limit], row_of)?;
    let raw = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    raw.into_iter().map(decode).collect()
}

/// 待我处理的新朋友，最近在前。
pub fn incoming(conn: &Connection, me: &str, limit: i64) -> Result<Vec<Request>> {
    list(conn, "to_uid", me, limit)
}

/// 我发出且仍在等对方处理的申请。
pub fn outgoing(conn: &Connection, me: &str, limit: i64) -> Result<Vec<Request>> {
    list(conn, "from_uid", me, limit)
}

/// 好友 id 列表（备注/标签在 [`crate::prefs`]）。
pub fn friend_ids(conn: &Connection, me: &str) -> Result<Vec<String>> {
    let mut stmt =
        conn.prepare("SELECT friend_id FROM friends WHERE user_id = ?1 ORDER BY created_at ASC")?;
    let rows = stmt.query_map(params![me], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

// ───────────────────────────────────────────────────────────────────────────
// 权限位视图（借 Tinode `AccessMode` 的推导规则；位的定义在 [`crate::port::Acs`]）
//
// `friends`/`blocks` 两张表只能回答"是不是好友"，答不了：
//
// * 我删了对方，但对方还没删我——他手里还有哪些位？（`given & want`）
// * "仅好友可加我 / 不允许陌生人加我"（隐私规则 = `S` 位）
// * 我把某人的提醒关了但还能看（`P` 位）
//
// 这几条全部落在**每一对关系**的两个字段上：`mode_want`（我自己要的）和
// `mode_given`（对方授予我的）——对应上游 `subs.ModeWant` / `subs.ModeGiven`。
// 有效权限永远是二者的交集，缺省（空串 = `UNSET`）走类目默认值而不是"关"。
// ───────────────────────────────────────────────────────────────────────────

/// 一对关系的两个方向各自存的位串。
struct StoredAcs {
    want: Acs,
    given: Acs,
}

/// 读 `friend_acs` 的一行。没有这一行 = 双方都没显式说过 = `(UNSET, UNSET)`。
///
/// 有这一行但串读不懂 → [`RelError::Corrupt`]。绝不能折成 `NONE`：那等于
/// "库里某行写坏了一个字母"就把两个人的关系判成互相屏蔽，而且和用户主动关
/// 掉权限长得一模一样，排查时根本分不开。
fn stored_acs(conn: &Connection, me: &str, peer: &str) -> Result<StoredAcs> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT mode_want, mode_given FROM friend_acs WHERE user_id = ?1 AND peer_id = ?2",
            params![me, peer],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((want, given)) = row else {
        return Ok(StoredAcs {
            want: Acs::UNSET,
            given: Acs::UNSET,
        });
    };
    Ok(StoredAcs {
        want: crate::parse_stored_acs(&want, "friend_acs.mode_want")?,
        given: crate::parse_stored_acs(&given, "friend_acs.mode_given")?,
    })
}

fn upsert_acs(
    conn: &Connection,
    me: &str,
    peer: &str,
    want: Acs,
    given: Acs,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO friend_acs(user_id, peer_id, mode_want, mode_given, updated_at) \
         VALUES(?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT(user_id, peer_id) DO UPDATE SET mode_want = ?3, mode_given = ?4, updated_at = ?5",
        params![me, peer, want.to_flags(), given.to_flags(), now],
    )?;
    Ok(())
}

/// 我的隐私规则：两类访问者各给一把默认位（上游 `types.DefaultAccess`）。
pub fn policy(conn: &Connection, me: &str) -> Result<DefaultAcs> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT access_auth, access_anon FROM friend_policy WHERE user_id = ?1",
            params![me],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((auth, anon)) = row else {
        return Ok(DefaultAcs::PLATFORM_DEFAULT);
    };
    Ok(DefaultAcs {
        auth: crate::parse_stored_acs(&auth, "friend_policy.access_auth")?,
        anon: crate::parse_stored_acs(&anon, "friend_policy.access_anon")?,
    })
}

/// 改隐私规则：`mutation` 是整串（`"JR"`）或增量（`"-S"` = "谁也别想加我"）。
///
/// 只允许改**自己**的规则；`me` 由调用方从会话里取，不接受前端传的用户 id。
pub fn set_policy(
    conn: &Connection,
    me: &str,
    level: RelationLevel,
    mutation: &str,
    now: i64,
) -> Result<DefaultAcs> {
    let mut current = policy(conn, me)?;
    let slot = match level {
        RelationLevel::Anon => &mut current.anon,
        // Root/None 都落到 auth 档：本域没有比"已认证"更高的私人档，
        // 系统自身的权力由服务端代码路径决定，不由用户表里的位决定。
        _ => &mut current.auth,
    };
    if !slot.is_defined() {
        *slot = match level {
            RelationLevel::Anon => DefaultAcs::PLATFORM_DEFAULT.anon,
            _ => DefaultAcs::PLATFORM_DEFAULT.auth,
        };
    }
    slot.apply_mutation(mutation)?;
    // 交集外的位（UNSET 之类）不该被写进库里。
    *slot = slot.masked();
    conn.execute(
        "INSERT INTO friend_policy(user_id, access_auth, access_anon, updated_at) \
         VALUES(?1, ?2, ?3, ?4) \
         ON CONFLICT(user_id) DO UPDATE SET access_auth = ?2, access_anon = ?3, updated_at = ?4",
        params![me, current.auth.to_flags(), current.anon.to_flags(), now],
    )?;
    audit(conn, me, me, "friend.policy", now)?;
    Ok(current)
}

/// `actor` 相对 `target` 是哪一档访问者（对应上游按 `authLvl` + 关系选默认位）。
///
/// 这里没有"用户存在与否"的知识（那是 identity 域），所以档位只看**关系形状**：
/// 互为好友或同处一个未解散的群 → [`RelationLevel::Auth`]，否则 [`RelationLevel::Anon`]。
pub fn level_toward(conn: &Connection, actor: &str, target: &str) -> Result<RelationLevel> {
    if actor == target {
        return Ok(RelationLevel::Root);
    }
    if are_friends(conn, actor, target)? {
        return Ok(RelationLevel::Auth);
    }
    let shared: i64 = conn.query_row(
        "SELECT COUNT(*) FROM group_members a \
         JOIN group_members b ON b.group_id = a.group_id \
         JOIN group_meta m ON m.group_id = a.group_id \
         WHERE a.user_id = ?1 AND b.user_id = ?2 AND m.dissolved_at IS NULL",
        params![actor, target],
        |r| r.get(0),
    )?;
    if shared > 0 {
        return Ok(RelationLevel::Auth);
    }
    Ok(RelationLevel::Anon)
}

/// `granter` 手里授予 `peer` 的那把位（还没算 `peer` 自己要的）。
///
/// 优先级照抄上游 `ownSub`/`anotherUserSub`：**显式授予 > 类目默认**，
/// 但拉黑永远在最前面短路——上游是 `ErrPermissionDenied`，这里是 `NONE`。
pub fn given_to(conn: &Connection, granter: &str, peer: &str) -> Result<Acs> {
    if blocked_either(conn, granter, peer)? {
        return Ok(Acs::NONE);
    }
    let stored = stored_acs(conn, granter, peer)?.given;
    if stored.is_defined() {
        return Ok(stored.masked());
    }
    // 没显式说过：好友按一对一默认（`ModeCP2P`），其余按对方的隐私规则。
    if are_friends(conn, granter, peer)? {
        return Ok(Acs::P2P);
    }
    Ok(policy(conn, granter)?.select(level_toward(conn, peer, granter)?))
}

/// `me` 自己主动要的那把位（`ModeWant`）。没人写过就是"能要的都想要"。
///
/// 默认给 `FULL` 而不是 `NONE` 是有意的：want 只会**收窄** given，
/// 交集里出不来的位本来就没有；把缺省 want 读成 `NONE` 会让所有
/// 从没动过"免打扰/屏蔽"的存量关系一起变成"看不见"。
pub fn want_of(conn: &Connection, me: &str, peer: &str) -> Result<Acs> {
    let stored = stored_acs(conn, me, peer)?.want;
    Ok(if stored.is_defined() {
        stored.masked()
    } else {
        Acs::FULL
    })
}

/// 累积权限：`me` 对 `peer` 实际拥有哪些位。**上游 `modeGiven & modeWant`**。
pub fn acs_toward(conn: &Connection, me: &str, peer: &str) -> Result<Acs> {
    let given = given_to(conn, peer, me)?;
    let want = want_of(conn, me, peer)?;
    Ok(Acs::cumulative(given, want))
}

/// `actor` 能不能把 `target` 加进来（加好友、拉进群共用这一条）。
///
/// 判定的是 **target 授予 actor 的 `S` 位**——"谁能加谁"的权力在被加方手里，
/// 不在发起方。拉黑同样在这里出局（`given_to` 已经把 `S` 关掉）。
pub fn may_add(conn: &Connection, actor: &str, target: &str) -> Result<bool> {
    if actor == target {
        return Ok(true);
    }
    Ok(given_to(conn, target, actor)?.is_sharer())
}

/// `viewer` 能不能看到 `target` 的内容/资料（`R` 位）。
pub fn may_see(conn: &Connection, viewer: &str, target: &str) -> Result<bool> {
    Ok(acs_toward(conn, viewer, target)?.is_reader())
}

/// 自己这一侧改位：免打扰（`-P`）、屏蔽对方动态（`-R`）、自禁（`-J`）。
///
/// 只能改 `want`。上游同一条纪律：**订阅方不能放大自己手里的 `given`**，
/// 否则"我把对方屏蔽了"和"我把对方给我的权限改了"就成了同一件事。
pub fn set_want(conn: &Connection, me: &str, peer: &str, mutation: &str, now: i64) -> Result<Acs> {
    if me == peer {
        return Err(RelError::BadInput("self relation"));
    }
    let mut want = want_of(conn, me, peer)?;
    want.apply_mutation(mutation)?;
    let given = stored_acs(conn, me, peer)?.given;
    upsert_acs(conn, me, peer, want.masked(), given, now)?;
    audit(conn, me, peer, "friend.want", now)?;
    Ok(want.masked())
}

/// 授予对方位（`given` 方向）。一对一里就是"我给 ta 开多少"。
///
/// 抄上游 `anotherUserSub` 里 P2P 的那两条夹紧：
/// `modeGiven = (modeGiven & ModeCP2P) | ModeApprove`——
/// 不能授出一对一范畴之外的位（`S`/`D`/`O` 在单聊里没有意义），
/// 而且**批准权摘不掉**（否则一方能把另一方锁死在"只能读"上还不许对方放行）。
pub fn grant(
    conn: &Connection,
    granter: &str,
    peer: &str,
    mutation: &str,
    now: i64,
) -> Result<Acs> {
    if granter == peer {
        return Err(RelError::BadInput("self relation"));
    }
    if blocked_either(conn, granter, peer)? {
        return Err(RelError::Forbidden("blocked"));
    }
    let base = match stored_acs(conn, granter, peer)?.given {
        stored if stored.is_defined() => stored,
        // 从默认位出发，避免"第一次授权 = 只给增量里那几个位"。
        _ => default_grant(conn, granter, peer)?,
    };
    let mut next = base;
    next.apply_mutation(mutation)?;
    let next = clamp_p2p(next);
    let want = stored_acs(conn, granter, peer)?.want;
    upsert_acs(conn, granter, peer, want, next, now)?;
    audit(conn, granter, peer, "friend.grant", now)?;
    Ok(next)
}

/// 上游的 `ModeCP2P` 夹紧 + `| ModeApprove`。
fn clamp_p2p(given: Acs) -> Acs {
    given.only(Acs::P2P.bits()).with(Acs::APPROVE).masked()
}

/// `given_to` 的默认部分，抽出来给 [`grant`] 复用。
fn default_grant(conn: &Connection, granter: &str, peer: &str) -> Result<Acs> {
    if are_friends(conn, granter, peer)? {
        return Ok(Acs::P2P);
    }
    Ok(policy(conn, granter)?.select(level_toward(conn, peer, granter)?))
}

/// 解除自禁：重新订阅时把 want 抬到"不比默认差"。
///
/// 逐行对应上游 `ownSub` 里那段注释 *"Set permissions NO WORSE than default,
/// but possibly better (admin or owner banned himself)"*：`!oldWant.isJoiner()`
/// 时执行 `modeWant = modeGiven | accessFor(lvl)`。**为什么单独做一个函数**：
/// 自禁是用户自己关的 J，别人给他开的位不该跟着一起丢；如果简单地
/// `set_want("+J")`，那些年被授予过的额外位仍然缺着，"解除屏蔽"解不干净。
pub fn rejoin(conn: &Connection, me: &str, peer: &str, now: i64) -> Result<Acs> {
    let old_want = want_of(conn, me, peer)?;
    if old_want.is_joiner() {
        return Ok(old_want);
    }
    let given = given_to(conn, peer, me)?;
    let next = given.union(default_grant(conn, peer, me)?).masked();
    let stored_given = stored_acs(conn, me, peer)?.given;
    upsert_acs(conn, me, peer, next, stored_given, now)?;
    audit(conn, me, peer, "friend.rejoin", now)?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;

    #[tokio::test]
    async fn duplicate_send_returns_the_same_row() {
        let conn = db();
        let a = send(&conn, "u1", "u2", "hi", 1_000).unwrap();
        let b = send(&conn, "u1", "u2", "hi again", 2_000).unwrap();
        let (SendOutcome::Created(first), SendOutcome::Duplicate(second)) = (a, b) else {
            panic!("第二次必须是 Duplicate");
        };
        assert_eq!(first.id, second.id);
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM friend_requests", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "去重：同向重复申请不产生第二行");
    }

    #[tokio::test]
    async fn reverse_request_auto_accepts() {
        let conn = db();
        send(&conn, "u1", "u2", "", 1_000).unwrap();
        let out = send(&conn, "u2", "u1", "", 2_000).unwrap();
        assert!(matches!(out, SendOutcome::AutoAccepted(_)));
        assert!(are_friends(&conn, "u1", "u2").unwrap());
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM friends", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2, "好友关系是两行，各持备注/星标");
    }

    #[tokio::test]
    async fn concurrent_accept_creates_one_pair() {
        let conn = db();
        let SendOutcome::Created(req) = send(&conn, "u1", "u2", "", 1_000).unwrap() else {
            panic!("created");
        };
        accept(&conn, "u2", &req.id, 1_100).unwrap();
        assert!(matches!(
            accept(&conn, "u2", &req.id, 1_200),
            Err(RelError::Conflict(_))
        ));
        assert!(are_friends(&conn, "u1", "u2").unwrap());
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM friends", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 2);
    }

    #[tokio::test]
    async fn only_addressee_can_accept() {
        let conn = db();
        let SendOutcome::Created(req) = send(&conn, "u1", "u2", "", 1_000).unwrap() else {
            panic!("created");
        };
        assert!(matches!(
            accept(&conn, "u3", &req.id, 1_100),
            Err(RelError::Forbidden(_))
        ));
        assert!(matches!(
            reject(&conn, "u1", &req.id, 1_100),
            Err(RelError::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn block_wins_over_everything() {
        let conn = db();
        let SendOutcome::Created(req) = send(&conn, "u1", "u2", "", 1_000).unwrap() else {
            panic!("created");
        };
        block(&conn, "u2", "u1", 1_100).unwrap();
        // 申请被清掉，再发直接被拒。
        assert!(load(&conn, &req.id).unwrap().is_none());
        assert!(matches!(
            send(&conn, "u1", "u2", "", 1_200),
            Err(RelError::Forbidden("blocked"))
        ));
        assert!(
            matches!(
                send(&conn, "u2", "u1", "", 1_200),
                Err(RelError::Forbidden("blocked"))
            ),
            "拉黑是双向闸门：拉黑方也不能再发起"
        );
    }

    #[tokio::test]
    async fn block_removes_friendship_and_unblock_does_not_restore() {
        let conn = db();
        send(&conn, "u1", "u2", "", 1_000).unwrap();
        send(&conn, "u2", "u1", "", 1_100).unwrap();
        assert!(are_friends(&conn, "u1", "u2").unwrap());
        block(&conn, "u1", "u2", 1_200).unwrap();
        assert!(!are_friends(&conn, "u1", "u2").unwrap());
        unblock(&conn, "u1", "u2", 1_300).unwrap();
        assert!(!are_friends(&conn, "u1", "u2").unwrap());
        assert!(!is_blocked(&conn, "u1", "u2").unwrap());
    }

    #[tokio::test]
    async fn blocked_either_via_is_symmetric_and_matches_connection_wrapper() {
        let conn = db();
        // 无拉黑：两个方向都为 false（RelExec 端口与 rusqlite 直连包装一致）。
        assert!(!blocked_either_via(&conn, "u1", "u2").await.unwrap());
        assert!(!blocked_either(&conn, "u1", "u2").unwrap());

        // u1 拉黑 u2：双向查询都命中，且不区分是哪一侧。
        block(&conn, "u1", "u2", 1_000).unwrap();
        assert!(blocked_either_via(&conn, "u1", "u2").await.unwrap());
        assert!(blocked_either_via(&conn, "u2", "u1").await.unwrap());
        assert!(blocked_either(&conn, "u2", "u1").unwrap());

        // 无关第三方不受影响。
        assert!(!blocked_either_via(&conn, "u1", "u3").await.unwrap());
        assert!(!blocked_either_via(&conn, "u3", "u2").await.unwrap());
    }

    #[tokio::test]
    async fn is_blocked_via_is_directional_and_matches_wrapper() {
        let conn = db();
        // 无拉黑：方向敏感查询两个方向都为 false（RelExec 端口与直连包装一致）。
        assert!(!is_blocked_via(&conn, "u1", "u2").await.unwrap());
        assert!(!is_blocked(&conn, "u1", "u2").unwrap());

        // u1 拉黑 u2：仅 u1→u2 命中，反向 u2→u1 不命中（不做双向合并）。
        block(&conn, "u1", "u2", 1_000).unwrap();
        assert!(is_blocked_via(&conn, "u1", "u2").await.unwrap());
        assert!(is_blocked(&conn, "u1", "u2").unwrap());
        assert!(!is_blocked_via(&conn, "u2", "u1").await.unwrap());
        assert!(!is_blocked(&conn, "u2", "u1").unwrap());

        // 第三方不受影响。
        assert!(!is_blocked_via(&conn, "u1", "u3").await.unwrap());
        assert!(!is_blocked_via(&conn, "u3", "u2").await.unwrap());
    }

    #[tokio::test]
    async fn blocked_ids_via_orders_by_created_at_and_isolates_users() {
        let conn = db();

        // 无拉黑：空列表。
        assert!(blocked_ids_via(&conn, "u5").await.unwrap().is_empty());

        // 故意按乱序时间戳插入 u2@1000、u3@2000、u4@1500：结果必须按
        // created_at 升序（u2,u4,u3），而不是插入顺序或 rowid。
        block(&conn, "u1", "u2", 1_000).unwrap();
        block(&conn, "u1", "u3", 2_000).unwrap();
        block(&conn, "u1", "u4", 1_500).unwrap();
        assert_eq!(
            blocked_ids_via(&conn, "u1").await.unwrap(),
            vec!["u2".to_string(), "u4".to_string(), "u3".to_string()]
        );

        // 用户隔离：u2 自己拉黑 u1，只返回 u2 的列表，不混入 u1 的拉黑集合。
        block(&conn, "u2", "u1", 3_000).unwrap();
        assert_eq!(
            blocked_ids_via(&conn, "u2").await.unwrap(),
            vec!["u1".to_string()]
        );
        // u1 的列表不受 u2 拉黑影响，顺序保持不变。
        assert_eq!(
            blocked_ids_via(&conn, "u1").await.unwrap(),
            vec!["u2".to_string(), "u4".to_string(), "u3".to_string()]
        );
    }

    #[tokio::test]
    async fn block_write_via_is_idempotent_directional_and_deletes() {
        let conn = db();
        // 首次写入命中 1 行，方向判定为 true。
        let n = insert_block_via(&conn, "u1", "u2", 1_000).await.unwrap();
        assert_eq!(n, 1);
        assert!(is_blocked_via(&conn, "u1", "u2").await.unwrap());
        // 重复拉黑走 INSERT OR IGNORE：0 行但 Ok（幂等，不触发唯一约束错误）。
        let n = insert_block_via(&conn, "u1", "u2", 1_100).await.unwrap();
        assert_eq!(n, 0);
        assert!(is_blocked_via(&conn, "u1", "u2").await.unwrap());
        // 方向隔离：反向未被拉黑。
        assert!(!is_blocked_via(&conn, "u2", "u1").await.unwrap());

        // 按方向删除命中 1 行，之后判定为 false；重复删除返回 0 且 Ok。
        let n = delete_block_via(&conn, "u1", "u2").await.unwrap();
        assert_eq!(n, 1);
        assert!(!is_blocked_via(&conn, "u1", "u2").await.unwrap());
        let n = delete_block_via(&conn, "u1", "u2").await.unwrap();
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn friend_request_write_vias_match_platform_state_machine() {
        let conn = db();

        // 新建 pending 申请：命中 1 行，load 可读出 pending 与附言。
        let n = insert_friend_request_via(&conn, "r1", "u1", "u2", "你好", 1_000)
            .await
            .unwrap();
        assert_eq!(n, 1);
        let req = load(&conn, "r1").unwrap().unwrap();
        assert_eq!(req.status, Status::Pending);
        assert_eq!(req.message, "你好");

        // 条件接受：首次命中 1 行，重复接受 0 行（pending 已被抢占）。
        assert_eq!(accept_friend_request_via(&conn, "r1").await.unwrap(), 1);
        assert_eq!(accept_friend_request_via(&conn, "r1").await.unwrap(), 0);
        assert_eq!(load(&conn, "r1").unwrap().unwrap().status, Status::Accepted);

        // 拒绝走平台字面量 'declined'（富命令模型用 'rejected'，薄 via 不转换）。
        insert_friend_request_via(&conn, "r2", "u1", "u3", "", 1_100)
            .await
            .unwrap();
        assert_eq!(decline_friend_request_via(&conn, "r2").await.unwrap(), 1);
        assert_eq!(decline_friend_request_via(&conn, "r2").await.unwrap(), 0);
        let status: String = conn
            .query_row(
                "SELECT status FROM friend_requests WHERE id = ?1",
                ["r2"],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(status, "declined");

        // 平台 reopen 无旧状态守卫：declined 行也被无条件置回 pending 并更新附言/时间。
        assert_eq!(
            reopen_friend_request_via(&conn, "r2", "再申请", 1_200)
                .await
                .unwrap(),
            1
        );
        let req = load(&conn, "r2").unwrap().unwrap();
        assert_eq!(req.status, Status::Pending);
        assert_eq!(req.message, "再申请");
        assert_eq!(req.created_at, 1_200);

        // ensure_friend 单向幂等：首次 1 行，重复 0 行；薄 via 不自动写反向。
        assert_eq!(
            ensure_friend_via(&conn, "u1", "u2", "request", 1_300)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            ensure_friend_via(&conn, "u1", "u2", "request", 1_400)
                .await
                .unwrap(),
            0
        );
        let friend_count = |a: &str, b: &str| -> i64 {
            conn.query_row(
                "SELECT COUNT(*) FROM friends WHERE user_id = ?1 AND friend_id = ?2",
                [a, b],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(friend_count("u1", "u2"), 1);
        assert_eq!(friend_count("u2", "u1"), 0, "双向由平台接受流程调用两次");

        // 备注按方向更新；不存在的方向命中 0 行。
        assert_eq!(
            set_friend_remark_via(&conn, "老板", "u1", "u2")
                .await
                .unwrap(),
            1
        );
        let remark: String = conn
            .query_row(
                "SELECT remark FROM friends WHERE user_id = 'u1' AND friend_id = 'u2'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remark, "老板");
        assert_eq!(
            set_friend_remark_via(&conn, "x", "u9", "u8").await.unwrap(),
            0
        );

        // 单向删除：命中 1 行，重复删除 0 行。
        assert_eq!(delete_friend_via(&conn, "u1", "u2").await.unwrap(), 1);
        assert_eq!(delete_friend_via(&conn, "u1", "u2").await.unwrap(), 0);
        assert_eq!(friend_count("u1", "u2"), 0);
    }

    #[tokio::test]
    async fn friend_meta_patch_via_coalesces_partial_fields_and_reports_zero_rows() {
        let conn = db();
        // 平台 friends 表的成员私有元数据列（relations 富模型用 friend_tag 表，
        // 薄 via 直接执行平台口径 SQL）；测试库补出同名列以模拟平台形状。
        conn.execute_batch(
            "ALTER TABLE friends ADD COLUMN tags TEXT NOT NULL DEFAULT '[]'; \
             ALTER TABLE friends ADD COLUMN friend_group TEXT NOT NULL DEFAULT '';",
        )
        .unwrap();
        assert_eq!(
            ensure_friend_via(&conn, "u1", "u2", "request", 1_000)
                .await
                .unwrap(),
            1
        );

        // 全量覆盖：星标 / 标签 JSON / 分组同时写入。
        assert_eq!(
            patch_friend_meta_via(&conn, "u1", "u2", Some(1), Some("[\"同事\"]"), Some("工作"))
                .await
                .unwrap(),
            1
        );
        let read_meta = || {
            conn.query_row(
                "SELECT starred, tags, friend_group FROM friends \
                 WHERE user_id = ?1 AND friend_id = ?2",
                ["u1", "u2"],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .unwrap()
        };
        assert_eq!(
            read_meta(),
            (1, "[\"同事\"]".to_string(), "工作".to_string())
        );

        // 局部 PATCH：starred/tags 传 None（SQL NULL）由 COALESCE 保留，仅改分组。
        assert_eq!(
            patch_friend_meta_via(&conn, "u1", "u2", None, None, Some("新组"))
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            read_meta(),
            (1, "[\"同事\"]".to_string(), "新组".to_string())
        );

        // 仅改星标为 0：tags/分组保留（COALESCE 区分 None 与显式 0）。
        assert_eq!(
            patch_friend_meta_via(&conn, "u1", "u2", Some(0), None, None)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            read_meta(),
            (0, "[\"同事\"]".to_string(), "新组".to_string())
        );

        // 不存在的方向命中 0 行（平台据此 ensure_updated 转 NotFound）。
        assert_eq!(
            patch_friend_meta_via(&conn, "u9", "u8", Some(1), None, None)
                .await
                .unwrap(),
            0
        );
        // 方向隔离：反向无好友行同样 0 行，不影响 u1→u2。
        assert_eq!(
            patch_friend_meta_via(&conn, "u2", "u1", Some(1), None, None)
                .await
                .unwrap(),
            0
        );
        assert_eq!(read_meta().0, 0);
    }

    #[tokio::test]
    async fn already_friends_is_not_an_error() {
        let conn = db();
        send(&conn, "u1", "u2", "", 1_000).unwrap();
        send(&conn, "u2", "u1", "", 1_100).unwrap();
        assert_eq!(
            send(&conn, "u1", "u2", "", 1_200).unwrap(),
            SendOutcome::AlreadyFriends
        );
    }

    #[tokio::test]
    async fn reapply_after_reject_reuses_the_row() {
        let conn = db();
        let SendOutcome::Created(first) = send(&conn, "u1", "u2", "one", 1_000).unwrap() else {
            panic!("created");
        };
        reject(&conn, "u2", &first.id, 1_100).unwrap();
        let SendOutcome::Created(again) = send(&conn, "u1", "u2", "two", 1_200).unwrap() else {
            panic!("重新申请");
        };
        assert_eq!(again.id, first.id, "UNIQUE(from,to) 只允许一行，复用即可");
        assert_eq!(again.status, Status::Pending);
        assert_eq!(again.message, "two");
    }

    #[tokio::test]
    async fn cancel_and_remove_and_lists() {
        let conn = db();
        assert!(incoming(&conn, "u2", 50).unwrap().is_empty());
        let SendOutcome::Created(req) = send(&conn, "u1", "u2", "", 1_000).unwrap() else {
            panic!("created");
        };
        assert_eq!(incoming(&conn, "u2", 50).unwrap().len(), 1);
        assert_eq!(outgoing(&conn, "u1", 50).unwrap().len(), 1);
        cancel(&conn, "u1", &req.id, 1_100).unwrap();
        assert!(incoming(&conn, "u2", 50).unwrap().is_empty());
        assert!(matches!(
            remove(&conn, "u1", "u2", 1_200),
            Err(RelError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn rejects_bad_input() {
        let conn = db();
        assert!(matches!(
            send(&conn, "u1", "u1", "", 1_000),
            Err(RelError::BadInput(_))
        ));
        let long = "x".repeat(MAX_MESSAGE_CHARS + 1);
        assert!(matches!(
            send(&conn, "u1", "u2", &long, 1_000),
            Err(RelError::BadInput(_))
        ));
        assert!(matches!(
            block(&conn, "u1", "u1", 1_000),
            Err(RelError::BadInput(_))
        ));
        assert!(matches!(
            unblock(&conn, "u1", "u2", 1_000),
            Err(RelError::NotFound(_))
        ));
    }
}
