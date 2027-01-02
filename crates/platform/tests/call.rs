//! 通话房间 HTTP 控制面契约（把 `rtc::room` 接进平台后的行为）。
//!
//! 覆盖：成员资格、开播/重复开播、进出房、静音权限、全员静音（参照 spreed
//! 的 force-mute）、踢人禁入、锁门、录制、移交主持、最后一人离开结束房间、
//! 出口码率分配接口。

mod common;

use common::PlatformRelExt;
use wxlike_platform::{CallInspector, Platform, RealtimeCalls};
use wxlike_rtc::room::Track;

struct Fixture {
    p: wxlike_platform::PlatformState,
    alice: String,
    bob: String,
    carol: String,
    dave: String,
    conv: String,
}

/// alice 建群，bob/carol 是成员，dave 是群外用户。
async fn fixture() -> Fixture {
    // #684 3B-2f：建群编排迁到 server RelationsService；这里先拿到共享句柄，
    // 经 `PlatformRelExt::create_group` 委托真实挂载（与 HTTP 栈同一规则）。
    let p = Platform::in_memory().unwrap().shared();
    let alice = p.register("alice", "pw").await.unwrap();
    let bob = p.register("bob", "pw").await.unwrap();
    let carol = p.register("carol", "pw").await.unwrap();
    let dave = p.register("dave", "pw").await.unwrap();
    let conv = p
        .create_group(&alice, "通话群", &[bob.clone(), carol.clone()])
        .await
        .unwrap();
    Fixture {
        p,
        alice,
        bob,
        carol,
        dave,
        conv,
    }
}

#[tokio::test]
async fn outsider_cannot_start_or_join() {
    let f = fixture().await;
    assert!(f.p.start_call(&f.conv, &f.dave, 8).await.is_err());
    assert!(f.p.join_call(&f.conv, &f.dave).await.is_err());
    // 群外用户也看不到房间状态
    assert!(f.p.call_state(&f.conv, &f.dave).await.is_err());
}

#[tokio::test]
async fn start_twice_conflicts_and_state_shows_host() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    assert!(f.p.start_call(&f.conv, &f.bob, 8).await.is_err());

    let st = f.p.call_state(&f.conv, &f.bob).await.unwrap().unwrap();
    assert!(st.live);
    assert_eq!(st.host.as_deref(), Some(f.alice.as_str()));
    assert_eq!(st.participants.len(), 1, "只有房主在房");
    assert_eq!(st.participants[0].role, "host");
}

#[tokio::test]
async fn join_leave_and_state() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();
    // 重复 join 幂等（客户端重连）
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    let st = f.p.call_state(&f.conv, &f.carol).await.unwrap().unwrap();
    assert_eq!(st.participants.len(), 2);

    f.p.leave_call(&f.conv, &f.bob).await.unwrap();
    let st = f.p.call_state(&f.conv, &f.carol).await.unwrap().unwrap();
    assert_eq!(st.participants.len(), 1);
}

#[tokio::test]
async fn member_cannot_mute_others_but_host_can() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();
    f.p.join_call(&f.conv, &f.carol).await.unwrap();

    // 普通成员不能静别人
    assert!(f
        .p
        .mute_in_call(&f.conv, &f.bob, &f.carol, Track::Audio, true)
        .await
        .is_err());
    // 自己静自己可以
    f.p.mute_in_call(&f.conv, &f.bob, &f.bob, Track::Audio, true)
        .await
        .unwrap();
    // 主持人可以静别人
    f.p.mute_in_call(&f.conv, &f.alice, &f.carol, Track::Video, true)
        .await
        .unwrap();

    let st = f.p.call_state(&f.conv, &f.bob).await.unwrap().unwrap();
    let bob = st.participants.iter().find(|p| p.user == f.bob).unwrap();
    let carol = st.participants.iter().find(|p| p.user == f.carol).unwrap();
    assert!(bob.audio_muted && !bob.video_muted, "音视频独立");
    assert!(carol.video_muted && !carol.audio_muted);
}

