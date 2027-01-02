//! import_rollback：由 g04.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

/// 导出计划必须与真实产品一致：同一查询序列、同一预算判定，外加
/// “ready 行背后字节还在”的完整性预检（#122 导出计划 + 完整性校验）。
#[tokio::test]
async fn export_plan_matches_the_package_and_flags_missing_blobs() {
    let dir = tempfile::tempdir().unwrap();
    let chat = Arc::new(ChatFixture::new(
        chat_messages(),
        ChatImportReport {
            imported: 2,
            conflicts: 0,
            preserved_local_seq: 0,
        },
    ));
    let service = service_at(dir.path()).await.with_chat_port(chat);
    let a = upload(
        &service,
        "u1",
        "a.bin",
        "application/octet-stream",
        Purpose::File,
        b"one",
    )
    .await;
    let b = upload(
        &service,
        "u1",
        "b.bin",
        "application/octet-stream",
        Purpose::File,
        b"two!",
    )
    .await;
    let plan = service
        .plan_backup_export("u1", "device-a", EncryptionMeta::plaintext())
        .await
        .unwrap();
    assert_eq!(plan.entries.len(), 2);
    assert!(plan.within_budget && plan.publishable);
    assert_eq!(plan.chat_messages, 2);
    assert_eq!(plan.payload_bytes, a.size + b.size);
    assert!(plan.entries.iter().all(|entry| entry.present));
    let summary = service
        .export_backup("u1", "device-a", EncryptionMeta::plaintext())
        .await
        .unwrap();
    assert_eq!(summary.total_bytes, plan.payload_bytes);
    assert_eq!(summary.entries as usize, plan.entries.len());
    let delta = (summary.package_bytes as i64 - plan.estimated_package_bytes as i64).abs();
    assert!(delta < 64, "计划估算与真实包尺寸必须接近: {delta}");

    // 完整性预检：盘上少字节，计划立刻判不可发布。
    std::fs::remove_file(dir.path().join(&a.object_id[..2]).join(&a.object_id)).unwrap();
    let plan = service
        .plan_backup_export("u1", "device-a", EncryptionMeta::plaintext())
        .await
        .unwrap();
    assert!(!plan.publishable);
    assert_eq!(plan.missing_objects, vec![a.object_id.clone()]);

    // 空库用户的计划是平凡可发布的空包。
    let empty = service
        .plan_backup_export("u9", "device-z", EncryptionMeta::plaintext())
        .await
        .unwrap();
    assert!(empty.entries.is_empty() && empty.publishable);
}

