use std::sync::Arc;

use wxlike_sqlstore::params;

use crate::error::AdminError;
use crate::rbac::Role;
use crate::read::now_ms;

use crate::audit::AuditLog;
use crate::auth::StepUp;
use crate::store::Store;

use super::helpers::csv_cell;
use super::model::mask_payout;
use super::service::refund::ReserveRefundInput;
use super::*;

fn service() -> (CommerceService, Arc<FixtureMoneyPort>, Store) {
    let store = Store::open_memory().unwrap();
    let audit = AuditLog::new(store.clone());
    let port = Arc::new(FixtureMoneyPort::new());
    let svc = CommerceService::new(
        store.clone(),
        audit,
        port.clone(),
        StepUp::new(store.clone()),
    );
    (svc, port, store)
}

fn open_step_up(store: &Store, actor: &str) {
    store
        .lock()
        .execute(
            "INSERT INTO g14_stepup (account_id, verified_at_ms) VALUES (?1, ?2) \
                 ON CONFLICT(account_id) DO UPDATE SET verified_at_ms = excluded.verified_at_ms",
            params![actor, now_ms()],
        )
        .unwrap();
}

fn seed(svc: &CommerceService, merchant: &str, order: &str, amount: i64) {
    if svc.merchants().unwrap().iter().all(|m| m.id != merchant) {
        svc.open_merchant(merchant, "测试商户", "6222 0000 1234 5678")
            .unwrap();
    }
    svc.ingest_order(&Order {
        id: order.to_string(),
        merchant_id: merchant.to_string(),
        internal_no: format!("in-{order}"),
        external_no: format!("out-{order}"),
        amount_cents: amount,
        currency: "CNY".into(),
        state: "paid".into(),
        created_at: now_ms(),
    })
    .unwrap();
}

#[test]
fn payout_details_are_masked() {
    assert_eq!(mask_payout("6222 0000 1234 5678"), "****5678");
    assert_eq!(mask_payout("123"), "***");
    let (svc, _p, _s) = service();
    let m = svc.open_merchant("m1", "店铺", "6222000012345678").unwrap();
    assert_eq!(m.payout_masked, "****5678");
    assert!(!serde_json::to_string(&m)
        .unwrap()
        .contains("6222000012345678"));
}

#[test]
fn filtered_paging_keeps_merchant_scope_and_total_before_offset() {
    let (svc, _port, store) = service();
    seed(&svc, "m1", "old", 1_000);
    seed(&svc, "m1", "new", 2_000);
    seed(&svc, "m1", "cancelled", 3_000);
    seed(&svc, "m2", "private", 9_000);
    store
        .lock()
        .execute("UPDATE g14_order SET created_at = amount_cents", [])
        .unwrap();
    store
        .lock()
        .execute(
            "UPDATE g14_order SET state = 'cancelled' WHERE id = 'cancelled'",
            [],
        )
        .unwrap();
    let scope = MerchantScope::Only("m1".into());
    let mut filter = OrderFilter {
        merchant_id: Some("m1".into()),
        state: Some("paid".into()),
        limit: Some(1),
        offset: Some(1),
    };
    let page = svc.orders(&scope, &filter).unwrap();
    assert_eq!((page.total, page.limit, page.offset), (2, 1, 1));
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].id, "old");
    filter.offset = Some(2);
    let empty = svc.orders(&scope, &filter).unwrap();
    assert_eq!(empty.total, 2);
    assert!(empty.rows.is_empty());
    filter.merchant_id = Some("m2".into());
    filter.offset = Some(0);
    let forbidden = svc.orders(&scope, &filter).unwrap();
    assert_eq!(forbidden.total, 0);
    assert!(forbidden.rows.is_empty());
}

#[test]
fn merchant_scope_hides_other_peoples_orders() {
    let (svc, _p, _s) = service();
    seed(&svc, "m1", "o1", 1_000);
    seed(&svc, "m2", "o2", 2_000);

    let all = svc
        .orders(&MerchantScope::All, &OrderFilter::default())
        .unwrap();
    assert_eq!(all.total, 2);

    let only = svc
        .orders(&MerchantScope::Only("m1".into()), &OrderFilter::default())
        .unwrap();
    assert_eq!(only.total, 1);
    assert_eq!(only.rows[0].id, "o1");

    // 越权单查 = NotFound（不暴露存在性）
    assert!(svc
        .order(&MerchantScope::Only("m1".into()), "o2")
        .unwrap()
        .is_none());
    // 越权商户也看不到别人的导出
    // 越权导出在权限层就被拒（ExportPii 只有 superadmin）
    let err = svc.export_orders(
        "ops",
        Role::Finance,
        "t",
        &MerchantScope::Only("m1".into()),
        &OrderFilter::default(),
    );
    assert!(matches!(err, Err(AdminError::Forbidden(_))), "{err:?}");
}

