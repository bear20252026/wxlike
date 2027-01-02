//! file_center：由 g04.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

#[tokio::test]
async fn file_center_projects_lists_and_pages() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    upload(&service, "u1", "b.txt", "text/plain", Purpose::File, b"b").await;
    upload(&service, "u1", "a.txt", "text/plain", Purpose::File, b"a").await;
    upload(&service, "u1", "c.txt", "text/plain", Purpose::File, b"c").await;
    let first = service
        .list_files(
            "u1",
            FileListQuery {
                sort: Some(FileSort::Name),
                limit: Some(2),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(first.items.len(), 2);
    assert_eq!(first.items[0].name, "a.txt");
    assert!(first.has_more);
    assert!(first.snapshot_version > 0);
    let second = service
        .list_files(
            "u1",
            FileListQuery {
                sort: Some(FileSort::Name),
                limit: Some(2),
                cursor: first.next_cursor,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].name, "c.txt");
    let images = service
        .list_files(
            "u1",
            FileListQuery {
                category: Some("image".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(images.items.is_empty());
}

#[tokio::test]
async fn file_center_does_not_leak_other_users_names() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    upload(
        &service,
        "u1",
        "private-doc.txt",
        "text/plain",
        Purpose::File,
        b"x",
    )
    .await;
    let page = service
        .list_files("u2", FileListQuery::default())
        .await
        .unwrap();
    assert!(page.items.iter().all(|item| item.name != "private-doc.txt"));
}

#[tokio::test]
async fn trash_keeps_history_refs_and_purge_collects() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    let done = upload(
        &service,
        "u1",
        "note.txt",
        "text/plain",
        Purpose::File,
        b"note",
    )
    .await;
    service
        .add_reference(
            "u1",
            &done.object_id,
            RefType::Message,
            "m-9",
            Audience::Conversation { id: "c1".into() },
            Purpose::Attachment,
        )
        .await
        .unwrap();
    service
        .rename_file("u1", &done.file_id, "renamed.txt")
        .await
        .unwrap();
    service
        .move_file("u1", &done.file_id, "2026/docs")
        .await
        .unwrap();
    service
        .trash_file("u1", &done.file_id)
        .await
        .unwrap();
    service.authorize_read("u2", &done.object_id).await.unwrap();
    assert!(service.open_object(&done.object_id).await.unwrap().is_some());
    service
        .restore_file("u1", &done.file_id)
        .await
        .unwrap();
    let page = service
        .list_files("u1", FileListQuery::default())
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    service
        .trash_file("u1", &done.file_id)
        .await
        .unwrap();
    service
        .purge_file("u1", &done.file_id)
        .await
        .unwrap();
    service.authorize_read("u2", &done.object_id).await.unwrap();
    service
        .remove_reference(&done.object_id, RefType::Message, "m-9")
        .await
        .unwrap();
    assert!(service.authorize_read("u2", &done.object_id).await.is_err());
    assert!(service.open_object(&done.object_id).await.unwrap().is_none());
}

#[tokio::test]
async fn reupload_revives_a_gc_deleted_object() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    let first = upload(
        &service,
        "u1",
        "revive.txt",
        "text/plain",
        Purpose::File,
        b"revive",
    )
    .await;
    service
        .trash_file("u1", &first.file_id)
        .await
        .unwrap();
    service
        .purge_file("u1", &first.file_id)
        .await
        .unwrap();
    let deleted = service.object(&first.object_id).await.unwrap();
    assert_eq!(deleted.status, "deleted");
    assert!(service.open_object(&first.object_id).await.unwrap().is_none());

    let second = upload(
        &service,
        "u1",
        "revive.txt",
        "text/plain",
        Purpose::File,
        b"revive",
    )
    .await;
    assert_eq!(second.object_id, first.object_id);
    assert!(
        second.newly_stored,
        "the deleted row must not count as a usable hit"
    );
    assert_eq!(service.object(&first.object_id).await.unwrap().status, "ready");
    assert!(service.open_object(&first.object_id).await.unwrap().is_some());
    service
        .authorize_read("u1", &first.object_id)
        .await
        .unwrap();
}

#[tokio::test]
async fn restore_refuses_an_object_marked_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("media.sqlite");
    let service = MediaService::open(
        MediaConfig::new(dir.path()),
        Some(db_path.to_str().unwrap()),
        Arc::new(Port::default()),
    )
    .await
    .unwrap();
    let done = upload(
        &service,
        "u1",
        "gone.txt",
        "text/plain",
        Purpose::File,
        b"gone",
    )
    .await;
    service
        .trash_file("u1", &done.file_id)
        .await
        .unwrap();
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute(
            "UPDATE media_object SET status = 'deleted', deleted_at = 1
             WHERE object_id = ?1",
            [done.object_id.as_str()],
        )
        .unwrap();
    }
    let error = service
        .restore_file("u1", &done.file_id)
        .await
        .unwrap_err();
    assert!(matches!(error, MediaError::Gone(_)), "{error:?}");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let trashed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM media_file
             WHERE file_id = ?1 AND trashed_at IS NOT NULL",
            [done.file_id.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(trashed, 1, "a refused restore must not untrash the row");
    let active_file_refs: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM media_ref
             WHERE object_id = ?1 AND ref_type = 'file' AND deleted_at IS NULL",
            [done.object_id.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        active_file_refs, 0,
        "no reference may point at a deleted object"
    );
}

