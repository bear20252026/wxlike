//! G06-04：转账确认令牌/冻结，红包预分配、并发领取与过期退回。

mod common;

use common::{cny, credit, fund, harness, FileHarness};
use wxlike_commerce::redpackets::RedPacketStatus;
use wxlike_commerce::transfers::TransferStatus;
use wxlike_commerce::CommerceError;

#[tokio::test]
async fn transfer_token_is_bound_and_the_nonce_cannot_be_replayed() {
    let h = harness();
    fund(&h, "alice", 10_000).await;
    let draft = h
        .commerce
        .prepare_transfer("alice", "bob", cny(4_000), "lunch")
        .await
        .expect("draft");

    assert!(matches!(
        h.commerce
            .create_transfer("alice", &draft, "forged", "t-1")
            .await,
        Err(CommerceError::InvalidSignature)
    ));
    assert!(matches!(
        h.commerce
            .create_transfer("bob", &draft, &draft.confirmation_token, "t-1")
            .await,
        Err(CommerceError::Forbidden)
    ));

    let transfer = h
        .commerce
        .create_transfer("alice", &draft, &draft.confirmation_token, "t-1")
        .await
        .expect("create");
    assert_eq!(transfer.status, TransferStatus::Pending);
    let again = h
        .commerce
        .create_transfer("alice", &draft, &draft.confirmation_token, "t-1")
        .await
        .expect("idempotent create");
    assert_eq!(again.id, transfer.id);

    let held = h
        .commerce
        .wallet_balance("alice", cny(0).currency())
        .await
        .expect("balance");
    assert_eq!(held.locked_minor, 4_000);
    assert_eq!(held.available_minor, 6_000);

    assert!(matches!(
        h.commerce
            .create_transfer("alice", &draft, &draft.confirmation_token, "t-2")
            .await,
        Err(CommerceError::Conflict(_))
    ));
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn accepting_a_transfer_moves_funds_once() {
    let h = harness();
    fund(&h, "alice", 10_000).await;
    let draft = h
        .commerce
        .prepare_transfer("alice", "bob", cny(4_000), "rent")
        .await
        .expect("draft");
    let transfer = h
        .commerce
        .create_transfer("alice", &draft, &draft.confirmation_token, "accept-1")
        .await
        .expect("create");

    assert!(matches!(
        h.commerce.accept_transfer("carol", &transfer.id).await,
        Err(CommerceError::Forbidden)
    ));
    let accepted = h
        .commerce
        .accept_transfer("bob", &transfer.id)
        .await
        .expect("accept");
    assert_eq!(accepted.status, TransferStatus::Accepted);
    let repeated = h
        .commerce
        .accept_transfer("bob", &transfer.id)
        .await
        .expect("idempotent accept");
    assert_eq!(repeated.status, TransferStatus::Accepted);

    let sender = h
        .commerce
        .wallet_balance("alice", cny(0).currency())
        .await
        .expect("sender");
    assert_eq!(sender.total_minor, 6_000);
    assert_eq!(sender.locked_minor, 0);
    let payee = h
        .commerce
        .wallet_balance("bob", cny(0).currency())
        .await
        .expect("payee");
    assert_eq!(payee.total(), cny(4_000));

    assert!(matches!(
        h.commerce.reject_transfer("bob", &transfer.id).await,
        Err(CommerceError::IllegalTransition(_))
    ));
    assert!(matches!(
        h.commerce.expire_transfer("alice", &transfer.id).await,
        Err(CommerceError::IllegalTransition(_))
    ));
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn rejecting_a_transfer_releases_the_hold() {
    let h = harness();
    fund(&h, "alice", 5_000).await;
    let draft = h
        .commerce
        .prepare_transfer("alice", "bob", cny(5_000), "split")
        .await
        .expect("draft");
    let transfer = h
        .commerce
        .create_transfer("alice", &draft, &draft.confirmation_token, "reject-1")
        .await
        .expect("create");
    assert!(matches!(
        h.commerce.reject_transfer("carol", &transfer.id).await,
        Err(CommerceError::Forbidden)
    ));
    let rejected = h
        .commerce
        .reject_transfer("bob", &transfer.id)
        .await
        .expect("reject");
    assert_eq!(rejected.status, TransferStatus::Rejected);
    assert_eq!(
        h.commerce
            .reject_transfer("bob", &transfer.id)
            .await
            .expect("idempotent")
            .status,
        TransferStatus::Rejected
    );

    let sender = h
        .commerce
        .wallet_balance("alice", cny(0).currency())
        .await
        .expect("sender");
    assert_eq!(sender.locked_minor, 0);
    assert_eq!(sender.available_minor, 5_000);
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn expired_transfer_refunds_the_sender_and_cannot_be_accepted() {
    let h = harness();
    fund(&h, "carol", 8_000).await;
    let draft = h
        .commerce
        .prepare_transfer("carol", "dave", cny(3_000), "deposit")
        .await
        .expect("draft");
    let transfer = h
        .commerce
        .create_transfer("carol", &draft, &draft.confirmation_token, "expire-1")
        .await
        .expect("create");

    assert!(matches!(
        h.commerce.expire_transfer("carol", &transfer.id).await,
        Err(CommerceError::Conflict(_))
    ));
    h.clock.advance(25 * 60 * 60 * 1000);
    assert!(matches!(
        h.commerce.accept_transfer("dave", &transfer.id).await,
        Err(CommerceError::Expired)
    ));
    let expired = h
        .commerce
        .transfer("carol", &transfer.id)
        .await
        .expect("view");
    assert_eq!(expired.status, TransferStatus::Expired);

    let sender = h
        .commerce
        .wallet_balance("carol", cny(0).currency())
        .await
        .expect("sender");
    assert_eq!(sender.locked_minor, 0);
    assert_eq!(sender.available_minor, 8_000);
    assert!(matches!(
        h.commerce.accept_transfer("dave", &transfer.id).await,
        Err(CommerceError::IllegalTransition(_))
    ));
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn transfer_requires_funds_and_hides_from_strangers() {
    let h = harness();
    fund(&h, "alice", 100).await;
    let draft = h
        .commerce
        .prepare_transfer("alice", "bob", cny(500), "too much")
        .await
        .expect("draft");
    assert!(matches!(
        h.commerce
            .create_transfer("alice", &draft, &draft.confirmation_token, "poor-1")
            .await,
        Err(CommerceError::InsufficientFunds)
    ));

    let funded = h
        .commerce
        .prepare_transfer("alice", "bob", cny(100), "ok")
        .await
        .expect("draft");
    let transfer = h
        .commerce
        .create_transfer("alice", &funded, &funded.confirmation_token, "poor-2")
        .await
        .expect("create");
    assert!(matches!(
        h.commerce.transfer("carol", &transfer.id).await,
        Err(CommerceError::Forbidden)
    ));
    assert!(matches!(
        h.commerce
            .prepare_transfer("alice", "alice", cny(1), "self")
            .await,
        Err(CommerceError::BadInput(_))
    ));
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn red_packet_requires_membership_and_valid_shape() {
    let h = harness();
    fund(&h, "alice", 10_000).await;
    assert!(matches!(
        h.commerce
            .create_red_packet("alice", "group-1", cny(1_000), 2, "hi", "", "rp-denied")
            .await,
        Err(CommerceError::Forbidden)
    ));
    h.membership.add("group-1", "alice");
    assert!(matches!(
        h.commerce
            .create_red_packet("alice", "group-1", cny(1_000), 0, "hi", "", "rp-zero")
            .await,
        Err(CommerceError::BadInput(_))
    ));
    assert!(matches!(
        h.commerce
            .create_red_packet("alice", "group-1", cny(2), 3, "hi", "", "rp-short")
            .await,
        Err(CommerceError::BadInput(_))
    ));
}

#[tokio::test]
async fn red_packet_claims_are_idempotent_and_split_the_total() {
    let h = harness();
    fund(&h, "alice", 10_000).await;
    for user in ["alice", "bob", "carol"] {
        h.membership.add("group-2", user);
    }
    // count=2：发送方 alice 被服务端禁止自领，两份份额由 bob/carol 分完。
    let packet = h
        .commerce
        .create_red_packet("alice", "group-2", cny(3_000), 2, "new year", "", "rp-1")
        .await
        .expect("packet");
    let first = h
        .commerce
        .claim_red_packet("bob", &packet.id)
        .await
        .expect("claim");
    let retry = h
        .commerce
        .claim_red_packet("bob", &packet.id)
        .await
        .expect("idempotent claim");
    assert_eq!(first, retry);
    let second = h
        .commerce
        .claim_red_packet("carol", &packet.id)
        .await
        .expect("claim");
    // 发送方 alice 领取自己的红包必须被服务端权威拒绝（Forbidden），不产生第三份。
    assert!(matches!(
        h.commerce.claim_red_packet("alice", &packet.id).await,
        Err(CommerceError::Forbidden)
    ));
    assert!(first.amount.minor() >= 1 && second.amount.minor() >= 1);
    assert_eq!(first.amount.minor() + second.amount.minor(), 3_000);

    let view = h
        .commerce
        .red_packet("alice", &packet.id)
        .await
        .expect("view");
    assert_eq!(view.packet.status, RedPacketStatus::Depleted);
    assert_eq!(view.claims.len(), 2);
    assert!(matches!(
        h.commerce.red_packet("dave", &packet.id).await,
        Err(CommerceError::Forbidden)
    ));
    h.membership.add("group-2", "dave");
    assert!(matches!(
        h.commerce.claim_red_packet("dave", &packet.id).await,
        Err(CommerceError::Conflict(_))
    ));
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn red_packet_sender_cannot_claim_own_packet_server_side_on_file_db() {
    // 真实文件 SQLite 路径（FileHarness，不 mock 规则）：发送方自领被拒且零副作用。
    let h = FileHarness::new("sender-self-claim");
    credit(&h.commerce, "alice", 10_000, "fund:alice:10000").await;
    h.membership.add("group-sender", "alice");
    h.membership.add("group-sender", "bob");
    let packet = h
        .commerce
        .create_red_packet(
            "alice",
            "group-sender",
            cny(3_000),
            2,
            "new year",
            "",
            "rp-sender-self",
        )
        .await
        .expect("packet");

    let err = h
        .commerce
        .claim_red_packet("alice", &packet.id)
        .await
        .expect_err("sender must be rejected by the server");
    assert!(
        matches!(err, CommerceError::Forbidden),
        "expected CommerceError::Forbidden, got {err:?}"
    );

    // 拒绝发生在开写事务之前：claims 无记录、份额无领取人、红包仍 active。
    assert_eq!(
        h.count(
            "SELECT COUNT(*) FROM commerce_redpacket_claims WHERE packet_id = ?1",
            &packet.id
        ),
        0
    );
    assert_eq!(
        h.count(
            "SELECT COUNT(*) FROM commerce_redpacket_shares WHERE packet_id = ?1 AND claimed_by IS NOT NULL",
            &packet.id
        ),
        0
    );
    let view = h
        .commerce
        .red_packet("alice", &packet.id)
        .await
        .expect("view");
    assert_eq!(view.packet.status, RedPacketStatus::Active);
    assert_eq!(view.claims.len(), 0);

    // 正常成员 bob 领取不受影响，证明规则只拦发送方、没有打挂领取链路。
    let bob = h
        .commerce
        .claim_red_packet("bob", &packet.id)
        .await
        .expect("bob claim");
    assert!(bob.amount.minor() >= 1);
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test(flavor = "multi_thread")]
async fn red_packet_last_share_goes_to_exactly_one_claimant() {
    let h = harness();
    fund(&h, "alice", 100).await;
    for user in ["alice", "bob", "carol"] {
        h.membership.add("group-3", user);
    }
    let packet = h
        .commerce
        .create_red_packet("alice", "group-3", cny(1), 1, "race", "", "rp-race")
        .await
        .expect("packet");
    let id = packet.id.clone();
    let commerce = h.commerce.clone();
    let b = tokio::spawn({
        let commerce = commerce.clone();
        let id = id.clone();
        async move { commerce.claim_red_packet("bob", &id).await }
    });
    let c = tokio::spawn({
        let commerce = commerce.clone();
        let id = id.clone();
        async move { commerce.claim_red_packet("carol", &id).await }
    });
    let (bob, carol) = (b.await.unwrap(), c.await.unwrap());
    let wins = [bob, carol].iter().filter(|claim| claim.is_ok()).count();
    assert_eq!(wins, 1, "only one claimant may take the last share");
    let view = h
        .commerce
        .red_packet("alice", &packet.id)
        .await
        .expect("view");
    assert_eq!(view.claims.len(), 1);
    assert_eq!(view.packet.status, RedPacketStatus::Depleted);
    h.commerce.verify_books().await.expect("balanced");
}

#[tokio::test]
async fn expired_red_packet_refunds_only_the_unclaimed_part() {
    let h = harness();
    fund(&h, "alice", 10_000).await;
    for user in ["alice", "bob", "carol"] {
        h.membership.add("group-4", user);
    }
    let packet = h
        .commerce
        .create_red_packet("alice", "group-4", cny(5_000), 2, "lucky", "", "rp-exp")
        .await
        .expect("packet");
    let claimed = h
        .commerce
        .claim_red_packet("bob", &packet.id)
        .await
        .expect("claim");

    assert!(matches!(
        h.commerce.expire_red_packet("alice", &packet.id).await,
        Err(CommerceError::Conflict(_))
    ));
    h.clock.advance(25 * 60 * 60 * 1000);
    assert!(matches!(
        h.commerce.claim_red_packet("carol", &packet.id).await,
        Err(CommerceError::Expired)
    ));
    assert!(matches!(
        h.commerce.expire_red_packet("bob", &packet.id).await,
        Err(CommerceError::Forbidden)
    ));
    let expired = h
        .commerce
        .expire_red_packet("alice", &packet.id)
        .await
        .expect("expire");
    assert_eq!(expired.status, RedPacketStatus::Expired);

    let sender = h
        .commerce
        .wallet_balance("alice", cny(0).currency())
        .await
        .expect("sender");
    assert_eq!(sender.total_minor, 10_000 - claimed.amount.minor());
    let bob = h
        .commerce
        .wallet_balance("bob", cny(0).currency())
        .await
        .expect("bob");
    assert_eq!(bob.total(), claimed.amount);
    h.commerce.verify_books().await.expect("balanced");
}
