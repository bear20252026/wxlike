//! P3 支柱 C：社区 / 频道 / 话题（合同 §3.4，ADR-16 三支柱之三）。
//!
//! Schema 形状借用 **TangSengDaoDaoServer**（Apache-2.0，`refs/TangSengDaoDaoServer`
//! `modules/group/sql/`）的群/成员表设计：角色编号 0=成员 1=群主 2=管理员、
//! `member_limit` 上限、`tenant_id` 预留列；频道四类型（文字/公告/语音/直播）
//! 按 Mattermost 的 channel-purpose 模型（仓外 `refs/mattermost` 已镜像：OSS 源码 AGPL-3.0、`webapp/` Apache-2.0，`LICENSE.enterprise` 排除；仅对照其文档
//! 模型）；话题（Thread）按 Zulip 的 topic 语义——**回复聚合在话题内，不占
//! 频道主时间线**（不变式 3 的直接推论）。
//!
//! 频道时间线**不在此存储**：直接复用 P3-1 读扩散信箱
//! （`wxlike_message::MessageStore`，owner=Channel）——三支柱共用一套信箱
//! 基础设施（不变式 1），本模块只管成员/权限/形态。
//!
//! Zone C（C1–C4）在此之上补三样：
//! * **频道级角色**（`channel_role` 表，owner/moderator/member/guest）——
//!   模型参照 Rocket.Chat 的 channel roles（MIT，未镜像，按其分层与命名重写），
//!   判定函数形状照 [`crate::perms`]，不另起一套；
//! * **按消息类型的发送闸门**（文字 / 附件走不同权限点）；
//! * **话题订阅的静音位 + 扇出名单**（`Platform::thread_fanout`）。
//!
//! 两层的分工要说死，否则加一个权限要改两处：
//! **社区角色**管"能不能建频道、踢人、提管理员"；**频道角色**管"在这个频道
//! 里能说什么、能不能撤别人的消息"。频道没有专属角色行时按 owner→owner、
//! admin→moderator、member→member 继承社区角色。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::communities`]。
//!
//! 拆分说明：成员/角色与社区本体在 `members`，频道角色与频道消息在
//! `channels`，话题（Thread）在 `threads`；三者共用本模块的常量、
//! 数据形状与纯函数。公开路径 `crate::domain::communities::*` 不变。

use serde::{Deserialize, Serialize};

mod channels;
mod members;
mod threads;

/// TangSeng 借用的角色编号（0 成员 / 1 群主 / 2 管理员）。
pub const ROLE_MEMBER: i64 = 0;
pub const ROLE_OWNER: i64 = 1;
pub const ROLE_ADMIN: i64 = 2;

/// 频道四类型（合同 §3.4）。
pub const CHANNEL_KINDS: [&str; 4] = ["text", "announce", "voice", "live"];

/// 带附件的消息类型：走 `PostMedia` 闸门（C2 的"每条消息类型的发送权限"）。
pub const MEDIA_TYPES: [&str; 5] = [
    "image",
    wxlike_core::msgmeta::rich_kind::FILE,
    wxlike_core::msgmeta::rich_kind::STICKER,
    wxlike_core::msgmeta::rich_kind::VOICE,
    wxlike_core::msgmeta::rich_kind::VIDEO,
];

/// 客户端能在频道里主动发的类型 = `text` + [`MEDIA_TYPES`]。
///
/// 白名单而不是黑名单：`system` / `msg.forward` 这些卡片
/// 由服务端逻辑落库，放开端点等于让人**伪造成系统口吻**发消息。
pub const CLIENT_SENDABLE: [&str; 6] = [
    "text",
    "image",
    wxlike_core::msgmeta::rich_kind::FILE,
    wxlike_core::msgmeta::rich_kind::STICKER,
    wxlike_core::msgmeta::rich_kind::VOICE,
    wxlike_core::msgmeta::rich_kind::VIDEO,
];

/// 发这条消息类型需要哪个权限点；注册表里没有的类型返回 `None`。
///
/// 判定顺序是"先问类型、再问频道形态"：公告频道额外要 `PostInAnnounce`，
/// 但类型闸门不会因此放松——公告频道里的图片仍然要同时持有两个点。
pub fn perm_for_type(type_id: &str) -> Option<crate::domain::perms::Perm> {
    if MEDIA_TYPES.contains(&type_id) {
        return Some(crate::domain::perms::Perm::PostMedia);
    }
    match wxlike_message::channel_class_of(type_id) {
        Some(wxlike_message::ChannelClass::Normal) => Some(crate::domain::perms::Perm::PostMessage),
        _ => None,
    }
}

