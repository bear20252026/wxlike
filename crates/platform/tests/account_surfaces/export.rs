//! export：由 account_surfaces.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::*;
use wxlike_platform::{AvatarAsset, MediaAssetError, MediaAssetPort};

/// 导出 happy-path 用的健康内存媒体端口：zip 产物按 sha256 键存内存，
/// 供 worker `put_artifact` 与下载面 `get_artifact` 闭环（真实实现由 server
/// 组合根适配 wxlike-media，见 `server/src/media_mount.rs`）。
#[derive(Default)]
struct ExportMemoryAssets {
    blobs: Mutex<HashMap<String, Vec<u8>>>,
}

#[async_trait::async_trait]
impl MediaAssetPort for ExportMemoryAssets {
    async fn verify_object(
        &self,
        _owner: &str,
        _object_id: &str,
        _require_image: bool,
    ) -> Result<AvatarAsset, MediaAssetError> {
        Err(MediaAssetError::NotFound)
    }
    async fn verify_avatar(
        &self,
        _owner: &str,
        _object_id: &str,
    ) -> Result<AvatarAsset, MediaAssetError> {
        Err(MediaAssetError::NotFound)
    }
    async fn put_artifact(&self, key: &str, bytes: &[u8]) -> Result<u64, MediaAssetError> {
        self.blobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(key.to_string(), bytes.to_vec());
        Ok(bytes.len() as u64)
    }
    async fn get_artifact(&self, key: &str) -> Result<Option<Vec<u8>>, MediaAssetError> {
        Ok(self
            .blobs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(key)
            .cloned())
    }
}

/// 给导出作业测试装一个健康内存媒体端口（#683 后导出 zip 经 MediaAssetPort 落盘）。
fn install_export_media(st: &PlatformState) {
    st.set_media_asset_port(Arc::new(ExportMemoryAssets::default()));
}

