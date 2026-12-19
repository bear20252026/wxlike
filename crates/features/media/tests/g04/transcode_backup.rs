//! transcode_backup：由 g04.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

#[test]
fn transcode_jobs_are_idempotent_and_publish_derived_objects() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).with_runner(Arc::new(FixtureRunner::new(fixture_probe())));
    let done = upload(
        &service,
        "u1",
        "clip.png",
        "image/png",
        Purpose::Video,
        &png_bytes(),
    );
    let first = service
        .submit_job("u1", &done.object_id, Preset::Thumbnail)
        .unwrap();
    let again = service
        .submit_job("u1", &done.object_id, Preset::Thumbnail)
        .unwrap();
    assert_eq!(first.job_id, again.job_id);
    assert_eq!(service.run_due_jobs(10).unwrap(), 1);
    let view = service.job_status("u1", &first.job_id).unwrap();
    assert_eq!(view.state, JobState::Succeeded);
    assert_eq!(view.progress, 100);
    assert_eq!(view.outputs.len(), 1);
    let artifact = &view.outputs[0];
    assert_eq!(artifact.kind, "thumbnail");
    assert!(service.authorize_read("u1", &artifact.object_id).is_ok());
    assert_eq!(service.run_due_jobs(10).unwrap(), 0);
    assert!(service.job_status("u2", &first.job_id).is_err());
}

#[test]
fn budget_failures_are_terminal_and_cancellation_sticks() {
    let dir = tempfile::tempdir().unwrap();
    let mut probe = fixture_probe();
    probe.duration_ms = processing::MAX_DURATION_MS + 1;
    let service = service_at(dir.path()).with_runner(Arc::new(FixtureRunner::new(probe)));
    let done = upload(
        &service,
        "u1",
        "long.png",
        "image/png",
        Purpose::Video,
        &png_bytes(),
    );
    let job = service
        .submit_job("u1", &done.object_id, Preset::Thumbnail)
        .unwrap();
    service.run_due_jobs(10).unwrap();
    let failed = service.job_status("u1", &job.job_id).unwrap();
    assert_eq!(failed.state, JobState::Failed);
    assert_eq!(failed.attempts, 1);
    assert_eq!(service.run_due_jobs(10).unwrap(), 0);

    let canceled = service
        .submit_job("u1", &done.object_id, Preset::Playback720)
        .unwrap();
    let canceled = service.cancel_job("u1", &canceled.job_id).unwrap();
    assert_eq!(canceled.state, JobState::Canceled);
    assert_eq!(service.run_due_jobs(10).unwrap(), 0);
}

#[test]
fn backup_includes_a_second_owners_logical_file_for_the_same_blob() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path());
    let shared = b"same bytes for two owners";

    let alice = upload(
        &service,
        "alice",
        "a.txt",
        "text/plain",
        Purpose::File,
        shared,
    );
    // Bob 上传同样的字节：content-addressed object 已存在，owner 仍是 alice，
    // 但 bob 会拿到自己的 media_file。
    let bob = upload(
        &service,
        "bob",
        "b.txt",
        "text/plain",
        Purpose::File,
        shared,
    );
    assert_eq!(alice.object_id, bob.object_id, "同一份内容同一个物理对象");

    let alice_plan = service
        .plan_backup_export("alice", "device-a", EncryptionMeta::plaintext())
        .unwrap();
    let bob_plan = service
        .plan_backup_export("bob", "device-b", EncryptionMeta::plaintext())
        .unwrap();
    assert_eq!(alice_plan.entries.len(), 1);
    assert_eq!(
        bob_plan.entries.len(),
        1,
        "bob 的逻辑文件必须进备份，不能因为 object.owner=alice 被漏掉"
    );
    assert_eq!(bob_plan.entries[0].object_id, bob.object_id);
    assert_eq!(bob_plan.entries[0].name, "b.txt");
    assert_eq!(
        bob_plan.payload_bytes,
        shared.len() as u64,
        "物理 blob 只算一次"
    );

    let bob_summary = service
        .export_backup("bob", "device-b", EncryptionMeta::plaintext())
        .unwrap();
    assert_eq!(bob_summary.entries, 1);
    let package = service
        .backup_package("bob", &bob_summary.backup_id)
        .unwrap();
    let target_dir = tempfile::tempdir().unwrap();
    let target = service_at(target_dir.path());
    let outcome = target.import_backup("bob", "device-c", &package).unwrap();
    assert_eq!(outcome.imported, 1);
    assert_eq!(
        target
            .authorize_read("bob", &bob.object_id)
            .unwrap()
            .object
            .object_id,
        bob.object_id
    );
}