/// 频道级角色（Zone C · C2）。名字与 Rocket.Chat 的频道角色对齐：
/// `owner` / `moderator` / `member` / `guest`。
///
/// 与社区级三档数字角色（`ROLE_OWNER` / `ROLE_ADMIN` / `ROLE_MEMBER`）的
/// 分工：**社区角色决定"能不能建/删频道、踢人、提管理员"，频道角色决定
/// "在这个频道里能说什么、能不能撤别人的消息"**。频道没有专属行时继承社区角色
/// （owner→owner、admin→moderator、member→member），有行则以行内为准——
/// 这样"把某人降成 guest 只准打字不准传图"不必动他的社区身份。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelRole {
    Owner,
    Moderator,
    Member,
    Guest,
}

impl ChannelRole {
    pub fn as_str(self) -> &'static str {
        match self {
            ChannelRole::Owner => "owner",
            ChannelRole::Moderator => "moderator",
            ChannelRole::Member => "member",
            ChannelRole::Guest => "guest",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "owner" => ChannelRole::Owner,
            "moderator" => ChannelRole::Moderator,
            "member" => ChannelRole::Member,
            "guest" => ChannelRole::Guest,
            _ => return None,
        })
    }

    /// 社区角色 → 频道角色的继承表。
    fn from_community(role: i64) -> Self {
        match role {
            ROLE_OWNER => ChannelRole::Owner,
            ROLE_ADMIN => ChannelRole::Moderator,
            _ => ChannelRole::Member,
        }
    }
}

/// 频道角色 → 权限集（纯函数，好测）。形状照 [`crate::domain::perms::role_perms`]。
///
/// * `owner`：这个频道里的一切，含提授频道角色与撤他人消息；
/// * `moderator`：能撤消息、能置顶、能在公告频道发，**不能授予角色**
///   （提权只归 owner，与社区层同一条规矩：被盗号的管理员不该自我复制）；
/// * `member`：打字 + 附件 + 开话题；
/// * `guest`：只能打字、开话题——**附件不行**（C2 的验收项）。
pub fn channel_role_perms(role: ChannelRole) -> &'static [crate::domain::perms::Perm] {
    use crate::domain::perms::Perm;
    const GUEST: &[Perm] = &[Perm::PostMessage, Perm::CreateThread];
    const MEMBER: &[Perm] = &[Perm::PostMessage, Perm::PostMedia, Perm::CreateThread];
    const MODERATOR: &[Perm] = &[
        Perm::PostMessage,
        Perm::PostMedia,
        Perm::PostInAnnounce,
        Perm::CreateThread,
        Perm::PinMessage,
        Perm::DeleteAnyMessage,
    ];
    const OWNER: &[Perm] = &[
        Perm::PostMessage,
        Perm::PostMedia,
        Perm::PostInAnnounce,
        Perm::CreateThread,
        Perm::PinMessage,
        Perm::DeleteAnyMessage,
        Perm::ManageChannel,
        Perm::ManageMembers,
        Perm::ManageRoles,
    ];
    match role {
        ChannelRole::Owner => OWNER,
        ChannelRole::Moderator => MODERATOR,
        ChannelRole::Member => MEMBER,
        ChannelRole::Guest => GUEST,
    }
}

// ---------------------------------------------------------------------------
// 数据形状
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CommunityRow {
    pub id: String,
    pub name: String,
    pub owner_uid: String,
    pub member_limit: i64,
    pub announcement: String,
    pub tenant_id: String,
    pub created_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ChannelRow {
    pub id: String,
    pub community_id: String,
    pub name: String,
    pub kind: String,
    pub tenant_id: String,
    pub created_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ThreadRow {
    pub id: String,
    pub channel_id: String,
    pub root_seq: i64,
    pub title: String,
    pub created_by: String,
    pub created_at: i64,
}

/// 频道角色名单的一行（`role` 是有效角色，`inherited` 说明它来自社区角色）。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ChannelRoleRow {
    pub user_id: String,
    pub role: String,
    pub inherited: bool,
    pub granted_by: String,
}

/// 社区级话题清单里的一行：话题本体 + 它所在的频道（跨频道聚合时必需）。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CommunityThreadRow {
    pub thread_id: String,
    pub channel_id: String,
    pub channel_name: String,
    pub root_seq: i64,
    pub title: String,
    pub created_by: String,
    pub created_at: i64,
    pub replies: i64,
    pub subscribed: bool,
}