/// #122 恢复语义：先落盘（blob 内容校验 + fsync + 元数据同事务）再切游标
/// （G05 快照端口）。聊天交接开始后回滚必须拒绝（端口可能已写入引用）；
/// 端口恢复后重跑从交接点继续；completed 之后同样拒绝回滚。
#[tokio::test]
async fn failed_chat_import_is_not_rollbackable_and_resumes() {
    let source_dir = tempfile::tempdir().unwrap();
    let source_chat = Arc::new(ChatFixture::new(
        chat_messages(),
        ChatImportReport::default(),
    ));
    let source = service_at(source_dir.path()).await.with_chat_port(source_chat);
    let a = upload(
        &source,
        "u1",
        "a.bin",
        "application/octet-stream",
        Purpose::File,
        b"alpha bytes",
    )
    .await;
    let b = upload(
        &source,
        "u1",
        "b.bin",
        "application/octet-stream",
        Purpose::File,
        b"beta bytes!",
    )
    .await;
    let summary = source
        .export_backup("u1", "device-a", EncryptionMeta::plaintext())
        .await
        .unwrap();
    let package = source
        .backup_package("u1", &summary.backup_id)
        .await
        .unwrap();

    let target_dir = tempfile::tempdir().unwrap();
    let flaky = Arc::new(ChatFixture::new(Vec::new(), ChatImportReport::default()));
    flaky.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    let target = service_at(target_dir.path())
        .await
        .with_chat_port(flaky.clone());
    let err = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap_err();
    assert!(matches!(err, MediaError::Unsupported(_)));

    // 失败发生在“切游标”阶段：落盘半区已完整可读可下载。
    for id in [&a.object_id, &b.object_id] {
        let path = target_dir.path().join(&id[..2]).join(id);
        assert!(path.is_file(), "blob {id} 必须已落盘");
        assert!(target.authorize_read("u1", id).await.is_ok());
    }
    assert_eq!(
        target
            .list_files("u1", FileListQuery::default())
            .await
            .unwrap()
            .items
            .len(),
        2
    );

    // 聊天交接已经开始（chat_committing），回滚必须拒绝：端口可能已经/即将
    // 写入引用这些 blob 的消息。失败后的恢复路径是重试，不是回滚。
    let verified = target.verify_backup(&package).unwrap();
    let err = target
        .rollback_backup_import("u1", &verified.backup_id)
        .await
        .unwrap_err();
    assert!(matches!(err, MediaError::Conflict(_)), "{err:?}");
    for id in [&a.object_id, &b.object_id] {
        assert!(
            target_dir.path().join(&id[..2]).join(id).is_file(),
            "拒绝回滚后 blob {id} 必须原样保留"
        );
        assert!(target.authorize_read("u1", id).await.is_ok());
    }
    assert_eq!(
        target
            .list_files("u1", FileListQuery::default())
            .await
            .unwrap()
            .items
            .len(),
        2
    );

    // 端口恢复 → 重跑 = 从 chat 交接点继续；已落盘条目走 skipped，
    // 交给 G05 端口的消息必须保持包内原始 seq/message_id（不许本地重编号）。
    flaky.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    let rerun = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap();
    assert_eq!(rerun.imported, 0, "已落盘条目不应重复计数");
    assert_eq!(rerun.skipped, 2);
    {
        let handed_over = flaky.imported.lock().unwrap();
        assert_eq!(handed_over.len(), 2);
        assert_eq!(handed_over[0].seq, 41);
        assert_eq!(handed_over[1].message_id, "m-2");
    }
    assert_eq!(rerun.state, "completed");

    // completed 拒绝回滚；他人/未知 id 一律 404 形状，不泄存在性。
    let err = target
        .rollback_backup_import("u1", &rerun.backup_id)
        .await
        .unwrap_err();
    assert!(matches!(err, MediaError::Conflict(_)));
    for id in [&a.object_id, &b.object_id] {
        assert!(target_dir.path().join(&id[..2]).join(id).is_file());
    }
    assert!(matches!(
        target
            .rollback_backup_import("u9", &rerun.backup_id)
            .await
            .unwrap_err(),
        MediaError::NotFound
    ));
    assert!(matches!(
        target
            .rollback_backup_import("u1", "bk_nope")
            .await
            .unwrap_err(),
        MediaError::NotFound
    ));
    assert!(matches!(
        target
            .rollback_backup_import("u1", "")
            .await
            .unwrap_err(),
        MediaError::BadInput(_)
    ));
}

/// M-14：默认 NoChatSnapshot 不能把“包里有聊天记录”的导入静默当成成功。
#[tokio::test]
async fn import_with_chat_messages_requires_a_configured_chat_port() {
    let source_dir = tempfile::tempdir().unwrap();
    let source = service_at(source_dir.path())
        .await
        .with_chat_port(Arc::new(ChatFixture::new(
            chat_messages(),
            ChatImportReport::default(),
        )));
    let a = upload(
        &source,
        "u1",
        "a.bin",
        "application/octet-stream",
        Purpose::File,
        b"alpha bytes",
    )
    .await;
    let summary = source
        .export_backup("u1", "device-a", EncryptionMeta::plaintext())
        .await
        .unwrap();
    let package = source
        .backup_package("u1", &summary.backup_id)
        .await
        .unwrap();

    let target_dir = tempfile::tempdir().unwrap();
    let target = service_at(target_dir.path()).await; // 默认 NoChatSnapshot
    let err = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap_err();
    assert!(matches!(err, MediaError::Unsupported(_)), "{err:?}");
    assert!(
        !target_dir
            .path()
            .join(&a.object_id[..2])
            .join(&a.object_id)
            .exists(),
        "fail closed 必须发生在落盘之前"
    );
    assert!(target
        .list_files("u1", FileListQuery::default())
        .await
        .unwrap()
        .items
        .is_empty());
}