#[test]
fn client_side_encryption_is_rejected_when_payload_is_plaintext() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path());
    upload(
        &service,
        "u1",
        "a.txt",
        "text/plain",
        Purpose::File,
        b"data",
    );
    let err = service
        .plan_backup_export("u1", "device-a", EncryptionMeta::client_side("kms-1"))
        .unwrap_err();
    assert!(matches!(err, MediaError::Unsupported(_)), "{err:?}");
    let err = service
        .export_backup("u1", "device-a", EncryptionMeta::client_side("kms-1"))
        .unwrap_err();
    assert!(matches!(err, MediaError::Unsupported(_)), "{err:?}");
}

#[test]
fn backup_roundtrip_preserves_ids_and_rejects_tampering() {
    let source_dir = tempfile::tempdir().unwrap();
    let chat = Arc::new(ChatFixture::new(
        chat_messages(),
        ChatImportReport {
            imported: 2,
            conflicts: 1,
            preserved_local_seq: 1,
        },
    ));
    let keys = Arc::new(KeyFixture {
        seen: Mutex::new(Vec::new()),
    });
    let source = service_at(source_dir.path())
        .with_chat_port(chat.clone())
        .with_key_port(keys.clone());
    let first = upload(
        &source,
        "u1",
        "a.png",
        "image/png",
        Purpose::File,
        &png_bytes(),
    );
    upload(
        &source,
        "u1",
        "b.txt",
        "text/plain",
        Purpose::File,
        b"backup me",
    );
    let summary = source
        .export_backup("u1", "device-a", EncryptionMeta::plaintext())
        .unwrap();
    assert_eq!(summary.entries, 2);
    let package = source.backup_package("u1", &summary.backup_id).unwrap();
    let verified = source.verify_backup(&package).unwrap();
    assert_eq!(verified.entries, 2);
    // 明文包没有 escrow key，恢复密钥必须明确拒绝。
    assert!(source
        .restore_backup_keys("u1", &summary.backup_id, &package)
        .is_err());
    assert!(keys.seen.lock().unwrap().is_empty());

    let target_dir = tempfile::tempdir().unwrap();
    let target = service_at(target_dir.path()).with_chat_port(chat.clone());
    let outcome = target.import_backup("u1", "device-b", &package).unwrap();
    assert_eq!(outcome.imported, 2);
    assert_eq!(outcome.state, "completed");
    assert_eq!(outcome.chat_imported, 2);
    assert_eq!(outcome.chat_conflicts, 1);
    let imported = chat.imported.lock().unwrap().clone();
    assert_eq!(imported[0].seq, 41);
    assert_eq!(imported[1].message_id, "m-2");
    let restored = target.authorize_read("u1", &first.object_id).unwrap();
    assert_eq!(restored.object.object_id, first.object_id);
    let page = target.list_files("u1", FileListQuery::default()).unwrap();
    assert_eq!(page.items.len(), 2);
    let rerun = target.import_backup("u1", "device-b", &package).unwrap();
    assert_eq!(rerun.skipped, 2);
    assert_eq!(rerun.imported, 0);

    let corrupt = target_dir.path().join("corrupt.wxbk");
    let mut bytes = std::fs::read(&package).unwrap();
    let middle = bytes.len() - 40;
    bytes[middle] ^= 0xFF;
    std::fs::write(&corrupt, bytes).unwrap();
    assert!(target
        .verify_backup(&corrupt)
        .is_err_and(|err| matches!(err, MediaError::Tampered(_))));

    // H-17：14 字节的包声明 4 GiB manifest。校验 remaining 后必须在分配前失败，
    // 不能先 vec![0; 4GiB] 再发现读不满。
    let huge_manifest = target_dir.path().join("huge-manifest.wxbk");
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"WXBK");
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    std::fs::write(&huge_manifest, bytes).unwrap();
    let err = target.verify_backup(&huge_manifest).unwrap_err();
    match err {
        MediaError::Tampered(msg) => assert!(msg.contains("manifest"), "{msg}"),
        other => panic!("must fail before allocation: {other:?}"),
    }
}

