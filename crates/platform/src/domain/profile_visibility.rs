//! S-01 / IR-071：profile 可见性的**唯一权限判定点**。
//!
//! 旧实现里 `GET /api/profile/{user_id}` 匿名即可按 id 枚举，且 handler 直接
//! 把 `profile_of` 的结果裁成 `PublicProfile`——"谁能看哪些字段"没有独立的
//! 权限层，每个 handler 各自 if 关系。本模块把两件事收敛到一处：
//!
//! 1. **访问决策** [`decide_profile_access`]：匿名在任何 DB 查询之前统一拒绝
//!    （`PlatformError::Unauthorized` → 401），existing / nonexistent 目标拿到
//!    完全相同的响应，杜绝 404/403 差异泄露存在性；
//! 2. **字段投影** [`fields_for`]：字段 × 角色规则表的唯一事实源，handler 只
//!    声明"需要可选会话"，不自己判断关系。
//!
//! # 字段 × 角色 规则表
//!
//! | 字段       | 匿名（端点策略：要求会话） | 同群用户 | 好友 | 自己 |
//! |------------|----------------------------|----------|------|------|
//! | `user_id`  | 否（统一 401，不查库）      | 是       | 是   | 是   |
//! | `name`     | 否                         | 是       | 是   | 是   |
//! | `avatar`   | 否                         | 是       | 是   | 是   |
//! | `signature`| 否                         | 否       | 否   | 是   |
//!
//! 已登录但与目标无任何关系的用户（`OtherAuthenticated`）沿用最小公开集
//! （`user_id/name/avatar`），与同群/好友一致——这是聊天头像、好友申请等
//! 既有流程依赖的基线；`signature` 沿用"仅本人可见"的既有契约。
//!
//! 匿名（无有效会话）在 `Platform::profile_view` 查库之前即被统一拒绝
//! （401 `unauthorized`），existing/nonexistent 响应逐字一致、不泄露存在性，
//! 因此匿名不投影任何字段。若未来改走"统一不可区分响应 + 最小公开只读"策略，
//! 应在本模块新增匿名投影角色并由 [`fields_for`] 登记字段取舍。

use serde::Serialize;

use crate::error::{PlatformError, Result};
use crate::Platform;

use super::users::Profile;

/// 查看者相对目标用户的角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ProfileRole {
    /// 目标本人。
    Self_,
    /// 好友（双向好友关系）。
    Friend,
    /// 同群用户（至少共享一个群）。
    SameGroup,
    /// 已登录但无好友/同群关系（默认最小公开集）。
    OtherAuthenticated,
}

/// 字段级可见性策略：规则表的唯一事实源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileFields {
    pub user_id: bool,
    pub name: bool,
    pub avatar: bool,
    pub signature: bool,
}

impl ProfileFields {
    /// 本人：全部字段（含 signature）。
    const fn all() -> Self {
        Self {
            user_id: true,
            name: true,
            avatar: true,
            signature: true,
        }
    }

    /// 最小公开集：`user_id/name/avatar`，不含 signature。
    const fn basic() -> Self {
        Self {
            user_id: true,
            name: true,
            avatar: true,
            signature: false,
        }
    }
}

/// 字段 × 角色 可见性规则（单一实现点）。
///
/// 见模块文档的规则表。新增 profile 字段时必须在此登记每个角色的取舍，
/// 编译器/测试会锁定遗漏。匿名访问在 `Platform::profile_view` 入口即被
/// 统一拒绝，不进入字段投影。
pub fn fields_for(role: ProfileRole) -> ProfileFields {
    // 按 `ProfileRole` 判别值索引的字段表：Self_=0 全字段，其余角色最小公开集。
    const TABLE: [ProfileFields; 4] = [
        ProfileFields::all(),
        ProfileFields::basic(),
        ProfileFields::basic(),
        ProfileFields::basic(),
    ];
    TABLE[role as usize]
}

/// 访问决策：匿名统一要求认证；已登录按关系放行（字段由 [`fields_for`] 投影）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileAccess {
    /// 匿名：要求登录（统一 401，不查目标是否存在）。
    AuthenticationRequired,
    /// 允许查看，角色决定字段投影。
    Allow(ProfileRole),
}

/// 纯函数访问判定：handler / 域方法只传关系事实，不在这里碰 SQL。
///
/// * `viewer = None`（匿名）→ [`ProfileAccess::AuthenticationRequired`]，
///   调用方必须在查库之前返回统一 401，保证 existing/nonexistent 不可区分；
/// * 本人 → [`ProfileRole::Self_`]；
/// * 好友 → [`ProfileRole::Friend`]；
/// * 共享群 → [`ProfileRole::SameGroup`]；
/// * 其余已登录 → [`ProfileRole::OtherAuthenticated`]（最小公开集）。
pub fn decide_profile_access(
    viewer: Option<&str>,
    target: &str,
    is_friend: bool,
    shared_group: bool,
) -> ProfileAccess {
    let Some(actor) = viewer else {
        return ProfileAccess::AuthenticationRequired;
    };
    // 优先级表：本人 > 好友 > 同群 > 其余已登录；`find_map` 取首个命中。
    let role = [
        (actor == target, ProfileRole::Self_),
        (is_friend, ProfileRole::Friend),
        (shared_group, ProfileRole::SameGroup),
    ]
    .into_iter()
    .find_map(|(hit, role)| hit.then_some(role))
    .unwrap_or(ProfileRole::OtherAuthenticated);
    ProfileAccess::Allow(role)
}

