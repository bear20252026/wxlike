//! 群：角色、成员、解散与可见性。
//!
//! 角色只有三级（owner / admin / member），规则全部在服务端：
//!
//! | 动作 | owner | admin | member |
//! |---|---|---|---|
//! | 拉人入群 | ✓ | ✓ | ✗ |
//! | 授予/收回 admin | ✓ | ✗ | ✗ |
//! | 踢人 | 任何人（除自己） | 只能踢 member | ✗ |
//! | 退群 | ✗（须先转让或解散） | ✓ | ✓ |
//! | 解散 | ✓ | ✗ | ✗ |
//!
//! 解散是**软删**：`group_meta.dissolved_at` 落时间戳，成员行保留供审计与
//! 对账；所有写命令都先过内部的 `require_active` 闸门，解散后的群不能再改。

use rusqlite::{params, Connection, OptionalExtension as _};

use crate::port::Acs;
use crate::{
    audit, check_text, random_hex, RelError, Result, GROUP_ID_BYTES, MAX_GROUP_MEMBERS,
    MAX_TEXT_CHARS,
};

/// 角色取值（封闭集合，与平台 `group_members.role` 同口径）。
pub const ROLES: [&str; 3] = ["owner", "admin", "member"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Owner,
    Admin,
    Member,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Admin => "admin",
            Self::Member => "member",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "owner" => Some(Self::Owner),
            "admin" => Some(Self::Admin),
            "member" => Some(Self::Member),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Private,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "public" => Some(Self::Public),
            "private" => Some(Self::Private),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub owner_uid: String,
    pub visibility: Visibility,
    pub created_at: i64,
    pub dissolved: bool,
    /// G02-09 管理端冻结：冻结后成员只读（与解散同口径，但可解冻恢复）。
    pub frozen: bool,
}

pub(super) const SELECT_GROUP: &str = "SELECT g.id, g.name, g.owner_uid, g.created_at, \
     m.visibility, m.dissolved_at, m.frozen_at FROM groups g \
     LEFT JOIN group_meta m ON m.group_id = g.id";

/// 原文读法：`visibility` 取 `Option<String>`，判定留到 [`decode_group`]。
pub(super) struct RawGroup {
    id: String,
    name: String,
    owner_uid: String,
    created_at: i64,
    visibility: Option<String>,
    dissolved_at: Option<i64>,
    frozen_at: Option<i64>,
}

pub(super) fn row_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<RawGroup> {
    Ok(RawGroup {
        id: r.get(0)?,
        name: r.get(1)?,
        owner_uid: r.get(2)?,
        created_at: r.get(3)?,
        visibility: r.get(4)?,
        dissolved_at: r.get(5)?,
        frozen_at: r.get(6)?,
    })
}

/// 原文 → 领域对象。
///
/// **`visibility` 读不懂时绝不能折成 `Public`**：`may_see` 对非成员的判定就是
/// "公开且未解散"，一个坏掉的私有群一旦折成公开，非成员立刻能看见它——这是
/// 向外敞开的 fail-open，比报错严重得多。
///
/// 只有一种情况容忍缺失：**整行 `group_meta` 不存在**（`NULL`）。那是本平台
/// 引入 `group_meta` 之前建出来的存量群，形状单一且可枚举，按公开处理是
/// 有意的向后兼容；而 `'privat'` 这种**存在但解析不出**的值是新写入的损坏，
/// 必须报错。这两者的区别正是本函数存在的理由。
pub(super) fn decode_group(raw: RawGroup) -> Result<Group> {
    let visibility = match raw.visibility.as_deref() {
        None => Visibility::Public,
        Some(v) => Visibility::parse(v).ok_or(RelError::Corrupt("group_meta.visibility"))?,
    };
    Ok(Group {
        id: raw.id,
        name: raw.name,
        owner_uid: raw.owner_uid,
        created_at: raw.created_at,
        visibility,
        dissolved: raw.dissolved_at.is_some(),
        frozen: raw.frozen_at.is_some(),
    })
}

pub(super) fn load(conn: &Connection, group_id: &str) -> Result<Group> {
    let sql = format!("{SELECT_GROUP} WHERE g.id = ?1");
    conn.query_row(&sql, params![group_id], row_of)
        .optional()?
        .map(decode_group)
        .transpose()?
        .ok_or(RelError::NotFound("group"))
}

