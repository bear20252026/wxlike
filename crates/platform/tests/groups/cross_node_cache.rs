//! #636 P2：`group_cache` 跨节点失效。
//!
//! 两个独立 [`Platform`]（各自持有进程内缓存、共享同一个 SQLite 文件库）模拟
//! 多节点部署：A 节点提交的成员变更会让 `groups.members_version` 经触发器自增，
//! B 节点下一次 `cached_members` 必须凭 DB 版本检测到本地条目陈旧并回库重载——
//! 不依赖 B 本地 `invalidate_group`，也不靠短 TTL。
//!
//! 同文件还覆盖并发读线程与写线程交错时不 panic、写停后两节点最终名单一致。

use std::path::PathBuf;
use std::sync::Arc;

use crate::common::PlatformRelExt;
use wxlike_platform::{Platform, PlatformOptions, PlatformState};

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("rt")
        .block_on(f)
}

fn temp_db_path(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "wxlike-cross-node-{}-{tag}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("platform.db")
}

fn open_node(path: &std::path::Path) -> PlatformState {
    Platform::open_with(
        Some(path.to_str().unwrap()),
        PlatformOptions {
            pbkdf2_rounds: 1_000,
            ..Default::default()
        },
    )
    .expect("open second node on the same SQLite file")
    .shared()
}

#[tokio::test]
async fn cross_node_membership_change_is_detected_via_db_version() {
    let path = temp_db_path("cache");
    let node_a = open_node(&path);
    let node_b = open_node(&path);

    let alice = node_a.register("alice", "pw").await.unwrap();
    let bob = node_a.register("bob", "pw").await.unwrap();
    let carol = node_a.register("carol", "pw").await.unwrap();

    let gid = node_a
        .create_group(&alice, "g", std::slice::from_ref(&bob))
        .await
        .unwrap();

    // B 节点首次读：回填本地缓存（建群时 owner+成员插入触发版本自增）。
    let b_first = node_b.cached_members(&gid).await.unwrap().unwrap();
    assert_eq!(b_first.len(), 2);
    assert_eq!(node_b.group_cache_len(), 1, "首次读回填一条缓存");

    // A 节点加人（触发器自增版本 + A 本地失效）；B 没有任何本地失效调用。
    let added = node_a
        .add_members(&gid, &alice, std::slice::from_ref(&carol))
        .await
        .unwrap();
    assert_eq!(added, 1);

    // B 下一次读必须凭 DB 版本发现陈旧并回库，名单变为 3 人。
    let b_after_add = node_b.cached_members(&gid).await.unwrap().unwrap();
    assert_eq!(b_after_add.len(), 3, "B 节点应跨节点看到 A 的加人");
    assert!(b_after_add.contains(&carol));
    // 条目原地更新（map len 仍为 1），不是重复插入。
    assert_eq!(node_b.group_cache_len(), 1);

    // A 踢人（bob）；B 再次凭版本看到 2 人且不含 bob。
    node_a.remove_member(&gid, &alice, &bob).await.unwrap();
    let b_after_remove = node_b.cached_members(&gid).await.unwrap().unwrap();
    assert_eq!(b_after_remove.len(), 2);
    assert!(!b_after_remove.contains(&bob));
    assert!(b_after_remove.contains(&carol));

    // 非群会话（DM id）在两个节点都保持 None 语义，不被版本查询误判成空群。
    assert_eq!(node_b.cached_members("d-alice~bob").await.unwrap(), None);

    drop(node_a);
    drop(node_b);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[tokio::test]
async fn concurrent_readers_on_second_node_stay_consistent_while_first_mutates() {
    let path = temp_db_path("conc");
    let node_a = Arc::new(open_node(&path));
    let node_b = Arc::new(open_node(&path));

    let alice = node_a.register("alice", "pw").await.unwrap();
    let bob = node_a.register("bob", "pw").await.unwrap();
    let carol = node_a.register("carol", "pw").await.unwrap();
    let gid = node_a
        .create_group(&alice, "g", std::slice::from_ref(&bob))
        .await
        .unwrap();
    // 预热 B 缓存。
    assert!(node_b.cached_members(&gid).await.unwrap().is_some());

    std::thread::scope(|s| {
        // 读线程：B 上反复读，任何一次都不得 panic，且群始终至少有 owner。
        for _ in 0..4 {
            let b = Arc::clone(&node_b);
            let gid = gid.clone();
            s.spawn(move || {
                block_on(async move {
                    for _ in 0..100 {
                        if let Some(members) = b.cached_members(&gid).await.unwrap() {
                            assert!(!members.is_empty());
                        }
                    }
                })
            });
        }

        // 写线程：A 上交替加/踢 carol，制造版本抖动与跨节点失效窗口。
        let a = Arc::clone(&node_a);
        let gid = gid.clone();
        let alice = alice.clone();
        s.spawn(move || {
            block_on(async move {
                for i in 0..30 {
                    if i % 2 == 0 {
                        a.add_members(&gid, &alice, std::slice::from_ref(&carol))
                            .await
                            .unwrap();
                    } else {
                        a.remove_member(&gid, &alice, &carol).await.unwrap();
                    }
                }
            });
        });
    });

    // 写线程结束后无并发写入：B 最终读到的名单必须与 A/DB 完全一致。
    let final_b = node_b.cached_members(&gid).await.unwrap().unwrap();
    let final_a = node_a.cached_members(&gid).await.unwrap().unwrap();
    assert_eq!(final_b, final_a, "B 最终必须与 A/DB 名单一致");

    drop(node_a);
    drop(node_b);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}
