//! 群权限与角色：ACS 权限位、角色上限、成员期望权限、授权 / 转让与审批闸门。
//!
//! 从原 `group.rs` 按"权限与角色"职责原样搬来；权限位视图、越权拒绝与
//! 群主转让的事务顺序不变。

use super::*;

// ───────────────────────────────────────────────────────────────────────────
// 权限位视图（借 Tinode `AccessMode`，定义见 [`crate::port::Acs`]）
//
// `role` 那一列还得留着——平台其它模块与 `group_members.role` 同口径，改它等于
// 改合同。这一层做的是 role 表达不了的那部分：**逐个成员开/关某些位**
// （只读旁观、免打扰、允许某个人拉人、把删除权单独给出去），
// 以及把"能不能拉人/踢人/转让"从三段 `match role` 升级成上游那种**位判定**。
//
// | 上游判定 | 本 crate 的位判定 |
// |---|---|
// | `modeGiven & modeWant` | `member_acs` |
// | `IsSharer()` → 能不能邀人 | `may_invite` |
// | `IsAdmin()` → 能不能给出非默认权限 | `grant_member` |
// | `IsOwner()` → 能不能转让 | `grant_member` 的 owner 分支 |
// | P2P `modeGiven & ModeCP2P 再补 A` | `friend::grant` 的夹紧 |
// ───────────────────────────────────────────────────────────────────────────
/// 角色 → 缺省授予的位。
///
/// | 角色 | 位 | 串 |
/// |---|---|---|
/// | owner | `JRWPASDO` | 上游 `ModeCFull`（255） |
/// | admin | `JRWPAS` | `ModeCPublic \| ModeApprove`（63） |
/// | member | `JRWP` | `ModeCPublic` **去掉 S**（15） |
///
/// **member 为什么比上游少一个 `S`**：上游 `ModeCPublic` 里普通成员可以邀人，
/// 本平台的产品口径（模块头的权限矩阵）是"member 拉人 = ✗"。缺省位因此收紧一格，
/// 需要放开时由 owner/admin 用 [`grant_member`] 单独给某个人 `+S`——
/// 差异登记在 `third_party/reviews/patches/UP-TINODE-relations-acs.md`。
pub fn acs_of_role(role: Role) -> Acs {
    match role {
        Role::Owner => Acs::FULL,
        Role::Admin => Acs::PUBLIC.with(Acs::APPROVE),
        Role::Member => Acs::PUBLIC.without(Acs::SHARE),
    }
}
/// 某个角色**能被授予**的上限位。
///
/// 显式授予的位串（[`grant_member`]）与读入库存的 `mode_given` 都要过这一层夹：
///
/// * `owner` → 全部（只有 ta 能把 `O` 给出去，见上游 `attempt to transfer
///   ownership by non-owner`）；
/// * `admin` → 除 `O` 之外全开；
/// * `member` → `JRWPS`——比 [`acs_of_role`] 的缺省多一格 `S`。
///
/// `S` 是本平台刻意留出的**比角色更细的那一格**："允许这个成员拉人进群，
/// 但不给他审批/踢人权"。角色枚举表达不了，位能。缺省不开，开了也不会改
/// `role` 标签（`role` 仍是平台其它模块读的兼容列）。
/// `O` 永远不能凭空出现在 member/admin 的行里：库里真出现了就是坏数据，
/// 读的时候直接抹掉——宁可少权限，也不让一行坏数据造出第二个群主。
fn role_cap(role: Role) -> Acs {
    match role {
        Role::Owner => Acs::FULL,
        Role::Admin => Acs::PUBLIC.with(Acs::APPROVE).with(Acs::DELETE),
        Role::Member => Acs::PUBLIC,
    }
}
/// 读 `group_member_acs` 一行；没有行 = `(UNSET, UNSET)`。
///
/// 与 `friend::stored_acs` 同一条纪律：存在但读不懂 → [`RelError::Corrupt`]，
/// 绝不折成"没权限"（会把好数据判成屏蔽）也绝不折成"全权限"。
pub(super) fn stored_member_acs(
    conn: &Connection,
    group_id: &str,
    user: &str,
) -> Result<(Acs, Acs)> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT mode_want, mode_given FROM group_member_acs WHERE group_id = ?1 AND user_id = ?2",
            params![group_id, user],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((want, given)) = row else {
        return Ok((Acs::UNSET, Acs::UNSET));
    };
    Ok((
        member_parse(&want, "group_member_acs.mode_want")?,
        member_parse(&given, "group_member_acs.mode_given")?,
    ))
}
fn member_parse(raw: &str, what: &'static str) -> Result<Acs> {
    if raw.is_empty() {
        return Ok(Acs::UNSET);
    }
    Acs::parse(raw).map_err(|_| RelError::Corrupt(what))
}
pub(super) fn upsert_member_acs(
    conn: &Connection,
    group_id: &str,
    user: &str,
    want: Acs,
    given: Acs,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO group_member_acs(group_id, user_id, mode_want, mode_given, updated_at) \
         VALUES(?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT(group_id, user_id) DO UPDATE SET mode_want = ?3, mode_given = ?4, updated_at = ?5",
        params![group_id, user, want.to_flags(), given.to_flags(), now],
    )?;
    Ok(())
}
/// 群授予 `user` 的位（还没算 ta 自己要的）。
///
/// 三档，与上游 `accessFor` + `anotherUserSub` 一致：
/// 1. 显式行里的 `mode_given`；
/// 2. 成员：按角色缺省（[`acs_of_role`]）；解散的群整群降为只读
///    （上游 `isReadOnly()` 之后任何写操作都 `ErrPermissionDenied`）；
/// 3. 非成员：公开且未解散 → `JR`（[`Acs::READ_ONLY`]，看得见进不来），
///    私有 → `N`。
fn given_of_member(conn: &Connection, group: &Group, user: &str) -> Result<Acs> {
    // 解散或管理端冻结 → 整群只读（冻结可经 unfreeze 恢复，解散不可）。
    let read_only = group.dissolved || group.frozen;
    let (_, stored) = stored_member_acs(conn, &group.id, user)?;
    if stored.is_defined() {
        // 显式授予也要被角色上限夹住：member 行里写着 `O` 是坏数据，不是特权。
        let cap = role_cap(role_of(conn, &group.id, user)?.unwrap_or(Role::Member));
        let given = stored.only(cap.bits()).masked();
        return Ok(if read_only {
            given.only(Acs::JOIN | Acs::READ)
        } else {
            given
        });
    }
    match role_of(conn, &group.id, user)? {
        Some(role) => Ok(if read_only {
            acs_of_role(role).only(Acs::JOIN | Acs::READ)
        } else {
            acs_of_role(role)
        }),
        None if group.dissolved => Ok(Acs::NONE),
        None => Ok(if group.visibility == Visibility::Public {
            Acs::READ_ONLY
        } else {
            Acs::NONE
        }),
    }
}
/// 我自己要进来的位（订阅方）。缺省 = 全都要（见 `friend::want_of` 的同款理由）。
pub fn member_want(conn: &Connection, group_id: &str, user: &str) -> Result<Acs> {
    let (want, _) = stored_member_acs(conn, group_id, user)?;
    Ok(if want.is_defined() {
        want.masked()
    } else {
        Acs::FULL
    })
}
/// 累积权限：`given & want`。**"谁能看到谁"在群里的唯一算法**。
pub fn member_acs(conn: &Connection, group_id: &str, user: &str, group: &Group) -> Result<Acs> {
    let given = given_of_member(conn, group, user)?;
    let want = member_want(conn, group_id, user)?;
    Ok(Acs::cumulative(given, want))
}
/// `actor` 能不能把 `target` 踢出去（上游的 A/O 判定，替代三段 `match role`）。
///
/// 规则：`actor` 必须有 `A`（approver）；`actor` 不是 owner 时，
/// **不能动同样有 `A` 或 `O` 的人**（admin 只能踢 member）；owner 不能踢自己。
pub fn can_kick(conn: &Connection, group_id: &str, actor: &str, target: &str) -> Result<bool> {
    let group = load(conn, group_id)?;
    // 两边都必须在成员表里。公开群的非成员手里有 `JR`（[`given_of_member`] 的
    // 第三档），那是"能被看见"，不是"在群里"——不先卡成员身份，owner 就能
    // "踢"一个从没进来过的陌生人。
    if role_of(conn, group_id, actor)?.is_none() || role_of(conn, group_id, target)?.is_none() {
        return Ok(false);
    }
    let mine = member_acs(conn, group_id, actor, &group)?;
    let theirs = member_acs(conn, group_id, target, &group)?;
    Ok(actor != target
        && mine.is_approver()
        && theirs.is_joiner()
        && (mine.is_owner() || !(theirs.is_approver() || theirs.is_owner())))
}
/// 逐个成员授予/收窄位。
///
/// 三条上游纪律一条不落（`anotherUserSub`）：
/// * 没有 `S` 的人连邀人都做不了，更别提交改权限；
/// * **只有 O/A 能写明确的位串**（`sharer cannot set explicit modeGiven`）：
///   增量（带 `+`/`-`）谁都能表达"我想要"，整串赋值是特权操作；
/// * **只有 owner 能给出 `O`**（`attempt to transfer ownership by non-owner`），
///   给出 `O` 即转让，原 owner 的 `O` 位连同 `A` 一起收回（上游 `ownerChange`
///   是把 `ModeOwner` 从 want/given 两边 `&^` 掉，本平台让 `role` 同步降级，
///   免得两套真相并存）。
pub fn grant_member(
    conn: &Connection,
    actor: &str,
    group_id: &str,
    target: &str,
    mutation: &str,
    now: i64,
) -> Result<Acs> {
    let group = require_active(conn, group_id)?;
    let mine = member_acs(conn, group_id, actor, &group)?;
    let explicit = check_approver(&mine, mutation)?;
    let (target_want, next) = next_acs(conn, group_id, target, &group, mutation, explicit, &mine)?;
    check_ceiling(conn, group_id, target, &group, next)?;

    let tx = conn.unchecked_transaction()?;
    upsert_member_acs(&tx, group_id, target, target_want, next, now)?;
    if next.is_owner() && group.owner_uid != target {
        transfer_ownership(&tx, group_id, target, &group, now)?;
    }
    audit(&tx, actor, target, "group.grant", now)?;
    tx.commit()?;
    Ok(next)
}
/// 操作者校验；返回这次是否为"整串赋值"（带显式位串，而非 `+`/`-` 增量）。
fn check_approver(mine: &Acs, mutation: &str) -> Result<bool> {
    if !mine.is_sharer() {
        return Err(RelError::Forbidden("approver has no permission"));
    }
    let explicit = !mutation.is_empty() && !mutation.contains(['+', '-']);
    if explicit && !mine.is_admin() {
        return Err(RelError::Forbidden("sharer cannot set explicit modeGiven"));
    }
    Ok(explicit)
}
/// 目标的新位串：取现状 → 应用增量 → 掩码，并守住"不静默 ban / 不越权转让"。
fn next_acs(
    conn: &Connection,
    group_id: &str,
    target: &str,
    group: &Group,
    mutation: &str,
    explicit: bool,
    mine: &Acs,
) -> Result<(Acs, Acs)> {
    let (target_want, target_given) = stored_member_acs(conn, group_id, target)?;
    let base = if target_given.is_defined() {
        target_given
    } else {
        given_of_member(conn, group, target)?
    };
    let mut next = base;
    next.apply_mutation(mutation)?;
    let next = next.masked();
    if !next.is_joiner() && !explicit {
        // `-J` 由 approver 表达"把人踢出去"，走 kick；这里拒绝静默 ban。
        return Err(RelError::BadInput("use kick to revoke join"));
    }
    if next.is_owner() && !mine.is_owner() {
        return Err(RelError::Forbidden("attempt to transfer ownership"));
    }
    Ok((target_want, next))
}
/// 新位串不能超过目标角色上限；转让是唯一允许 `O` 越过上限的例外。
fn check_ceiling(
    conn: &Connection,
    group_id: &str,
    target: &str,
    group: &Group,
    next: Acs,
) -> Result<()> {
    let transferring = next.is_owner() && group.owner_uid != target;
    let ceiling = role_cap(role_of(conn, group_id, target)?.unwrap_or(Role::Member));
    let ceiling = if transferring {
        ceiling.with(Acs::OWNER)
    } else {
        ceiling
    };
    if next.better_than(ceiling) {
        return Err(RelError::Forbidden("grant exceeds role ceiling"));
    }
    Ok(())
}
/// 转让：老 owner 的位与角色一起降回 admin（见 `grant_member` 头的说明）。
fn transfer_ownership(
    tx: &Connection,
    group_id: &str,
    target: &str,
    group: &Group,
    now: i64,
) -> Result<()> {
    let (old_want, old_given) = stored_member_acs(tx, group_id, &group.owner_uid)?;
    let demote = |a: Acs| -> Acs {
        if a.is_defined() {
            a.without(Acs::OWNER).masked()
        } else {
            a
        }
    };
    upsert_member_acs(
        tx,
        group_id,
        &group.owner_uid,
        demote(old_want),
        demote(old_given),
        now,
    )?;
    tx.execute(
        "UPDATE group_members SET role = 'admin' WHERE group_id = ?1 AND user_id = ?2",
        params![group_id, group.owner_uid],
    )?;
    tx.execute(
        "UPDATE group_members SET role = 'owner' WHERE group_id = ?1 AND user_id = ?2",
        params![group_id, target],
    )?;
    tx.execute(
        "UPDATE groups SET owner_uid = ?2 WHERE id = ?1",
        params![group_id, target],
    )?;
    Ok(())
}
/// 自己这一侧改位：退订提示（`-P` = 免打扰）、看不见（`-R`）、自禁（`-J`）。
///
/// 上游在 `ownSub` 里对 `-P` 会先发一条 `off+dis` 在场通知、对丢 J 直接
/// `evictUser`。本平台把这两件事交回调用方（通知走 G03，成员行留着才有审计），
/// 这里只保证**位改对了**并且改完的累积权限如实返回。
pub fn set_member_want(
    conn: &Connection,
    user: &str,
    group_id: &str,
    mutation: &str,
    now: i64,
) -> Result<Acs> {
    let group = require_active(conn, group_id)?;
    if role_of(conn, group_id, user)?.is_none() {
        return Err(RelError::NotFound("member"));
    }
    let (want, given) = stored_member_acs(conn, group_id, user)?;
    let mut next = if want.is_defined() { want } else { Acs::FULL };
    next.apply_mutation(mutation)?;
    upsert_member_acs(conn, group_id, user, next.masked(), given, now)?;
    audit(conn, user, group_id, "group.want", now)?;
    Ok(Acs::cumulative(
        given_of_member(conn, &group, user)?,
        next.masked(),
    ))
}
/// 清掉一位成员的两个位（踢人/退群时调用，避免残留行在重新入群后复活旧特权）。
pub(super) fn forget_member_acs(conn: &Connection, group_id: &str, user: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM group_member_acs WHERE group_id = ?1 AND user_id = ?2",
        params![group_id, user],
    )?;
    Ok(())
}
