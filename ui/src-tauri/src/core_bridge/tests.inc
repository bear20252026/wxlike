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
    fn bridge_error_codes_are_explicit_variants() {
        // 错误码由 contracts/error-codes.json 生成的 code() match 保证；
        // 这里钉住核心路径的显式变体映射，禁止回退到 From<String> 子串猜测。
        assert_eq!(BridgeError::Unauth("x".into()).code(), "UNAUTHENTICATED");
        assert_eq!(BridgeError::Forbidden("x".into()).code(), "FORBIDDEN");
        assert_eq!(BridgeError::Validation("x".into()).code(), "VALIDATION");
        assert_eq!(BridgeError::NotImpl("x".into()).code(), "NOT_IMPLEMENTED");
        assert_eq!(
            BridgeError::Dependency("x".into()).code(),
            "DEPENDENCY_UNAVAILABLE"
        );
        assert_eq!(BridgeError::Other("x".into()).code(), "INTERNAL");
        assert_eq!(
            BridgeError::Domain {
                code: "TRANSLATION_TIMEOUT",
                message: "m".into(),
                retryable: true
            }
            .code(),
            "TRANSLATION_TIMEOUT"
        );
        assert!(!BridgeError::NotImpl("x".into()).retryable());
        assert!(BridgeError::Offline("x".into()).retryable());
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

    // ==================== r42/a1：群能力 + 桌面平台能力 ====================

    #[test]
    fn group_member_add_body_and_array_validation() {
        let body = group_member_add_body(&["u1".to_string(), "u2".to_string()]);
        assert_eq!(body["user_ids"], serde_json::json!(["u1", "u2"]));

        let ok = string_array_param(&serde_json::json!({"user_ids": ["a", " b "]}), "user_ids").unwrap();
        assert_eq!(ok, vec!["a", "b"]);

        assert!(string_array_param(&serde_json::json!({}), "user_ids").is_err());
        assert!(string_array_param(&serde_json::json!({"user_ids": "x"}), "user_ids").is_err());
        assert!(string_array_param(&serde_json::json!({"user_ids": [1]}), "user_ids").is_err());
        assert!(string_array_param(&serde_json::json!({"user_ids": [""]}), "user_ids").is_err());
    }

    #[test]
    fn group_member_remove_rejects_empty_ids_before_http() {
        // 失败路径：空 group_id / user_id 必须在发请求前被 VALIDATION 拦下。
        let err = param_path_id(&serde_json::json!({"group_id": "", "user_id": "u1"}), "group_id").unwrap_err();
        assert_eq!(err.code(), "VALIDATION");
        let err = param_path_id(&serde_json::json!({"group_id": "g1", "user_id": "bad/id"}), "user_id").unwrap_err();
        assert_eq!(err.code(), "VALIDATION");
    }

    #[test]
    fn group_settings_plan_routes_real_server_fields() {
        let params = serde_json::json!({
            "join_approval": true,
            "all_muted": false,
            "visibility": "private"
        });
        let writes = plan_group_settings_writes("g-1", &params).unwrap();
        assert_eq!(writes.len(), 3);
        assert_eq!(writes[0].field, "join_approval");
        assert_eq!(writes[0].path, "/api/groups/g-1/approval");
        assert_eq!(writes[0].body["on"], true);
        assert_eq!(writes[1].field, "all_muted");
        assert_eq!(writes[1].path, "/api/groups/g-1/mute-all");
        assert_eq!(writes[1].body["on"], false);
        assert_eq!(writes[2].field, "visibility");
        assert_eq!(writes[2].path, "/api/groups/g-1/visibility");
        assert_eq!(writes[2].body["visibility"], "private");
    }

    #[test]
    fn group_settings_plan_rejects_rename_and_bad_inputs() {
        // 群名服务端无 PUT 路由：明确 NOT_IMPLEMENTED，不打到 405 假装成功。
        let err = plan_group_settings_writes("g-1", &serde_json::json!({"name": "新群名"})).unwrap_err();
        assert_eq!(err.code(), "NOT_IMPLEMENTED");
        assert!(err.message().contains("群名称"));

        // 非法 visibility / 错误类型 / 空 patch 都是 VALIDATION。
        let err = plan_group_settings_writes("g-1", &serde_json::json!({"visibility": "weird"})).unwrap_err();
        assert_eq!(err.code(), "VALIDATION");
        let err = plan_group_settings_writes("g-1", &serde_json::json!({"join_approval": "yes"})).unwrap_err();
        assert_eq!(err.code(), "VALIDATION");
        let err = plan_group_settings_writes("g-1", &serde_json::json!({})).unwrap_err();
        assert_eq!(err.code(), "VALIDATION");
    }

    #[test]
    fn group_announcement_payload_handles_404_and_200() {
        let empty = group_announcement_payload("g-1", None);
        assert_eq!(empty["exists"], false);
        assert!(empty["text"].is_null());

        let full = group_announcement_payload(
            "g-1",
            Some(&serde_json::json!({"text": "公告", "media_id": "m1", "updated_at": 1792886400000i64})),
        );
        assert_eq!(full["exists"], true);
        assert_eq!(full["text"], "公告");
        assert_eq!(full["media_id"], "m1");
        assert_eq!(full["updated_at_ms"], "2026-10-25T00:00:00.000Z");
    }

    #[test]
    fn group_settings_get_payload_marks_unreadable_approval() {
        let info = serde_json::json!({
            "name": "群", "owner_uid": "o1", "my_role": "owner",
            "visibility": "public", "dissolved": false
        });
        let ann = group_announcement_payload("g-1", None);
        let payload = group_settings_get_payload("g-1", &info, Some(ann), Some(true));
        assert_eq!(payload["name"], "群");
        assert_eq!(payload["all_muted"], true);
        assert!(payload["join_approval"].is_null());
        assert_eq!(payload["join_approval_readable"], false);
        assert_eq!(payload["writable"]["name"], false);
        assert_eq!(payload["writable"]["announcement"], true);
        assert_eq!(payload["writable"]["remark"], true);
    }

    #[test]
    fn group_qr_get_returns_structured_not_implemented() {
        let err = group_qr_not_implemented();
        assert_eq!(err.code(), "NOT_IMPLEMENTED");
        assert!(err.message().contains("二维码"));
        assert!(err.message().contains("invites"));
    }

    #[test]
    fn group_remark_set_allows_empty_and_announcement_requires_text() {
        // 备注允许空串（清空）；公告 text 缺失必须 VALIDATION。
        let remark = opt_str(&serde_json::json!({"remark": ""}), "remark").unwrap();
        assert_eq!(remark, "");
        assert!(param_str(&serde_json::json!({}), "text").is_err());
        assert!(param_str(&serde_json::json!({"text": "  "}), "text").is_err());
    }

    #[test]
    fn storage_dir_size_and_cache_clear_keep_db() {
        let dir = TempDedupeDir::new("storage-cache");
        let data = dir.path();
        std::fs::create_dir_all(data.join("cache/sub")).unwrap();
        std::fs::write(data.join("cache/a.txt"), b"aaaa").unwrap(); // 4
        std::fs::write(data.join("cache/sub/b.bin"), b"bbbbbb").unwrap(); // 6
        std::fs::write(data.join("messages.db"), b"db").unwrap(); // 2，绝不能被清

        assert_eq!(dir_size_bytes(&data.join("cache")), 10);
        let (freed, cleared) = clear_cache_dir_contents(&data.join("cache"));
        assert_eq!(freed, 10);
        assert_eq!(cleared.len(), 2);
        assert!(data.join("cache").is_dir()); // 目录本身保留
        assert!(data.join("messages.db").exists()); // 消息库保留
        assert_eq!(dir_size_bytes(&data.join("cache")), 0);

        // 不存在的缓存目录：0 字节、空清单，不报错。
        let (freed2, cleared2) = clear_cache_dir_contents(&data.join("no-cache"));
        assert_eq!(freed2, 0);
        assert!(cleared2.is_empty());
    }

    #[test]
    fn storage_probe_writable_detects_temp_dir_and_missing() {
        let dir = TempDedupeDir::new("storage-probe");
        assert!(probe_dir_writable(dir.path()));
        assert!(!probe_dir_writable(&dir.path().join("does-not-exist")));
    }

    #[test]
    fn autostart_artifact_paths_and_mechanism_are_real() {
        let home = std::path::Path::new("/tmp/fake-home");
        assert_eq!(
            autostart_launch_agent_path(home),
            std::path::PathBuf::from("/tmp/fake-home/Library/LaunchAgents/com.wxlike.desktop.plist")
        );
        assert_eq!(
            autostart_windows_run_key(),
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"
        );
        let (mechanism, artifact) = autostart_mechanism_info();
        assert!(mechanism.contains("autostart"));
        assert!(!artifact.is_empty());
    }

    #[test]
    fn app_update_check_no_source_is_not_implemented() {
        let err = update_check_manifest_decision("1.0.0", None).unwrap_err();
        assert_eq!(err.code(), "NOT_IMPLEMENTED");
        assert!(err.message().contains("tauri-plugin-updater"));
        assert!(err.message().contains("发布源"));
    }

    #[test]
    fn app_update_check_manifest_compares_versions() {
        let newer = serde_json::json!({"latest": "2.0.0", "download_url": "https://example.com/wxlike-2.0.0.exe"});
        let available = update_check_manifest_decision("1.0.0", Some(&newer)).unwrap();
        assert_eq!(available["available"], true);
        assert_eq!(available["latest"], "2.0.0");
        assert_eq!(available["download_url"], "https://example.com/wxlike-2.0.0.exe");

        let same = serde_json::json!({"latest": "1.0.0", "download_url": "https://example.com/x"});
        let up_to_date = update_check_manifest_decision("1.0.0", Some(&same)).unwrap();
        assert_eq!(up_to_date["available"], false);
        assert_eq!(up_to_date["download_url"], "");

        let bad = serde_json::json!({"download_url": "https://example.com/x"});
        assert!(update_check_manifest_decision("1.0.0", Some(&bad)).is_err());
    }

    #[test]
    fn app_info_payload_uses_real_package_version_and_platform() {
        let info = app_info_payload();
        assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(info["platform"], std::env::consts::OS);
        assert_eq!(info["arch"], std::env::consts::ARCH);
        assert!(matches!(info["build_profile"].as_str(), Some("debug") | Some("release")));
    }

    #[test]
    fn not_implemented_error_uses_structured_code() {
        let err = BridgeError::NotImpl("缺依赖".into());
        assert_eq!(err.code(), "NOT_IMPLEMENTED");
        assert_eq!(err.message(), "缺依赖");
    }

    // ==================== P0：platform.file 句柄令牌 + 允许根白名单 ====================

    #[test]
    fn file_handle_error_maps_to_semantic_bridge_codes() {
        use crate::app_state::FileHandleError;
        assert_eq!(
            file_handle_err(FileHandleError::Permission("x".into())).code(),
            "FORBIDDEN"
        );
        assert_eq!(
            file_handle_err(FileHandleError::NotFound("x".into())).code(),
            "NOT_FOUND"
        );
        assert_eq!(
            file_handle_err(FileHandleError::Validation("x".into())).code(),
            "VALIDATION"
        );
        assert_eq!(
            file_handle_err(FileHandleError::Io("x".into())).code(),
            "IO_ERROR"
        );
    }

    #[test]
    fn io_errors_never_map_to_not_implemented() {
        let not_found = io_err_to_bridge(std::io::Error::new(std::io::ErrorKind::NotFound, "gone"));
        assert_eq!(not_found.code(), "NOT_FOUND");
        let denied = io_err_to_bridge(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ));
        assert_eq!(denied.code(), "FORBIDDEN");
        let other = io_err_to_bridge(std::io::Error::new(std::io::ErrorKind::Other, "boom"));
        assert_eq!(other.code(), "IO_ERROR");
        for code in [not_found.code(), denied.code(), other.code()] {
            assert_ne!(code, "NOT_IMPLEMENTED", "IO 错误禁止映射成 NotImpl");
        }
    }

    #[test]
    fn read_chunk_from_disk_roundtrips_base64_and_eof() {
        let dir = TempDedupeDir::new("file-chunk");
        let path = dir.path().join("data.bin");
        std::fs::write(&path, b"hello-file-handle").unwrap();

        let first = read_chunk_from_disk(&path, 0, 5).unwrap();
        assert_eq!(first["eof"], false);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(first["base64"].as_str().unwrap())
            .unwrap();
        assert_eq!(decoded, b"hello");

        let rest = read_chunk_from_disk(&path, 5, 1024).unwrap();
        assert_eq!(rest["eof"], true);
        let decoded_rest = base64::engine::general_purpose::STANDARD
            .decode(rest["base64"].as_str().unwrap())
            .unwrap();
        assert_eq!(decoded_rest, b"-file-handle");

        // offset 越界 → VALIDATION（不是 NotImpl）。
        let err = read_chunk_from_disk(&path, 999_999, 16).unwrap_err();
        assert_eq!(err.code(), "VALIDATION");
        // 不存在文件 → NOT_FOUND（不是 NotImpl）。
        let err = read_chunk_from_disk(&dir.path().join("missing.bin"), 0, 16).unwrap_err();
        assert_eq!(err.code(), "NOT_FOUND");
    }

    #[test]
    fn allowed_roots_always_include_temp_dir_in_mock_runtime() {
        let app = tauri::test::mock_app();
        let handle = app.handle().clone();
        let roots = platform_file_allowed_roots(&handle);
        assert!(
            roots.iter().any(|r| r == &std::env::temp_dir()),
            "系统临时目录必须是允许根之一：{roots:?}"
        );
    }

    // ---- Q-26：app.state panic 面收口到 bridge_state（缺失回 NOT_READY，不 abort）----

    #[derive(Default, Debug)]
    struct ProbeBridgeState;

    #[test]
    fn bridge_state_missing_returns_not_ready_instead_of_panic() {
        let app = tauri::test::mock_app();
        let handle = app.handle().clone();

        // 未注册 CoreState / AppState：访问器必须返回 Err(NOT_READY)，而不是 panic。
        // 不用 unwrap_err：State<CoreState> 未实现 Debug，改用 err() 取错误。
        let core_err = handle
            .bridge_state::<CoreState>()
            .err()
            .expect("CoreState 未注册时必须返回 Err(NOT_READY)");
        assert_eq!(core_err.code(), "NOT_READY");
        assert!(
            core_err.message().contains("CoreState"),
            "错误消息应带类型名便于定位：{}",
            core_err.message()
        );

        let app_err = handle
            .bridge_state::<crate::AppState>()
            .err()
            .expect("AppState 未注册时必须返回 Err(NOT_READY)");
        assert_eq!(app_err.code(), "NOT_READY");
        assert!(!app_err.retryable(), "状态未注册属装配问题，不应提示自动重试");
    }

    #[test]
    fn bridge_state_managed_returns_state() {
        let app = tauri::test::mock_app();
        let handle = app.handle().clone();
        app.manage(ProbeBridgeState::default());
        let state = handle.bridge_state::<ProbeBridgeState>();
        assert!(state.is_ok(), "已注册状态必须可取回：{state:?}");
    }

    #[test]
    fn core_subscribe_not_ready_envelope_shape() {
        // commands::core_subscribe（裸 Value 返回面）在状态缺失时经
        // bridge_error_to_value 构造错误信封；这里锁定信封形状：
        // NOT_READY / retryable=false / request_id 透传 / 消息带类型名，绝不 panic/abort。
        let err = BridgeError::NotReady("核心状态尚未就绪（CoreState 未注册）".into());
        let value = CoreReply::bridge_error_to_value(&err, "req-1");
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["code"], "NOT_READY");
        assert_eq!(value["error"]["retryable"], false);
        assert_eq!(value["error"]["request_id"], "req-1");
        assert!(
            value["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("CoreState"),
            "错误消息应带类型名便于定位：{value}"
        );
    }

    #[test]
    fn emit_core_missing_core_does_not_panic() {
        let app = tauri::test::mock_app();
        let handle = app.handle().clone();
        // fire-and-forget 事件出口在状态缺失时静默放弃本条事件，不得 abort。
        emit_core(&handle, "test.event", "agg-1", json!({ "x": 1 }));
    }

    #[test]
    fn platform_secret_get_missing_core_returns_not_ready() {
        let app = tauri::test::mock_app();
        let handle = app.handle().clone();
        // platform.inc 六个收口点之一：首行即访问器，缺失直接 NOT_READY，不触达 keyring。
        let err = platform_secret_get(&handle, "q26-probe-key").unwrap_err();
        assert_eq!(err.code(), "NOT_READY");
    }

    #[test]
    fn all_app_state_access_sites_go_through_bridge_state() {
        // 静态收口扫描：Q-26 清单里的五个文件不得再出现裸 app.state::<T>()，
        // 且每个文件都必须经 bridge_state 取状态（防回归，覆盖全部收口点）。
        let files = [
            include_str!("../commands.rs"),
            include_str!("platform.inc"),
            include_str!("identity.inc"),
            include_str!("server.inc"),
            include_str!("support_events.inc"),
        ];
        for src in files {
            assert!(
                !src.contains(".state::<"),
                "仍存在裸 app.state::<T>() 调用，必须收口到 bridge_state：\n{src}"
            );
            assert!(
                src.contains("bridge_state"),
                "该收口点文件必须使用 bridge_state：\n{src}"
            );
        }
    }
}

