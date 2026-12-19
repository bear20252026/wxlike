//! `mq_hub` 单元测试（原文件内 `#[cfg(test)]` 模块整体迁移，逻辑未改）。

use std::collections::HashMap;
use std::sync::Arc;

use wxlike_core::Envelope;

use crate::conn::PeerConn;
use crate::offline::{MemoryOffline, OfflineStore};

use super::delivery::{deliver_to, mirror_content, DeliveryWrite};
use super::routing::deliver_here;
use super::state::build_hub_state;
use super::*;

#[cfg(test)]
mod mailbox_replay_tests {
    use super::*;
    use wxlike_message::{MessageStore, MessageStorePort};

    /// H-07：重复 msg_id 镜像进信箱时必须沿用原消息 seq，不能拿当前 head。
    #[tokio::test]
    async fn duplicate_mirror_keeps_the_original_mailbox_seq() {
        let mailbox = Arc::new(MessageStore::open(None).unwrap()) as Arc<dyn MessageStorePort>;
        let mut first = Envelope::direct("conv1", "alice", vec!["bob".into()], 1, "one");
        mirror_content(mailbox.as_ref(), &mut first).await;
        assert_eq!(first.seq, 1);

        let mut second = Envelope::direct("conv1", "alice", vec!["bob".into()], 1, "two");
        mirror_content(mailbox.as_ref(), &mut second).await;
        assert_eq!(second.seq, 2);

        let mut duplicate = first.clone();
        duplicate.seq = 0;
        mirror_content(mailbox.as_ref(), &mut duplicate).await;
        assert_eq!(
            duplicate.seq, 1,
            "duplicate keeps its original seq, not head 2"
        );
    }
}
#[cfg(test)]
mod delivery_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use wxlike_mq::memory::{MemoryMq, MemoryRoutes};
    use wxlike_mq::MqRouter;

    struct Tx {
        sends: Arc<AtomicUsize>,
        aborts: Arc<AtomicUsize>,
        block: bool,
    }

    #[async_trait::async_trait]
    impl crate::conn::FrameTx for Tx {
        async fn send_frame(&mut self, _frame: &[u8]) -> anyhow::Result<()> {
            self.sends.fetch_add(1, Ordering::Relaxed);
            if self.block {
                std::future::pending::<()>().await;
            }
            Ok(())
        }

        async fn abort(&mut self) {
            self.aborts.fetch_add(1, Ordering::Relaxed);
        }
    }

    struct Rx;

    #[async_trait::async_trait]
    impl crate::conn::FrameRx for Rx {
        async fn read_frame(&mut self) -> anyhow::Result<Vec<u8>> {
            anyhow::bail!("not read in this test")
        }
    }

    fn conn(block: bool, aborts: Arc<AtomicUsize>) -> (PeerConn, Arc<AtomicUsize>) {
        let sends = Arc::new(AtomicUsize::new(0));
        (
            PeerConn::new(
                Box::new(Tx {
                    sends: sends.clone(),
                    aborts,
                    block,
                }),
                Box::new(Rx),
            ),
            sends,
        )
    }

    #[tokio::test]
    async fn a_partial_multi_device_write_parks_a_durable_copy() {
        let offline = MemoryOffline::new(10);
        let options = MqHubOptions {
            offline: offline.clone(),
            ..Default::default()
        };
        let state = build_hub_state(
            "h".into(),
            MqRouter::new(Arc::new(MemoryMq::new()), MemoryRoutes::new()),
            options,
        );
        let aborts = Arc::new(AtomicUsize::new(0));
        let (good, _good_sends) = conn(false, Arc::new(AtomicUsize::new(0)));
        let (bad, _bad_sends) = conn(true, aborts.clone());
        state
            .peers
            .write()
            .await
            .insert("u".into(), HashMap::from([(1u64, good), (2u64, bad)]));
        state
            .conn_devices
            .write()
            .await
            .insert(1, "good-phone".into());
        state
            .conn_devices
            .write()
            .await
            .insert(2, "bad-tablet".into());

        let first = deliver_to(&state, "u", b"frame").await;
        assert_eq!(
            first,
            DeliveryWrite {
                written: 1,
                failed_devices: vec!["bad-tablet".into()],
                failed_unknown: 0
            }
        );
        assert_eq!(
            aborts.load(Ordering::Relaxed),
            1,
            "timed-out conn is aborted"
        );

        // 一台成功不等整个用户成功：补发只落给失败的那台设备。
        deliver_here(&state, "u", b"frame", true).await.unwrap();
        assert_eq!(offline.depth("u").await.unwrap(), 1);
        assert!(
            offline
                .claim("u", Some("good-phone"), 10)
                .await
                .unwrap()
                .is_empty(),
            "成功设备不能领走失败设备的专属补发"
        );
        assert_eq!(
            offline
                .claim("u", Some("bad-tablet"), 10)
                .await
                .unwrap()
                .len(),
            1
        );
    }

    /// 一台成功、两台失败（一台认领设备、一台旧连接）：失败设备各拿自己的
    /// 补发，旧连接只能靠 any-device 行；成功设备不能领走别人的行。
    #[tokio::test]
    async fn failed_devices_and_unknown_connections_get_separate_rows() {
        let offline = MemoryOffline::new(10);
        let options = MqHubOptions {
            offline: offline.clone(),
            ..Default::default()
        };
        let state = build_hub_state(
            "h".into(),
            MqRouter::new(Arc::new(MemoryMq::new()), MemoryRoutes::new()),
            options,
        );
        let aborts = Arc::new(AtomicUsize::new(0));
        let (good, _) = conn(false, Arc::new(AtomicUsize::new(0)));
        let (bad_device, _) = conn(true, aborts.clone());
        let (bad_unknown, _) = conn(true, aborts.clone());
        state.peers.write().await.insert(
            "u".into(),
            HashMap::from([(1u64, good), (2u64, bad_device), (3u64, bad_unknown)]),
        );
        state
            .conn_devices
            .write()
            .await
            .insert(1, "good-phone".into());
        state
            .conn_devices
            .write()
            .await
            .insert(2, "bad-tablet".into());

        let write = deliver_to(&state, "u", b"frame").await;
        assert_eq!(write.written, 1);
        assert_eq!(write.failed_devices, vec!["bad-tablet".to_string()]);
        assert_eq!(write.failed_unknown, 1);

        deliver_here(&state, "u", b"frame", true).await.unwrap();
        assert_eq!(offline.depth("u").await.unwrap(), 2);
        assert_eq!(
            offline.claim("u", None, 10).await.unwrap().len(),
            1,
            "旧连接靠 any-device 行"
        );
        assert!(
            offline
                .claim("u", Some("good-phone"), 10)
                .await
                .unwrap()
                .is_empty(),
            "成功设备已经收到，不能再领补发"
        );
        assert_eq!(
            offline
                .claim("u", Some("bad-tablet"), 10)
                .await
                .unwrap()
                .len(),
            1,
            "失败设备拿到自己的专项行"
        );
    }
}