#[test]
fn refund_requires_two_distinct_approvers_above_threshold() {
    let (svc, port, store) = service();
    seed(&svc, "m1", "o1", 900_000);
    open_step_up(&store, "fin_a");
    open_step_up(&store, "fin_b");

    let refund = svc
        .request_refund(&RequestRefundInput {
            actor: "fin_a",
            role: Role::Finance,
            trace: "t1",
            scope: &MerchantScope::All,
            order_id: "o1",
            amount_cents: 600_000,
            reason: "重复扣款",
            idem: "idem-r1",
        })
        .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        // 第一人：只到 partially_approved，不打款
        let first = svc
            .approve_refund("fin_a", Role::Finance, "t2", &refund.id, "同意")
            .await
            .unwrap();
        assert_eq!(first.state, "partially_approved");
        assert!(port.calls().is_empty(), "一人批准不能打款");

        // 同一人再批：拒（不能自己凑成双人）
        let err = svc
            .approve_refund("fin_a", Role::Finance, "t3", &refund.id, "再同意")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("两个不同的人"), "{err}");

        // 第二人：打款，状态 approved
        let done = svc
            .approve_refund("fin_b", Role::Finance, "t4", &refund.id, "复核通过")
            .await
            .unwrap();
        assert_eq!(done.state, "approved");
        assert_eq!(port.calls().len(), 1);

        // 重复审批幂等：不再打款
        let again = svc
            .approve_refund("fin_b", Role::Finance, "t5", &refund.id, "复核通过")
            .await
            .unwrap();
        assert_eq!(again.state, "approved");
        assert_eq!(port.calls().len(), 1);
    });
}

#[test]
fn refund_idempotency_key_prevents_duplicate_requests() {
    let (svc, _p, _s) = service();
    seed(&svc, "m1", "o1", 10_000);
    let a = svc
        .request_refund(&RequestRefundInput {
            actor: "fin_a",
            role: Role::Finance,
            trace: "t1",
            scope: &MerchantScope::All,
            order_id: "o1",
            amount_cents: 1_000,
            reason: "少发",
            idem: "k1",
        })
        .unwrap();
    let b = svc
        .request_refund(&RequestRefundInput {
            actor: "fin_a",
            role: Role::Finance,
            trace: "t2",
            scope: &MerchantScope::All,
            order_id: "o1",
            amount_cents: 1_000,
            reason: "少发",
            idem: "k1",
        })
        .unwrap();
    assert_eq!(a.id, b.id);
    assert_eq!(svc.refunds().unwrap().len(), 1);
}

#[test]
fn refund_reservation_is_a_compare_and_swap() {
    let (svc, _p, _s) = service();
    seed(&svc, "m1", "o1", 5_000);
    let refund = svc
        .request_refund(&RequestRefundInput {
            actor: "fin_a",
            role: Role::Finance,
            trace: "t1",
            scope: &MerchantScope::All,
            order_id: "o1",
            amount_cents: 1_000,
            reason: "少发",
            idem: "cas-1",
        })
        .unwrap();
    assert!(svc
        .reserve_refund(&ReserveRefundInput {
            refund_id: &refund.id,
            expected_state: "pending",
            expected_first: None,
            expected_second: None,
            first: Some("fin_a"),
            second: None,
            next_state: "processing",
        })
        .unwrap());
    assert!(
        !svc.reserve_refund(&ReserveRefundInput {
            refund_id: &refund.id,
            expected_state: "pending",
            expected_first: None,
            expected_second: None,
            first: Some("fin_b"),
            second: None,
            next_state: "processing",
        })
        .unwrap(),
        "第二个并发审批必须 CAS 失败"
    );
    assert_eq!(svc.refund(&refund.id).unwrap().unwrap().state, "processing");
}

