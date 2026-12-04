//! 账本的存储层。
//!
//! 这里的函数都接受 `&Connection`；调用方既可以给独立连接，也可以在
//! commerce 的同一个事务里调用——资金分录与业务记录因此能同库提交。
//! 所有写事务必须用 `IMMEDIATE` 开启（见 [`crate::Ledger`] 与 commerce），
//! 否则"先查可用余额再写锁额"会在并发下退化。
//!
//! 拆分说明：账户与余额（`account`）、记账与幂等（`posting`）、锁额
//! （`hold`）、流水与守恒校验（`statement`）、日结（`closing`）分在兄弟
//! 子模块；公开面仍由 `store` 根模块经 `crate::lib` 的 `pub use store::{...}`
//! 暴露，调用点不需要改。

mod account;
mod closing;
mod hold;
mod posting;
mod statement;

pub use account::{available_minor, balance_minor, create_account_in, load_account, locked_minor};
pub use closing::{close_range_in, closing_balances_in, closings_in, verify_closing_in};
pub use hold::{capture_hold_in, hold_in, release_hold_in};
pub use posting::{
    post_checked_in, post_in, request_digest, stored_request_digest, transaction_by_key,
    transfer_request,
};
pub use statement::{statement_in, total_sum_is_zero, type_total, verify_journals};

use sha2::{Digest as _, Sha256};

/// 单页最大条数。
pub const MAX_PAGE: u32 = 200;

/// 长度前缀的 SHA-256 摘要（对外稳定：commerce 的幂等键摘要同用一套规范）。
pub fn request_digest_hex(parts: &[&str]) -> String {
    let owned: Vec<String> = parts.iter().map(|part| (*part).to_string()).collect();
    digest_parts(&owned)
}

