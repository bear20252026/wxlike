use wxlike_ledger::{LedgerError, LedgerRepo};
use wxlike_persistence::LedgerApplyOutcome;

use crate::common::{post_req, setup_pg, teardown_pg, NOW};

#[tokio::test]
async fn pg_ledger_concurrency_no_overissue_and_idempotent() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 并发测试");
        return;
    };
    let (pg, schema) = setup_pg(&url).await;

    // 账户：conc 仅 1,000 分，20 个线程各借 100 → 恰好 10 笔成功，绝不超发。
    pg.create_account("rev", "revenue", "CNY", "virtual", "", NOW)
        .await
        .unwrap();
    pg.create_account("conc", "wallet", "CNY", "virtual", "", NOW)
        .await
        .unwrap();
    pg.create_account("sink", "wallet", "CNY", "virtual", "", NOW)
        .await
        .unwrap();
    pg.post_checked(
        &post_req(
            "conc-fund",
            "deposit",
            "fund",
            &[("conc", 1_000), ("rev", -1_000)],
        ),
        NOW,
    )
    .await
    .unwrap();

    let mut ok = 0usize;
    let mut insufficient = 0usize;
    let mut handles = Vec::new();
    for i in 0..20 {
        let pg = pg.clone();
        let req = post_req(
            &format!("conc-pay-{i}"),
            "payment",
            "并发消费",
            &[("conc", -100), ("sink", 100)],
        );
        handles.push(tokio::task::spawn(async move {
            pg.post_checked(&req, NOW).await
        }));
    }
    for h in handles {
        match h.await.expect("join post_checked").unwrap() {
            Ok(_) => ok += 1,
            Err(LedgerError::InsufficientFunds(..)) => insufficient += 1,
            Err(e) => panic!("并发双写出现非预期错误: {e:?}"),
        }
    }
    assert_eq!(ok, 10, "恰好 10 笔成功");
    assert_eq!(insufficient, 10, "其余 10 笔余额不足");
    assert_eq!(
        pg.balance_minor("conc").await.expect("balance"),
        0,
        "余额必须为 0，不得为负"
    );
    assert!(pg.available_minor("conc").await.expect("available") >= 0);

    // 同一幂等键 10 线程并发：只落一笔（2 条分录），其余 Replayed。
    pg.create_account("dup", "wallet", "CNY", "virtual", "", NOW)
        .await
        .unwrap();
    pg.post_checked(
        &post_req(
            "dup-fund",
            "deposit",
            "fund",
            &[("dup", 1_000_000), ("rev", -1_000_000)],
        ),
        NOW,
    )
    .await
    .unwrap();
    let mut applied = 0usize;
    let mut replayed = 0usize;
    let mut handles = Vec::new();
    for _ in 0..10 {
        let pg = pg.clone();
        handles.push(tokio::task::spawn(async move {
            let req = post_req(
                "dup-key",
                "payment",
                "并发幂等",
                &[("dup", -100), ("sink", 100)],
            );
            pg.post_checked(&req, NOW).await
        }));
    }
    for h in handles {
        match h.await.expect("join replay").unwrap().outcome {
            LedgerApplyOutcome::Applied => applied += 1,
            LedgerApplyOutcome::Replayed => replayed += 1,
        }
    }
    assert_eq!(applied, 1, "并发同键只允许一笔 Applied");
    assert_eq!(replayed, 9, "其余 9 笔 Replayed");
    let tx = pg
        .transaction_by_key("dup-key")
        .await
        .expect("q")
        .expect("幂等交易存在");
    assert_eq!(tx.entries.len(), 2, "只落一笔交易的两条分录");
    assert_eq!(
        pg.balance_minor("dup").await.expect("balance"),
        999_900,
        "只扣一次 100"
    );

    teardown_pg(&pg, &schema).await;
}
