//! Cross-node routing: alice on hub-a, bob on hub-b, messages flow through
//! the shared MQ (memory backend stands in for Redis; same trait).

use std::sync::Arc;

use wxlike_core::{Envelope, Store};
use wxlike_mq::{memory::MemoryMq, memory::MemoryRoutes, MqRouter};
use wxlike_net::{run_mq_hub, run_mq_hub_with, MqHubOptions};
use wxlike_transport_client::Client;

#[tokio::test]
async fn direct_message_routes_across_hubs_via_mq() {
    let mq = Arc::new(MemoryMq::new());
    let routes = MemoryRoutes::new();
    let router = MqRouter::new(mq.clone(), routes.clone());

    let hub_a = run_mq_hub("hub-a", "127.0.0.1:0".parse().unwrap(), router.clone())
        .await
        .unwrap();
    let hub_b = run_mq_hub("hub-b", "127.0.0.1:0".parse().unwrap(), router)
        .await
        .unwrap();

    // alice connects to hub-a, bob to hub-b
    let alice = Client::connect(hub_a.local_addr().unwrap(), "localhost", "alice")
        .await
        .unwrap();
    let bob = Client::connect(hub_b.local_addr().unwrap(), "localhost", "bob")
        .await
        .unwrap();
    // let binds settle
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    // directed message alice -> bob crosses hubs via the queue
    alice
        .send(&Envelope::direct(
            "dm-alice-bob",
            "alice",
            vec!["bob".into()],
            1,
            "hello across nodes",
        ))
        .await
        .unwrap();

    let got = tokio::time::timeout(std::time::Duration::from_secs(5), bob.next_envelope())
        .await
        .expect("cross-hub delivery within timeout")
        .unwrap();
    assert_eq!(got.sender, "alice");
    assert!(matches!(got.body, wxlike_core::MsgBody::Text(ref t) if t == "hello across nodes"));

    // reply crosses back
    bob.send(&Envelope::direct(
        "dm-alice-bob",
        "bob",
        vec!["alice".into()],
        1,
        "hi from node b",
    ))
    .await
    .unwrap();
    let reply = tokio::time::timeout(std::time::Duration::from_secs(5), alice.next_envelope())
        .await
        .expect("reply within timeout")
        .unwrap();
    assert_eq!(reply.sender, "bob");
}

#[tokio::test]
async fn broadcast_fans_out_to_all_hubs() {
    let mq = Arc::new(MemoryMq::new());
    let routes = MemoryRoutes::new();
    let router = MqRouter::new(mq.clone(), routes.clone());

    let hub_a = run_mq_hub("hub-a", "127.0.0.1:0".parse().unwrap(), router.clone())
        .await
        .unwrap();
    let hub_b = run_mq_hub("hub-b", "127.0.0.1:0".parse().unwrap(), router)
        .await
        .unwrap();

    let alice = Client::connect(hub_a.local_addr().unwrap(), "localhost", "alice")
        .await
        .unwrap();
    let bob = Client::connect(hub_b.local_addr().unwrap(), "localhost", "bob")
        .await
        .unwrap();
    let carol = Client::connect(hub_b.local_addr().unwrap(), "localhost", "carol")
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    // **用户通道**的空收件人广播已经被拒（issue #13）：这条帧必须被丢掉，
    // 不能触达不相关的人。
    alice
        .send(&Envelope::text("room", "alice", 1, "should not fan out"))
        .await
        .unwrap();
    for (who, client) in [("bob", &bob), ("carol", &carol)] {
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(300),
                client.next_envelope()
            )
            .await
            .is_err(),
            "{who} 不该收到用户发起的广播"
        );
    }

    // 服务端内部广播走**独立可信入口**（`HubHandle::publish`），语义不变：
    // 本 hub 全体 + 其他 hub 各一份。
    hub_a
        .handle()
        .publish(&Envelope::text("room", "system", 2, "server broadcast"))
        .await
        .unwrap();

    for (who, client) in [("bob", &bob), ("carol", &carol)] {
        let got = tokio::time::timeout(std::time::Duration::from_secs(5), client.next_envelope())
            .await
            .unwrap_or_else(|_| panic!("{who} should receive broadcast"))
            .unwrap();
        assert_eq!(got.sender, "system", "{who} 应当收到服务端广播");
    }
}

#[tokio::test]
async fn offline_recipient_is_reported_not_crashing() {
    let mq = Arc::new(MemoryMq::new());
    let router = MqRouter::new(mq, MemoryRoutes::new());
    let hub = run_mq_hub("hub-a", "127.0.0.1:0".parse().unwrap(), router)
        .await
        .unwrap();
    let alice = Client::connect(hub.local_addr().unwrap(), "localhost", "alice")
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    // nobody named "ghost" anywhere: must not crash, just drop
    alice
        .send(&Envelope::direct(
            "dm",
            "alice",
            vec!["ghost".into()],
            1,
            "anyone?",
        ))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await; // let hub process
}

