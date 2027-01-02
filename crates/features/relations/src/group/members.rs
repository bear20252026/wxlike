//! 群成员管理：角色查询、成员列表、角色设置、踢人、退群与解散。
//!
//! 从原 `group.rs` 按"成员管理"职责原样搬来；成员表写入与审计口径不变。

use super::*;
use crate::exec::{RelExec, RelParam};

/// 群内角色（非成员返回 `None`）。
///
/// "这一行存在但 `role` 读不懂"和"这一行不存在"必须分开：把损坏折成 `None`
/// 会让成员被告知"你不是成员"，而排查方向就此指向了错误的地方。
pub fn role_of(conn: &Connection, group_id: &str, user: &str) -> Result<Option<Role>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT role FROM group_members WHERE group_id = ?1 AND user_id = ?2",
            params![group_id, user],
            |r| r.get(0),
        )
        .optional()?;
    match raw {
        None => Ok(None),
        Some(v) => Role::parse(&v)
            .map(Some)
            .ok_or(RelError::Corrupt("group_members.role")),
    }
}
/// 成员 id 列表（owner 在前，其次按入群时间）。
pub fn members(conn: &Connection, group_id: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT user_id FROM group_members WHERE group_id = ?1 \
         ORDER BY CASE role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END, joined_at ASC",
    )?;
    let rows = stmt.query_map(params![group_id], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}
/// 授予/收回角色。只有 owner 能改；把某人设为 owner 即**转让**，原 owner 降为 admin。
pub fn set_role(
    conn: &Connection,
    actor: &str,
    group_id: &str,
    target: &str,
    role: Role,
    now: i64,
) -> Result<()> {
    require_active(conn, group_id)?;
    let actor_role = role_of(conn, group_id, actor)?.ok_or(RelError::Forbidden("not a member"))?;
    if actor_role != Role::Owner {
        return Err(RelError::Forbidden("owner only"));
    }
    if target == actor && role != Role::Owner {
        return Err(RelError::Conflict("owner must transfer or dissolve"));
    }
    let tx = conn.unchecked_transaction()?;
    let n = tx.execute(
        "UPDATE group_members SET role = ?3 WHERE group_id = ?1 AND user_id = ?2",
        params![group_id, target, role.as_str()],
    )?;
    if n == 0 {
        return Err(RelError::NotFound("member"));
    }
    // 角色一改，那一行的 `mode_given` 就按新角色重写成缺省位。
    //
    // 为什么必须重写而不是留着：位是比角色更细的真相，但**角色变更是用户对
    // "这个人是什么"的显式裁决**，留着旧的显式行会出现"降级成 member 却仍带 A"
    // 这种两套真相打架的行（`role_cap` 的读时夹紧只是兜底，不是同步机制）。
    // 副作用是随角色变更一起清掉单独授予的 S——要恢复就再 `grant_member("+S")`。
    let (target_want, _) = stored_member_acs(&tx, group_id, target)?;
    upsert_member_acs(&tx, group_id, target, target_want, acs_of_role(role), now)?;
    if role == Role::Owner {
        let (actor_want, _) = stored_member_acs(&tx, group_id, actor)?;
        upsert_member_acs(
            &tx,
            group_id,
            actor,
            actor_want,
            acs_of_role(Role::Admin),
            now,
        )?;
        tx.execute(
            "UPDATE groups SET owner_uid = ?2 WHERE id = ?1",
            params![group_id, target],
        )?;
        tx.execute(
            "UPDATE group_members SET role = 'admin' WHERE group_id = ?1 AND user_id = ?2",
            params![group_id, actor],
        )?;
    }
    audit(&tx, actor, target, "group.role", now)?;
    tx.commit()?;
    Ok(())
}
/// 踢人。owner 可踢任何人（除自己）；admin 只能踢 member。
///
/// 判定权交给位模型（[`can_kick`]），这里只保留写入。成员行与位行**一起删**：
/// 残留的 `mode_given` 行会在他被重新拉进群时复活旧的 S/A 特权，
/// 而上游删除订阅时是把两个 mode 一起带走的。
pub fn kick(conn: &Connection, actor: &str, group_id: &str, target: &str, now: i64) -> Result<()> {
    require_active(conn, group_id)?;
    // 读取顺序是钉死的：**先发起方、后目标**。
    // * 发起方那一行存在但 `role` 读不懂 → `Corrupt` 必须先冒出来
    //   （`tests/corrupt_rows.rs`），不能被"目标不在群里"的 NotFound 抢掉；
    // * 目标根本不是成员 → `NotFound`（`tests/group_rbac.rs`）：approver 已经
    //   知道群里有谁，"没这个人"与"你没权力"必须是两种答案。
    role_of(conn, group_id, actor)?.ok_or(RelError::Forbidden("not a member"))?;
    role_of(conn, group_id, target)?.ok_or(RelError::NotFound("member"))?;
    if !can_kick(conn, group_id, actor, target)? {
        return Err(RelError::Forbidden("insufficient role"));
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM group_members WHERE group_id = ?1 AND user_id = ?2",
        params![group_id, target],
    )?;
    forget_member_acs(&tx, group_id, target)?;
    tx.commit()?;
    audit(conn, actor, target, "group.kick", now)?;
    Ok(())
}
/// 退群。owner 不能直接退（否则群无人负责），必须先转让或解散。
pub fn leave(conn: &Connection, user: &str, group_id: &str, now: i64) -> Result<()> {
    require_active(conn, group_id)?;
    match role_of(conn, group_id, user)? {
        None => return Err(RelError::NotFound("member")),
        Some(Role::Owner) => return Err(RelError::Conflict("owner must transfer or dissolve")),
        Some(_) => {}
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM group_members WHERE group_id = ?1 AND user_id = ?2",
        params![group_id, user],
    )?;
    forget_member_acs(&tx, group_id, user)?;
    tx.commit()?;
    audit(conn, user, group_id, "group.leave", now)?;
    Ok(())
}