#[test]
fn cumulative_refunds_cannot_exceed_the_order() {
    let (svc, _p, _s) = service();
    seed(&svc, "m1", "o1", 10_000);
    svc.request_refund(&RequestRefundInput {
        actor: "fin_a",
        role: Role::Finance,
        trace: "t1",
        scope: &MerchantScope::All,
        order_id: "o1",
        amount_cents: 8_000,
        reason: "第一笔",
        idem: "cum-1",
    })
    .unwrap();
    let err = svc
        .request_refund(&RequestRefundInput {
            actor: "fin_a",
            role: Role::Finance,
            trace: "t2",
            scope: &MerchantScope::All,
            order_id: "o1",
            amount_cents: 3_000,
            reason: "第二笔",
            idem: "cum-2",
        })
        .unwrap_err();
    assert!(err.to_string().contains("累计退款"), "{err}");
    assert_eq!(svc.refunds().unwrap().len(), 1, "超额申请不能落行");

    let last = svc
        .request_refund(&RequestRefundInput {
            actor: "fin_a",
            role: Role::Finance,
            trace: "t3",
            scope: &MerchantScope::All,
            order_id: "o1",
            amount_cents: 2_000,
            reason: "补足差额",
            idem: "cum-3",
        })
        .unwrap();
    assert_eq!(last.amount_cents, 2_000);
}

#[test]
fn refund_amount_is_capped_by_the_order() {
    let (svc, _p, _s) = service();
    seed(&svc, "m1", "o1", 5_000);
    let err = svc
        .request_refund(&RequestRefundInput {
            actor: "a",
            role: Role::Finance,
            trace: "t",
            scope: &MerchantScope::All,
            order_id: "o1",
            amount_cents: 5_001,
            reason: "超额",
            idem: "k",
        })
        .unwrap_err();
    assert!(err.to_string().contains("1..=5000"), "{err}");
}

#[test]
fn journal_must_balance_and_cannot_be_edited() {
    let (svc, _p, store) = service();
    open_step_up(&store, "ops");
    let unbalanced = vec![
        JournalLine {
            account: "user_wallet:u1".into(),
            direction: "credit".into(),
            amount_cents: 100,
        },
        JournalLine {
            account: "platform_revenue".into(),
            direction: "debit".into(),
            amount_cents: 99,
        },
    ];
    let err = svc
        .post_journal(
            "ops",
            Role::Finance,
            "t1",
            "E1",
            "补账",
            "manual",
            &unbalanced,
        )
        .unwrap_err();
    assert!(err.to_string().contains("借贷不平"), "{err}");
    assert!(svc.journal().unwrap().is_empty());

    let balanced = vec![
        JournalLine {
            account: "user_wallet:u1".into(),
            direction: "credit".into(),
            amount_cents: 100,
        },
        JournalLine {
            account: "platform_revenue".into(),
            direction: "debit".into(),
            amount_cents: 100,
        },
    ];
    let entries = svc
        .post_journal(
            "ops",
            Role::Finance,
            "t2",
            "E1",
            "补账",
            "manual",
            &balanced,
        )
        .unwrap();
    assert_eq!(entries.len(), 2);
    // 同一分录号不能重放（分录不可改，只能冲销）
    let err = svc
        .post_journal(
            "ops",
            Role::Finance,
            "t3",
            "E1",
            "补账",
            "manual",
            &balanced,
        )
        .unwrap_err();
    assert!(err.to_string().contains("已存在"), "{err}");
}

#[test]
fn no_balance_column_exists_anywhere() {
    let store = Store::open_memory().unwrap();
    let conn = store.lock();
    for table in ["g14_merchant", "g14_order", "g14_card", "g14_journal"] {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        let cols: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<std::result::Result<Vec<_>, _>>()
            .unwrap();
        assert!(
            !cols.iter().any(|c| c.contains("balance")),
            "{table} 出现了 balance 列：余额只能由分录推导"
        );
    }
}

#[test]
fn csv_export_blocks_formula_injection() {
    let (svc, _p, store) = service();
    open_step_up(&store, "ops");
    // 订单 id 会进路径段（有形状校验），把注入串放在商户可控的 external_no 上
    seed(&svc, "m1", "o_csv", 1_000);
    svc.ingest_order(&Order {
        id: "o_csv2".into(),
        merchant_id: "m1".into(),
        internal_no: "in-csv2".into(),
        external_no: "=cmd|'/c calc'!A1".into(),
        amount_cents: 2_000,
        currency: "CNY".into(),
        state: "paid".into(),
        created_at: now_ms(),
    })
    .unwrap_or_else(|_| panic!("external_no 不该参与形状校验"));
    let csv = svc
        .export_orders(
            "ops",
            Role::Superadmin,
            "t",
            &MerchantScope::All,
            &OrderFilter::default(),
        )
        .unwrap();
    assert!(csv.contains("'=cmd"), "公式必须被前缀化: {csv}");
    // 常规值不受影响
    assert_eq!(csv_cell("o1"), "o1");
    assert_eq!(csv_cell("a,b"), "\"a,b\"");
    assert_eq!(csv_cell("he said \"hi\""), "\"he said \"\"hi\"\"\"");
    assert_eq!(csv_cell("@SUM(1)"), "'@SUM(1)");
}