#[test]
fn cache_plan_protects_unique_objects_and_keeps_history_downloadable() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path());
    let done = upload(
        &service,
        "u1",
        "keep.txt",
        "text/plain",
        Purpose::File,
        b"keep",
    );
    let cache_dir = dir.path().join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    std::fs::write(cache_dir.join("download-1"), b"cached bytes").unwrap();
    let plan = service
        .plan_cache(
            "u1",
            0,
            vec![
                backup::CacheCandidate {
                    key: "download-1".into(),
                    object_id: Some(done.object_id.clone()),
                    bytes: 12,
                    kind: backup::CacheKind::Downloaded,
                },
                backup::CacheCandidate {
                    key: "unsent-unique".into(),
                    object_id: None,
                    bytes: 999,
                    kind: backup::CacheKind::Unknown,
                },
            ],
        )
        .unwrap();
    assert_eq!(plan.protected.len(), 1);
    assert_eq!(plan.protected[0].key, "unsent-unique");
    assert!(plan.entries.iter().any(|entry| entry.recoverable));
    let freed = service.execute_cache_plan("u1", &plan).unwrap();
    assert!(freed > 0);
    assert!(!cache_dir.join("download-1").exists());
    assert!(service.authorize_read("u1", &done.object_id).is_ok());
    assert!(service
        .verify_object_digest(&done.object_id)
        .unwrap()
        .unwrap());
}

#[test]
fn cache_execute_rejects_foreign_and_unbacked_entries() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path());
    let done = upload(
        &service,
        "u1",
        "secret.txt",
        "text/plain",
        Purpose::File,
        b"secret-bytes",
    );
    let cache_dir = dir.path().join("cache");
    std::fs::create_dir_all(&cache_dir).unwrap();
    let victim = cache_dir.join("download-secret");
    std::fs::write(&victim, b"cached").unwrap();

    let forged_entry = |recoverable: bool, object_id: Option<String>| backup::CacheEntry {
        key: "download-secret".into(),
        object_id,
        bytes: 12,
        kind: backup::CacheKind::Downloaded,
        recoverable,
        reason: "forged".into(),
    };
    let forged_plan = |entries: Vec<backup::CacheEntry>| backup::CachePlan {
        budget_bytes: 0,
        total_bytes: 12,
        reclaim_bytes: 12,
        can_meet_budget: true,
        entries,
        protected: vec![],
    };

    // 1) 外人 u2 伪造 recoverable 计划、指向 u1 的对象：执行端必须拒绝删除。
    let foreign = forged_plan(vec![forged_entry(true, Some(done.object_id.clone()))]);
    let freed = service.execute_cache_plan("u2", &foreign).unwrap();
    assert_eq!(freed, 0, "外人不得删除他人对象背书的缓存");
    assert!(victim.exists(), "他人缓存文件必须保留");

    // 2) 无 object_id 背书的条目，即使 recoverable=true 也不得按客户端 key 删。
    let unbacked = forged_plan(vec![forged_entry(true, None)]);
    let freed = service.execute_cache_plan("u1", &unbacked).unwrap();
    assert_eq!(freed, 0, "无服务端对象背书的缓存不得删除");
    assert!(victim.exists(), "无背书缓存文件必须保留");

    // 3) 属主 u1 经 plan_cache 正规产出的计划仍可删除（正例不被误伤）。
    let ok_plan = service
        .plan_cache(
            "u1",
            0,
            vec![backup::CacheCandidate {
                key: "download-secret".into(),
                object_id: Some(done.object_id.clone()),
                bytes: 12,
                kind: backup::CacheKind::Downloaded,
            }],
        )
        .unwrap();
    let freed = service.execute_cache_plan("u1", &ok_plan).unwrap();
    assert!(freed > 0, "属主合法回收应成功");
    assert!(!victim.exists());
}