#[tokio::test]
async fn export_payload_actually_contains_the_users_data() {
    let st = platform();
    install_export_media(&st);
    let app = app(st.clone());
    let (alice, at, _r) = login(&app, "erin", "dev-e").await;
    let (_bob, bt, _) = login(&app, "frank", "dev-f").await;

    put_prefs(&app, &at, json!({"patch": {"general.language": "zh-CN"}})).await;
    // #682 PR2.4 B3：旧 `POST /api/favorites` platform 路由已删除（收藏迁到
    // `/api/v1/favorites/actions/*`）。导出 worker 的 messages 域直接读平台旧表
    // `favorites`（account.rs `SQL_MESSAGES`：user_id + revoked=0），故这里用测试
    // harness 直接 SQL 播种一条本人收藏快照，列覆盖迁移补出的
    // source_kind/source_id/snapshot_label/revoked，等价旧路由写入的行；断言不弱化：
    // 下方仍要求导出 messages 恰好 1 条且 text 为该快照正文。
    st.db()
        .acquire()
        .execute(
            "INSERT INTO favorites \
             (id, user_id, source_conv, source_msg_id, kind, text, media_id, sender, \
              sent_at_ms, created_at, source_kind, source_id, snapshot_label, revoked) \
             VALUES (?1, ?2, 'd-erin~frank', ?3, 'text', '登机口 B12 改了', '', 'frank', \
                      1, 1700000000000, 'message', ?3, '登机口 B12 改了', 0)",
            params![
                "fav-export-erin-1",
                alice,
                "0123456789abcdef0123456789abcdef",
            ],
        )
        .await
        .expect("seed favorite row for export");
    // #684：旧 platform ledger 导出域已随钱包栈删除，资金流水归 commerce/ledger
    // （其导出/对账由 commerce 测试覆盖）；platform 数据导出不再包含 ledger 键。

    // 申请：只回执作业 handle，状态是真的"排队中"
    let (status, body) = request_export(&app, &at).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["status"], "queued");
    assert_eq!(body["kind"], "export");
    assert_eq!(body["download_ready"], false);
    let job = body["job_id"].as_str().unwrap().to_string();

    // 重复申请是同一作业（不重复打包）
    let (_, again) = request_export(&app, &at).await;
    assert_eq!(again["job_id"], job, "导出必须幂等: {again}");

    // 没做完就想签下载链接 → 403
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/account/export/{job}/link"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "还没产物就签链接是假的成功");

    // 推进作业（服务端由 worker 周期跑，测试直接调，推进是确定的）
    assert_eq!(st.run_account_jobs().await.unwrap(), 1);

    let (status, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/account/export/{job}"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "done");
    assert_eq!(body["download_ready"], true);
    assert!(body["bytes"].as_i64().unwrap() > 0, "{body}");

    let (status, link) = call(
        &app,
        req(
            "POST",
            &format!("/api/account/export/{job}/link"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{link}");
    assert_eq!(link["single_use"], true);
    let url = link["url"].as_str().unwrap().to_string();

    // 取件：里面的必须是这个人的真数据
    let (status, doc) = call(&app, req("GET", &url, None, None)).await;
    assert_eq!(status, StatusCode::OK, "{doc}");
    assert_eq!(doc["profile"]["name"], "erin");
    assert_eq!(doc["profile"]["id"], alice);
    assert_eq!(doc["settings"]["preferences"]["general.language"], "zh-CN");
    let messages = doc["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 1, "收藏就是这个人的一条消息快照: {doc}");
    assert_eq!(messages[0]["text"], "登机口 B12 改了");
    // #684：ledger 域已移出 platform 导出（唯一账本在 commerce/ledger），
    // 导出文档不再声明旧 ledger 键；契约 scope 数量保持不变。
    assert!(
        doc.get("ledger").is_none(),
        "platform 导出不应再含已删除的旧 ledger 域: {doc}"
    );
    assert_eq!(doc["scopes"].as_array().unwrap().len(), 6);
    for scope in wxlike_identity::preferences::EXPORT_SCOPES {
        // ledger 域的旧 platform 数据已删除（见上），其余五个契约域必须仍在。
        if scope == "ledger" {
            continue;
        }
        assert!(
            doc.get(scope).is_some(),
            "导出缺少契约声明的 {scope} 域: {doc}"
        );
    }

    // 凭据材料一律不外泄
    let rendered = doc.to_string();
    for banned in ["pw_hash", "pw_salt", "totp_secret", "token"] {
        assert!(
            !rendered.contains(banned),
            "导出里出现了 {banned}: {rendered}"
        );
    }

    // 单次兑换
    let (status, _) = call(&app, req("GET", &url, None, None)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "下载链接必须只能用一次");

    // 别人的作业读不到（也不告诉你它存在）
    let (status, _) = call(
        &app,
        req(
            "GET",
            &format!("/api/account/export/{job}"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_corrupt_job_row_is_dead_lettered_not_a_fabricated_export() {
    let st = platform();
    install_export_media(&st);
    let app = app(st.clone());
    let (_uid, tok, _) = login(&app, "gina", "dev-g").await;

    let (_, body) = request_export(&app, &tok).await;
    let job = body["job_id"].as_str().unwrap().to_string();

    // 模拟别的写入方/迁移留下的坏行：kind 是拼错的 delete
    st.db()
        .acquire()
        .execute(
            "UPDATE identity_job SET kind = 'deleet' WHERE id = ?1",
            params![job],
        )
        .await
        .unwrap();

    // 旧实现 `unwrap_or(JobKind::Export)` 会在这里回一个正常的 export。
    // 现在必须是 500：坏数据不许假装功能正常。
    let (status, body) = call(
        &app,
        req(
            "GET",
            &format!("/api/account/export/{job}"),
            None,
            Some(&tok),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "坏行必须报错，实际回的是: {body}"
    );
    assert_ne!(body["kind"], "export", "{body}");

    // M-47：坏行不能永远卡住队列。它先被条件 UPDATE 成 failed（原因入库），
    // worker 继续领下一条正常作业；新排队的一条 export 必须能跑完，而不是
    // 因为前面有一条坏 kind 永远返回错误、把整个队列耗死。
    let (_, body) = request_export(&app, &tok).await;
    let healthy = body["job_id"].as_str().unwrap().to_string();
    let processed = st
        .run_account_jobs()
        .await
        .expect("坏行必须被 dead-letter，而不是把 worker 打挂");
    assert_eq!(processed, 1, "坏行之后的那条正常作业必须被推进");
    assert_eq!(
        text(&st, "SELECT status FROM identity_job WHERE id = ?1", &job).await,
        "failed",
        "坏 kind 只能进 dead-letter，绝不能假装成 export 跑完"
    );
    assert!(
        text(&st, "SELECT error FROM identity_job WHERE id = ?1", &job)
            .await
            .contains("corrupt"),
        "坏行的失败原因必须写清楚是数据损坏"
    );
    assert_eq!(
        text(
            &st,
            "SELECT status FROM identity_job WHERE id = ?1",
            &healthy
        )
        .await,
        "done",
        "排在坏行后面的正常导出不能被毒死"
    );
}
