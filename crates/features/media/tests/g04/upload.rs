//! upload：由 g04.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

#[tokio::test]
async fn upload_is_resumable_and_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let service = chunked_service(dir.path(), 4).await;
    let start = service
        .upload_start(
            "u1",
            UploadStart {
                purpose: Purpose::File,
                name: "report.bin".into(),
                size: 10,
                mime: "application/octet-stream".into(),
                digest: String::new(),
                duration_ms: None,
                waveform: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(start.chunk_size, 4);
    service
        .upload_chunk(
            "u1",
            &start.upload_id,
            0,
            b"abcd",
            Some(&ids::sha256_hex(b"abcd")),
        )
        .await
        .unwrap();
    service
        .upload_chunk("u1", &start.upload_id, 4, b"efgh", None)
        .await
        .unwrap();
    let progress = service
        .upload_chunk("u1", &start.upload_id, 4, b"efgh", None)
        .await
        .unwrap();
    assert_eq!(progress.offset, 8, "a replayed chunk must not move offset");
    assert!(service
        .upload_chunk("u1", &start.upload_id, 4, b"zzzz", None)
        .await
        .is_err());
    service
        .upload_chunk("u1", &start.upload_id, 8, b"ij", None)
        .await
        .unwrap();
    let digest = ids::sha256_hex(b"abcdefghij");
    let first = service
        .upload_complete("u1", &start.upload_id, Some(&digest))
        .await
        .unwrap();
    assert!(first.newly_stored);
    let second = service
        .upload_complete("u1", &start.upload_id, Some(&digest))
        .await
        .unwrap();
    assert!(!second.newly_stored);
    assert_eq!(first.object_id, second.object_id);
    assert!(!dir
        .path()
        .join(".uploads")
        .join(format!("{}.part", start.upload_id))
        .exists());
}

#[tokio::test]
async fn cancel_removes_staged_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    let start = service
        .upload_start(
            "u1",
            UploadStart {
                purpose: Purpose::File,
                name: "a.bin".into(),
                size: 4,
                mime: "application/octet-stream".into(),
                digest: String::new(),
                duration_ms: None,
                waveform: None,
            },
        )
        .await
        .unwrap();
    service
        .upload_chunk("u1", &start.upload_id, 0, b"data", None)
        .await
        .unwrap();
    let staged = dir
        .path()
        .join(".uploads")
        .join(format!("{}.part", start.upload_id));
    assert!(staged.is_file());
    let canceled = service
        .upload_cancel("u1", &start.upload_id)
        .await
        .unwrap();
    assert_eq!(canceled.status, UploadStatus::Canceled);
    assert!(!staged.exists());
    assert!(service
        .upload_complete("u1", &start.upload_id, None)
        .await
        .is_err());
}

#[tokio::test]
async fn content_hash_is_not_a_capability() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    let done = upload(
        &service,
        "u1",
        "secret.txt",
        "text/plain",
        Purpose::File,
        b"private",
    )
    .await;
    assert!(service.authorize_read("u2", &done.object_id).await.is_err());
    assert!(service
        .download_authorize("u2", &done.object_id)
        .await
        .is_err());
    assert!(service
        .add_reference(
            "u2",
            &done.object_id,
            RefType::Message,
            "m1",
            Audience::Public,
            Purpose::Attachment,
        )
        .await
        .is_err());
    assert!(service.object("not-a-digest").await.is_err());
}

#[tokio::test]
async fn signed_urls_expire_and_revocation_is_immediate() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    let done = upload(
        &service,
        "u1",
        "a.txt",
        "text/plain",
        Purpose::File,
        b"hello",
    )
    .await;
    let access = service
        .download_authorize("u1", &done.object_id)
        .await
        .unwrap();
    service
        .verify_signed(
            &done.object_id,
            access.expires_at,
            access.epoch,
            &access.signature(),
            access.expires_at - 1,
        )
        .await
        .unwrap();
    assert!(service
        .verify_signed(
            &done.object_id,
            access.expires_at,
            access.epoch,
            &access.signature(),
            access.expires_at + 1
        )
        .await
        .is_err());
    let epoch = service
        .revoke_object_access("u1", &done.object_id)
        .await
        .unwrap();
    assert!(epoch > access.epoch);
    assert!(service
        .verify_signed(
            &done.object_id,
            access.expires_at,
            access.epoch,
            &access.signature(),
            access.expires_at - 1
        )
        .await
        .is_err());
}

#[tokio::test]
async fn group_audience_is_checked_by_the_port() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    let done = upload(
        &service,
        "u1",
        "pic.png",
        "image/png",
        Purpose::Attachment,
        &png_bytes(),
    )
    .await;
    service
        .add_reference(
            "u1",
            &done.object_id,
            RefType::Message,
            "m-1",
            Audience::Group { id: "g1".into() },
            Purpose::Attachment,
        )
        .await
        .unwrap();
    service.authorize_read("u2", &done.object_id).await.unwrap();
    assert!(service.authorize_read("u3", &done.object_id).await.is_err());
    assert!(!service
        .authorize_read("outside", &done.object_id)
        .await
        .is_ok());
}

#[tokio::test]
async fn large_upload_uses_bounded_chunks_and_matching_digest() {
    let dir = tempfile::tempdir().unwrap();
    let service = chunked_service(dir.path(), 1024 * 1024).await;
    let bytes: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
    let done = upload(
        &service,
        "u1",
        "big.bin",
        "application/octet-stream",
        Purpose::File,
        &bytes,
    )
    .await;
    assert_eq!(done.size, bytes.len() as u64);
    assert_eq!(service.capabilities().max_object_bytes, GIB);
    assert_eq!(service.capabilities().max_chunk_bytes, 1024 * 1024);
    assert_eq!(
        service.verify_object_digest(&done.object_id).await.unwrap(),
        Some(true)
    );
}
