use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;

use wxlike_discovery::clock::{Clock, ManualClock};
use wxlike_discovery::geo::{
    Cell, DistanceBand, GeoConfig, GeoService, NearbyRelation, Visibility,
};
use wxlike_discovery::matching::{MatchOutcome, MotionSample, ShakeMatcher};
use wxlike_discovery::DiscoveryError;

const NOW: i64 = 1_700_000_000_000;

fn geo_config(queries: u32) -> GeoConfig {
    GeoConfig {
        default_ttl_ms: 30_000,
        max_ttl_ms: 60_000,
        queries_per_minute: queries,
        max_results: 50,
    }
}

fn sample() -> MotionSample {
    MotionSample {
        magnitude_g: 3.0,
        sampled_at_ms: NOW,
    }
}

/// 测试用关系端口：显式好友/拉黑集合，语义与平台适配器一致（双向匹配）。
struct FakeRelations {
    friends: HashSet<(String, String)>,
    blocked: HashSet<(String, String)>,
}

#[async_trait]
impl NearbyRelation for FakeRelations {
    async fn is_friend(&self, a: &str, b: &str) -> bool {
        self.friends.contains(&(a.to_owned(), b.to_owned()))
            || self.friends.contains(&(b.to_owned(), a.to_owned()))
    }

    async fn blocked_either(&self, a: &str, b: &str) -> bool {
        self.blocked.contains(&(a.to_owned(), b.to_owned()))
            || self.blocked.contains(&(b.to_owned(), a.to_owned()))
    }
}

#[tokio::test]
async fn location_is_off_until_explicitly_enabled_and_revocable() {
    let clock = Arc::new(ManualClock::new(NOW));
    let geo = GeoService::new(clock.clone(), geo_config(10));
    assert_eq!(
        geo.publish("alice", 39.9, 116.4, Visibility::Everyone, None)
            .await
            .unwrap_err(),
        DiscoveryError::Unauthorized
    );
    geo.set_opt_in("alice", true).await.unwrap();
    let view = geo
        .publish("alice", 39.9, 116.4, Visibility::Everyone, None)
        .await
        .unwrap();
    assert_eq!(view.cell, Cell::quantize(39.9, 116.4).unwrap());
    assert!(geo.presence("alice").await.is_some());
    geo.revoke("alice").await.unwrap();
    assert!(geo.presence("alice").await.is_none());
    assert!(geo
        .nearby("bob", 39.9, 116.4, 1_000.0)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn nearby_returns_coarse_cells_and_bands_only() {
    let clock = Arc::new(ManualClock::new(NOW));
    let geo = GeoService::new(clock, geo_config(10));
    geo.set_opt_in("alice", true).await.unwrap();
    let published = geo
        .publish("alice", 39.900_01, 116.400_01, Visibility::Everyone, None)
        .await
        .unwrap();
    for (lat, lng) in [
        (39.900_02, 116.400_02),
        (39.900_1, 116.400_1),
        (39.900_2, 116.400_2),
    ] {
        let peers = geo.nearby("bob", lat, lng, 1_000.0).await.unwrap();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].cell, published.cell);
        assert_eq!(peers[0].distance_band, DistanceBand::Under500m);
    }
    assert!(geo.nearby("bob", 39.9, 116.4, 0.0).await.is_err());
    assert!(geo.nearby("bob", 200.0, 116.4, 1_000.0).await.is_err());
}

