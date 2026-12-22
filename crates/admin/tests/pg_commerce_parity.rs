//! G00-04 admin commerce SQLite↔PostgreSQL 语义 parity 测试（真实 PG19）。
//!
//! 运行：
//! ```sh
//! WXLIKE_TEST_PG_URL='postgresql://postgres:postgres@127.0.0.1:5432/postgres' \
//!   cargo test -p wxlike-admin --test pg_commerce_parity -- --nocapture
//! ```
//! 未设置 `WXLIKE_TEST_PG_URL` 时直接 return。设置后真连 5432，在自建临时
//! schema 中建 `g14_*` commerce 表（PG DDL 是 `0001_g14_ops.sql` 的忠实类型翻译），
//! 跑完 `DROP SCHEMA ... CASCADE`。
//!
//! 同一套业务脚本（商户/订单/发卡核销/退款幂等与容量/补账分录/对账差异）分别在
//! SQLite 临时文件库与 PG 临时 schema 执行，断言行内容、退款幂等、容量边界、
//! 分录借贷与去重、对账去重与状态流转完全一致；并发退款不超发、同幂等键只落一笔。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_admin::commerce::{CommerceRepoError, PgCommerceRepo, SqliteCommerceRepo};
use wxlike_admin::store::{UP_SQL, UP_SQL_V2, UP_SQL_V3, UP_SQL_V4};
use wxlike_persistence::{
    CommerceCardRow, CommerceJournalEntryRow, CommerceJournalLine, CommerceMerchantRow,
    CommerceOrderRow, CommerceReconDiffRow, CommerceRefundRow, CommerceRepo,
};
use wxlike_sqlstore::Connection;

const NOW: i64 = 1_700_000_000_000;

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn merchant(id: &str) -> CommerceMerchantRow {
    CommerceMerchantRow {
        id: id.to_string(),
        name: format!("商户{id}"),
        state: "active".to_string(),
        payout_masked: "****1234".to_string(),
        created_at: NOW,
    }
}

fn order(id: &str, merchant_id: &str, amount: i64) -> CommerceOrderRow {
    CommerceOrderRow {
        id: id.to_string(),
        merchant_id: merchant_id.to_string(),
        internal_no: format!("INT-{id}"),
        external_no: format!("EXT-{id}"),
        amount_cents: amount,
        currency: "CNY".to_string(),
        state: "paid".to_string(),
        created_at: NOW,
    }
}

fn card(id: &str, merchant_id: &str, face: i64) -> CommerceCardRow {
    CommerceCardRow {
        id: id.to_string(),
        merchant_id: merchant_id.to_string(),
        title: format!("券{id}"),
        face_value_cents: face,
        state: "active".to_string(),
        issued_at: NOW,
    }
}

fn refund(id: &str, order_id: &str, amount: i64, idem: &str) -> CommerceRefundRow {
    CommerceRefundRow {
        id: id.to_string(),
        order_id: order_id.to_string(),
        amount_cents: amount,
        state: "pending".to_string(),
        reason: "测试退款".to_string(),
        requested_by: "op1".to_string(),
        approved_by: None,
        second_approver: None,
        idem: idem.to_string(),
        created_at: NOW,
        updated_at: NOW,
    }
}

fn recon(id: &str, batch: &str, external: &str) -> CommerceReconDiffRow {
    CommerceReconDiffRow {
        id: id.to_string(),
        batch: batch.to_string(),
        external_no: external.to_string(),
        internal_no: "I1".to_string(),
        kind: "missing".to_string(),
        amount_delta_cents: 100,
        state: "open".to_string(),
        note: String::new(),
        resolved_by: None,
        resolved_at: None,
    }
}

#[derive(Debug, PartialEq)]
struct CommerceSnap {
    merchants: Vec<CommerceMerchantRow>,
    orders: Vec<CommerceOrderRow>,
    cards: Vec<CommerceCardRow>,
    refunds: Vec<CommerceRefundRow>,
    journal: Vec<CommerceJournalEntryRow>,
    recon: Vec<CommerceReconDiffRow>,
    redeem_face: i64,
    duplicate_redeem_rejected: bool,
    duplicate_idem_replay: bool,
    capacity_rejected: bool,
    boundary_ok: bool,
    journal_dup_rejected: bool,
    journal_unbalanced_rejected: bool,
    recon_dup_import_false: bool,
    recon_resolve_twice_rejected: bool,
}

