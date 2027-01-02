//! crash_recovery：由 g04.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

/// (a) 落盘阶段真的失败（磁盘报错，一条字节都没写进去）时：
/// 游标绝不能跑到字节前面，聊天记录游标一次都不许被交接，
/// 状态必须是可回滚的 `failed`；盘修好后重跑 = 续跑而不是重导。
#[tokio::test]
async fn disk_failure_while_landing_keeps_every_cursor_behind_the_bytes() {
    let source_dir = tempfile::tempdir().unwrap();
    let (backup_id, package, ids) = two_entry_package(source_dir.path()).await;

    let target_dir = tempfile::tempdir().unwrap();
    let chat = Arc::new(ChatFixture::new(Vec::new(), ChatImportReport::default()));
    let faults = Arc::new(Faults::default());
    // 第二条落盘时报错：第一条正常落盘，落盘半途断掉。
    faults.fail_at(2, false);
    let target = faulty_service_at(target_dir.path(), Arc::clone(&faults))
        .await
        .with_chat_port(chat.clone());

    let err = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap_err();
    assert!(
        matches!(err, MediaError::Io(_)),
        "磁盘故障必须如实报存储错误: {err:?}"
    );

    let after = scene(target_dir.path());
    assert_eq!(after.state, "failed", "落盘失败 = 可回滚的 failed");
    assert_eq!(after.blobs.len(), 1, "只落了 1 个 blob: {after:?}");
    // 核心不变式：imported=1 的条目，字节必须已经在盘上；反之亦然。
    let landed = after
        .cursors
        .iter()
        .filter(|(_, imported, _)| *imported == 1)
        .collect::<Vec<_>>();
    assert_eq!(landed.len(), 1, "恰好一条游标前进: {after:?}");
    for (_, imported, object_id) in &after.cursors {
        let present = after
            .blobs
            .iter()
            .any(|(path, _)| path.ends_with(object_id.as_str()));
        assert_eq!(
            *imported == 1,
            present,
            "游标(imported={imported}) 必须与盘上字节一致: {object_id}"
        );
        if *imported == 1 {
            assert!(target.authorize_read("u1", object_id).await.is_ok());
        } else {
            assert!(matches!(
                target.authorize_read("u1", object_id).await,
                Err(MediaError::NotFound)
            ));
        }
    }
    // 游标没走完 = 聊天真相一次都没交接（不许半途切游标）。
    assert_eq!(chat.calls(), 0, "落盘失败时聊天记录游标不得前进");
    assert_eq!(after.files, 1, "落了盘的条目才有文件行: {after:?}");

    // 磁盘修好 → 续跑：已游标条目 skip，未落盘条目补导，聊天只交接一次。
    faults.heal();
    let rerun = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap();
    assert_eq!(rerun.backup_id, backup_id);
    assert_eq!((rerun.skipped, rerun.imported), (1, 1));
    assert_eq!(rerun.state, "completed");
    assert_eq!(chat.calls(), 1);
    assert_eq!(chat.imported.lock().unwrap().len(), 2);
    let after = scene(target_dir.path());
    assert_eq!(after.blobs.len(), 2);
    assert!(after.cursors.iter().all(|(_, imported, _)| *imported == 1));
    for id in &ids {
        assert!(target.authorize_read("u1", id).await.is_ok());
    }
}

/// (b) 「落盘后、切游标前」断电那一格：字节已 rename 到位但回执丢了。
/// 游标必须仍是 0（账实不一致时以实为准，宁可重落），聊天真相不许交接；
/// 回滚必须把这份孤儿字节清掉，让现场逐项回到恢复前 —— 这才是「能回到恢复前」。
#[tokio::test]
async fn crash_after_publish_before_cursor_is_rerolled_back_to_the_pre_restore_scene() {
    let source_dir = tempfile::tempdir().unwrap();
    let (backup_id, package, ids) = two_entry_package(source_dir.path()).await;

    let target_dir = tempfile::tempdir().unwrap();
    let chat = Arc::new(ChatFixture::new(Vec::new(), ChatImportReport::default()));
    let faults = Arc::new(Faults::default());
    let target = faulty_service_at(target_dir.path(), Arc::clone(&faults))
        .await
        .with_chat_port(chat.clone());
    let before = scene(target_dir.path());
    assert!(before.blobs.is_empty() && before.objects == 0 && before.files == 0);

    // 第一条落盘：字节写完、rename 到位，然后断电（回执失败）。
    faults.fail_next_put(true);
    let err = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap_err();
    assert!(matches!(err, MediaError::Io(_)), "{err:?}");

    let crashed = scene(target_dir.path());
    assert_eq!(crashed.state, "failed");
    assert_eq!(crashed.blobs.len(), 1, "孤儿字节确实在盘上");
    assert!(
        crashed
            .cursors
            .iter()
            .all(|(_, imported, _)| *imported == 0),
        "落盘中途断电不得让任何游标前进: {crashed:?}"
    );
    assert_eq!(crashed.objects, 0, "元数据事务没跑: {crashed:?}");
    assert_eq!(crashed.files, 0);
    assert_eq!(chat.calls(), 0, "游标没落齐 = 聊天真相不许交接");

    let outcome = target
        .rollback_backup_import("u1", &backup_id)
        .await
        .unwrap();
    assert_eq!(outcome.state, "rolled_back");
    assert_eq!(outcome.reset_entries, 0, "没有游标可复位");
    assert_eq!(outcome.removed_objects, 1, "孤儿字节必须被回收");
    assert_eq!(outcome.kept_objects, 0);
    assert_eq!(outcome.removed_files, 0);

    // 逐项回到恢复前：字节、对象账、引用、文件行、游标全部复原。
    let after = scene(target_dir.path());
    assert_eq!(after.blobs, before.blobs, "回滚后盘上一字节不剩");
    assert_eq!(after.objects, before.objects);
    assert_eq!(after.live_refs, before.live_refs);
    assert_eq!(after.files, before.files);
    assert!(after.cursors.iter().all(|(_, imported, _)| *imported == 0));
    assert_eq!(after.state, "rolled_back");
    for id in &ids {
        assert!(matches!(
            target.authorize_read("u1", id).await,
            Err(MediaError::NotFound)
        ));
    }

    // 回滚不是终点：修好磁盘后必须能从零导入成功。
    faults.heal();
    let rerun = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap();
    assert_eq!(rerun.imported, 2, "回滚后重跑必须从零导入");
    assert_eq!(rerun.skipped, 0);
    assert_eq!(rerun.state, "completed");
    assert_eq!(chat.calls(), 1);
    let final_scene = scene(target_dir.path());
    assert_eq!(final_scene.blobs.len(), 2);
    assert_eq!(final_scene.files, 2);
    assert!(final_scene
        .cursors
        .iter()
        .all(|(_, imported, _)| *imported == 1));
    for id in &ids {
        assert!(target.authorize_read("u1", id).await.is_ok());
    }
}