#[tokio::test]
async fn a_remote_delivery_receipt_retires_the_source_outbox() {
    let mq = Arc::new(MemoryMq::new());
    let routes = MemoryRoutes::new();
    let source_store = Arc::new(Store::open(None).unwrap());
    let router_a = MqRouter::new(mq.clone(), routes.clone());
    let router_b = MqRouter::new(mq, routes);

    let hub_a = run_mq_hub_with(
        "hub-a",
        "127.0.0.1:0".parse().unwrap(),
        router_a,
        MqHubOptions {
            auth: Some(Arc::new(wxlike_net::auth::StaticAuth)),
            storage: Some(source_store.clone()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let hub_b = run_mq_hub_with(
        "hub-b",
        "127.0.0.1:0".parse().unwrap(),
        router_b,
        MqHubOptions {
            auth: Some(Arc::new(wxlike_net::auth::StaticAuth)),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    let alice = Client::connect(hub_a.local_addr().unwrap(), "localhost", "alice")
        .await
        .unwrap();
    let bob = Client::connect(hub_b.local_addr().unwrap(), "localhost", "bob")
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let msg = Envelope::direct("dm", "alice", vec!["bob".into()], 1, "receipt please");
    let msg_key = hex::encode(msg.msg_id);
    alice.send(&msg).await.unwrap();

    let got = tokio::time::timeout(std::time::Duration::from_secs(5), bob.next_envelope())
        .await
        .expect("target hub delivers")
        .unwrap();
    assert_eq!(got.sender, "alice");

    // 目标 hub 写成功后发回执；源端只有收到回执才把该收件人记为 delivered。
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if source_store
                .pending_deliveries(&msg_key)
                .unwrap()
                .is_empty()
            {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("source outbox retires after the receipt");
}

/// H-35：一个 hub 的 backlog 额度满了，不能把同一次广播里其他 hub 的投递
/// 一起中断。
///
/// 这里用一个只对 hub-b 队列失败的 `MessageQueue` 包住内存后端：hub-a 发起
/// 服务端广播时，hub-b 这一份会拿到预算错误，但 hub-c 上的 carol 仍然必须
/// 收到；错误最终还是要抛给调用方（不吞错），只是排在其余 hub 投完之后。
#[tokio::test]
async fn one_hub_over_budget_does_not_starve_the_others() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct BudgetedMq {
        inner: Arc<MemoryMq>,
        fail_for: String,
        attempts: Arc<AtomicUsize>,
    }

    #[async_trait::async_trait]
    impl wxlike_mq::MessageQueue for BudgetedMq {
        async fn publish(&self, queue: &str, payload: Vec<u8>) -> anyhow::Result<()> {
            if queue == self.fail_for {
                self.attempts.fetch_add(1, Ordering::SeqCst);
                anyhow::bail!("mq backlog budget exceeded: global limit 0 entries");
            }
            self.inner.publish(queue, payload).await
        }

        async fn consume(&self, queue: &str) -> anyhow::Result<Vec<u8>> {
            self.inner.consume(queue).await
        }
    }

    let attempts = Arc::new(AtomicUsize::new(0));
    let mq = Arc::new(BudgetedMq {
        inner: Arc::new(MemoryMq::new()),
        fail_for: wxlike_mq::hub_queue("hub-b"),
        attempts: attempts.clone(),
    });
    let router = MqRouter::new(mq, MemoryRoutes::new());

    let hub_a = run_mq_hub("hub-a", "127.0.0.1:0".parse().unwrap(), router.clone())
        .await
        .unwrap();
    let hub_b = run_mq_hub("hub-b", "127.0.0.1:0".parse().unwrap(), router.clone())
        .await
        .unwrap();
    let hub_c = run_mq_hub("hub-c", "127.0.0.1:0".parse().unwrap(), router)
        .await
        .unwrap();

    // 连接本身要在整个用例期间活着（断了 hub 就不知道这些用户在线了）。
    let _alice = Client::connect(hub_a.local_addr().unwrap(), "localhost", "alice")
        .await
        .unwrap();
    let bob = Client::connect(hub_b.local_addr().unwrap(), "localhost", "bob")
        .await
        .unwrap();
    let carol = Client::connect(hub_c.local_addr().unwrap(), "localhost", "carol")
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let err = hub_a
        .handle()
        .publish(&Envelope::text("room", "system", 2, "budgeted broadcast"))
        .await
        .expect_err("预算错误必须报给调用方");
    assert!(err.to_string().contains("budget"), "{err}");
    assert_eq!(attempts.load(Ordering::SeqCst), 1, "失败的那一份只投一次");

    let got = tokio::time::timeout(std::time::Duration::from_secs(5), carol.next_envelope())
        .await
        .expect("hub-c 不应被 hub-b 的预算错误饿死")
        .unwrap();
    assert_eq!(got.sender, "system");
    // hub-b 没拿到那一份是预期内的：广播本来就是尽力而为，权威状态靠信箱/历史补拉。
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), bob.next_envelope())
            .await
            .is_err(),
        "hub-b 的队列写失败了就不该收到"
    );
}
