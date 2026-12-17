//! P2-2 红包过期 sweep 在真实 PostgreSQL 上的并发/幂等取证。
//!
//! 与 `wallet.rs` 内的 SQLite 单测分开存放：本测试依赖 `WXLIKE_TEST_PG_URL`
//! 连真实 PG（无该变量时开头普通 return，不使用 `#[ignore]`），由
//! `ci/jobs/build/pg_platform_tests.sh` 的 platform 段以 `postgres_` 过滤器选中。
//! 两条独立连接池（两个 `Platform` 实例）在同一屏障后并发 sweep，验证条件 UPDATE
//! 的行锁守卫让败者影响 0 行、整轮只退款一次，且二次顺序 sweep 幂等返回 0。

use crate::Platform;

/// P2-2 真实 PostgreSQL 并发 sweep：两条独立池连接（两个 Platform 实例）
/// 在同一屏障后并发跑过期红包 sweep，条件 UPDATE 的行锁守卫必须让败者
/// 影响 0 行，整轮只退款一次（余额增量恰为未领余额，二次顺序 sweep 为 0）。
/// 无 `WXLIKE_TEST_PG_URL` 时普通 return（不使用 `#[ignore]`）；由
/// pg-integration job 的 `cargo test -p wxlike-platform --lib -- postgres_` 选中。
#[cfg(test)]
#[test]
fn postgres_wallet_sweep_concurrent_refunds_once() {
    let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    std::env::set_var("WXLIKE_STORAGE", "postgres");
    std::env::set_var("WXLIKE_PG_URL", &url);

    let p = Platform::open_with(None, crate::PlatformOptions::default())
        .expect("open PG platform for wallet sweep");
    let suffix = crate::auth::random_hex(8);
    let alice = p
        .register(&format!("pg_sweep_{suffix}"), "pw")
        .expect("register alice");
    p.fund(&alice, 1_000, "test").expect("fund alice");
    let rp = p
        .create_redpacket(&alice, 300, 3, "pg sweep 包", None)
        .expect("create redpacket");
    // 不领取任何份额，把截止时间拨到过去，使未领余额 300 可被 sweep 退款。
    {
        let c = p.db().acquire();
        c.execute(
            "UPDATE redpackets SET expire_at = ?1 WHERE id = ?2",
            crate::storage::params![1_i64, rp.clone()],
        )
        .expect("expire redpacket");
    }
    let before = crate::domain::repo::wallet::wallet_balance(&p.db().acquire(), &alice)
        .expect("balance before sweep")
        .expect("alice wallet row");

    // 两个独立 Platform（各自连接池）在屏障后并发 sweep，制造真实 PG 行锁竞争。
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            // WXLIKE_STORAGE/WXLIKE_PG_URL 由主线程在 spawn 前设置，进程内可见。
            let worker = Platform::open_with(None, crate::PlatformOptions::default())
                .expect("open worker PG platform");
            barrier.wait();
            worker.sweep_expired_redpackets()
        }));
    }
    let mut claimed = 0usize;
    for handle in handles {
        let n = handle
            .join()
            .expect("sweep worker thread panicked")
            .expect("concurrent sweep");
        claimed += n;
    }
    assert_eq!(claimed, 1, "两条并发 sweep 必须只有一个赢家认领退款");

    // 赢家提交后，顺序再 sweep 一次：包已 expired，返回 0、不重复退款。
    assert_eq!(
        p.sweep_expired_redpackets().expect("idempotent sweep"),
        0,
        "二次 sweep 不得新增退款"
    );
    let after = crate::domain::repo::wallet::wallet_balance(&p.db().acquire(), &alice)
        .expect("balance after sweep")
        .expect("alice wallet row");
    assert_eq!(
        after - before,
        300,
        "并发 sweep 只能退款一次（未领余额 300），双退会得到 600、漏退为 0"
    );
    assert_eq!(
        p.redpacket(&rp).expect("redpacket").expect("row").status,
        "expired",
        "认领成功的红包状态必须翻成 expired"
    );
}