/// 群存在且未解散，否则写入一律失败。
pub(super) fn require_active(conn: &Connection, group_id: &str) -> Result<Group> {
    let g = load(conn, group_id)?;
    if g.dissolved {
        return Err(RelError::Conflict("group dissolved"));
    }
    Ok(g)
}
pub(super) fn join(
    conn: &Connection,
    group_id: &str,
    user: &str,
    role: Role,
    now: i64,
) -> Result<usize> {
    Ok(conn.execute(
        "INSERT OR IGNORE INTO group_members(group_id, user_id, role, my_remark, joined_at) \
         VALUES(?1, ?2, ?3, '', ?4)",
        params![group_id, user, role.as_str(), now],
    )?)
}

mod admin;
mod members;
mod permissions;
mod profile;
mod read;

pub use admin::{
    delete_group_member_mute_via, group_all_muted_via, group_announcement_via, group_invite_via,
    group_join_approval_via, group_join_request_status_via, group_join_requests_via,
    group_member_mute_until_via, group_mentions_for_user_via, insert_group_invite_via,
    insert_group_mention_via, set_group_all_muted_via, set_group_join_approval_via,
    update_group_join_request_status_via, upsert_group_announcement_via,
    upsert_group_join_request_via, upsert_group_member_mute_via, GroupAnnouncementRow,
    GroupInviteRow, GroupJoinRequestRow, GroupMentionRow,
};
pub use members::{
    delete_group_member_via, dissolve, insert_group_member_via, kick, leave,
    mark_group_dissolved_via, members, role_of, set_group_member_remark_via,
    set_group_member_role_via, set_role,
};
pub use permissions::{
    acs_of_role, can_kick, grant_member, member_acs, member_want, set_member_want,
};
pub use profile::{
    add_members, common_group_ids_via, common_groups, create, groups_of, insert_group_row_via,
    may_invite, may_see, rename_group_via, set_group_visibility_via, set_visibility,
    shares_active_group_via,
};
pub use read::{
    group_admin_count_via, group_exists_via, group_has_member_via, group_header_via,
    group_ids_of_user_via, group_member_count_via, group_member_ids_via, group_member_role_via,
    group_members_page_via, group_members_version_via, group_members_via, group_meta_via,
    group_owner_via, group_summary_via, members_page_sql_via, GroupHeaderRow, GroupMemberRow,
    GroupMetaRow, GroupSummaryRow,
};

pub(in crate::group) use permissions::{forget_member_acs, stored_member_acs, upsert_member_acs};
#[cfg(test)]
mod acs_tests {
    use super::*;
    use crate::port::Acs;
    use crate::testing::db;

