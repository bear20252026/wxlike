//! #655 子线 H：直播连麦审批与权限清理负向测试。
//!
//! 覆盖：
//! * 未显式审批不得入会（fail-closed，且不留半连接）；
//! * host 不能经连麦路径被批准/入会/撤销（防房主权限被降级或提权）；
//! * 撤销连麦同时清审批与发布权限；
//! * 离开/被踢后连接、连麦名单、审批全部清理，重连必须重新审批；
//! * 停播清空审批。

use std::collections::HashMap;
use std::net::UdpSocket;

use wxlike_platform::{AccountSessions, Platform, PlatformState};
use wxlike_rtc::media::MediaSession;
use wxlike_sfu::live::{LiveRoom, LiveRoomError};
use wxlike_sfu::SfuRoom;

struct Fixture {
    platform: PlatformState,
    conv: String,
    ids: HashMap<&'static str, String>,
    tokens: HashMap<&'static str, String>,
}

fn fixture() -> Fixture {
    let p = Platform::in_memory().unwrap();
    let alice = p.register("alice", "pw").unwrap();
    let bob = p.register("bob", "pw").unwrap();
    let carol = p.register("carol", "pw").unwrap();
    let conv = p
        .create_group(&alice, "live-room", &[bob.clone(), carol.clone()])
        .unwrap();
    let ids = HashMap::from([("alice", alice), ("bob", bob), ("carol", carol)]);
    let tokens = ids
        .iter()
        .map(|(name, id)| (*name, p.create_session(id, 3_600_000).unwrap()))
        .collect();
    Fixture {
        platform: p.shared(),
        conv,
        ids,
        tokens,
    }
}

fn offer() -> serde_json::Value {
    let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
    socket.set_nonblocking(true).unwrap();
    let local = socket.local_addr().unwrap();
    let mut session = MediaSession::new(true);
    session.add_host_candidate(local);
    session.offer(false).unwrap()
}

fn new_live(f: &Fixture) -> LiveRoom {
    let room = SfuRoom::new(
        f.platform.clone(),
        &f.conv,
        Some("127.0.0.1".parse().unwrap()),
        0,
    );
    LiveRoom::new(room, f.ids["alice"].as_str())
}

#[test]
fn unapproved_cohost_join_is_rejected_and_leaves_no_connection() {
    let f = fixture();
    let mut live = new_live(&f);

    let err = live
        .join_cohost(&f.ids["carol"], &f.tokens["carol"], offer(), false)
        .unwrap_err();
    assert!(
        matches!(err, LiveRoomError::NotApproved),
        "未审批必须拒绝: {err:?}"
    );
    assert_eq!(live.viewer_connections(), 0, "拒绝后不得留下半连接");
    assert!(!live.is_cohost(&f.ids["carol"]));
    assert!(!live.is_approved_cohost(&f.ids["carol"]));
}

#[test]
fn host_cannot_be_approved_joined_or_revoked_as_cohost() {
    let f = fixture();
    let mut live = new_live(&f);

    // 审批入口拒绝 host
    assert!(!live.approve_cohost(&f.ids["alice"]));
    assert!(!live.is_approved_cohost(&f.ids["alice"]));

    // 连麦入会路径拒绝 host（防止把房主塞进 cohosts 后被 revoke 降级）
    let err = live
        .join_cohost(&f.ids["alice"], &f.tokens["alice"], offer(), false)
        .unwrap_err();
    assert!(matches!(err, LiveRoomError::HostProtected), "{err:?}");

    // 主播正常入会并发布
    live.join_host(&f.ids["alice"], &f.tokens["alice"], offer(), false)
        .unwrap();
    assert!(live.media().is_publisher(&f.ids["alice"]));

    // 经 cohost 路径撤销 host 权限被拒，房主发布权限保持
    assert!(!live.revoke_cohost(&f.ids["alice"]));
    assert!(live.media().is_publisher(&f.ids["alice"]));
    assert!(!live.is_cohost(&f.ids["alice"]));
}

#[test]
fn revoke_clears_approval_and_publisher() {
    let f = fixture();
    let mut live = new_live(&f);

    assert!(live.approve_cohost(&f.ids["carol"]));
    live.join_cohost(&f.ids["carol"], &f.tokens["carol"], offer(), false)
        .unwrap();
    assert!(live.is_cohost(&f.ids["carol"]));
    assert!(live.is_approved_cohost(&f.ids["carol"]));
    assert!(live.media().is_publisher(&f.ids["carol"]));

    // 撤销：连麦名单、审批、发布权限一并清除
    assert!(live.revoke_cohost(&f.ids["carol"]));
    assert!(!live.is_cohost(&f.ids["carol"]));
    assert!(!live.is_approved_cohost(&f.ids["carol"]));
    assert!(!live.media().is_publisher(&f.ids["carol"]));

    // 审批已清，未重新批准不能再入会（审批先于 room.join，不会撞 PeerConflict）
    let err = live
        .join_cohost(&f.ids["carol"], &f.tokens["carol"], offer(), false)
        .unwrap_err();
    assert!(matches!(err, LiveRoomError::NotApproved));
}

#[test]
fn leave_clears_connection_cohost_and_approval() {
    let f = fixture();
    let mut live = new_live(&f);

    assert!(live.approve_cohost(&f.ids["carol"]));
    live.join_cohost(&f.ids["carol"], &f.tokens["carol"], offer(), false)
        .unwrap();
    assert_eq!(live.viewer_connections(), 1);

    // 离开/被踢统一清理
    live.leave_participant(&f.ids["carol"]);
    assert_eq!(live.viewer_connections(), 0);
    assert!(!live.is_cohost(&f.ids["carol"]));
    assert!(!live.is_approved_cohost(&f.ids["carol"]));

    // 离开后审批失效：直接重连被拒
    let err = live
        .join_cohost(&f.ids["carol"], &f.tokens["carol"], offer(), false)
        .unwrap_err();
    assert!(matches!(err, LiveRoomError::NotApproved));

    // 重新审批后可以再次入会
    assert!(live.approve_cohost(&f.ids["carol"]));
    live.join_cohost(&f.ids["carol"], &f.tokens["carol"], offer(), false)
        .unwrap();
    assert!(live.is_cohost(&f.ids["carol"]));
    assert!(live.is_approved_cohost(&f.ids["carol"]));
}

#[test]
fn stop_clears_approved_cohosts() {
    let f = fixture();
    let mut live = new_live(&f);
    assert!(live.approve_cohost(&f.ids["carol"]));
    assert!(live.is_approved_cohost(&f.ids["carol"]));

    let disconnected = live.stop();
    assert_eq!(disconnected, 0);
    assert!(!live.is_approved_cohost(&f.ids["carol"]));
    assert!(!live.is_cohost(&f.ids["carol"]));

    // 停播后任何入会都被拒
    let err = live
        .join_cohost(&f.ids["carol"], &f.tokens["carol"], offer(), false)
        .unwrap_err();
    assert!(matches!(err, LiveRoomError::Stopped));
}
