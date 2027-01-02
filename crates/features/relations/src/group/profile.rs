//! 群资料与邀请：建群、加人、群列表 / 共同群、可见性与邀请权限。
//!
//! 从原 `group.rs` 按"群资料与邀请"职责原样搬来；建群去重、可见性解析与
//! 邀请闸门不变。

use super::*;
use crate::exec::{RelExec, RelKind, RelParam};

/// 建群：owner 自动入群，`members` 去重后一并加入（被拉黑的人仍可同群，
/// 群内关系由消息层按黑名单过滤，不在这里拒绝建群）。
pub fn create(
    conn: &Connection,
    owner: &str,
    name: &str,
    members: &[String],
    visibility: Visibility,
    now: i64,
) -> Result<Group> {
    let name = check_text(name, MAX_TEXT_CHARS, "group name")?;
    if name.is_empty() {
        return Err(RelError::BadInput("group name"));
    }
    let mut unique: Vec<&String> = Vec::new();
    for m in members {
        if m != owner && !unique.contains(&m) {
            unique.push(m);
        }
    }
    if unique.len() + 1 > MAX_GROUP_MEMBERS {
        return Err(RelError::BadInput("too many members"));
    }
    let id = random_hex(GROUP_ID_BYTES);
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "INSERT INTO groups(id, name, owner_uid, created_at) VALUES(?1, ?2, ?3, ?4)",
        params![id, name, owner, now],
    )?;
    tx.execute(
        "INSERT INTO group_meta(group_id, visibility) VALUES(?1, ?2)",
        params![id, visibility.as_str()],
    )?;
    join(&tx, &id, owner, Role::Owner, now)?;
    for m in unique {
        join(&tx, &id, m, Role::Member, now)?;
    }
    audit(&tx, owner, &id, "group.create", now)?;
    tx.commit()?;
    load(conn, &id)
}
/// 拉人入群。判定全部走位（见 [`may_invite`]）：
/// 发起方要有 `S`，被拉方要允许这个人加 ta（ta 的隐私规则 + 拉黑）。
/// 已在群里的人静默跳过（幂等）。
pub fn add_members(
    conn: &Connection,
    actor: &str,
    group_id: &str,
    targets: &[String],
    now: i64,
) -> Result<usize> {
    require_active(conn, group_id)?;
    if !may_invite(conn, actor, group_id, actor)? {
        // 空列表也要先问发起方有没有 `S`：否则"零个目标"成了一条免检通道。
        return Err(RelError::Forbidden("cannot invite"));
    }
    let fresh: Vec<&String> = targets.iter().filter(|t| !t.is_empty()).collect();
    for target in &fresh {
        if !may_invite(conn, actor, group_id, target)? {
            // 不区分"我没权力拉人"与"对方不接受入群"：两条路只回同一个
            // Forbidden，都不透露目标账号是否存在（防枚举）。
            return Err(RelError::Forbidden("cannot invite"));
        }
    }
    let current = members(conn, group_id)?.len();
    if current + fresh.len() > MAX_GROUP_MEMBERS {
        return Err(RelError::BadInput("too many members"));
    }
    let tx = conn.unchecked_transaction()?;
    let mut added = 0;
    for target in &fresh {
        added += join(&tx, group_id, target, Role::Member, now)?;
    }
    audit(&tx, actor, group_id, "group.add", now)?;
    tx.commit()?;
    Ok(added)
}
/// 我参与的群（不含已解散）。
pub fn groups_of(conn: &Connection, user: &str) -> Result<Vec<Group>> {
    let sql = format!(
        "{SELECT_GROUP} JOIN group_members gm ON gm.group_id = g.id AND gm.user_id = ?1 \
         WHERE m.dissolved_at IS NULL ORDER BY g.created_at ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![user], row_of)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(decode_group)
        .collect()
}
/// 共同群：**交集**查询，两边都必须是成员。
///
/// 非成员看不到任何行——所以"共同群"不会泄漏私有群的存在；群名是否可见另由
/// [`may_see`] 判定（非成员 + 私有群 = 不可见）。
pub fn common_groups(conn: &Connection, a: &str, b: &str) -> Result<Vec<Group>> {
    let sql = format!(
        "{SELECT_GROUP} \
         JOIN group_members ma ON ma.group_id = g.id AND ma.user_id = ?1 \
         JOIN group_members mb ON mb.group_id = g.id AND mb.user_id = ?2 \
         WHERE m.dissolved_at IS NULL ORDER BY g.created_at ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![a, b], row_of)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(decode_group)
        .collect()
}

/// 两人共同**活跃群**的交集谓词：[`common_group_ids_via`] 与
/// [`shares_active_group_via`] 共用同一份文本，杜绝 id 列表与存在性判定
/// 两条路径语义漂移。
///
/// 两边都必须是 `group_members` 成员（两个方向的成员 JOIN 取交集）；
/// `LEFT JOIN group_meta` 后 `m.dissolved_at IS NULL` 同时覆盖：
/// * 未解散群（`dissolved_at` 为 NULL）；
/// * 迁移前没有 `group_meta` 行的老群（LEFT JOIN 补 NULL，按未解散兼容）。
///
/// 已解散群（`dissolved_at` 非空）被排除。
const ACTIVE_COMMON_GROUP_FROM: &str = "FROM groups g \
     JOIN group_members ma ON ma.group_id = g.id AND ma.user_id = ?1 \
     JOIN group_members mb ON mb.group_id = g.id AND mb.user_id = ?2 \
     LEFT JOIN group_meta m ON m.group_id = g.id \
     WHERE m.dissolved_at IS NULL";

/// 两人共同的、未解散群 id（按建群时间升序），经 [`RelExec`] 端口执行。
///
/// 与 [`common_groups`] 同一套交集谓词（两边都必须是成员、排除已解散），
/// 但只回 id；平台 repo 经 平台异步 RelExec 适配器 复用，避免两条路径各抄一份 SQL。
pub async fn common_group_ids_via<E: RelExec + ?Sized>(
    exec: &E,
    a: &str,
    b: &str,
) -> Result<Vec<String>> {
    let sql = format!("SELECT g.id {ACTIVE_COMMON_GROUP_FROM} ORDER BY g.created_at ASC");
    let rows = exec
        .query_many(
            &sql,
            &[RelParam::Text(a.to_string()), RelParam::Text(b.to_string())],
            &[RelKind::Text],
        )
        .await?;
    rows.into_iter()
        .map(|row| {
            row.into_iter()
                .next()
                .ok_or_else(|| RelError::Corrupt("common group id missing"))?
                .into_text()
        })
        .collect()
}

/// 两人是否共享至少一个**未解散**群（存在性判定），经 [`RelExec`] 端口执行。
///
/// 与 [`common_group_ids_via`] 共用 `ACTIVE_COMMON_GROUP_FROM` 谓词：
/// 排除已解散群、兼容无 `group_meta` 行的老群（视为未解散）、无共同群返回
/// `false`。平台 `repo::keys::shares_group` 经 平台异步 RelExec 适配器 复用本函数，
/// 不再在 platform 侧手抄一份存在性 SQL；`COUNT(*) > 0` 与 id 列表非空等价。
pub async fn shares_active_group_via<E: RelExec + ?Sized>(
    exec: &E,
    a: &str,
    b: &str,
) -> Result<bool> {
    let sql = format!("SELECT COUNT(*) {ACTIVE_COMMON_GROUP_FROM}");
    let row = exec
        .query(
            &sql,
            &[RelParam::Text(a.to_string()), RelParam::Text(b.to_string())],
            &[RelKind::Int],
        )
        .await?
        .ok_or_else(|| RelError::Corrupt("common group count missing"))?;
    let n = row
        .into_iter()
        .next()
        .ok_or_else(|| RelError::Corrupt("common group count missing"))?
        .into_int()?;
    Ok(n > 0)
}

/// 设置群可见性（只有 owner 能改；`require_active` 之外的唯一入口）。
///
/// 规则放在本 crate 而不是各调用方各写一条 `UPDATE group_meta`，是因为
/// `may_see` 判定的就是这一列：任何"顺手改一下可见性"的写入都必须走同一条
/// 权限判定，否则就会出现成员名单没变、群却对陌生人敞开的路径。
pub fn set_visibility(
    conn: &Connection,
    actor: &str,
    group_id: &str,
    visibility: Visibility,
    now: i64,
) -> Result<Visibility> {
    let group = require_active(conn, group_id)?;
    if group.owner_uid != actor {
        return Err(RelError::Forbidden("owner only"));
    }
    conn.execute(
        "INSERT INTO group_meta(group_id, visibility) VALUES(?1, ?2) \
         ON CONFLICT(group_id) DO UPDATE SET visibility = excluded.visibility",
        params![group_id, visibility.as_str()],
    )?;
    audit(conn, actor, group_id, "group.visibility", now)?;
    Ok(visibility)
}
/// 某人能否看到这个群（累积权限的 `R` 位）。
///
/// 三种"看不到"是三条不同的路径，判定只有一处：非成员 + 私有群（`given` 里
/// 就没有 R）、成员自己把 R 关了（`want` 收窄，见 [`set_member_want`]）、
/// 群不存在（`NotFound`）。前两种都只回 `false`，形状相同——
/// 调用方无法用它试探"这个私有群到底存不存在"。
pub fn may_see(conn: &Connection, viewer: &str, group_id: &str) -> Result<bool> {
    let group = load(conn, group_id)?;
    Ok(member_acs(conn, group_id, viewer, &group)?.is_reader())
}
/// `actor` 能不能把 `target` 拉进群。两个闸门，缺一不可：
///
/// 1. **actor 手里有 `S`**（上游 `IsSharer()`：owner/approver/sharer）；
/// 2. **target 允许 actor 加 ta**（`friend::given_to(target, actor)` 的 `S` 位，
///    即 ta 的隐私规则 + 拉黑）。
///
/// 第 2 条是这次移植真正新增的能力：上游只在群这一侧判 `IsSharer`，
/// 被邀方的意愿走的是 `modeWant`（先加进来再由对方退订）。wxlike 的产品口径
/// 是"入群需要被邀方确认"，所以把判定提前到写入之前——少一次"被莫名拉群"。
pub fn may_invite(conn: &Connection, actor: &str, group_id: &str, target: &str) -> Result<bool> {
    let group = load(conn, group_id)?;
    if group.dissolved {
        return Ok(false);
    }
    let mine = member_acs(conn, group_id, actor, &group)?;
    if !mine.is_sharer() {
        return Ok(false);
    }
    crate::friend::may_add(conn, actor, target)
}

// ───────────────────────────────────────────────────────────────────────────
// 平台 `repo::groups` 写路径的薄执行变体（2b-8）。
//
// 与本模块富命令 [`create`]/[`set_visibility`] 不同：富命令带校验、事务、ACS 与
// 事件；平台域层保留自己的编排（`with_tx`、owner 校验、`ensure_updated`、审计），
// 这里逐字执行平台单条 SQL，只替换执行通道，不做额外判定。
// ───────────────────────────────────────────────────────────────────────────

/// 插入群主表行（平台 `insert_group`；普通 INSERT，重复 id 会报错，由建群幂等
/// 流程在调用前保证不重复）。
const INSERT_GROUP_ROW_SQL: &str =
    "INSERT INTO groups(id, name, owner_uid, created_at) VALUES(?1, ?2, ?3, ?4)";

/// 经 [`RelExec`] 插入群主表行，返回受影响行数（正常为 1）。
pub async fn insert_group_row_via<E: RelExec + ?Sized>(
    exec: &E,
    id: &str,
    name: &str,
    owner_uid: &str,
    now: i64,
) -> Result<usize> {
    exec.exec(
        INSERT_GROUP_ROW_SQL,
        &[
            RelParam::Text(id.to_string()),
            RelParam::Text(name.to_string()),
            RelParam::Text(owner_uid.to_string()),
            RelParam::Int(now),
        ],
    )
    .await
}

/// 改群名（平台 `rename_group`；`?1` 为新名，`?2` 为群 id）。
const RENAME_GROUP_SQL: &str = "UPDATE groups SET name = ?1 WHERE id = ?2";

/// 经 [`RelExec`] 更新群名，返回受影响行数（平台据此 `ensure_updated`，0 行→404）。
pub async fn rename_group_via<E: RelExec + ?Sized>(
    exec: &E,
    name: &str,
    group_id: &str,
) -> Result<usize> {
    exec.exec(
        RENAME_GROUP_SQL,
        &[
            RelParam::Text(name.to_string()),
            RelParam::Text(group_id.to_string()),
        ],
    )
    .await
}

/// 写群可见性（平台 `set_visibility`；UPSERT `group_meta.visibility`）。
const SET_GROUP_VISIBILITY_SQL: &str =
    "INSERT INTO group_meta(group_id, visibility) VALUES(?1, ?2) \
     ON CONFLICT(group_id) DO UPDATE SET visibility = excluded.visibility";

/// 经 [`RelExec`] UPSERT 群可见性，返回受影响行数。
pub async fn set_group_visibility_via<E: RelExec + ?Sized>(
    exec: &E,
    group_id: &str,
    visibility: &str,
) -> Result<usize> {
    exec.exec(
        SET_GROUP_VISIBILITY_SQL,
        &[
            RelParam::Text(group_id.to_string()),
            RelParam::Text(visibility.to_string()),
        ],
    )
    .await
}
