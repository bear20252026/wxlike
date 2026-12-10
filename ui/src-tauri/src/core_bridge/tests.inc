#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_ms_formats_utc() {
        assert_eq!(iso_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_ms(1_000), "1970-01-01T00:00:01.000Z");
        // 2026-10-25 00:00:00 UTC = 1792838400
        assert_eq!(iso_ms(1_792_886_400_000), "2026-10-25T00:00:00.000Z");
        assert_eq!(iso_ms(86_399_000), "1970-01-01T23:59:59.000Z");
        // 闰日：2024-02-29 12:00:00 = 1709208000
        assert_eq!(iso_ms(1_709_208_000_000), "2024-02-29T12:00:00.000Z");
    }

    #[test]
    fn row_to_message_maps_kinds() {
        let me = "u1";
        let out = row_to_message(
            &json!({ "sender": "u1", "conv_id": "d-u1~u2", "seq": 3, "sent_at_ms": 1000, "msg_id": "ab", "kind": "text", "text": "hi" }),
            me,
        );
        assert_eq!(out["direction"], "out");
        assert_eq!(out["body"]["kind"], "text");
        assert_eq!(out["seq"], "3");
        let file = row_to_message(
            &json!({ "sender": "u2", "conv_id": "d-u1~u2", "seq": 4, "sent_at_ms": 2000, "msg_id": "cd", "kind": "msg.file", "payload": { "media_id": "m1", "name": "a.txt", "size": 5 } }),
            me,
        );
        assert_eq!(file["direction"], "in");
        assert_eq!(file["body"]["kind"], "file");
        assert_eq!(file["body"]["name"], "a.txt");
    }

    #[test]
    fn peer_of_finds_the_other_side() {
        assert_eq!(peer_of("d-u1~u2", "u1").as_deref(), Some("u2"));
        assert_eq!(peer_of("g-abc", "u1"), None);
    }

    #[test]
    fn bridge_error_codes() {
        assert_eq!(
            BridgeError::from("401 unauthorized".to_string()).code(),
            "UNAUTHENTICATED"
        );
        assert_eq!(
            BridgeError::from("未连接到服务器".to_string()).code(),
            "OFFLINE"
        );
        assert_eq!(BridgeError::from("boom".to_string()).code(), "INTERNAL");
        assert!(!BridgeError::NotImpl("x".into()).retryable());
    }

    #[test]
    fn cursor_parsing_accepts_string_and_number() {
        let p = json!({ "cursor": "12" });
        assert_eq!(cursor_usize(&p), 12);
        assert_eq!(cursor_i64(&p), 12);
        let p = json!({ "cursor": 7 });
        assert_eq!(cursor_usize(&p), 7);
        let p = json!({});
        assert_eq!(cursor_i64(&p), 0);
    }

    // ---- messaging.send 幂等去重缓存（契约 §4.2）----

    #[test]
    fn send_dedupe_same_key_runs_once_and_returns_same_value() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let core = CoreState::new();
        let key = (
            "d-u1~u2".to_string(),
            "messaging.send:d-u1~u2:c1".to_string(),
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let make_run = || {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(json!({
                    "msg_id": "m-1",
                    "client_msg_id": "c1",
                    "state": "SERVER_ACCEPTED",
                }))
            }
        };

        let first = core.send_dedupe(Some(&key), make_run()).unwrap();
        let second = core.send_dedupe(Some(&key), make_run()).unwrap();

        assert_eq!(calls.load(Ordering::SeqCst), 1, "同 key 重发不得二次执行发送");
        assert_eq!(first, second, "同 key 重发必须返回首次的同一 Value");
        assert_eq!(first["msg_id"], json!("m-1"));
    }

    #[test]
    fn send_dedupe_different_keys_run_separately() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let core = CoreState::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let k1 = ("d-c".to_string(), "k-1".to_string());
        let k2 = ("d-c".to_string(), "k-2".to_string());
        let make_run = |msg: &'static str| {
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "msg_id": msg, "state": "SERVER_ACCEPTED" }))
            }
        };

        let v1 = core.send_dedupe(Some(&k1), make_run("m-1")).unwrap();
        let v2 = core.send_dedupe(Some(&k2), make_run("m-2")).unwrap();

        assert_eq!(calls.load(Ordering::SeqCst), 2, "不同 key 必须各发一次");
        assert_ne!(v1["msg_id"], v2["msg_id"]);
    }

    #[test]
    fn send_dedupe_error_is_not_cached_and_retries() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let core = CoreState::new();
        let key = ("d-c".to_string(), "k-err".to_string());
        let attempts = AtomicUsize::new(0);

        let first = core.send_dedupe(Some(&key), || {
            attempts.fetch_add(1, Ordering::SeqCst);
            Err(BridgeError::Offline("模拟网络失败".into()))
        });
        assert!(first.is_err(), "首次失败必须如实返回错误");

        let second = core
            .send_dedupe(Some(&key), || {
                attempts.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "msg_id": "m-ok", "state": "SERVER_ACCEPTED" }))
            })
            .unwrap();
        assert_eq!(attempts.load(Ordering::SeqCst), 2, "错误不缓存，第二次必须允许重试");

        let third = core
            .send_dedupe(Some(&key), || panic!("成功结果已缓存，不应再执行发送"))
            .unwrap();
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert_eq!(third, second, "重试成功后同 key 命中缓存");
    }

    #[test]
    fn send_dedupe_local_queued_result_is_cached() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let core = CoreState::new();
        let key = ("d-c".to_string(), "k-queued".to_string());
        let calls = AtomicUsize::new(0);

        let first = core
            .send_dedupe(Some(&key), || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "client_msg_id": "c", "state": "LOCAL_QUEUED" }))
            })
            .unwrap();
        let second = core
            .send_dedupe(Some(&key), || panic!("LOCAL_QUEUED 也应被缓存，不应重发"))
            .unwrap();

        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(first, second);
        assert_eq!(second["state"], json!("LOCAL_QUEUED"));
    }

    #[test]
    fn send_dedupe_without_key_always_runs() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let core = CoreState::new();
        let calls = AtomicUsize::new(0);
        for _ in 0..2 {
            core.send_dedupe(None, || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "state": "SERVER_ACCEPTED" }))
            })
            .unwrap();
        }
        assert_eq!(calls.load(Ordering::SeqCst), 2, "无幂等键时保持原行为，每次都发送");
    }

    #[test]
    fn send_dedupe_expired_entry_allows_resend() {
        let core = CoreState::new();
        let key = ("d-c".to_string(), "k-ttl".to_string());

        let first = core
            .send_dedupe(Some(&key), || {
                Ok(json!({ "msg_id": "m-old", "state": "SERVER_ACCEPTED" }))
            })
            .unwrap();
        assert_eq!(first["msg_id"], json!("m-old"));

        // 把完成时间戳拨到 TTL 之外，模拟 10 分钟过期。
        {
            let mut cache = core
                .send_dedupe
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(SendDedupeEntry::Done { at_ms, .. }) = cache.entries.get_mut(&key) {
                *at_ms = 0;
            }
        }

        let second = core
            .send_dedupe(Some(&key), || {
                Ok(json!({ "msg_id": "m-new", "state": "SERVER_ACCEPTED" }))
            })
            .unwrap();
        assert_eq!(second["msg_id"], json!("m-new"), "过期条目必须允许重发");
    }

    #[test]
    fn send_dedupe_cache_is_bounded_and_evicts_oldest() {
        let core = CoreState::new();
        for i in 0..SEND_DEDUPE_CAP {
            let key = ("d-c".to_string(), format!("k-{i}"));
            core.send_dedupe_complete(
                &key,
                json!({ "msg_id": format!("m-{i}"), "state": "SERVER_ACCEPTED" }),
            );
        }
        assert_eq!(
            core.send_dedupe
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entries
                .len(),
            SEND_DEDUPE_CAP,
            "填满后容量必须等于上限"
        );

        // 把时间戳拨成可区分的序列，找出当前最旧条目。
        let oldest_key = {
            let mut cache = core
                .send_dedupe
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for (i, entry) in cache.entries.values_mut().enumerate() {
                if let SendDedupeEntry::Done {
                    at_ms, last_used_ms, ..
                } = entry
                {
                    *at_ms = 1000 + i as u64;
                    *last_used_ms = 1000 + i as u64;
                }
            }
            cache
                .entries
                .iter()
                .min_by_key(|(_, e)| match e {
                    SendDedupeEntry::Done { last_used_ms, .. } => *last_used_ms,
                    SendDedupeEntry::InFlight { .. } => u64::MAX,
                })
                .map(|(k, _)| k.clone())
                .expect("缓存非空")
        };

        let new_key = ("d-c".to_string(), "k-new".to_string());
        core.send_dedupe_complete(
            &new_key,
            json!({ "msg_id": "m-new", "state": "SERVER_ACCEPTED" }),
        );

        let cache = core
            .send_dedupe
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(cache.entries.len(), SEND_DEDUPE_CAP, "超限后必须淘汰回上限");
        assert!(
            !cache.entries.contains_key(&oldest_key),
            "最久未用的已完成条目应被淘汰"
        );
        assert!(cache.entries.contains_key(&new_key), "新写入条目应保留");
    }

    #[test]
    fn send_dedupe_concurrent_same_key_runs_once() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let core = Arc::new(CoreState::new());
        let key = ("d-c".to_string(), "k-conc".to_string());
        let calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(std::sync::Barrier::new(4));
        let mut handles = Vec::new();

        for _ in 0..4 {
            let core = core.clone();
            let calls = calls.clone();
            let key = key.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                core.send_dedupe(Some(&key), || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(150));
                    Ok(json!({ "msg_id": "m-conc", "state": "SERVER_ACCEPTED" }))
                })
                .unwrap()
            }));
        }

        let results: Vec<Value> = handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "并发同 key 只能真正发送一次");
        assert!(
            results.iter().all(|v| v["msg_id"] == json!("m-conc")),
            "所有并发调用必须拿到同一次结果：{results:?}"
        );
    }

    // ---- 跨进程 / 重启持久化（send_dedupe_store.inc）----
    //
    // 所有持久化测试都用 tempdir 风格的独立临时目录（std::env::temp_dir +
    // pid/测试名/纳秒），绝不写用户真实 app data dir，避免 CI 互相污染。

    struct TempDedupeDir(std::path::PathBuf);

    impl TempDedupeDir {
        fn new(tag: &str) -> Self {
            static TEMP_SEQ: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let mut p = std::env::temp_dir();
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let seq = TEMP_SEQ.fetch_add(1, Ordering::SeqCst);
            p.push(format!(
                "wxlike-idem-{}-{}-{}-{}",
                std::process::id(),
                tag,
                seq,
                nanos
            ));
            std::fs::create_dir_all(&p).expect("创建临时测试目录");
            Self(p)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn read_disk(&self) -> Value {
            let raw = std::fs::read_to_string(self.0.join("send_dedupe.json"))
                .unwrap_or_else(|_| "{}".to_string());
            serde_json::from_str(&raw).expect("落盘 JSON 必须可解析")
        }
    }

    impl Drop for TempDedupeDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn send_dedupe_persists_across_restart_same_key_returns_first_msg_id() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let dir = TempDedupeDir::new("restart");
        let key = ("d-u1~u2".to_string(), "k-restart".to_string());
        let calls = Arc::new(AtomicUsize::new(0));

        let core1 = CoreState::new_with_dedupe_dir(dir.path()).unwrap();
        let first = core1
            .send_dedupe(Some(&key), {
                let calls = calls.clone();
                move || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(json!({ "msg_id": "m-1", "state": "SERVER_ACCEPTED" }))
                }
            })
            .unwrap();
        assert_eq!(first["msg_id"], json!("m-1"));
        drop(core1);

        // 磁盘记录字段齐全：conv_id/token/value/msg_id/state/时间戳。
        let disk = dir.read_disk();
        assert_eq!(disk["records"][0]["conv_id"], json!("d-u1~u2"));
        assert_eq!(disk["records"][0]["token"], json!("k-restart"));
        assert_eq!(disk["records"][0]["msg_id"], json!("m-1"));
        assert_eq!(disk["records"][0]["state"], json!("SERVER_ACCEPTED"));
        assert_eq!(disk["records"][0]["value"]["msg_id"], json!("m-1"));
        assert!(disk["records"][0]["at_ms"].as_u64().unwrap_or(0) > 0);

        // 模拟进程重启：同一路径用新 CoreState 重开。
        let core2 = CoreState::new_with_dedupe_dir(dir.path()).unwrap();
        let second = core2
            .send_dedupe(Some(&key), || panic!("重启后命中持久缓存，不得再次发送"))
            .unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "重启后同 key 只能发一次");
        assert_eq!(second, first, "重启后必须返回第一次的完整结果");
        assert_eq!(second["msg_id"], json!("m-1"));
    }

    #[test]
    fn send_dedupe_two_stores_same_key_only_one_send() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let dir = TempDedupeDir::new("two-proc");
        let key = ("d-c".to_string(), "k-cross".to_string());
        let calls = Arc::new(AtomicUsize::new(0));
        // 两个独立 store 实例指向同一目录，模拟同机两个进程。
        let core1 = Arc::new(CoreState::new_with_dedupe_dir(dir.path()).unwrap());
        let core2 = Arc::new(CoreState::new_with_dedupe_dir(dir.path()).unwrap());
        let barrier = Arc::new(std::sync::Barrier::new(2));

        let c1 = core1.clone();
        let calls1 = calls.clone();
        let k1 = key.clone();
        let b1 = barrier.clone();
        let h1 = std::thread::spawn(move || {
            b1.wait();
            c1.send_dedupe(Some(&k1), move || {
                calls1.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(200));
                Ok(json!({ "msg_id": "m-cross", "state": "SERVER_ACCEPTED" }))
            })
            .unwrap()
        });

        let c2 = core2.clone();
        let calls2 = calls.clone();
        let k2 = key.clone();
        let b2 = barrier.clone();
        let h2 = std::thread::spawn(move || {
            b2.wait();
            c2.send_dedupe(Some(&k2), move || {
                // 跨进程赢家不确定（谁先抢到 OS 锁），两个闭包返回同一规范结果；
                // calls 计数证明只有一个闭包真正执行。
                calls2.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(200));
                Ok(json!({ "msg_id": "m-cross", "state": "SERVER_ACCEPTED" }))
            })
            .unwrap()
        });

        let v1 = h1.join().unwrap();
        let v2 = h2.join().unwrap();
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "两个独立 store 实例（模拟两进程）同 key 只能真正发送一次"
        );
        assert_eq!(v1["msg_id"], json!("m-cross"), "获胜实例返回首次结果");
        assert_eq!(v2["msg_id"], json!("m-cross"), "等待实例必须读到同一条结果");
    }

    #[test]
    fn send_dedupe_os_lock_is_exclusive_across_instances() {
        let dir = TempDedupeDir::new("os-lock");
        let s1 = SendDedupeStore::new(dir.path()).unwrap();
        let s2 = SendDedupeStore::new(dir.path()).unwrap();
        let g1 = s1.try_lock().unwrap();
        assert!(
            s2.try_lock().is_err(),
            "同一锁文件被持有时，第二个实例必须拿不到跨进程锁"
        );
        drop(g1);
        assert!(
            s2.try_lock().is_ok(),
            "持有者释放后第二个实例应能获取锁（崩溃时由 OS 自动释放）"
        );
    }

    #[test]
    fn send_dedupe_fresh_marker_blocks_second_claim_until_complete() {
        let dir = TempDedupeDir::new("marker");
        let s1 = SendDedupeStore::new(dir.path()).unwrap();
        let s2 = SendDedupeStore::new(dir.path()).unwrap();
        let key = ("d-c".to_string(), "k-marker".to_string());

        assert!(matches!(s1.claim(&key, 1000).unwrap(), SendDedupeClaim::Leader));
        assert!(
            matches!(s2.claim(&key, 1000).unwrap(), SendDedupeClaim::InFlight),
            "新鲜 marker 存在时第二个实例必须等待，不得成为 Leader"
        );
        s1.complete(
            &key,
            &json!({ "msg_id": "m-marker", "state": "SERVER_ACCEPTED" }),
            1000,
        )
        .unwrap();
        match s2.claim(&key, 1001).unwrap() {
            SendDedupeClaim::Cached(v) => assert_eq!(v["msg_id"], json!("m-marker")),
            other => panic!("完成后第二个实例应命中 Cached，实际：{other:?}"),
        }
    }

    #[test]
    fn send_dedupe_expired_persisted_entry_allows_resend_after_restart() {
        let dir = TempDedupeDir::new("ttl-restart");
        let key = ("d-c".to_string(), "k-ttl-disk".to_string());

        let core1 = CoreState::new_with_dedupe_dir(dir.path()).unwrap();
        let first = core1
            .send_dedupe(Some(&key), || {
                Ok(json!({ "msg_id": "m-old", "state": "SERVER_ACCEPTED" }))
            })
            .unwrap();
        assert_eq!(first["msg_id"], json!("m-old"));
        drop(core1);

        // 把磁盘记录时间戳拨到 TTL（10min）之外，模拟重启后过期。
        let path = dir.path().join("send_dedupe.json");
        let mut disk: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        disk["records"][0]["at_ms"] = json!(0);
        std::fs::write(&path, serde_json::to_vec(&disk).unwrap()).unwrap();

        let core2 = CoreState::new_with_dedupe_dir(dir.path()).unwrap();
        let second = core2
            .send_dedupe(Some(&key), || {
                Ok(json!({ "msg_id": "m-new", "state": "SERVER_ACCEPTED" }))
            })
            .unwrap();
        assert_eq!(second["msg_id"], json!("m-new"), "重启后过期条目不得命中，必须允许重发");

        // 过期旧记录在 claim 时被清除，磁盘只留新结果。
        let disk2 = dir.read_disk();
        assert_eq!(disk2["records"].as_array().unwrap().len(), 1);
        assert_eq!(disk2["records"][0]["msg_id"], json!("m-new"));
    }

    #[test]
    fn send_dedupe_persisted_cap_evicts_oldest_on_disk() {
        let dir = TempDedupeDir::new("cap-disk");
        let store = SendDedupeStore::new(dir.path()).unwrap();
        for i in 0..SEND_DEDUPE_CAP {
            store
                .complete(
                    &("d-c".to_string(), format!("k-{i}")),
                    &json!({ "msg_id": format!("m-{i}"), "state": "SERVER_ACCEPTED" }),
                    1000 + i as u64,
                )
                .unwrap();
        }
        // 第 CAP+1 条：按 LRU 淘汰最旧的 k-0。
        store
            .complete(
                &("d-c".to_string(), "k-new".to_string()),
                &json!({ "msg_id": "m-new", "state": "SERVER_ACCEPTED" }),
                1000 + SEND_DEDUPE_CAP as u64,
            )
            .unwrap();

        let disk = dir.read_disk();
        let records = disk["records"].as_array().unwrap();
        assert_eq!(records.len(), SEND_DEDUPE_CAP, "磁盘条目数必须回到 CAP");
        assert!(
            !records.iter().any(|r| r["token"] == json!("k-0")),
            "最旧条目必须被淘汰"
        );
        assert!(
            records.iter().any(|r| r["token"] == json!("k-new")),
            "新写入条目必须保留"
        );
    }

    #[test]
    fn send_dedupe_persistent_concurrent_threads_merge() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let dir = TempDedupeDir::new("conc-persist");
        let core = Arc::new(CoreState::new_with_dedupe_dir(dir.path()).unwrap());
        let key = ("d-c".to_string(), "k-conc-disk".to_string());
        let calls = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(std::sync::Barrier::new(8));
        let mut handles = Vec::new();

        for _ in 0..8 {
            let core = core.clone();
            let calls = calls.clone();
            let key = key.clone();
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                core.send_dedupe(Some(&key), || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(120));
                    Ok(json!({ "msg_id": "m-conc-disk", "state": "SERVER_ACCEPTED" }))
                })
                .unwrap()
            }));
        }

        let results: Vec<Value> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "持久化模式并发同 key 仍只发一次");
        assert!(
            results.iter().all(|v| v["msg_id"] == json!("m-conc-disk")),
            "所有并发线程必须拿到同一次结果：{results:?}"
        );
    }

    #[test]
    fn send_dedupe_failure_and_unknown_shape_are_not_persisted() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = TempDedupeDir::new("no-cache-fail");
        let core = CoreState::new_with_dedupe_dir(dir.path()).unwrap();
        let key = ("d-c".to_string(), "k-err-disk".to_string());
        let attempts = AtomicUsize::new(0);

        let err = core.send_dedupe(Some(&key), || {
            attempts.fetch_add(1, Ordering::SeqCst);
            Err(BridgeError::Offline("模拟网络失败".into()))
        });
        assert!(err.is_err(), "首次失败必须如实返回错误");
        assert_eq!(
            dir.read_disk()["records"].as_array().map(|a| a.len()).unwrap_or(0),
            0,
            "Err 结果不得落盘"
        );

        // 未知响应形状（state 非 SERVER_ACCEPTED/LOCAL_QUEUED）同样 abort、不落盘。
        let key2 = ("d-c".to_string(), "k-weird".to_string());
        let weird = core
            .send_dedupe(Some(&key2), || {
                Ok(json!({ "msg_id": "m-weird", "state": "WHATEVER" }))
            })
            .unwrap();
        assert_eq!(weird["state"], json!("WHATEVER"));
        assert_eq!(
            dir.read_disk()["records"].as_array().map(|a| a.len()).unwrap_or(0),
            0,
            "未知形状不得缓存/落盘"
        );

        // 失败后重试成功：允许重发并落盘。
        let ok = core
            .send_dedupe(Some(&key), || {
                attempts.fetch_add(1, Ordering::SeqCst);
                Ok(json!({ "msg_id": "m-ok", "state": "SERVER_ACCEPTED" }))
            })
            .unwrap();
        assert_eq!(ok["msg_id"], json!("m-ok"));
        assert_eq!(attempts.load(Ordering::SeqCst), 2, "失败后必须允许重试");
        let disk = dir.read_disk();
        assert_eq!(disk["records"].as_array().unwrap().len(), 1);
        assert_eq!(disk["records"][0]["msg_id"], json!("m-ok"));
    }

    #[test]
    fn send_dedupe_stale_marker_is_claimed_after_lease() {
        let dir = TempDedupeDir::new("stale-marker");
        let store = SendDedupeStore::new(dir.path()).unwrap();
        let key = ("d-c".to_string(), "k-stale".to_string());

        assert!(matches!(store.claim(&key, 1000).unwrap(), SendDedupeClaim::Leader));

        // 模拟持有者崩溃：marker 时间戳拨到租约（120s）之外。
        let path = dir.path().join("send_dedupe.json");
        let mut disk: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        disk["markers"][0]["started_at_ms"] = json!(0);
        std::fs::write(&path, serde_json::to_vec(&disk).unwrap()).unwrap();

        // 新实例（新"进程"）应能接管过期 marker，而不是永久等待。
        let store2 = SendDedupeStore::new(dir.path()).unwrap();
        assert!(
            matches!(store2.claim(&key, 200_000).unwrap(), SendDedupeClaim::Leader),
            "超过租约的残留 marker 必须可被接管"
        );
    }

    // ---------------------------------------------------------------- 服务端幂等透传

    #[test]
    fn messaging_send_wire_body_carries_key_and_server_shape() {
        // 文本：kind/text/idempotency_key 齐备，键在 body（服务端不读头）。
        let text = messaging_send_wire_body("text", "你好", "", Some("k-text")).unwrap();
        assert_eq!(text["kind"], json!("text"));
        assert_eq!(text["text"], json!("你好"));
        assert_eq!(text["idempotency_key"], json!("k-text"));

        // 图片：kind=image + media_id，文本可空。
        let image = messaging_send_wire_body("image", "", "med-1", Some("k-img")).unwrap();
        assert_eq!(image["kind"], json!("image"));
        assert_eq!(image["media_id"], json!("med-1"));
        assert_eq!(image["idempotency_key"], json!("k-img"));

        // 无键 / 空白键：不插入该字段，绝不替调用方编键。
        let no_key = messaging_send_wire_body("text", "hi", "", None).unwrap();
        assert!(no_key.get("idempotency_key").is_none());
        let blank = messaging_send_wire_body("text", "hi", "", Some("   ")).unwrap();
        assert!(blank.get("idempotency_key").is_none());

        // 服务端 /send 只接受 text/image；file/voice/sticker 返回 None 走 QUIC。
        assert!(messaging_send_wire_body("file", "x", "", Some("k")).is_none());
        assert!(messaging_send_wire_body("voice", "x", "", Some("k")).is_none());
    }

    /// 真起一个回环 HTTP server（std::net，无外部依赖），验证 `send_message_http`
    /// 把 `idempotency_key` 放进 POST body、打到 `/api/conv/{conv}/send` 并带鉴权头。
    #[test]
    fn send_message_http_posts_idempotency_key_in_body() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;
        use std::time::Duration;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_server = stop.clone();
        let server = std::thread::spawn(move || {
            let mut recorded: Vec<(String, String)> = Vec::new();
            while !stop_server.load(Ordering::SeqCst) {
                let (mut stream, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(15));
                        continue;
                    }
                    Err(_) => break,
                };
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut header_end = None;
                while header_end.is_none() {
                    match stream.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&chunk[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                header_end = Some(pos + 4);
                            }
                        }
                        Err(_) => break,
                    }
                }
                let Some(he) = header_end else { continue };
                let head = String::from_utf8_lossy(&buf[..he]).to_string();
                // 头名大小写不敏感：ureq 3.x 实际发小写 `content-length`。
                let cl = head
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                while buf.len() < he + cl {
                    match stream.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        Err(_) => break,
                    }
                }
                let body = String::from_utf8_lossy(&buf[he..he + cl]).to_string();
                let request_line = head.lines().next().unwrap_or("").to_string();
                if request_line.contains("/send") {
                    recorded.push((head.clone(), body.clone()));
                    let resp = r#"{"msg_id":"0123456789abcdef0123456789abcdef","accepted":true}"#;
                    let _ = stream.write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            resp.len(),
                            resp
                        )
                        .as_bytes(),
                    );
                } else {
                    // 回显路径会调 GET /api/me；给一个最小身份。
                    let resp = r#"{"user_id":"u-1","name":"t"}"#;
                    let _ = stream.write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            resp.len(),
                            resp
                        )
                        .as_bytes(),
                    );
                }
                let _ = stream.flush();
            }
            recorded
        });

        let state = AppState::new(format!("http://{addr}"));
        state.set_auth_token("test-token");
        let wire =
            messaging_send_wire_body("text", "你好", "", Some("messaging.send:d-u1~u2:c1")).unwrap();
        let reply = state.send_message_http("d-u1~u2", vec![], &wire).unwrap();
        assert!(reply.is_some(), "2xx 必须返回 Some(reply)");

        stop.store(true, Ordering::SeqCst);
        let recorded = server.join().expect("fake server thread");
        assert_eq!(recorded.len(), 1, "应只发出一次 POST /send");
        let (head, body) = &recorded[0];
        assert!(
            head.starts_with("POST /api/conv/d-u1~u2/send"),
            "请求行/路径错误: {head}"
        );
        // HTTP 头名大小写不敏感；ureq 实际按小写 `authorization` 发出。
        let head_lc = head.to_lowercase();
        assert!(
            head_lc.contains("authorization: bearer test-token"),
            "必须带鉴权头: {head}"
        );
        let v: Value = serde_json::from_str(body).expect("wire body 是 JSON");
        assert_eq!(v["idempotency_key"], json!("messaging.send:d-u1~u2:c1"));
        assert_eq!(v["text"], json!("你好"));
        assert_eq!(v["kind"], json!("text"));
    }
}