/// 群成员写入的唯一 SQL：幂等加入（主键冲突时忽略，重复加入不报错）。
///
/// 与平台 `repo::groups::insert_member` 逐字一致：`my_remark` 落默认空串，
/// `ON CONFLICT(group_id, user_id) DO NOTHING` 同时兼容 SQLite/PG（区别于本
/// 模块命令路径 `join` 使用的 SQLite 专属 `INSERT OR IGNORE`）。
const INSERT_GROUP_MEMBER_SQL: &str =
    "INSERT INTO group_members(group_id, user_id, role, my_remark, joined_at) \
     VALUES(?1, ?2, ?3, '', ?4) ON CONFLICT(group_id, user_id) DO NOTHING";

/// 经 [`RelExec`] 幂等写入一条群成员关系，返回受影响行数（重复加入为 0，
/// 调用方按幂等处理，不把 0 行当错误）。
pub async fn insert_group_member_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
    role: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        INSERT_GROUP_MEMBER_SQL,
        &[
            RelParam::Text(group_id.to_string()),
            RelParam::Text(user_id.to_string()),
            RelParam::Text(role.to_string()),
            RelParam::Int(now),
        ],
    )
    .await
}

/// 群成员删除的唯一 SQL：按群 + 用户方向删除，返回受影响行数（非成员为 0）。
const DELETE_GROUP_MEMBER_SQL: &str =
    "DELETE FROM group_members WHERE group_id = ?1 AND user_id = ?2";

/// 经 [`RelExec`] 删除一条群成员关系，返回受影响行数（非成员为 0；是否把 0 行
/// 转成错误由调用方决定，平台侧踢人/退群前已做成员与权限校验）。
pub async fn delete_group_member_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    user_id: &str,
) -> Result<usize> {
    exec.exec(
        DELETE_GROUP_MEMBER_SQL,
        &[
            RelParam::Text(group_id.to_string()),
            RelParam::Text(user_id.to_string()),
        ],
    )
    .await
}

// ───────────────────────────────────────────────────────────────────────────
// 平台 `repo::groups` 管理写路径的薄执行变体（2b-8）。
//
// 与本模块富命令 [`set_role`]/[`dissolve`] 不同：富命令自带权限校验、事务、审计与
// 事件；平台域层保留自己的编排（owner/admin 判定、`ensure_updated`、缓存失效、
// 通知），这里逐字执行平台单条 SQL，只替换执行通道，不做额外判定。
// ───────────────────────────────────────────────────────────────────────────