/// M-14：聊天交接（chat_committing）期间并发回滚必须被拒绝，blob 不能被删。
#[tokio::test]
async fn rollback_during_chat_handoff_is_refused() {
    let source_dir = tempfile::tempdir().unwrap();
    let source = service_at(source_dir.path())
        .await
        .with_chat_port(Arc::new(ChatFixture::new(
            chat_messages(),
            ChatImportReport::default(),
        )));
    let a = upload(
        &source,
        "u1",
        "a.bin",
        "application/octet-stream",
        Purpose::File,
        b"alpha bytes",
    )
    .await;
    let summary = source
        .export_backup("u1", "device-a", EncryptionMeta::plaintext())
        .await
        .unwrap();
    let package = source
        .backup_package("u1", &summary.backup_id)
        .await
        .unwrap();

    let target_dir = tempfile::tempdir().unwrap();
    let (chat, entered) = BlockingChat::new();
    let chat = Arc::new(chat);
    let target = Arc::new(
        service_at(target_dir.path())
            .await
            .with_chat_port(chat.clone()),
    );

    // import 在聊天交接端口上阻塞（条件变量等待）；该阻塞点离开 runtime worker，
    // 放进独立 blocking 线程里驱动 async import_backup，避免卡住 tokio worker。
    let handle = tokio::runtime::Handle::current();
    let import = tokio::task::spawn_blocking({
        let target = Arc::clone(&target);
        let package = package.clone();
        move || handle.block_on(async move { target.import_backup("u1", "device-b", &package).await })
    });
    entered
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("聊天端口应在 5 秒内进入 import");
    let err = target
        .rollback_backup_import("u1", &summary.backup_id)
        .await
        .unwrap_err();
    assert!(matches!(err, MediaError::Conflict(_)), "{err:?}");
    assert!(
        target_dir
            .path()
            .join(&a.object_id[..2])
            .join(&a.object_id)
            .is_file(),
        "交接期间回滚不许删 blob"
    );
    chat.release();
    let outcome = import.await.unwrap().unwrap();
    assert_eq!(outcome.state, "completed");
}

/// 去重内容在回滚时必须保留：目标机上本地原件先引用着同一内容地址，
/// 导入只该加 restore 引用；回滚撤掉 restore 的文件行/引用后，
/// 对象因仍有本地引用而保留（kept_objects），原件照常可下载。
#[tokio::test]
async fn rollback_keeps_content_the_local_library_still_needs() {
    let source_dir = tempfile::tempdir().unwrap();
    let (backup_id, package, ids) = two_entry_package(source_dir.path()).await;

    let target_dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default());
    let target = faulty_service_at(target_dir.path(), Arc::clone(&faults))
        .await
        .with_chat_port(Arc::new(ChatFixture::new(Vec::new(), ChatImportReport::default())));

    // 目标机先有第一条内容的本地原件（dedup 命中）；本地这次上传占掉 put #1，
    // 导入时第一条不再写盘，第二条 put #2 失败 → 状态 failed，可回滚。
    let local = upload(
        &target,
        "u1",
        "local-copy.bin",
        "application/octet-stream",
        Purpose::File,
        b"the first payload lands",
    )
    .await;
    assert_eq!(local.object_id, ids[0]);
    faults.fail_at(2, false);
    assert!(target
        .import_backup("u1", "device-b", &package)
        .await
        .is_err());
    faults.heal();

    let outcome = target
        .rollback_backup_import("u1", &backup_id)
        .await
        .unwrap();
    assert_eq!(outcome.reset_entries, 1);
    assert_eq!(outcome.removed_objects, 0);
    assert_eq!(outcome.kept_objects, 1);
    assert_eq!(outcome.removed_files, 1);
    // 本地原件完好，restore 的文件行已消失（列表回到 1 条）。
    let page = target
        .list_files("u1", FileListQuery::default())
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].file_id, local.file_id);
    assert!(target.authorize_read("u1", &ids[0]).await.is_ok());
    assert!(target
        .verify_object_digest(&ids[0])
        .await
        .unwrap()
        .unwrap());
}

