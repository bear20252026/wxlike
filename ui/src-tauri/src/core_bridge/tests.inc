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
}