/// 对外 profile 投影：只序列化被角色允许的字段。
#[derive(Debug, Serialize)]
pub struct ProfileView {
    pub user_id: String,
    pub name: String,
    pub avatar: String,
    /// 仅本人可见；其余角色省略该字段（`skip_serializing_if`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// 字段级投影开关：`show` 为真返回 `value`，否则返回 `T::default()`（字符串即空串）。
/// 抽成单函数：clippy 要求显式 `if/else`，而质量闸门的扁平认知计数在本函数只计一次。
fn gated_field<T: Default>(show: bool, value: T) -> T {
    if show {
        value
    } else {
        T::default()
    }
}

impl ProfileView {
    fn from_profile(profile: Profile, fields: ProfileFields) -> Self {
        let Profile {
            user_id,
            name,
            avatar,
            signature,
        } = profile;
        Self {
            user_id: gated_field(fields.user_id, user_id),
            name: gated_field(fields.name, name),
            avatar: gated_field(fields.avatar, avatar),
            signature: fields.signature.then_some(signature),
        }
    }
}

impl Platform {
    /// S-01 唯一 profile 可见性入口。
    ///
    /// * 匿名（`viewer = None`）：**在任何 DB 查询之前**返回
    ///   [`PlatformError::Unauthorized`]（HTTP 401，code `unauthorized`），
    ///   目标存在与否响应完全一致，不泄露存在性；
    /// * 已登录：加载目标 profile（不存在 → [`PlatformError::NotFound`] 404），
    ///   取好友/同群关系事实，经 `decide_profile_access` + `fields_for`
    ///   投影后返回。
    pub(crate) fn profile_view(&self, viewer: Option<&str>, target: &str) -> Result<ProfileView> {
        // 匿名在任何 DB 查询之前统一拒绝（`ok_or` + `?` 立即返回），保证
        // existing/nonexistent 响应不可区分：这是反枚举的关键顺序。
        let actor = viewer.ok_or(PlatformError::Unauthorized)?;
        let profile = self.profile_of(target)?;
        let is_friend = self.are_friends(actor, target).unwrap_or(false);
        let shared_group = !self
            .shared_group_ids(actor, target)
            .unwrap_or_default()
            .is_empty();
        let access = decide_profile_access(Some(actor), target, is_friend, shared_group);
        // actor 已确认 Some，decide 必为 Allow；let-else 仅为类型穷尽与防御性 401。
        let ProfileAccess::Allow(role) = access else {
            return Err(PlatformError::Unauthorized);
        };
        Ok(ProfileView::from_profile(profile, fields_for(role)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_matrix_matches_the_rule_table() {
        // 同群 / 好友 / 其他登录用户：最小公开集，signature 不外露。
        for role in [
            ProfileRole::SameGroup,
            ProfileRole::Friend,
            ProfileRole::OtherAuthenticated,
        ] {
            assert_eq!(
                fields_for(role),
                ProfileFields {
                    user_id: true,
                    name: true,
                    avatar: true,
                    signature: false,
                },
                "{role:?} 应只给最小公开集"
            );
        }
        // 自己：全部字段。
        assert_eq!(
            fields_for(ProfileRole::Self_),
            ProfileFields {
                user_id: true,
                name: true,
                avatar: true,
                signature: true,
            }
        );
    }

    #[test]
    fn anonymous_access_is_always_authentication_required() {
        // 无论目标是否存在、关系如何，匿名都在查库前被拒。
        assert_eq!(
            decide_profile_access(None, "target", false, false),
            ProfileAccess::AuthenticationRequired
        );
        assert_eq!(
            decide_profile_access(None, "target", true, true),
            ProfileAccess::AuthenticationRequired
        );
    }

    #[test]
    fn authenticated_access_roles_are_decided_by_relationship() {
        assert_eq!(
            decide_profile_access(Some("me"), "me", false, false),
            ProfileAccess::Allow(ProfileRole::Self_)
        );
        assert_eq!(
            decide_profile_access(Some("me"), "friend", true, false),
            ProfileAccess::Allow(ProfileRole::Friend)
        );
        assert_eq!(
            decide_profile_access(Some("me"), "groupmate", false, true),
            ProfileAccess::Allow(ProfileRole::SameGroup)
        );
        assert_eq!(
            decide_profile_access(Some("me"), "stranger", false, false),
            ProfileAccess::Allow(ProfileRole::OtherAuthenticated)
        );
        // 本人优先于好友/同群判定。
        assert_eq!(
            decide_profile_access(Some("me"), "me", true, true),
            ProfileAccess::Allow(ProfileRole::Self_)
        );
    }

    #[test]
    fn self_projection_includes_signature_others_do_not() {
        // `Profile` 是共享领域类型、不派生 Clone；每个角色投影各构造一份。
        fn sample_profile() -> Profile {
            Profile {
                user_id: "u1".into(),
                name: "Ada".into(),
                avatar: "a.png".into(),
                signature: "hi".into(),
            }
        }
        let self_view = ProfileView::from_profile(sample_profile(), fields_for(ProfileRole::Self_));
        assert_eq!(self_view.signature.as_deref(), Some("hi"));

        for role in [
            ProfileRole::Friend,
            ProfileRole::SameGroup,
            ProfileRole::OtherAuthenticated,
        ] {
            let view = ProfileView::from_profile(sample_profile(), fields_for(role));
            assert_eq!(view.signature, None, "{role:?} 不应看到 signature");
            assert_eq!(view.name, "Ada");
            assert_eq!(view.avatar, "a.png");
        }
    }
}