/// 回滚不许误伤本地已有的同内容原件：崩溃残留的清扫只针对「账上无人引用」的
/// 地址，用户自己上传过的原件（有 `media_object` 行 + 引用 + 文件行）必须
/// 原样保留，即使它和孤儿字节同在一次失败的导入里。
#[tokio::test]
async fn rollback_of_a_crashed_landing_keeps_a_local_original_of_the_same_content() {
    let source_dir = tempfile::tempdir().unwrap();
    let source_chat = Arc::new(ChatFixture::new(Vec::new(), ChatImportReport::default()));
    let source = service_at(source_dir.path())
        .await
        .with_chat_port(source_chat);
    let shared = upload(
        &source,
        "u1",
        "shared.bin",
        "application/octet-stream",
        Purpose::File,
        b"content the target already owns",
    )
    .await;
    let unique = upload(
        &source,
        "u1",
        "unique.bin",
        "application/octet-stream",
        Purpose::File,
        b"content only this package carries",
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
    let faults = Arc::new(Faults::default());
    let target = faulty_service_at(target_dir.path(), Arc::clone(&faults))
        .await
        .with_chat_port(chat.clone());
    let local = upload(
        &target,
        "u1",
        "local.bin",
        "application/octet-stream",
        Purpose::File,
        b"content the target already owns",
    )
    .await;
    assert_eq!(local.object_id, shared.object_id);
    let objects = target_dir.path().join("objects");

    // dedup 命中不发 put_file，所以注入落在唯一内容那条上：字节到位、回执丢失。
    faults.fail_next_put(true);
    let err = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap_err();
    assert!(matches!(err, MediaError::Io(_)), "{err:?}");
    assert_eq!(chat.calls(), 0, "落盘没跑完就不许切聊天游标");

    let outcome = target
        .rollback_backup_import("u1", &summary.backup_id)
        .await
        .unwrap();
    assert_eq!(outcome.state, "rolled_back");
    assert_eq!(outcome.removed_objects, 1, "只该回收那份无人引用的孤儿字节");

    // 本地原件：字节、对象账、文件行、可读性全部完好。
    assert!(objects
        .join(&local.object_id[..2])
        .join(&local.object_id)
        .is_file());
    assert!(!objects
        .join(&unique.object_id[..2])
        .join(&unique.object_id)
        .is_file());
    assert!(target.authorize_read("u1", &local.object_id).await.is_ok());
    assert!(target
        .verify_object_digest(&local.object_id)
        .await
        .unwrap()
        .unwrap());
    let page = target
        .list_files("u1", FileListQuery::default())
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1, "本地文件行不能少，restore 行不能留");
    assert_eq!(page.items[0].file_id, local.file_id);
    let after = scene(target_dir.path());
    assert!(after.cursors.iter().all(|(_, imported, _)| *imported == 0));

    // 修好磁盘后重跑：唯一内容真落盘，同内容仍走 dedup。
    faults.heal();
    let rerun = target
        .import_backup("u1", "device-b", &package)
        .await
        .unwrap();
    assert_eq!(rerun.backup_id, summary.backup_id);
    assert_eq!(rerun.state, "completed");
    assert_eq!(rerun.imported + rerun.deduped, 2);
    assert_eq!(rerun.skipped, 0);
    assert!(objects
        .join(&unique.object_id[..2])
        .join(&unique.object_id)
        .is_file());
    assert_eq!(chat.calls(), 1);
}