/// 同一套 commerce 业务脚本，SQLite 与 PG 各跑一遍。
fn run_script<R: CommerceRepo<Error = CommerceRepoError>>(
    repo: &R,
) -> Result<CommerceSnap, CommerceRepoError> {
    // 1) 商户 + 订单 + 卡券。
    repo.insert_merchant(&merchant("m1"))?;
    repo.insert_order(&order("o1", "m1", 10_000))?;
    repo.insert_card(&card("c1", "m1", 5_000))?;

    // 2) 卡券核销；同卡同单重复核销必须拒绝。
    let redeem_face = repo.redeem_card("c1", "o1", "rd1", NOW)?;
    let duplicate_redeem_rejected = repo.redeem_card("c1", "o1", "rd2", NOW).is_err();

    // 3) 退款：幂等重放 + 容量边界。
    let (rf1, first) = repo.request_refund(&refund("rf1", "o1", 3_000, "idem-1"))?;
    assert!(!first);
    let (rf1_replay, replay) = repo.request_refund(&refund("rf1", "o1", 3_000, "idem-1"))?;
    assert!(replay);
    assert_eq!(rf1_replay.id, rf1.id);
    let duplicate_idem_replay = replay;

    let capacity_rejected = repo
        .request_refund(&refund("rf2", "o1", 8_000, "idem-2"))
        .is_err();
    let boundary_ok = repo
        .request_refund(&refund("rf3", "o1", 7_000, "idem-3"))
        .is_ok();
    assert!(repo
        .request_refund(&refund("rf4", "o1", 1, "idem-4"))
        .is_err());

    // 4) 补账分录：平衡写入；重复 entry_no 拒绝；不平衡拒绝。
    let balanced = vec![
        CommerceJournalLine {
            account: "1001".to_string(),
            direction: "debit".to_string(),
            amount_cents: 1_000,
        },
        CommerceJournalLine {
            account: "2001".to_string(),
            direction: "credit".to_string(),
            amount_cents: 1_000,
        },
    ];
    let journal_rows = repo.insert_journal("J1", "补账", "manual", "fin", &balanced, NOW)?;
    assert_eq!(journal_rows.len(), 2);
    let journal_dup_rejected = repo
        .insert_journal("J1", "补账", "manual", "fin", &balanced, NOW)
        .is_err();
    let unbalanced = vec![CommerceJournalLine {
        account: "1001".to_string(),
        direction: "debit".to_string(),
        amount_cents: 1_000,
    }];
    let journal_unbalanced_rejected = repo
        .insert_journal("J2", "不平", "manual", "fin", &unbalanced, NOW)
        .is_err();

    // 5) 对账差异：导入去重 + 处理状态流转。
    let d1 = recon("rd1", "B1", "E1");
    assert!(repo.import_recon_diff(&d1)?);
    let recon_dup_import_false = !repo.import_recon_diff(&d1)?;
    repo.resolve_recon_diff("rd1", "resolved", "核对无误", "fin", NOW)?;
    let recon_resolve_twice_rejected = repo
        .resolve_recon_diff("rd1", "resolved", "再次处理", "fin", NOW)
        .is_err();

    // 6) 汇总快照。
    Ok(CommerceSnap {
        merchants: repo.list_merchants()?,
        orders: repo.list_orders(None, None, 100, 0)?,
        cards: repo.list_cards(None)?,
        refunds: repo.list_refunds()?,
        journal: repo.list_journal()?,
        recon: repo.list_recon_diffs(None)?,
        redeem_face,
        duplicate_redeem_rejected,
        duplicate_idem_replay,
        capacity_rejected,
        boundary_ok,
        journal_dup_rejected,
        journal_unbalanced_rejected,
        recon_dup_import_false,
        recon_resolve_twice_rejected,
    })
}

fn setup_pg(url: &str) -> (PgCommerceRepo, String) {
    let schema = format!("wxlike_commerce_parity_{}_{}", std::process::id(), nanos());
    let sep = if url.contains('?') { '&' } else { '?' };
    let pg_url = format!("{url}{sep}options=-csearch_path%3D{schema}");
    let pg = PgCommerceRepo::open(&pg_url).expect("真实连接 PG19 并建池");
    pg.block_on(async {
        sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
            .execute(pg.pool())
            .await
    })
    .expect("create temp schema");
    pg.init_schema().expect("init g14 commerce schema");
    (pg, schema)
}

fn teardown_pg(pg: &PgCommerceRepo, schema: &str) {
    let _ = pg.block_on(async {
        sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
            .execute(pg.pool())
            .await
    });
}

