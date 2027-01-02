//! shares：由 g04.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

#[tokio::test]
async fn shares_are_revocable_bearer_references() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    let done = upload(
        &service,
        "u1",
        "shared.txt",
        "text/plain",
        Purpose::File,
        b"shared",
    )
    .await;
    let grant = service
        .create_share("u1", &done.file_id, 60_000, None)
        .await
        .unwrap();
    assert!(grant.url.contains("share="));
    assert_eq!(
        service
            .resolve_share(&grant.token, None)
            .await
            .unwrap()
            .object_id,
        done.object_id
    );
    service
        .revoke_share("u1", &grant.share_id)
        .await
        .unwrap();
    assert!(service.resolve_share(&grant.token, None).await.is_err());
    assert!(service.resolve_share("bogus-token", None).await.is_err());
}

#[tokio::test]
async fn directed_shares_check_the_audience_on_every_resolve() {
    let dir = tempfile::tempdir().unwrap();
    let service = service_at(dir.path()).await;
    let done = upload(
        &service,
        "u1",
        "directed.txt",
        "text/plain",
        Purpose::File,
        b"directed",
    )
    .await;

    let user_grant = service
        .create_share(
            "u1",
            &done.file_id,
            60_000,
            Some(Audience::User { id: "u2".into() }),
        )
        .await
        .unwrap();
    assert!(service
        .resolve_share(&user_grant.token, None)
        .await
        .is_err());
    assert!(service
        .resolve_share(&user_grant.token, Some("u3"))
        .await
        .is_err());
    assert!(service
        .resolve_share(&user_grant.token, Some("u2"))
        .await
        .is_ok());
    // Owner preview still works.
    assert!(service
        .resolve_share(&user_grant.token, Some("u1"))
        .await
        .is_ok());

    let group_grant = service
        .create_share(
            "u1",
            &done.file_id,
            60_000,
            Some(Audience::Group { id: "g1".into() }),
        )
        .await
        .unwrap();
    assert!(service
        .resolve_share(&group_grant.token, Some("u2"))
        .await
        .is_ok());
    assert!(service
        .resolve_share(&group_grant.token, Some("u3"))
        .await
        .is_err());
    assert!(service
        .resolve_share(&group_grant.token, None)
        .await
        .is_err());

    service
        .revoke_share("u1", &user_grant.share_id)
        .await
        .unwrap();
    assert!(service
        .resolve_share(&user_grant.token, Some("u2"))
        .await
        .is_err());
}

#[test]
fn attachment_manifest_enforces_type_and_length_limits() {
    let bytes = b"voice";
    let digest = ids::sha256_hex(bytes);
    let mut manifest = AttachmentManifest {
        kind: AttachmentKind::Voice,
        media_id: digest.clone(),
        name: "voice.ogg".into(),
        size: bytes.len() as u64,
        digest: digest.clone(),
        mime: "audio/ogg".into(),
        duration_ms: Some(1200),
        waveform: Some(vec![10u8; 40]),
    };
    manifest.validate().unwrap();
    manifest.verify_download(bytes).unwrap();
    manifest.waveform = Some(vec![10u8; 39]);
    assert!(manifest.validate().is_err());
    manifest.waveform = Some(vec![10u8; 40]);
    manifest.mime = "video/mp4".into();
    assert!(manifest.validate().is_err());
    let mut image = AttachmentManifest {
        kind: AttachmentKind::Image,
        media_id: digest.clone(),
        name: "a.png".into(),
        size: 21 * 1024 * 1024,
        digest: digest.clone(),
        mime: "image/png".into(),
        duration_ms: None,
        waveform: None,
    };
    assert!(image.validate().is_err());
    image.size = 1024;
    image.mime = "image/png".into();
    image.validate().unwrap();
    assert!(image.verify_download(b"different").is_err());
}