#[test]
fn platform_fixture_is_shared_across_bridges() {
    let fixture = r#"{"request_id":"r1","user_gesture":true,"capability":"save_download",
        "suggested_name":"report.pdf","bytes":10}"#;
    let request: PlatformRequest = serde_json::from_str(fixture).unwrap();
    let broker = PlatformBroker::new();
    let web = broker.authorize(PlatformKind::Web, "u1", &request).unwrap();
    assert!(matches!(
        web,
        PlatformResult::Saved {
            destination: SaveDestination::BrowserDownload { .. }
        }
    ));
    let desktop = broker
        .authorize(PlatformKind::Desktop, "u1", &request)
        .unwrap();
    assert!(matches!(
        desktop,
        PlatformResult::Saved {
            destination: SaveDestination::Dialog { .. }
        }
    ));
    let silent = PlatformRequest {
        user_gesture: false,
        ..request
    };
    assert!(matches!(
        broker.authorize(PlatformKind::Web, "u1", &silent).unwrap(),
        PlatformResult::PermissionDenied { .. }
    ));
    assert!(broker
        .authorize(
            PlatformKind::Web,
            "u1",
            &PlatformRequest {
                request_id: "r2".into(),
                user_gesture: true,
                kind: platform::PlatformRequestKind::SaveDownload {
                    suggested_name: "../escape.pdf".into(),
                    bytes: 1,
                },
            }
        )
        .is_err());
}

#[test]
fn session_ttl_expiry_closes_the_upload() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = MediaConfig::new(dir.path());
    config.session_ttl_ms = -1;
    let service = MediaService::open(config, None, Arc::new(Port::default())).unwrap();
    let start = service
        .upload_start(
            "u1",
            UploadStart {
                purpose: Purpose::File,
                name: "late.bin".into(),
                size: 4,
                mime: "application/octet-stream".into(),
                digest: String::new(),
                duration_ms: None,
                waveform: None,
            },
        )
        .unwrap();
    std::thread::sleep(Duration::from_millis(2));
    let status = service.upload_status("u1", &start.upload_id).unwrap();
    assert_eq!(status.status, UploadStatus::Expired);
    assert!(service
        .upload_chunk("u1", &start.upload_id, 0, b"data", None)
        .is_err());
}

/// 挂载路由（#295）之后，"提交转码"必须真的有人在执行——这条测的就是执行者。
///
/// 为什么单独一条：`run_due_jobs` 此前的调用方**只有测试**，所以"作业会做完"
/// 一直是靠测试自己调用它来成立的，运行中的进程里没人调。这条改成
/// "提交 → 交给 worker → 不主动调 run_due_jobs"，把它和上面那些用例区分开。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submitted_jobs_finish_without_the_test_calling_run_due_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let service =
        Arc::new(service_at(dir.path()).with_runner(Arc::new(FixtureRunner::new(fixture_probe()))));
    let done = upload(
        &service,
        "u1",
        "clip.png",
        "image/png",
        Purpose::Video,
        &png_bytes(),
    );
    let job = service
        .submit_job("u1", &done.object_id, Preset::Thumbnail)
        .unwrap();
    assert_eq!(
        service.job_status("u1", &job.job_id).unwrap().state,
        JobState::Pending,
        "提交后只入队，不该有东西替测试执行它"
    );

    let worker = Arc::clone(&service).spawn_job_worker(Duration::from_millis(5), 4);
    // 有界轮询而不是"睡一个够长的时间"：轮询次数用完仍不是 Succeeded 就红，
    // 不会因为 CI 慢就假失败，也不会因为本机快就假通过。
    let mut final_state = service.job_status("u1", &job.job_id).unwrap().state;
    for _ in 0..400 {
        let state = service.job_status("u1", &job.job_id).unwrap().state;
        if state == JobState::Succeeded {
            final_state = state;
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    worker.abort();
    assert_eq!(
        final_state,
        JobState::Succeeded,
        "worker 起了就必须把作业做完；没做完说明循环没跑或跑在错的地方"
    );
    assert_eq!(service.job_status("u1", &job.job_id).unwrap().progress, 100);
}