/// 角色任免 UPDATE（平台 `set_member_role`；`?1` 为角色，`?2/?3` 为群 + 用户）。
const SET_GROUP_MEMBER_ROLE_SQL: &str =
    "UPDATE group_members SET role = ?1 WHERE group_id = ?2 AND user_id = ?3";

/// 经 [`RelExec`] 更新成员角色，返回受影响行数（平台据此 `ensure_updated`）。
pub async fn set_group_member_role_via<E: RelExec + ?Sized>(
    exec: &E,
    role: &str,
    group_id: &str,
    user_id: &str,
) -> Result<usize> {
    exec.exec(
        SET_GROUP_MEMBER_ROLE_SQL,
        &[
            RelParam::Text(role.to_string()),
            RelParam::Text(group_id.to_string()),
            RelParam::Text(user_id.to_string()),
        ],
    )
    .await
}

/// 成员个人群备注 UPDATE（平台 `set_my_remark`；`?1` 为备注，`?2/?3` 为群 + 用户）。
const SET_GROUP_MEMBER_REMARK_SQL: &str =
    "UPDATE group_members SET my_remark = ?1 WHERE group_id = ?2 AND user_id = ?3";

/// 经 [`RelExec`] 更新成员个人备注，返回受影响行数（平台据此 `ensure_updated`）。
pub async fn set_group_member_remark_via<E: RelExec + ?Sized>(
    exec: &E,
    remark: &str,
    group_id: &str,
    user_id: &str,
) -> Result<usize> {
    exec.exec(
        SET_GROUP_MEMBER_REMARK_SQL,
        &[
            RelParam::Text(remark.to_string()),
            RelParam::Text(group_id.to_string()),
            RelParam::Text(user_id.to_string()),
        ],
    )
    .await
}

/// 解散软删标记（平台 `mark_dissolved`）。
///
/// 逐字保留平台口径：INSERT 分支把 `visibility` 硬编码为 `'public'`，而
/// ON CONFLICT 分支只更新 `dissolved_at/dissolved_by`（不覆盖既有 visibility）。
/// 富命令 [`dissolve`] 在 INSERT 分支写入当前 visibility，二者在 `group_meta`
/// 已存在（建群必写）的常态下效果一致；薄 via 不套用富命令的 ACS/事件/frozen 流程。
const MARK_GROUP_DISSOLVED_SQL: &str =
    "INSERT INTO group_meta(group_id, visibility, dissolved_at, dissolved_by) \
     VALUES(?1, 'public', ?2, ?3) \
     ON CONFLICT(group_id) DO UPDATE SET dissolved_at = excluded.dissolved_at, \
     dissolved_by = excluded.dissolved_by";

/// 经 [`RelExec`] 写入群解散标记，返回受影响行数。
pub async fn mark_group_dissolved_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    now: i64,
    actor: &str,
) -> Result<usize> {
    exec.exec(
        MARK_GROUP_DISSOLVED_SQL,
        &[
            RelParam::Text(group_id.to_string()),
            RelParam::Int(now),
            RelParam::Text(actor.to_string()),
        ],
    )
    .await
}

/// 解散（owner）。返回需要通知的成员 id（含 owner）。
pub fn dissolve(conn: &Connection, actor: &str, group_id: &str, now: i64) -> Result<Vec<String>> {
    let group = require_active(conn, group_id)?;
    if group.owner_uid != actor {
        return Err(RelError::Forbidden("owner only"));
    }
    let list = members(conn, group_id)?;
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO group_meta(group_id, visibility, dissolved_at, dissolved_by) \
         VALUES(?1, ?2, ?3, ?4) \
         ON CONFLICT(group_id) DO UPDATE SET dissolved_at = ?3, dissolved_by = ?4",
        params![group_id, group.visibility.as_str(), now, actor],
    )?;
    audit(&tx, actor, group_id, "group.dissolve", now)?;
    tx.commit()?;
    Ok(list)
}