#[tokio::test]
async fn mute_all_requires_moderator_and_affects_everyone() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();
    f.p.join_call(&f.conv, &f.carol).await.unwrap();

    // 普通成员不能全员静音
    assert!(f
        .p
        .mute_all_in_call(&f.conv, &f.bob, Track::Audio, true)
        .await
        .is_err());

    let affected =
        f.p.mute_all_in_call(&f.conv, &f.alice, Track::Audio, true)
            .await
            .unwrap();
    assert_eq!(affected, 3);
    let st = f.p.call_state(&f.conv, &f.bob).await.unwrap().unwrap();
    assert!(st.participants.iter().all(|p| p.audio_muted));

    // 解除也只由主持人做
    f.p.mute_all_in_call(&f.conv, &f.alice, Track::Audio, false)
        .await
        .unwrap();
    let st = f.p.call_state(&f.conv, &f.bob).await.unwrap().unwrap();
    assert!(st.participants.iter().all(|p| !p.audio_muted));
}

#[tokio::test]
async fn kick_removes_and_blocks_rejoin() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    // 成员不能踢人
    assert!(f.p.kick_from_call(&f.conv, &f.bob, &f.alice).await.is_err());
    // 主持人可以，且不能踢自己
    assert!(f
        .p
        .kick_from_call(&f.conv, &f.alice, &f.alice)
        .await
        .is_err());
    f.p.kick_from_call(&f.conv, &f.alice, &f.bob).await.unwrap();

    let st = f.p.call_state(&f.conv, &f.carol).await.unwrap().unwrap();
    assert_eq!(st.participants.len(), 1);
    // 被踢者不可再进
    assert!(f.p.join_call(&f.conv, &f.bob).await.is_err());
}

#[tokio::test]
async fn lock_blocks_new_members() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    assert!(
        f.p.lock_call(&f.conv, &f.bob, true).await.is_err(),
        "仅主持人可锁"
    );
    f.p.lock_call(&f.conv, &f.alice, true).await.unwrap();

    assert!(
        f.p.join_call(&f.conv, &f.carol).await.is_err(),
        "锁门后新人进不来"
    );
    // 已在房内的人不受影响
    let st = f.p.call_state(&f.conv, &f.bob).await.unwrap().unwrap();
    assert_eq!(st.participants.len(), 2);
    assert!(st.locked);

    f.p.lock_call(&f.conv, &f.alice, false).await.unwrap();
    f.p.join_call(&f.conv, &f.carol).await.unwrap();
}

#[tokio::test]
async fn recording_is_host_only_and_visible() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    assert!(f.p.record_call(&f.conv, &f.bob, true).await.is_err());
    f.p.record_call(&f.conv, &f.alice, true).await.unwrap();

    let st = f.p.call_state(&f.conv, &f.bob).await.unwrap().unwrap();
    assert!(st.recording);
}

#[tokio::test]
async fn transfer_changes_host_and_demotes_previous() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    f.p.transfer_call(&f.conv, &f.alice, &f.bob).await.unwrap();
    let st = f.p.call_state(&f.conv, &f.carol).await.unwrap().unwrap();
    assert_eq!(st.host.as_deref(), Some(f.bob.as_str()));
    // 原主持人已无锁门权
    assert!(f.p.lock_call(&f.conv, &f.alice, true).await.is_err());
    // 新主持人可以
    f.p.lock_call(&f.conv, &f.bob, true).await.unwrap();
}

#[tokio::test]
async fn last_participant_leaving_ends_the_room() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    assert_eq!(f.p.calls().len(), 1);

    f.p.leave_call(&f.conv, &f.alice).await.unwrap();
    assert_eq!(f.p.calls().len(), 0, "最后一人离开即结束");
    assert!(f.p.call_state(&f.conv, &f.bob).await.unwrap().is_none());
}

#[tokio::test]
async fn hand_raise_is_visible_in_state() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    f.p.hand_in_call(&f.conv, &f.bob, true).await.unwrap();
    let st = f.p.call_state(&f.conv, &f.alice).await.unwrap().unwrap();
    let bob = st.participants.iter().find(|p| p.user == f.bob).unwrap();
    assert!(bob.hand_raised);
}

#[tokio::test]
async fn egress_endpoint_returns_probe_plan_without_subscriptions() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    let plan = f.p.call_egress(&f.conv, &f.bob, 1_000_000).await.unwrap();
    assert!(plan.tracks.is_empty());
    assert_eq!(plan.bwe.0, wxlike_rtc::sfu::NO_TRACK_BWE_CURRENT);
}