#[tokio::test]
async fn upload_waits_for_gc_unlink_and_never_leaves_a_dangling_file() {
    let dir = tempfile::tempdir().unwrap();
    let objects = dir.path().join("objects");
    let db = dir.path().join("media.db");
    let entered = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let release = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let store = Arc::new(GcBlockStore {
        inner: LocalObjectStore::new(&objects).unwrap(),
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let service = Arc::new(
        MediaService::open(
            MediaConfig::new(&objects),
            Some(db.to_str().unwrap()),
            Arc::new(Port::default()),
        )
        .await
        .unwrap()
        .with_store(store),
    );
    // Stage the second upload while the object is still absent. If we started
    // it after GC marked the row deleted, `upload_start` would block on the
    // lifecycle guard itself and prove nothing about the completion path.
    let second = service
        .upload_start(
            "u1",
            UploadStart {
                purpose: Purpose::File,
                name: "race.txt".into(),
                size: 4,
                mime: "text/plain".into(),
                digest: ids::sha256_hex(b"race"),
                duration_ms: None,
                waveform: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(second.status, UploadStatus::Open);
    service
        .upload_chunk("u1", &second.upload_id, 0, b"race", None)
        .await
        .unwrap();
    let first = upload(
        &service,
        "u1",
        "race.txt",
        "text/plain",
        Purpose::File,
        b"race",
    )
    .await;
    service
        .trash_file("u1", &first.file_id)
        .await
        .unwrap();
    // GC 的物理 unlink 在 GcBlockStore::delete 里用条件变量阻塞等待；该阻塞点
    // 必须离开 runtime worker，放进独立 blocking 线程里驱动 async purge_file。
    let handle = tokio::runtime::Handle::current();
    let purge = tokio::task::spawn_blocking({
        let service = Arc::clone(&service);
        let file_id = first.file_id.clone();
        move || handle.block_on(async move { service.purge_file("u1", &file_id).await })
    });
    wait_for(&entered);

    let releaser = {
        let release = Arc::clone(&release);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            let (lock, cv) = &*release;
            *lock.lock().unwrap_or_else(|error| error.into_inner()) = true;
            cv.notify_all();
        })
    };
    let first_attempt = service
        .upload_complete("u1", &second.upload_id, Some(&ids::sha256_hex(b"race")))
        .await;
    releaser.join().unwrap();
    purge.await.unwrap().unwrap();
    let completed = match first_attempt {
        Ok(completed) => completed,
        Err(error) => {
            assert!(matches!(error, MediaError::Gone(_)), "{error:?}");
            service
                .upload_complete("u1", &second.upload_id, Some(&ids::sha256_hex(b"race")))
                .await
                .unwrap()
        }
    };
    assert_eq!(completed.object_id, first.object_id);
    assert_eq!(service.object(&first.object_id).await.unwrap().status, "ready");
    assert!(service.open_object(&first.object_id).await.unwrap().is_some());
    service
        .authorize_read("u1", &first.object_id)
        .await
        .unwrap();
    let page = service
        .list_files("u1", FileListQuery::default())
        .await
        .unwrap();
    assert_eq!(
        page.items.len(),
        1,
        "the revived upload must own exactly one file row"
    );
}