#[tokio::test]
async fn ttl_expiry_and_rate_limit_are_enforced() {
    let clock = Arc::new(ManualClock::new(NOW));
    let geo = GeoService::new(clock.clone(), geo_config(2));
    geo.set_opt_in("alice", true).await.unwrap();
    geo.publish("alice", 39.9, 116.4, Visibility::Everyone, Some(1_000))
        .await
        .unwrap();
    clock.advance(1_001);
    assert!(geo
        .nearby("bob", 39.9, 116.4, 1_000.0)
        .await
        .unwrap()
        .is_empty());

    geo.set_opt_in("alice", true).await.unwrap();
    geo.publish("alice", 39.9, 116.4, Visibility::Everyone, None)
        .await
        .unwrap();
    assert_eq!(
        geo.nearby("bob", 39.9, 116.4, 1_000.0).await.unwrap().len(),
        1
    );
    assert_eq!(
        geo.nearby("bob", 39.9, 116.4, 1_000.0).await.unwrap_err(),
        DiscoveryError::RateLimited
    );
    clock.advance(60_001);
    geo.publish("alice", 39.9, 116.4, Visibility::Everyone, None)
        .await
        .unwrap();
    assert_eq!(
        geo.nearby("bob", 39.9, 116.4, 1_000.0).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn blocklist_filters_both_directions_and_reports_are_traceable() {
    let clock = Arc::new(ManualClock::new(NOW));
    let geo = GeoService::new(clock.clone(), geo_config(20));
    geo.set_opt_in("alice", true).await.unwrap();
    geo.publish("alice", 39.9, 116.4, Visibility::Everyone, None)
        .await
        .unwrap();
    geo.block("bob", "alice").await.unwrap();
    assert!(geo
        .nearby("bob", 39.9, 116.4, 1_000.0)
        .await
        .unwrap()
        .is_empty());
    geo.block("alice", "bob").await.unwrap();
    geo.unblock("bob", "alice").await.unwrap();
    assert!(geo
        .nearby("bob", 39.9, 116.4, 1_000.0)
        .await
        .unwrap()
        .is_empty());

    let record = geo
        .report("bob", "alice", "repeated harassment")
        .await
        .unwrap();
    assert_eq!(record.reported_at_ms, NOW);
    assert_eq!(geo.reports_for("alice").await.len(), 1);
    assert!(geo.report("bob", "alice", "").await.is_err());
}

#[tokio::test]
async fn shake_requires_gesture_two_sided_confirmation_and_expires() {
    let clock = Arc::new(ManualClock::new(NOW));
    let matcher = ShakeMatcher::new(clock.clone());
    assert!(matcher
        .start(
            "alice",
            MotionSample {
                magnitude_g: 0.5,
                sampled_at_ms: NOW,
            }
        )
        .await
        .is_err());
    assert!(matcher
        .start(
            "alice",
            MotionSample {
                magnitude_g: 3.0,
                sampled_at_ms: NOW - 5_000,
            }
        )
        .await
        .is_err());

    let ticket = matcher
        .start(
            "alice",
            MotionSample {
                magnitude_g: 3.0,
                sampled_at_ms: NOW,
            },
        )
        .await
        .unwrap();
    assert!(matcher
        .start(
            "alice",
            MotionSample {
                magnitude_g: 3.0,
                sampled_at_ms: NOW,
            }
        )
        .await
        .is_err());
    assert!(matcher.join("alice", &ticket.id).await.is_err());
    let proposal = matcher.join("bob", &ticket.id).await.unwrap();
    assert!(matcher.join("carol", &ticket.id).await.is_err());

    assert_eq!(
        matcher.confirm("alice", &proposal).await.unwrap(),
        MatchOutcome::Pending {
            needs_host: false,
            needs_guest: true
        }
    );
    match matcher.confirm("bob", &proposal).await.unwrap() {
        MatchOutcome::Matched(record) => {
            assert_eq!(record.users, ["alice".to_owned(), "bob".to_owned()]);
        }
        other => panic!("unexpected {other:?}"),
    }
    assert!(matcher.ticket(&ticket.id).await.is_none());
}

#[tokio::test]
async fn shake_window_expires_and_cancel_sets_cooldown() {
    let clock = Arc::new(ManualClock::new(NOW));
    let matcher = ShakeMatcher::new(clock.clone());
    let ticket = matcher
        .start(
            "alice",
            MotionSample {
                magnitude_g: 3.0,
                sampled_at_ms: NOW,
            },
        )
        .await
        .unwrap();
    clock.advance(30_001);
    assert!(matcher.ticket(&ticket.id).await.is_none());
    assert_eq!(
        matcher.join("bob", &ticket.id).await.unwrap_err(),
        DiscoveryError::Expired
    );
    clock.advance(60_000);
    let ticket = matcher
        .start(
            "alice",
            MotionSample {
                magnitude_g: 3.0,
                sampled_at_ms: clock.now_ms(),
            },
        )
        .await
        .unwrap();
    let _proposal = matcher.join("bob", &ticket.id).await.unwrap();
    matcher.cancel("alice", &ticket.id).await.unwrap();
    assert_eq!(
        matcher
            .start(
                "alice",
                MotionSample {
                    magnitude_g: 3.0,
                    sampled_at_ms: clock.now_ms(),
                }
            )
            .await
            .unwrap_err(),
        DiscoveryError::RateLimited
    );
}

#[tokio::test]
async fn nearby_respects_friends_visibility_and_relation_block() {
    let clock = Arc::new(ManualClock::new(NOW));
    let mut friends = HashSet::new();
    friends.insert(("carol".to_owned(), "alice".to_owned()));
    let mut blocked = HashSet::new();
    blocked.insert(("dave".to_owned(), "alice".to_owned()));
    let relations = Arc::new(FakeRelations { friends, blocked });
    let geo = GeoService::new_with_relations(clock, geo_config(20), relations);
    geo.set_opt_in("alice", true).await.unwrap();
    geo.publish("alice", 39.9, 116.4, Visibility::Friends, None)
        .await
        .unwrap();

    // 非好友 bob 看不到 Friends 在场。
    assert!(geo
        .nearby("bob", 39.9, 116.4, 1_000.0)
        .await
        .unwrap()
        .is_empty());
    // 好友 carol 可见。
    let peers = geo.nearby("carol", 39.9, 116.4, 1_000.0).await.unwrap();
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].user_id, "alice");
    // 拉黑 dave 即使在好友集合外也被双向过滤（block 优先于可见性）。
    assert!(geo
        .nearby("dave", 39.9, 116.4, 1_000.0)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn nearby_without_relation_port_hides_friends_visibility_fail_closed() {
    let clock = Arc::new(ManualClock::new(NOW));
    let geo = GeoService::new(clock, geo_config(10));
    geo.set_opt_in("alice", true).await.unwrap();
    geo.publish("alice", 39.9, 116.4, Visibility::Friends, None)
        .await
        .unwrap();
    // 未注入关系端口时无法证实好友关系：Friends 一律隐藏（fail-closed）。
    assert!(geo
        .nearby("bob", 39.9, 116.4, 1_000.0)
        .await
        .unwrap()
        .is_empty());
    // Everyone 可见性不受影响。
    geo.publish("alice", 39.9, 116.4, Visibility::Everyone, None)
        .await
        .unwrap();
    assert_eq!(
        geo.nearby("bob", 39.9, 116.4, 1_000.0).await.unwrap().len(),
        1
    );
}

#[tokio::test]
async fn cancel_by_stranger_is_forbidden_and_keeps_proposal() {
    let clock = Arc::new(ManualClock::new(NOW));
    let matcher = ShakeMatcher::new(clock);
    let ticket = matcher.start("alice", sample()).await.unwrap();
    let proposal = matcher.join("bob", &ticket.id).await.unwrap();

    // 非参与者 carol 取消：必须 403，且不得先删除 proposal/ticket。
    assert_eq!(
        matcher.cancel("carol", &ticket.id).await.unwrap_err(),
        DiscoveryError::Forbidden
    );
    assert!(matcher.ticket(&ticket.id).await.is_some());

    // 双方仍可正常确认，证明 proposal 未被未授权取消误删。
    assert_eq!(
        matcher.confirm("alice", &proposal).await.unwrap(),
        MatchOutcome::Pending {
            needs_host: false,
            needs_guest: true
        }
    );
    assert!(matches!(
        matcher.confirm("bob", &proposal).await.unwrap(),
        MatchOutcome::Matched(_)
    ));
}

#[tokio::test]
async fn cancel_by_guest_removes_ticket_and_sets_cooldown_for_both() {
    let clock = Arc::new(ManualClock::new(NOW));
    let matcher = ShakeMatcher::new(clock);
    let ticket = matcher.start("alice", sample()).await.unwrap();
    let _proposal = matcher.join("bob", &ticket.id).await.unwrap();

    // guest 是合法参与者，可取消。
    matcher.cancel("bob", &ticket.id).await.unwrap();
    assert!(matcher.ticket(&ticket.id).await.is_none());
    // 宿主与 guest 都进入冷却。
    assert_eq!(
        matcher.start("alice", sample()).await.unwrap_err(),
        DiscoveryError::RateLimited
    );
    assert_eq!(
        matcher.start("bob", sample()).await.unwrap_err(),
        DiscoveryError::RateLimited
    );
}

#[tokio::test]
async fn ticket_for_restricts_to_host_and_guest() {
    let clock = Arc::new(ManualClock::new(NOW));
    let matcher = ShakeMatcher::new(clock);
    let ticket = matcher.start("alice", sample()).await.unwrap();

    // 宿主可读；加入前陌生人不可读。
    assert!(matcher
        .ticket_for("alice", &ticket.id)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        matcher.ticket_for("carol", &ticket.id).await.unwrap_err(),
        DiscoveryError::Forbidden
    );

    let _proposal = matcher.join("bob", &ticket.id).await.unwrap();
    // guest 可读；其他陌生人仍拒。
    assert!(matcher
        .ticket_for("bob", &ticket.id)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        matcher.ticket_for("carol", &ticket.id).await.unwrap_err(),
        DiscoveryError::Forbidden
    );
    // 不存在的票据返回 Ok(None) 而非泄露存在性错误。
    assert!(matcher
        .ticket_for("alice", "missing")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn ticket_for_expired_returns_none() {
    let clock = Arc::new(ManualClock::new(NOW));
    let matcher = ShakeMatcher::new(clock.clone());
    let ticket = matcher.start("alice", sample()).await.unwrap();
    clock.advance(30_001);
    assert!(matcher
        .ticket_for("alice", &ticket.id)
        .await
        .unwrap()
        .is_none());
}