#[test]
fn pg_commerce_sqlite_pg_parity() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG commerce parity（本地无 PG）");
        return;
    };

    // ---- SQLite 临时文件库（应用 admin 全部迁移，含 g14 commerce 表）----
    let sqlite_path = std::env::temp_dir().join(format!(
        "wxlike_commerce_parity_{}_{}.db",
        std::process::id(),
        nanos()
    ));
    let conn = Connection::open(&sqlite_path).expect("open sqlite temp file");
    for sql in [UP_SQL, UP_SQL_V2, UP_SQL_V3, UP_SQL_V4] {
        conn.execute_batch(sql).expect("apply admin migration");
    }
    let sqlite_repo = SqliteCommerceRepo::new(&conn);
    let sqlite_snap = run_script(&sqlite_repo).expect("sqlite commerce script");
    drop(conn);
    let _ = std::fs::remove_file(&sqlite_path);
    let _ = std::fs::remove_file(format!("{}.wal", sqlite_path.display()));
    let _ = std::fs::remove_file(format!("{}.shm", sqlite_path.display()));

    // ---- PG 临时 schema（真实 5432）----
    let (pg, schema) = setup_pg(&url);
    let version: String = pg
        .block_on(async {
            sqlx::query_scalar("select version()")
                .fetch_one(pg.pool())
                .await
        })
        .expect("select version()");
    let db: String = pg
        .block_on(async {
            sqlx::query_scalar("select current_database()")
                .fetch_one(pg.pool())
                .await
        })
        .expect("current_database()");
    let current_schema: String = pg
        .block_on(async {
            sqlx::query_scalar("select current_schema()")
                .fetch_one(pg.pool())
                .await
        })
        .expect("current_schema()");
    eprintln!("PG 连接证据: version={version} db={db} schema={current_schema}");
    assert!(
        version.contains("PostgreSQL 19"),
        "必须连到 PG19，实际: {version}"
    );

    let pg_snap = run_script(&pg).expect("pg commerce script");

    assert_eq!(
        sqlite_snap, pg_snap,
        "SQLite 与 PG commerce 快照必须完全一致"
    );

    // 显式语义断言。
    assert_eq!(sqlite_snap.redeem_face, 5_000);
    assert!(sqlite_snap.duplicate_redeem_rejected);
    assert!(sqlite_snap.duplicate_idem_replay);
    assert!(sqlite_snap.capacity_rejected);
    assert!(sqlite_snap.boundary_ok);
    assert!(sqlite_snap.journal_dup_rejected);
    assert!(sqlite_snap.journal_unbalanced_rejected);
    assert!(sqlite_snap.recon_dup_import_false);
    assert!(sqlite_snap.recon_resolve_twice_rejected);
    // 退款单：rf1(3000) + rf3(7000) 两笔，rf2/rf4 被拒。
    assert_eq!(sqlite_snap.refunds.len(), 2);
    assert_eq!(
        sqlite_snap
            .refunds
            .iter()
            .map(|r| r.amount_cents)
            .sum::<i64>(),
        10_000
    );
    // 补账分录两行，借贷各 1000。
    assert_eq!(sqlite_snap.journal.len(), 2);
    assert_eq!(
        sqlite_snap
            .journal
            .iter()
            .map(|e| if e.direction == "debit" {
                e.amount_cents
            } else {
                0
            })
            .sum::<i64>(),
        1_000
    );

    teardown_pg(&pg, &schema);
}

#[test]
fn pg_commerce_concurrency_refund_capacity_and_idem() {
    let Some(url) = std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
    else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG commerce 并发测试");
        return;
    };
    let (pg, schema) = setup_pg(&url);

    // 订单 o1 额度 10,000：10 线程各退 2,000（异幂等键）→ 恰好 5 笔成功，不超发。
    pg.insert_merchant(&merchant("m1")).unwrap();
    pg.insert_order(&order("o1", "m1", 10_000)).unwrap();

    let mut ok = 0usize;
    let mut capacity = 0usize;
    std::thread::scope(|s| {
        let mut handles = Vec::new();
        for i in 0..10 {
            let pg = pg.clone();
            handles.push(s.spawn(move || {
                let rf = refund(&format!("rf{i}"), "o1", 2_000, &format!("idem-{i}"));
                pg.request_refund(&rf)
            }));
        }
        for h in handles {
            match h.join().unwrap() {
                Ok((_, false)) => ok += 1,
                Ok((_, true)) => panic!("异幂等键不应重放"),
                Err(CommerceRepoError::Business(msg)) if msg.contains("capacity") => capacity += 1,
                Err(e) => panic!("并发退款出现非预期错误: {e:?}"),
            }
        }
    });
    assert_eq!(ok, 5, "额度内恰好 5 笔成功");
    assert_eq!(capacity, 5, "其余 5 笔容量拒绝");
    assert_eq!(pg.refund_capacity_used("o1").unwrap(), 10_000);

    // 同一幂等键 10 线程并发：只落一笔。
    pg.insert_order(&order("o2", "m1", 10_000)).unwrap();
    let mut inserted = 0usize;
    let mut replayed = 0usize;
    std::thread::scope(|s| {
        let mut handles = Vec::new();
        for _ in 0..10 {
            let pg = pg.clone();
            handles.push(s.spawn(move || {
                let rf = refund("rf-same", "o2", 1_000, "same-idem");
                pg.request_refund(&rf)
            }));
        }
        for h in handles {
            let (_, replay) = h.join().unwrap().unwrap();
            if replay {
                replayed += 1;
            } else {
                inserted += 1;
            }
        }
    });
    assert_eq!(inserted, 1, "并发同幂等键只允许一笔插入");
    assert_eq!(replayed, 9, "其余 9 笔重放");
    let same_count = pg
        .list_refunds()
        .unwrap()
        .into_iter()
        .filter(|r| r.idem == "same-idem")
        .count();
    assert_eq!(same_count, 1);

    teardown_pg(&pg, &schema);
}
