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
    tokens: HashMap<&'static str, String>,
}

const NAMES: [&str; 8] = [
    "alice", "bob", "carol", "dave", "erin", "frank", "grace", "heidi",
];

fn fixture() -> Fixture {
    let p = Platform::in_memory().unwrap();
    let alice = p.register("alice", "pw").unwrap();
    let mut members = Vec::new();
    let mut ids = HashMap::new();
    ids.insert("alice", alice.clone());
    for name in &NAMES[1..] {
        let id = p.register(name, "pw").unwrap();
        members.push(id.clone());
        ids.insert(*name, id);
    }
    let conv = p.create_group(&alice, "flood-room", &members).unwrap();
    let tokens = ids
        .iter()
        .map(|(name, id)| (*name, p.create_session(id, 3_600_000).unwrap()))
        .collect();
    Fixture {
        platform: p.shared(),
        conv,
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
    // 8 个参与者各自的 socket 各有独立内核接收缓冲。单 socket 默认 rcvbuf
    // 只能容纳约 221 个 64B 包，单个 socket 灌 1200 包会被内核提前丢弃，
    // 测试将无法稳定制造“预算外仍有数据待收”的状态。
    let mut media_addrs = Vec::new();
    for name in NAMES {
        let reply = room
            .join(&f.tokens[name], offer(), false)
            .expect("join 成功");
        media_addrs.push(reply.media_addr);
    }

    // 裸 UDP 洪泛：每个参与者 100 个 64B 包（每 socket 约 6% 缓冲占用），
    // 合计 800 > 单 tick 预算 512；首轮每 socket 上限 64，预算内共收 512。
    let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
    const PER_SOCKET: usize = 100;
    let total = (NAMES.len() * PER_SOCKET) as u64;
    for addr in &media_addrs {
        for _ in 0..PER_SOCKET {
            sender.send_to(&[0xAAu8; 64], *addr).unwrap();
        }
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
    assert!(room.recv_packets <= total, "不得超过实际发送数 {total}");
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