fn digest_parts(parts: &[String]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    hex::encode(hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;
    use rusqlite::Connection;

    use crate::model::{
        AccountSpec, AccountType, ApplyOutcome, Asset, Metadata, PostingLine, PostingRequest,
    };
    use crate::LedgerError;
    use wxlike_types::{Currency, Money};

    use super::posting::posting_digest;

    const EQUITY: &str = "revenue:capital";
    const ALICE: &str = "wallet:alice";
    const BOB: &str = "wallet:bob";

    fn conn() -> Connection {
        let c = Connection::open_in_memory().expect("db");
        schema::init_schema(&c).expect("schema");
        for (name, kind) in [
            (EQUITY, AccountType::Revenue),
            (ALICE, AccountType::Wallet),
            (BOB, AccountType::Wallet),
        ] {
            create_account_in(
                &c,
                &AccountSpec::new(name, kind, Currency::CNY),
                1_700_000_000_000,
            )
            .expect("account");
        }
        c
    }

    fn fund(c: &Connection, minor: i64, key: &str) {
        post_in(
            c,
            &transfer_request(key, EQUITY, ALICE, Money::cny_minor(minor)),
            1_700_000_000_000,
        )
        .expect("fund");
    }

    fn request(key: &str, lines: Vec<PostingLine>) -> PostingRequest {
        PostingRequest::new(key, "transfer", Currency::CNY, lines)
    }

    /// 升级兼容：不带 asset/metadata 时，摘要必须与旧版逐字节一致，
    /// 否则历史重试会被误判成"参数变更"。
    #[test]
    fn digest_matches_the_pre_asset_format_when_undeclared() {
        let req = request(
            "k1",
            vec![
                PostingLine::debit(ALICE, 100),
                PostingLine::credit(BOB, 100),
            ],
        );
        let legacy = digest_parts(&[
            "transfer".to_string(),
            "CNY".to_string(),
            String::new(),
            ALICE.to_string(),
            (-100_i64).to_string(),
            BOB.to_string(),
            "100".to_string(),
        ]);
        assert_eq!(posting_digest(&req).expect("digest"), legacy);
    }

    #[test]
    fn asset_and_metadata_join_the_idempotency_digest() {
        let c = conn();
        fund(&c, 1_000, "j-fund");
        let plain = request(
            "j-pay",
            vec![
                PostingLine::debit(ALICE, 100),
                PostingLine::credit(BOB, 100),
            ],
        );
        post_in(&c, &plain, 1).expect("first");

        // 同键 + 补一个规范 asset：参数变了，必须拒。
        let with_asset = plain.clone().with_asset(Asset::new(Currency::CNY));
        assert!(matches!(
            post_in(&c, &with_asset, 2),
            Err(LedgerError::IdempotencyConflict)
        ));
        // 同键 + 补 metadata：同样拒。
        let with_meta = plain.clone().with_metadata(
            Metadata::from_pairs([("src".to_string(), "app".to_string())]).expect("m"),
        );
        assert!(matches!(
            post_in(&c, &with_meta, 3),
            Err(LedgerError::IdempotencyConflict)
        ));
        // 被拒的重试一个字都没写。
        assert_eq!(journal_rows(&c), 2);

        // 换一个新业务键声明 asset + metadata：入账一次，重放一次。
        let both = with_asset.with_metadata(
            Metadata::from_pairs([("src".to_string(), "app".to_string())]).expect("m"),
        );
        let declared = both
            .clone()
            .with_business_key("j-pay-declared")
            .with_memo("declared");
        let first = post_checked_in(&c, &declared, 4).expect("post");
        assert_eq!(first.outcome, ApplyOutcome::Applied);
        assert_eq!(first.transaction.entries.len(), 2);
        let again = post_checked_in(&c, &declared, 5).expect("replay");
        assert!(again.is_replay());
        assert_eq!(again.transaction, first.transaction);
        assert_eq!(again.transaction.asset, Some(Asset::new(Currency::CNY)));
        assert_eq!(again.transaction.metadata.get("src"), Some("app"));
        assert_eq!(journal_rows(&c), 3);
        // 只改 metadata 的一个值 → 同键换参。
        let changed = declared.clone().with_metadata(
            Metadata::from_pairs([("src".to_string(), "h5".to_string())]).expect("m"),
        );
        assert!(matches!(
            post_in(&c, &changed, 6),
            Err(LedgerError::IdempotencyConflict)
        ));
        assert_eq!(journal_rows(&c), 3);
    }

    fn journal_rows(c: &Connection) -> i64 {
        c.query_row("SELECT COUNT(*) FROM ledger_journals", [], |r| {
            r.get::<_, i64>(0)
        })
        .expect("count")
    }

    /// 借 Formance 的 typed asset：声明错了币种就是记错账。
    #[test]
    fn declared_asset_must_match_the_journal_currency() {
        let c = conn();
        let usd = Asset::parse("USD/2").expect("usd");
        let req = request(
            "j-asset",
            vec![PostingLine::debit(ALICE, 1), PostingLine::credit(BOB, 1)],
        )
        .with_asset(usd);
        assert!(matches!(
            post_in(&c, &req, 1),
            Err(LedgerError::AssetMismatch { .. })
        ));
        // 非规范写法在进数据库之前就被拒。
        assert!(matches!(
            request(
                "j-asset",
                vec![PostingLine::debit(ALICE, 1), PostingLine::credit(BOB, 1)]
            )
            .try_with_asset("CNY/1"),
            Err(LedgerError::BadAsset(_))
        ));
    }

    /// 幂等分流要能区分"这次真入账"和"这次只是重放"。
    #[test]
    fn replay_is_reported_separately_from_a_fresh_post() {
        let c = conn();
        fund(&c, 1_000, "j-fund");
        let req = request(
            "j-move",
            vec![
                PostingLine::debit(ALICE, 300),
                PostingLine::credit(BOB, 300),
            ],
        );
        let first = post_checked_in(&c, &req, 1).expect("first");
        assert_eq!(first.outcome, ApplyOutcome::Applied);
        let second = post_checked_in(&c, &req, 2).expect("second");
        assert_eq!(second.outcome, ApplyOutcome::Replayed);
        assert_eq!(second.transaction, first.transaction);
        assert_eq!(balance_minor(&c, BOB).expect("bob"), 300);
        assert!(matches!(
            post_checked_in(
                &c,
                &request("j-move", req.lines.clone()).with_memo("改了附言"),
                3
            ),
            Err(LedgerError::IdempotencyConflict)
        ));
    }

    /// 分录集合在入账那一刻就定死：事后想给既有 journal 再补一条，
    /// 由数据库拒绝（把"借贷必须相抵"从一次性的 Rust 校验升级成约束）。
    #[test]
    fn appending_an_extra_entry_to_a_journal_is_refused_by_the_database() {
        let c = conn();
        fund(&c, 1_000, "j-fund");
        let error = c
            .execute(
                "INSERT INTO ledger_entries
                    (journal_id, seq, account, amount_minor, currency, memo, created_at)
                 SELECT id, 3, 'wallet:alice', -1, 'CNY', '多一条', 1
                 FROM ledger_journals WHERE business_key = 'j-fund'",
                [],
            )
            .expect_err("extra entry must be refused");
        assert!(
            error.to_string().contains("frozen"),
            "unexpected error: {error}"
        );
        verify_journals(&c).expect("still balanced");
    }

    #[test]
    fn stored_request_digest_reads_only_the_frozen_hash() {
        let c = conn();
        assert!(stored_request_digest(&c, "j-none")
            .expect("query")
            .is_none());
        fund(&c, 500, "j-fund");
        let digest = stored_request_digest(&c, "j-fund")
            .expect("query")
            .expect("present");
        assert_eq!(digest.len(), 64);
        assert_eq!(
            digest,
            stored_request_digest(&c, "j-fund").expect("q").expect("p2")
        );
    }

    #[test]
    fn metadata_survives_the_round_trip_through_the_journal_row() {
        let c = conn();
        fund(&c, 1_000, "j-fund");
        let meta = Metadata::from_pairs([
            ("z".to_string(), "最后".to_string()),
            ("a".to_string(), "第一".to_string()),
        ])
        .expect("pairs");
        let req = request(
            "j-meta",
            vec![PostingLine::debit(ALICE, 10), PostingLine::credit(BOB, 10)],
        )
        .with_metadata(meta.clone());
        post_in(&c, &req, 1).expect("post");
        let tx = transaction_by_key(&c, "j-meta")
            .expect("load")
            .expect("present");
        assert_eq!(tx.metadata, meta);
        assert_eq!(
            tx.metadata.iter().next().map(|(k, _)| k.as_str()),
            Some("a")
        );
    }
}
