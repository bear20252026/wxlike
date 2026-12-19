//! #655 子线 H：`SfuRoom::receive_all` 单 tick 收包预算。
//!
//! 远端洪泛不得在一个 tick 内无界收包卡死整个房间：
//! * 单次 `poll()` 收到的包数不得超过 `MAX_PACKETS_PER_TICK`；
//! * 预算耗尽后剩余数据报留在 OS 缓冲，后续 tick 继续收（不静默丢弃）。

use std::collections::HashMap;
use std::net::UdpSocket;

use wxlike_platform::{AccountSessions, Platform, PlatformState};
use wxlike_rtc::media::MediaSession;
use wxlike_sfu::{SfuRoom, MAX_PACKETS_PER_TICK};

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
    let conv = p
        .create_group(&alice, "flood-room", &[bob.clone()])
        .unwrap();
    let ids = HashMap::from([("alice", alice), ("bob", bob)]);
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

#[test]
fn single_tick_is_bounded_and_remaining_packets_are_deferred() {
    let f = fixture();
    let mut room = SfuRoom::new(
        f.platform.clone(),
        &f.conv,
        Some("127.0.0.1".parse().unwrap()),
        0,
    );
    let reply = room
        .join(&f.tokens["alice"], offer(), false)
        .expect("join 成功");

    // 裸 UDP 洪泛：1200 个 64B 包（约 75KiB，低于常见 socket 接收缓冲，
    // 且远大于单 tick 预算 512）。
    let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
    for _ in 0..1200 {
        sender.send_to(&[0xAAu8; 64], reply.media_addr).unwrap();
    }

    room.poll();
    let first_tick = room.recv_packets;
    assert!(first_tick > 0, "应收到洪泛包");
    assert!(
        first_tick <= MAX_PACKETS_PER_TICK as u64,
        "单 tick 收包不得超过预算 {MAX_PACKETS_PER_TICK}，实际 {first_tick}"
    );

    // 后续 tick 继续收剩余包：预算是每 tick 重置，不是永久丢弃。
    for _ in 0..10 {
        room.poll();
    }
    assert!(
        room.recv_packets > first_tick,
        "预算外的包应留待后续 tick 接收，首 tick={first_tick} 总收={}",
        room.recv_packets
    );
    assert!(room.recv_packets <= 1200, "不得超过实际发送数");
}

#[test]
fn idle_tick_does_not_grow_counter() {
    let f = fixture();
    let mut room = SfuRoom::new(
        f.platform.clone(),
        &f.conv,
        Some("127.0.0.1".parse().unwrap()),
        0,
    );
    room.join(&f.tokens["alice"], offer(), false).unwrap();
    room.poll();
    assert_eq!(room.recv_packets, 0);
    room.poll();
    assert_eq!(room.recv_packets, 0);
}