/// 并发：同一备份包同时被两个导入者落地、又赶上第三个线程申请回滚时，
/// 状态机守卫必须保证账实一致——要么 completed（引用双份齐全），要么被
/// 回滚守卫挡住报错，绝不允许半套 restore 引用存活、也绝不双删对象。
#[tokio::test]
async fn concurrent_imports_of_one_package_converge() {
    let source_dir = tempfile::tempdir().unwrap();
    let source_chat = Arc::new(ChatFixture::new(Vec::new(), ChatImportReport::default()));
    let source = service_at(source_dir.path()).await.with_chat_port(source_chat);
    upload(
        &source,
        "u1",
        "p.bin",
        "application/octet-stream",
        Purpose::File,
        b"parallel one",
    )
    .await;
    upload(
        &source,
        "u1",
        "q.bin",
        "application/octet-stream",
        Purpose::File,
        b"parallel two",
    )
    .await;
    let summary = source
        .export_backup("u1", "device-a", EncryptionMeta::plaintext())
        .await
        .unwrap();
    let package = source
        .backup_package("u1", &summary.backup_id)
        .await
        .unwrap();

    let target_dir = tempfile::tempdir().unwrap();
    let chat = Arc::new(ChatFixture::new(Vec::new(), ChatImportReport::default()));
    let target = Arc::new(
        service_at(target_dir.path())
            .await
            .with_chat_port(chat),
    );
    let package = Arc::new(package);
    // 并发导入/回滚都放进独立 blocking 线程驱动 async 任务，交错语义与原
    // scope.spawn 一致；不在 runtime worker 上跑可能阻塞的 DB 编排。
    let rt_handle = tokio::runtime::Handle::current();
    let rollback = {
        let target = Arc::clone(&target);
        let backup_id = summary.backup_id.clone();
        let rt = rt_handle.clone();
        tokio::task::spawn_blocking(move || {
            rt.block_on(async move {
                target
                    .rollback_backup_import("u1", &backup_id)
                    .await
                    .map(|outcome| outcome.state)
            })
        })
    };
    let mut handles = Vec::new();
    for _ in 0..2 {
        let target = Arc::clone(&target);
        let package = Arc::clone(&package);
        let rt = rt_handle.clone();
        handles.push(tokio::task::spawn_blocking(move || {
            rt.block_on(async move { target.import_backup("u1", "device-b", &package).await })
        }));
    }
    let mut imports = Vec::with_capacity(handles.len());
    for handle in handles {
        imports.push(handle.await);
    }
    let rollback = rollback.await;
    for outcome in imports.iter().filter_map(|res| res.as_ref().ok()) {
        match outcome {
            Ok(ok) => assert_eq!(ok.state, "completed"),
            Err(err) => assert!(
                matches!(err, MediaError::Conflict(_)),
                "并发只允许状态冲突类失败: {err:?}"
            ),
        }
    }
    if let Some(state) = rollback.as_ref().ok().and_then(|res| res.as_ref().ok()) {
        assert_eq!(state, "rolled_back");
    } else if let Some(err) = rollback.as_ref().ok().and_then(|res| res.as_ref().err()) {
        assert!(
            matches!(err, MediaError::Conflict(_) | MediaError::NotFound),
            "抢不到窗口的回滚必须干脆拒绝: {err:?}"
        );
    }
    // 不论交错顺序如何，收尾必须是完整一致的状态：把回滚后的局面重导一遍，
    // 第三次顺序导入总能得到 2 个可下载对象、2 条文件行。
    let final_outcome = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap();
    assert_eq!(final_outcome.state, "completed");
    let page = target
        .list_files("u1", FileListQuery::default())
        .await
        .unwrap();
    assert_eq!(page.items.len(), 2, "restore 文件行不许双份也不许残缺");
    let ids: Vec<&str> = page
        .items
        .iter()
        .map(|item| item.object_id.as_str())
        .collect();
    assert_eq!(
        ids.len(),
        page.items
            .iter()
            .map(|i| &i.object_id)
            .collect::<std::collections::HashSet<_>>()
            .len()
    );
    for item in &page.items {
        assert!(target.authorize_read("u1", &item.object_id).await.is_ok());
    }
}

/// 跨用户状态机回退防护：外来用户即使持有同一备份包，也不能把属主已完成的
/// 导入记录重置回 `importing`。属主闸门必须在任何 `state` 写回之前拒绝，且
/// 拒绝后属主侧终态不变（completed 仍拒绝回滚）。同属主的幂等重导/崩溃恢复
/// （failed/rolled_back/chat_committing 续跑）由其它用例覆盖，不在此禁止。
#[tokio::test]
async fn foreign_user_cannot_reset_another_users_backup_import_state() {
    let source_dir = tempfile::tempdir().unwrap();
    let source = service_at(source_dir.path()).await;
    upload(
        &source,
        "u1",
        "a.bin",
        "application/octet-stream",
        Purpose::File,
        b"alpha bytes",
    )
    .await;
    let summary = source
        .export_backup("u1", "device-a", EncryptionMeta::plaintext())
        .await
        .unwrap();
    let package = source
        .backup_package("u1", &summary.backup_id)
        .await
        .unwrap();

    let target_dir = tempfile::tempdir().unwrap();
    let target = service_at(target_dir.path()).await;
    let first = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap();
    assert_eq!(first.state, "completed");

    // u2 持同一备份包重复导入：必须在写 state 前被属主闸门拒绝。
    let err = target
        .import_backup("u2", "device-c", &package)
        .await
        .unwrap_err();
    assert!(
        matches!(err, MediaError::Forbidden),
        "外来用户导入他人备份必须 Forbidden: {err:?}"
    );

    // 状态未被打回 importing：completed 终态仍拒绝回滚（Conflict）。若 u2 成功
    // 把状态重置为 importing，u1 的回滚会进入执行路径而不是在终态闸门处 Conflict。
    let rollback_err = target
        .rollback_backup_import("u1", &summary.backup_id)
        .await
        .unwrap_err();
    assert!(
        matches!(rollback_err, MediaError::Conflict(_)),
        "completed 备份必须保持终态并拒绝回滚: {rollback_err:?}"
    );
}