    fn seed(conn: &Connection) -> Group {
        create(
            conn,
            "u1",
            "研发群",
            &["u2".to_string(), "u3".to_string()],
            Visibility::Public,
            1_000,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn role_defaults_map_to_documented_bits() {
        assert_eq!(acs_of_role(Role::Owner), Acs::FULL);
        assert_eq!(acs_of_role(Role::Admin).bits(), 63, "JRWPAS");
        assert_eq!(acs_of_role(Role::Member).bits(), 15, "JRWP：member 没有 S");
        // 权限矩阵的三行必须与位一致，否则表与代码会各自演化。
        assert!(!acs_of_role(Role::Member).is_sharer());
        assert!(acs_of_role(Role::Admin).is_sharer());
        assert!(acs_of_role(Role::Admin).is_approver());
        assert!(!acs_of_role(Role::Admin).is_owner());
    }

    #[tokio::test]
    async fn outsider_of_public_group_is_reader_only() {
        let conn = db();
        let g = seed(&conn);
        let acs = member_acs(&conn, &g.id, "u9", &g).unwrap();
        assert_eq!(acs, Acs::READ_ONLY, "看得见、进不来、发不了");
        assert!(
            !acs.is_writer(),
            "READ_ONLY 里的 J 只表示能被看见，发不了言"
        );
        let secret = create(&conn, "u1", "私密", &[], Visibility::Private, 2_000).unwrap();
        assert_eq!(
            member_acs(&conn, &secret.id, "u9", &secret).unwrap(),
            Acs::NONE
        );
        assert!(!may_see(&conn, "u9", &secret.id).unwrap());
        assert!(may_see(&conn, "u2", &g.id).unwrap());
    }

    #[tokio::test]
    async fn invite_needs_both_shares() {
        let conn = db();
        let g = seed(&conn);
        // member 没有 S：拉不动人（与权限矩阵、与旧的角色判定同结果）。
        assert!(!may_invite(&conn, "u2", &g.id, "u8").unwrap());
        assert!(may_invite(&conn, "u1", &g.id, "u8").unwrap());
        // 给 u2 单开 S 位之后就能拉人——这是角色枚举做不到的那一格。
        grant_member(&conn, "u1", &g.id, "u2", "+S", 1_100).unwrap();
        assert!(may_invite(&conn, "u2", &g.id, "u8").unwrap());
        // 被邀方自己关掉了"允许别人加我"：拉人方有 S 也不行。
        crate::friend::set_policy(&conn, "u8", crate::port::RelationLevel::Anon, "-S", 1_200)
            .unwrap();
        assert!(!may_invite(&conn, "u1", &g.id, "u8").unwrap());
        assert!(!crate::friend::may_add(&conn, "u1", "u8").unwrap());
    }

    #[tokio::test]
    async fn only_admin_writes_explicit_mode_and_only_owner_transfers() {
        let conn = db();
        let g = seed(&conn);
        grant_member(&conn, "u1", &g.id, "u2", "+S", 1_100).unwrap();
        let e = grant_member(&conn, "u2", &g.id, "u3", "JR", 1_200);
        assert!(
            matches!(e, Err(RelError::Forbidden(_))),
            "sharer 不能写明确位串（上游同一条）"
        );
        let e = grant_member(&conn, "u2", &g.id, "u3", "+D", 1_200);
        assert!(
            matches!(e, Err(RelError::Forbidden(_))),
            "u2 有 S 能拉人，但 D 超出 member 的角色上限"
        );
        let e = grant_member(&conn, "u1", &g.id, "u3", "JRWPASDO", 1_300);
        assert!(
            matches!(e, Err(RelError::Forbidden(_))),
            "转让只能给 O 这一格，整串塞满 A/D 一样越权"
        );
        let e = grant_member(&conn, "u1", &g.id, "u3", "-J", 1_400);
        assert!(
            matches!(e, Err(RelError::BadInput(_))),
            "静默 ban 走 kick，不走增量"
        );
    }

    #[tokio::test]
    async fn ownership_transfer_strips_old_owner_bits() {
        let conn = db();
        let g = seed(&conn);
        let granted = grant_member(&conn, "u1", &g.id, "u2", "+O", 1_100).unwrap();
        assert!(granted.is_owner());
        assert_eq!(role_of(&conn, &g.id, "u2").unwrap(), Some(Role::Owner));
        assert_eq!(role_of(&conn, &g.id, "u1").unwrap(), Some(Role::Admin));
        let old = member_acs(&conn, &g.id, "u1", &load(&conn, &g.id).unwrap()).unwrap();
        assert!(!old.is_owner(), "老 owner 的 O 必须收回，不能两个 owner");
        assert!(old.is_approver(), "降级为 admin：仍保留 A/S");
    }

    #[tokio::test]
    async fn kick_is_decided_by_bits() {
        let conn = db();
        let g = seed(&conn);
        assert!(can_kick(&conn, &g.id, "u1", "u2").unwrap());
        assert!(
            !can_kick(&conn, &g.id, "u1", "u1").unwrap(),
            "owner 不能踢自己"
        );
        assert!(
            !can_kick(&conn, &g.id, "u2", "u3").unwrap(),
            "member 没有 A"
        );
        set_role(&conn, "u1", &g.id, "u2", Role::Admin, 1_100).unwrap();
        assert!(can_kick(&conn, &g.id, "u2", "u3").unwrap());
        assert!(!can_kick(&conn, &g.id, "u2", "u1").unwrap(), "不能动 owner");
        assert!(!can_kick(&conn, &g.id, "u2", "u2").unwrap());
    }

    #[tokio::test]
    async fn want_can_narrow_given_but_never_widen() {
        let conn = db();
        let g = seed(&conn);
        // 关掉提示（免打扰）：还在群里、还能读写，只是不再收 presence。
        let acc = set_member_want(&conn, "u2", &g.id, "-P", 1_100).unwrap();
        assert!(!acc.is_presencer() && acc.is_reader() && acc.is_writer());
        // 关掉 R：等同"看不见这个群"，但成员行还在（may_see 走累积权限）。
        set_member_want(&conn, "u3", &g.id, "-R", 1_200).unwrap();
        assert!(!may_see(&conn, "u3", &g.id).unwrap());
        // 反向：want 里写 S 不会凭空得到 S——given 才是权力来源。
        set_member_want(&conn, "u3", &g.id, "+S", 1_300).unwrap();
        let group = load(&conn, &g.id).unwrap();
        assert!(!member_acs(&conn, &g.id, "u3", &group).unwrap().is_sharer());
        assert!(matches!(
            set_member_want(&conn, "u9", &g.id, "-P", 1_400),
            Err(RelError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn explicit_grant_is_capped_by_role() {
        let conn = db();
        let g = seed(&conn);
        // 直接往 member 行里写一个 member 本不该有的位：被角色夹住。
        // 一行里既有合法位（JRW）又有越权位（O）：越权的那格抹掉，合法的那几格留。
        let poisoned = Acs::parse("JRW").unwrap().with(Acs::OWNER);
        upsert_member_acs(&conn, &g.id, "u2", Acs::UNSET, poisoned, 1_100).unwrap();
        let group = load(&conn, &g.id).unwrap();
        let acs = member_acs(&conn, &g.id, "u2", &group).unwrap();
        assert!(!acs.is_owner() && !acs.is_approver(), "越权位不产生特权");
        assert!(
            acs.is_reader() && acs.is_writer(),
            "合法位不该被一行坏数据连坐"
        );
        // 纯越权的一行（只有 O）夹完就是零位：宁可不给，也不凭空造出第二个 owner。
        upsert_member_acs(
            &conn,
            &g.id,
            "u3",
            Acs::UNSET,
            Acs::parse("O").unwrap(),
            1_100,
        )
        .unwrap();
        let acs = member_acs(&conn, &g.id, "u3", &group).unwrap();
        assert!(acs.is_zero(), "只写着 O 的 member 行 → 无任何权限");
    }

    #[tokio::test]
    async fn corrupt_acs_string_is_not_folded() {
        let conn = db();
        let g = seed(&conn);
        conn.execute(
            "INSERT INTO friend_acs(user_id, peer_id, mode_want, mode_given, updated_at) \
             VALUES('u2','u1','','Z',1_300)",
            [],
        )
        .unwrap();
        assert!(matches!(
            crate::friend::acs_toward(&conn, "u1", "u2"),
            Err(RelError::Corrupt(_))
        ));
        conn.execute(
            "INSERT INTO group_member_acs(group_id, user_id, mode_want, mode_given, updated_at) \
             VALUES(?1,'u2','ZQ','',1_300)",
            params![g.id],
        )
        .unwrap();
        assert!(matches!(
            set_member_want(&conn, "u2", &g.id, "-P", 1_200),
            Err(RelError::Corrupt(_))
        ));
    }

    #[tokio::test]
    async fn dissolved_group_drops_to_read_only_for_members() {
        let conn = db();
        let g = seed(&conn);
        dissolve(&conn, "u1", &g.id, 1_100).unwrap();
        let group = load(&conn, &g.id).unwrap();
        let acs = member_acs(&conn, &g.id, "u2", &group).unwrap();
        assert!(acs.is_reader() && !acs.is_writer(), "解散后只读");
        assert!(!may_invite(&conn, "u1", &g.id, "u8").unwrap());
    }

    #[tokio::test]
    async fn kick_and_leave_clear_acs_rows() {
        let conn = db();
        let g = seed(&conn);
        grant_member(&conn, "u1", &g.id, "u2", "+S", 1_100).unwrap();
        kick(&conn, "u1", &g.id, "u2", 1_200).unwrap();
        let left: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM group_member_acs WHERE group_id = ?1 AND user_id = 'u2'",
                params![g.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0, "残留位行会在重新入群时复活旧特权");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;

    fn team(conn: &Connection) -> Group {
        create(
            conn,
            "u1",
            "研发群",
            &["u2".to_string(), "u3".to_string()],
            Visibility::Public,
            1_000,
        )
        .unwrap()
    }

    #[tokio::test]
    async fn create_dedupes_and_sets_owner() {
        let conn = db();
        let g = create(
            &conn,
            "u1",
            "群",
            &["u2".into(), "u2".into(), "u1".into()],
            Visibility::Public,
            1_000,
        )
        .unwrap();
        assert_eq!(members(&conn, &g.id).unwrap(), vec!["u1", "u2"]);
        assert_eq!(role_of(&conn, &g.id, "u1").unwrap(), Some(Role::Owner));
        assert_eq!(role_of(&conn, &g.id, "u9").unwrap(), None);
    }

    #[tokio::test]
    async fn member_cannot_invite_or_kick() {
        let conn = db();
        let g = team(&conn);
        assert!(matches!(
            add_members(&conn, "u2", &g.id, &["u9".into()], 1_100),
            Err(RelError::Forbidden(_))
        ));
        assert!(matches!(
            kick(&conn, "u2", &g.id, "u3", 1_100),
            Err(RelError::Forbidden(_))
        ));
        assert!(matches!(
            set_role(&conn, "u2", &g.id, "u3", Role::Admin, 1_100),
            Err(RelError::Forbidden(_))
        ));
    }

    #[tokio::test]
    async fn admin_can_kick_member_but_not_admin() {
        let conn = db();
        let g = team(&conn);
        set_role(&conn, "u1", &g.id, "u2", Role::Admin, 1_100).unwrap();
        kick(&conn, "u2", &g.id, "u3", 1_200).unwrap();
        set_role(&conn, "u1", &g.id, "u4", Role::Admin, 1_200).ok();
        add_members(&conn, "u1", &g.id, &["u4".into()], 1_250).unwrap();
        set_role(&conn, "u1", &g.id, "u4", Role::Admin, 1_260).unwrap();
        assert!(
            matches!(
                kick(&conn, "u2", &g.id, "u4", 1_300),
                Err(RelError::Forbidden(_))
            ),
            "admin 不能踢同级"
        );
        assert!(
            matches!(
                kick(&conn, "u2", &g.id, "u2", 1_300),
                Err(RelError::Forbidden(_))
            ),
            "admin 不能踢自己"
        );
    }

    #[tokio::test]
    async fn owner_transfer_demotes_old_owner() {
        let conn = db();
        let g = team(&conn);
        set_role(&conn, "u1", &g.id, "u2", Role::Owner, 1_100).unwrap();
        assert_eq!(role_of(&conn, &g.id, "u2").unwrap(), Some(Role::Owner));
        assert_eq!(role_of(&conn, &g.id, "u1").unwrap(), Some(Role::Admin));
        let owner: String = conn
            .query_row(
                "SELECT owner_uid FROM groups WHERE id = ?1",
                params![g.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(owner, "u2");
        assert!(
            matches!(
                set_role(&conn, "u1", &g.id, "u3", Role::Admin, 1_200),
                Err(RelError::Forbidden(_))
            ),
            "降级后不再有改角色的权力"
        );
    }

    #[tokio::test]
    async fn owner_cannot_leave_but_can_dissolve() {
        let conn = db();
        let g = team(&conn);
        assert!(matches!(
            leave(&conn, "u1", &g.id, 1_100),
            Err(RelError::Conflict(_))
        ));
        leave(&conn, "u2", &g.id, 1_100).unwrap();
        assert_eq!(members(&conn, &g.id).unwrap().len(), 2);
        assert!(matches!(
            dissolve(&conn, "u2", &g.id, 1_200),
            Err(RelError::Forbidden(_))
        ));
        let notified = dissolve(&conn, "u1", &g.id, 1_300).unwrap();
        assert_eq!(notified.len(), 2);
        assert!(matches!(
            add_members(&conn, "u1", &g.id, &["u9".into()], 1_400),
            Err(RelError::Conflict(_))
        ));
        assert!(groups_of(&conn, "u1").unwrap().is_empty());
    }

    #[tokio::test]
    async fn common_groups_is_an_intersection() {
        let conn = db();
        let g1 = team(&conn);
        create(
            &conn,
            "u1",
            "另一个群",
            &["u3".into()],
            Visibility::Private,
            2_000,
        )
        .unwrap();
        let shared = common_groups(&conn, "u1", "u3").unwrap();
        assert_eq!(shared.len(), 2);
        assert!(common_groups(&conn, "u1", "u9").unwrap().is_empty());
        assert_eq!(shared[0].id, g1.id);
    }

    #[tokio::test]
    async fn common_group_ids_via_matches_common_groups_and_excludes_dissolved() {
        let conn = db();
        let g1 = team(&conn);
        let g2 = create(
            &conn,
            "u1",
            "第二个共同群",
            &["u3".into()],
            Visibility::Private,
            2_000,
        )
        .unwrap();
        // 只含 u1、不含 u3 的群，以及只含 u3、不含 u1 的群：两个方向的成员
        // JOIN 缺一不可，否则交集会误纳单边群。
        let g3 = create(
            &conn,
            "u1",
            "u1 单边群",
            &["u2".into()],
            Visibility::Private,
            4_000,
        )
        .unwrap();
        let g4 = create(
            &conn,
            "u3",
            "u3 单边群",
            &["u2".into()],
            Visibility::Private,
            5_000,
        )
        .unwrap();

        // RelExec 端口返回的 id 集合与顺序，和富对象 common_groups 一致。
        let via = common_group_ids_via(&conn, "u1", "u3").await.unwrap();
        let rich_ids: Vec<String> = common_groups(&conn, "u1", "u3")
            .unwrap()
            .into_iter()
            .map(|g| g.id)
            .collect();
        assert_eq!(via, rich_ids);
        assert_eq!(via, vec![g1.id.clone(), g2.id.clone()]);
        assert!(!via.contains(&g3.id));
        assert!(!via.contains(&g4.id));

        // 非成员拿不到任何行（不泄漏私有群的存在）。
        assert!(common_group_ids_via(&conn, "u1", "u9")
            .await
            .unwrap()
            .is_empty());

        // 解散（软删）后从共同群 id 中排除。
        dissolve(&conn, "u1", &g2.id, 6_000).unwrap();
        assert_eq!(
            common_group_ids_via(&conn, "u1", "u3").await.unwrap(),
            vec![g1.id]
        );
    }

    #[tokio::test]
    async fn shares_active_group_via_matches_ids_and_covers_edge_cases() {
        let conn = db();
        // u1 与 u3 共享两个活跃群（多群）。
        let g_a = create(
            &conn,
            "u1",
            "共同群 A",
            &["u3".into()],
            Visibility::Public,
            1_000,
        )
        .unwrap();
        let g_b = create(
            &conn,
            "u1",
            "共同群 B",
            &["u3".into()],
            Visibility::Private,
            2_000,
        )
        .unwrap();
        // 第三个共同群：删掉 group_meta 行，模拟迁移前的老群（无 meta 视为未解散）。
        let g_c = create(
            &conn,
            "u1",
            "无 meta 老群 C",
            &["u3".into()],
            Visibility::Public,
            3_000,
        )
        .unwrap();
        conn.execute(
            "DELETE FROM group_meta WHERE group_id = ?1",
            params![g_c.id],
        )
        .unwrap();
        // 单边群：u1+u2、u3+u4，互不为共同成员。
        let g_d = create(
            &conn,
            "u1",
            "u1 单边群",
            &["u2".into()],
            Visibility::Private,
            4_000,
        )
        .unwrap();
        let g_e = create(
            &conn,
            "u3",
            "u3 单边群",
            &["u4".into()],
            Visibility::Private,
            5_000,
        )
        .unwrap();

        // 无共同群：false 且 id 列表为空。
        assert!(!shares_active_group_via(&conn, "u1", "u9").await.unwrap());
        assert!(common_group_ids_via(&conn, "u1", "u9")
            .await
            .unwrap()
            .is_empty());

        // 多群 + 无 group_meta 老群：存在性为 true，与 id 列表非空严格等价，
        // 且三个共同群都在（g_c 缺 meta 行被兼容为活跃）。
        assert!(shares_active_group_via(&conn, "u1", "u3").await.unwrap());
        let ids = common_group_ids_via(&conn, "u1", "u3").await.unwrap();
        assert_eq!(ids, vec![g_a.id.clone(), g_b.id.clone(), g_c.id.clone()]);

        // 方向隔离：u3 与 u2、u1 与 u4 没有共同群（单边群不授予）。
        assert!(!shares_active_group_via(&conn, "u3", "u2").await.unwrap());
        assert!(!shares_active_group_via(&conn, "u1", "u4").await.unwrap());
        assert!(common_group_ids_via(&conn, "u3", "u2")
            .await
            .unwrap()
            .is_empty());

        // 对称性：a,b 互换结果一致（成员 JOIN 取交集，本就无方向）。
        assert_eq!(
            shares_active_group_via(&conn, "u3", "u1").await.unwrap(),
            shares_active_group_via(&conn, "u1", "u3").await.unwrap()
        );
        assert_eq!(
            shares_active_group_via(&conn, "u2", "u1").await.unwrap(),
            shares_active_group_via(&conn, "u1", "u2").await.unwrap()
        );
        // u1 与 u2 仅在 g_d 共同。
        assert!(shares_active_group_via(&conn, "u1", "u2").await.unwrap());
        assert_eq!(
            common_group_ids_via(&conn, "u1", "u2").await.unwrap(),
            vec![g_d.id.clone()]
        );
        // u3 与 u4 仅在 g_e 共同。
        assert!(shares_active_group_via(&conn, "u3", "u4").await.unwrap());
        assert_eq!(
            common_group_ids_via(&conn, "u3", "u4").await.unwrap(),
            vec![g_e.id.clone()]
        );

        // 解散 g_a：存在性仍为 true（g_b/g_c 还在），id 列表排除 g_a。
        dissolve(&conn, "u1", &g_a.id, 6_000).unwrap();
        assert!(shares_active_group_via(&conn, "u1", "u3").await.unwrap());
        assert_eq!(
            common_group_ids_via(&conn, "u1", "u3").await.unwrap(),
            vec![g_b.id.clone(), g_c.id.clone()]
        );

        // 解散剩余两个共同群（g_c 经 dissolve 补回 meta 时间戳）：false + 空列表。
        dissolve(&conn, "u1", &g_b.id, 7_000).unwrap();
        dissolve(&conn, "u1", &g_c.id, 8_000).unwrap();
        assert!(!shares_active_group_via(&conn, "u1", "u3").await.unwrap());
        assert!(common_group_ids_via(&conn, "u1", "u3")
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn private_group_name_is_hidden_from_outsiders() {
        let conn = db();
        let g = create(
            &conn,
            "u1",
            "私密",
            &["u2".into()],
            Visibility::Private,
            1_000,
        )
        .unwrap();
        assert!(may_see(&conn, "u2", &g.id).unwrap());
        assert!(!may_see(&conn, "u9", &g.id).unwrap());
        assert!(common_groups(&conn, "u2", "u9").unwrap().is_empty());
        let public = team(&conn);
        assert!(may_see(&conn, "u9", &public.id).unwrap());
    }

    #[tokio::test]
    async fn group_member_write_via_is_idempotent_directional_and_deletes() {
        let conn = db();
        let g = create(&conn, "u1", "群", &[], Visibility::Public, 1_000).unwrap();

        // 首次加成员命中 1 行，角色可读为 member。
        let n = insert_group_member_via(&conn, &g.id, "u2", "member", 1_100)
            .await
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(role_of(&conn, &g.id, "u2").unwrap(), Some(Role::Member));
        assert_eq!(members(&conn, &g.id).unwrap().len(), 2);

        // 重复加入走 ON CONFLICT DO NOTHING：0 行但 Ok（幂等，不触发唯一约束错误）。
        let n = insert_group_member_via(&conn, &g.id, "u2", "member", 1_200)
            .await
            .unwrap();
        assert_eq!(n, 0);
        assert_eq!(members(&conn, &g.id).unwrap().len(), 2);

        // 按群 + 用户方向删除命中 1 行，成员消失；重复删除返回 0 且 Ok。
        let n = delete_group_member_via(&conn, &g.id, "u2").await.unwrap();
        assert_eq!(n, 1);
        assert_eq!(role_of(&conn, &g.id, "u2").unwrap(), None);
        assert_eq!(members(&conn, &g.id).unwrap().len(), 1);
        let n = delete_group_member_via(&conn, &g.id, "u2").await.unwrap();
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn add_is_idempotent_and_limited() {
        let conn = db();
        let g = team(&conn);
        assert_eq!(
            add_members(&conn, "u1", &g.id, &["u2".into(), "u9".into()], 1_100).unwrap(),
            1,
            "已在群里的人不重复加"
        );
        assert_eq!(members(&conn, &g.id).unwrap().len(), 4);
    }

    #[tokio::test]
    async fn bad_input() {
        let conn = db();
        assert!(matches!(
            create(&conn, "u1", "  ", &[], Visibility::Public, 1_000),
            Err(RelError::BadInput(_))
        ));
        let long = "x".repeat(MAX_TEXT_CHARS + 1);
        assert!(matches!(
            create(&conn, "u1", &long, &[], Visibility::Public, 1_000),
            Err(RelError::BadInput(_))
        ));
        assert!(role_of(&conn, "missing", "u1").unwrap().is_none());
        assert!(matches!(
            kick(&conn, "u1", "missing", "u2", 1_000),
            Err(RelError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn group_management_write_vias_match_platform_sql() {
        let conn = db();
        let g = create(
            &conn,
            "u1",
            "群",
            &["u2".to_string()],
            Visibility::Public,
            1_000,
        )
        .unwrap();

        // 建群行：普通 INSERT 命中 1 行，字段逐字落库。
        assert_eq!(
            insert_group_row_via(&conn, "g2", "二号群", "u1", 1_050)
                .await
                .unwrap(),
            1
        );
        let (name, owner, created): (String, String, i64) = conn
            .query_row(
                "SELECT name, owner_uid, created_at FROM groups WHERE id = 'g2'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (name.as_str(), owner.as_str(), created),
            ("二号群", "u1", 1_050)
        );

        // 改名命中 1 行；不存在的群 0 行（平台据此 ensure_updated→404）。
        assert_eq!(rename_group_via(&conn, "新群名", &g.id).await.unwrap(), 1);
        let name: String = conn
            .query_row("SELECT name FROM groups WHERE id = ?1", [&g.id], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(name, "新群名");
        assert_eq!(rename_group_via(&conn, "x", "missing").await.unwrap(), 0);

        // 角色任免：u2 member→admin；非成员 0 行。
        assert_eq!(
            set_group_member_role_via(&conn, "admin", &g.id, "u2")
                .await
                .unwrap(),
            1
        );
        assert_eq!(role_of(&conn, &g.id, "u2").unwrap(), Some(Role::Admin));
        assert_eq!(
            set_group_member_role_via(&conn, "member", &g.id, "u9")
                .await
                .unwrap(),
            0
        );

        // 个人备注按群 + 用户更新；非成员 0 行。
        assert_eq!(
            set_group_member_remark_via(&conn, "老板", &g.id, "u2")
                .await
                .unwrap(),
            1
        );
        let remark: String = conn
            .query_row(
                "SELECT my_remark FROM group_members WHERE group_id = ?1 AND user_id = 'u2'",
                [&g.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(remark, "老板");
        assert_eq!(
            set_group_member_remark_via(&conn, "x", &g.id, "u9")
                .await
                .unwrap(),
            0
        );

        // 可见性 UPSERT：首次与重复都命中 1 行，值被更新。
        assert_eq!(
            set_group_visibility_via(&conn, &g.id, "private")
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            set_group_visibility_via(&conn, &g.id, "private")
                .await
                .unwrap(),
            1
        );
        let visibility: String = conn
            .query_row(
                "SELECT visibility FROM group_meta WHERE group_id = ?1",
                [&g.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(visibility, "private");

        // 解散标记：CONFLICT 分支只更新 dissolved_at/by，不覆盖既有 visibility。
        assert_eq!(
            mark_group_dissolved_via(&conn, &g.id, 2_000, "u1")
                .await
                .unwrap(),
            1
        );
        let (dissolved_at, dissolved_by, visibility): (i64, String, String) = conn
            .query_row(
                "SELECT dissolved_at, dissolved_by, visibility FROM group_meta WHERE group_id = ?1",
                [&g.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(dissolved_at, 2_000);
        assert_eq!(dissolved_by, "u1");
        assert_eq!(visibility, "private", "ON CONFLICT 不重写 visibility");
        // 再次解散更新时间戳（excluded 引用）。
        assert_eq!(
            mark_group_dissolved_via(&conn, &g.id, 2_100, "u1")
                .await
                .unwrap(),
            1
        );
        let dissolved_at: i64 = conn
            .query_row(
                "SELECT dissolved_at FROM group_meta WHERE group_id = ?1",
                [&g.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(dissolved_at, 2_100);
    }
}