#[tokio::test]
async fn capacity_is_enforced() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 2).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();
    assert!(f.p.join_call(&f.conv, &f.carol).await.is_err(), "满员拒绝");
}

// -- 通话信令中继（offer/answer/ICE）：媒体面协商的前置 ----------------------

use wxlike_rtc::signal::{Signal, SignalContent};

fn invite(call_id: &str, from: &str, to: &str) -> Signal {
    Signal::new(
        call_id,
        from,
        to,
        SignalContent::Invite {
            sdp: serde_json::json!({"type": "offer", "sdp": "v=0"}),
            video: true,
        },
    )
}

#[tokio::test]
async fn signals_relay_between_participants() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    // alice 发 offer 给 bob
    let dropped =
        f.p.post_call_signal(&f.conv, &f.alice, invite("c1", &f.alice, &f.bob))
            .await
            .unwrap();
    assert_eq!(dropped, 0);

    let got = f.p.take_call_signals(&f.conv, &f.bob).await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].call_id, "c1");
    assert_eq!(got[0].from, f.alice);

    // 读即清：再取一次为空
    assert!(f
        .p
        .take_call_signals(&f.conv, &f.bob)
        .await
        .unwrap()
        .is_empty());
    // alice 自己队列里没有东西
    assert!(f
        .p
        .take_call_signals(&f.conv, &f.alice)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn forged_sender_is_overwritten() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    // bob 谎称自己是 alice
    let mut forged = invite("c1", &f.alice, &f.alice);
    forged.from = f.alice.clone();
    f.p.post_call_signal(&f.conv, &f.bob, forged).await.unwrap();
    let got = f.p.take_call_signals(&f.conv, &f.alice).await.unwrap();
    assert_eq!(got[0].from, f.bob, "from 必须被改写成真实发送者");
}

#[tokio::test]
async fn signals_rejected_for_outsiders_and_absent_recipients() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    // 收件人不在房里
    assert!(f
        .p
        .post_call_signal(&f.conv, &f.alice, invite("c1", &f.alice, &f.carol))
        .await
        .is_err());
    // 群外用户发不了
    assert!(f
        .p
        .post_call_signal(&f.conv, &f.dave, invite("c1", &f.dave, &f.alice))
        .await
        .is_err());
    // 非成员取不到（会先被成员判定挡住）
    assert!(f.p.take_call_signals(&f.conv, &f.dave).await.is_err());
}

#[tokio::test]
async fn signal_queue_is_bounded_and_drops_oldest() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();

    let mut dropped = 0;
    for i in 0..70 {
        let mut sig = invite(&format!("c{i}"), &f.alice, &f.bob);
        sig.content = SignalContent::Candidate {
            sdp_mid: "0".into(),
            sdp_mline_index: 0,
            candidate: format!("cand-{i}"),
        };
        dropped += f.p.post_call_signal(&f.conv, &f.alice, sig).await.unwrap();
    }
    assert_eq!(dropped, 6, "70 条塞进 64 的队列，丢 6 条最旧");
    let got = f.p.take_call_signals(&f.conv, &f.bob).await.unwrap();
    assert_eq!(got.len(), 64);
    // 留下的是最新的那批
    match &got[0].content {
        SignalContent::Candidate { candidate, .. } => assert_eq!(candidate, "cand-6"),
        other => panic!("unexpected {other:?}"),
    }
}

#[tokio::test]
async fn leaving_clears_pending_signals() {
    let f = fixture().await;
    f.p.start_call(&f.conv, &f.alice, 8).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();
    f.p.post_call_signal(&f.conv, &f.alice, invite("c1", &f.alice, &f.bob))
        .await
        .unwrap();

    f.p.leave_call(&f.conv, &f.bob).await.unwrap();
    f.p.join_call(&f.conv, &f.bob).await.unwrap();
    assert!(
        f.p.take_call_signals(&f.conv, &f.bob)
            .await
            .unwrap()
            .is_empty(),
        "离房即丢弃积压，避免重连时读到陈旧 offer"
    );
}