#[test]
fn export_without_step_up_is_refused() {
    let (svc, _p, _s) = service();
    seed(&svc, "m1", "o1", 1_000);
    let err = svc
        .export_orders(
            "ops",
            Role::Superadmin,
            "t",
            &MerchantScope::All,
            &OrderFilter::default(),
        )
        .unwrap_err();
    assert!(matches!(err, AdminError::MfaRequired(_)), "{err:?}");
}

#[test]
fn recon_diff_cannot_be_resolved_twice() {
    let (svc, _p, store) = service();
    open_step_up(&store, "ops");
    let diff = ReconDiff {
        id: "d1".into(),
        batch: "2026-10-23".into(),
        external_no: "out-1".into(),
        internal_no: "in-1".into(),
        kind: "amount_mismatch".into(),
        amount_delta_cents: -100,
        state: "open".into(),
        note: String::new(),
        resolved_by: None,
        resolved_at: None,
    };
    assert!(svc.import_diff(&diff).unwrap());
    assert!(!svc.import_diff(&diff).unwrap(), "同批同外部单号不重复入");

    let resolved = svc
        .resolve_diff(
            "ops",
            Role::Finance,
            "t1",
            "d1",
            "adjusted",
            "已补 1 元差额",
        )
        .unwrap();
    assert_eq!(resolved.state, "adjusted");
    let err = svc
        .resolve_diff("ops", Role::Finance, "t2", "d1", "adjusted", "重复")
        .unwrap_err();
    assert!(err.to_string().contains("不能重复处理"), "{err}");
    // 差异处理后批次收敛（没有 open 项）
    assert!(svc
        .diffs(Some("2026-10-23"))
        .unwrap()
        .iter()
        .all(|d| d.state != "open"));
}

#[test]
fn card_redeem_cannot_cross_merchants() {
    let (svc, _p, _s) = service();
    seed(&svc, "m1", "o1", 1_000);
    seed(&svc, "m2", "o2", 1_000);
    let card = svc
        .issue_card("ops", Role::Finance, "t1", "m1", "满100减10", 1_000)
        .unwrap();
    let err = svc
        .redeem_card("ops", Role::Finance, "t2", &card.id, "o2")
        .unwrap_err();
    assert!(err.to_string().contains("跨商户"), "{err}");
    assert_eq!(
        svc.redeem_card("ops", Role::Finance, "t3", &card.id, "o1")
            .unwrap(),
        1_000
    );
    // 已核销不能再用
    assert!(svc
        .redeem_card("ops", Role::Finance, "t4", &card.id, "o1")
        .is_err());
}

#[test]
fn from_platform_pool_reuses_shared_runtime_without_building_one() {
    // #669 P0 回归：`PgCommerceRepo::from_platform_pool` 旧实现每次调用都
    // `tokio::runtime::Builder::new_multi_thread()` 新建多线程 runtime 并装进
    // 仓储，重复构造/装配会泄漏一整个线程池。修复后生产路径只克隆平台
    // `PostgresPool`（其内部 `Arc<Runtime>` 共享），backend.rs 内不得再出现
    // runtime 构造。该断言在修复前的源码上必然失败（旧 backend.rs 含 Builder）。
    let src = include_str!("backend.rs");
    // 忽略注释行（文档里会解释旧实现用 Builder::new_multi_thread 的历史），
    // 只对实际代码断言禁止 runtime 构造。
    let code: String = src
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !code.contains("Builder"),
        "from_platform_pool 必须复用平台共享 runtime，禁止在 backend.rs 内构造 Runtime"
    );
    assert!(
        !code.contains("new_multi_thread"),
        "禁止在 from_platform_pool 路径新建多线程 runtime"
    );
    assert!(
        code.contains("PgCommerceDriver::Shared") && code.contains("pool.clone()"),
        "from_platform_pool 必须以 Shared 驱动复用平台 PostgresPool"
    );
}