/// 话题订阅关系（C3）：`muted` = 收得到历史但不再收推送。
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct ThreadSubscription {
    pub user_id: String,
    pub muted: bool,
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::perms::Perm;
    use crate::Platform;

    /// 矩阵本身要能被钉住：加一个权限点、动一档角色，先在这里红。
    #[tokio::test]
    async fn channel_role_matrix_tiers_are_strictly_separated() {
        let guest = channel_role_perms(ChannelRole::Guest);
        assert!(guest.contains(&Perm::PostMessage));
        assert!(!guest.contains(&Perm::PostMedia), "guest 不能发附件");
        assert!(!guest.contains(&Perm::PostInAnnounce));

        let member = channel_role_perms(ChannelRole::Member);
        assert!(member.contains(&Perm::PostMedia), "成员能发附件");
        assert!(
            !member.contains(&Perm::DeleteAnyMessage),
            "成员撤不动别人的"
        );

        let moderator = channel_role_perms(ChannelRole::Moderator);
        assert!(
            moderator.contains(&Perm::DeleteAnyMessage),
            "moderator 代撤"
        );
        assert!(moderator.contains(&Perm::PostInAnnounce));
        assert!(
            !moderator.contains(&Perm::ManageRoles),
            "提权只归 owner：被盗号的 moderator 不能自我复制"
        );

        let owner = channel_role_perms(ChannelRole::Owner);
        assert!(owner.contains(&Perm::ManageRoles));
        assert!(owner.contains(&Perm::ManageChannel));
    }

    /// 类型 → 权限点。注册表外的类型不给放行（包括 high_priority/ephemeral：
    /// 它们本来就不该从频道时间线口进来）。
    #[tokio::test]
    async fn message_type_maps_to_one_perm_point() {
        assert_eq!(perm_for_type("text"), Some(Perm::PostMessage));
        assert_eq!(perm_for_type("system"), Some(Perm::PostMessage));
        assert_eq!(perm_for_type("image"), Some(Perm::PostMedia));
        assert_eq!(
            perm_for_type(wxlike_core::msgmeta::rich_kind::VOICE),
            Some(Perm::PostMedia)
        );
        assert_eq!(perm_for_type("typing"), None, "high_priority 不进时间线");
        assert_eq!(perm_for_type("no.such.type"), None, "未注册的类型不放行");
    }

    #[tokio::test]
    async fn channel_role_names_round_trip_and_inherit() {
        for role in [
            ChannelRole::Owner,
            ChannelRole::Moderator,
            ChannelRole::Member,
            ChannelRole::Guest,
        ] {
            assert_eq!(ChannelRole::parse(role.as_str()), Some(role));
        }
        assert_eq!(ChannelRole::parse("boss"), None);
        assert_eq!(ChannelRole::from_community(ROLE_OWNER), ChannelRole::Owner);
        assert_eq!(
            ChannelRole::from_community(ROLE_ADMIN),
            ChannelRole::Moderator
        );
        assert_eq!(
            ChannelRole::from_community(ROLE_MEMBER),
            ChannelRole::Member
        );
    }

    /// 扇出的第一层：频道的信箱成员快照必须跟着社区成员走。
    /// 建频道落一次、入社区刷一次——漏掉任何一次，那个人就永远收不到频道消息。
    #[tokio::test]
    async fn sync_channel_members_tracks_the_community_roster() {
        let p = Platform::in_memory().unwrap();
        let owner = p.register("owner", "pw").await.unwrap();
        let bob = p.register("bob", "pw").await.unwrap();
        let community = p.create_community(&owner, "社群", 10).await.unwrap();
        p.join_community(&community, &bob).await.unwrap();
        let channel = p
            .create_channel(&community, &owner, "综合", "text")
            .await
            .unwrap();
        let roster = || async {
            p.message_port()
                .unwrap()
                .members((wxlike_message::OwnerType::Channel, &channel))
                .await
                .unwrap()
        };
        let mut got = roster().await;
        got.sort();
        let mut want = vec![owner.clone(), bob.clone()];
        want.sort();
        assert_eq!(got, want, "建频道就把社区成员写进信箱快照");

        let carol = p.register("carol", "pw").await.unwrap();
        p.join_community(&community, &carol).await.unwrap();
        assert_eq!(
            roster().await.len(),
            3,
            "入社区要刷新该社区下所有频道的快照"
        );

        // 频道不存在时报错，不静默过去（静默降级是本项目明令禁止的）
        let other = p
            .create_channel(&community, &owner, "招聘", "text")
            .await
            .unwrap();
        assert!(p.sync_channel_members("deadbeef").await.is_err());
        assert_eq!(roster().await.len(), 3, "另一个频道不受影响");
        assert_eq!(
            p.message_port()
                .unwrap()
                .members((wxlike_message::OwnerType::Channel, &other))
                .await
                .unwrap()
                .len(),
            3
        );
    }
}
