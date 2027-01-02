//! 原生 PostgreSQL 媒体元数据真实集成测试（issue #683 Stage 3A）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行；CI pg-integration 已应用
//! `migrations/0003_media_native.sql`。缺失时返回跳过，不使用 `#[ignore]`。
//! 测试函数以 `postgres_` 开头，由 ci/jobs/build/pg_platform_tests.sh 自动发现。

use std::sync::Arc;

use async_trait::async_trait;
use wxlike_media::{
    ids, Audience, AudiencePort, MediaConfig, MediaService, PostgresPool, Purpose, RefType,
    UploadStart,
};

struct AllowAll;

#[async_trait]
impl AudiencePort for AllowAll {
    async fn may_read_conversation(&self, _: &str, _: &str) -> bool {
        true
    }
    async fn may_read_group(&self, _: &str, _: &str) -> bool {
        true
    }
}

#[tokio::test]
async fn postgres_media_metadata_owner_and_signature_roundtrip() {
    let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
        eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
        return;
    };
    if url.trim().is_empty() {
        return;
    }
    let pool = PostgresPool::open(&url).expect("postgres pool");
    let dir = tempfile::tempdir().expect("tempdir");
    let key = [0x5au8; 32];
    let service = MediaService::open_pg(
        MediaConfig::new(dir.path()).with_signing_key(key),
        pool,
        Arc::new(AllowAll),
    )
    .await
    .expect("open media on shared PG pool");

    let owner = format!(
        "pg-media-owner-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    );
    let other = format!("{owner}-other");
    let bytes = b"postgres media roundtrip";
    let start = service
        .upload_start(
            &owner,
            UploadStart {
                purpose: Purpose::File,
                name: "pg.txt".into(),
                size: bytes.len() as u64,
                mime: "text/plain".into(),
                digest: ids::sha256_hex(bytes),
                duration_ms: None,
                waveform: None,
            },
        )
        .await
        .expect("upload_start on PG");
    service
        .upload_chunk(
            &owner,
            &start.upload_id,
            0,
            bytes,
            Some(&ids::sha256_hex(bytes)),
        )
        .await
        .expect("upload_chunk on PG");
    let done = service
        .upload_complete(&owner, &start.upload_id, Some(&ids::sha256_hex(bytes)))
        .await
        .expect("upload_complete on PG");
    assert!(done.newly_stored);

    // 属主可拿短期签名 URL；非属主在未授权时被拒。
    let grant = service
        .download_authorize(&owner, &done.object_id)
        .await
        .expect("owner download authorize");
    assert!(grant.url.starts_with("/api/v1/objects/"));
    let signed = service
        .verify_signed(
            &done.object_id,
            grant.expires_at,
            grant.epoch,
            &grant.signature(),
            wxlike_media::db::now_ms(),
        )
        .await
        .expect("owner signed access verifies on PG");
    assert_eq!(signed.object_id, done.object_id);
    assert!(service
        .download_authorize(&other, &done.object_id)
        .await
        .is_err());

    // 显式授予定向 audience 后，另一用户可读且签名语义不变。
    service
        .add_reference(
            &owner,
            &done.object_id,
            RefType::File,
            &format!("grant-{other}"),
            Audience::User { id: other.clone() },
            Purpose::File,
        )
        .await
        .expect("add_reference on PG");
    let other_grant = service
        .download_authorize(&other, &done.object_id)
        .await
        .expect("granted user download authorize");
    let verified = service
        .verify_signed(
            &done.object_id,
            other_grant.expires_at,
            other_grant.epoch,
            &other_grant.signature(),
            wxlike_media::db::now_ms(),
        )
        .await
        .expect("verify signed on PG");
    assert_eq!(verified.object_id, done.object_id);
    assert_eq!(verified.owner, owner);
}
