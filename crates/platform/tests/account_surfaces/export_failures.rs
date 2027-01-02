//! export_failures：由 account_surfaces.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

/// 超时/断网：媒体资产端口写不进去时，作业**不许**是 done。
///
/// 这是供应商故障注入（DoD 允许 mock 的唯一用途）：内存健康端口被包一层，
/// `put_artifact` 永远返回 `Unavailable`。断言的是库里的状态与下载面，不是响应里的好话。
#[tokio::test]
async fn export_fails_closed_when_the_media_asset_port_is_unreachable() {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use wxlike_platform::{AvatarAsset, MediaAssetError, MediaAssetPort};

    /// 内存健康端口：导出产物按 sha256 键存 HashMap（头像校验在本用例不涉及）。
    #[derive(Default)]
    struct MemoryAssets {
        blobs: Mutex<HashMap<String, Vec<u8>>>,
    }

    #[async_trait::async_trait]
    impl MediaAssetPort for MemoryAssets {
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

    /// 故障注入包装：写产物永远失败，读/校验委托给健康端口。
    struct Offline {
        inner: Arc<dyn MediaAssetPort>,
    }

    #[async_trait::async_trait]
    impl MediaAssetPort for Offline {
        async fn verify_object(
            &self,
            owner: &str,
            object_id: &str,
            require_image: bool,
        ) -> Result<AvatarAsset, MediaAssetError> {
            self.inner
                .verify_object(owner, object_id, require_image)
                .await
        }
        async fn verify_avatar(
            &self,
            owner: &str,
            object_id: &str,
        ) -> Result<AvatarAsset, MediaAssetError> {
            self.inner.verify_avatar(owner, object_id).await
        }
        async fn put_artifact(&self, _key: &str, _bytes: &[u8]) -> Result<u64, MediaAssetError> {
            Err(MediaAssetError::Unavailable)
        }
        async fn get_artifact(&self, key: &str) -> Result<Option<Vec<u8>>, MediaAssetError> {
            self.inner.get_artifact(key).await
        }
    }

    let st = platform();
    let app = app(st.clone());
    let (_uid, at, _) = login(&app, "umbra", "dev-u").await;
    let (_, body) = request_export(&app, &at).await;
    let job = body["job_id"].as_str().unwrap().to_string();

    let healthy: Arc<dyn MediaAssetPort> = Arc::new(MemoryAssets::default());
    st.set_media_asset_port(Arc::new(Offline {
        inner: healthy.clone(),
    }));

    // worker 这一轮必须失败，而不是"完成 1 条"
    let err = st.run_account_jobs().await.unwrap_err();
    assert!(
        err.to_string().contains("export storage unreachable"),
        "要报出存储不可达，而不是一个笼统的成功: {err}"
    );

    // 库里的状态：failed + 有原因 + 没有产物地址
    assert_eq!(
        text(&st, "SELECT status FROM identity_job WHERE id = ?1", &job).await,
        "failed"
    );
    assert!(
        text(&st, "SELECT error FROM identity_job WHERE id = ?1", &job)
            .await
            .contains("storage"),
        "用户得能看到为什么没导出来"
    );
    assert_eq!(
        text(&st, "SELECT artifact FROM identity_job WHERE id = ?1", &job).await,
        "",
        "没写进仓就绝不该有产物地址"
    );

    // 对外同样不伪装：状态面 done=false / download_ready=false，签链接 403
    let (status, reply) = call(
        &app,
        req(
            "GET",
            &format!("/api/account/export/{job}"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["status"], "failed");
    assert_eq!(reply["download_ready"], false);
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
    assert_eq!(status, StatusCode::FORBIDDEN, "失败的作业签不出链接");

    // 网络恢复：重新申请是一条**新**作业，旧的仍是 failed（不会被悄悄重跑）
    st.set_media_asset_port(healthy);
    let (_, again) = request_export(&app, &at).await;
    let job2 = again["job_id"].as_str().unwrap().to_string();
    assert_ne!(job2, job, "失败的作业不该被当成在排的那一条");
    assert_eq!(st.run_account_jobs().await.unwrap(), 1);
    assert_eq!(
        text(&st, "SELECT status FROM identity_job WHERE id = ?1", &job2).await,
        "done"
    );
    assert_eq!(
        text(&st, "SELECT status FROM identity_job WHERE id = ?1", &job).await,
        "failed",
        "旧作业的状态不该被下一次成功改写"
    );
}

/// 取消：排队中的导出可以撤回；注销**撤回不了**，且拒绝必须一行都不动。
#[tokio::test]
async fn cancel_stops_a_queued_export_and_never_undoes_a_deletion() {
    let st = platform();
    let app = app(st.clone());
    let (alice, at, _) = login(&app, "vera", "dev-v").await;
    let (_bob, bt, _) = login(&app, "walt", "dev-w").await;

    let (_, body) = request_export(&app, &at).await;
    let job = body["job_id"].as_str().unwrap().to_string();

    // 别人的作业取消不了，也不告诉你它存在
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/account/jobs/{job}/cancel"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // 没带令牌 → 401
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/account/jobs/{job}/cancel"),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // 取消不该有任何副作用：库里仍是 queued
    assert_eq!(
        text(&st, "SELECT status FROM identity_job WHERE id = ?1", &job).await,
        "queued"
    );

    // 取消
    let (status, reply) = call(
        &app,
        req(
            "POST",
            &format!("/api/account/jobs/{job}/cancel"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["status"], "cancelled");
    assert_eq!(reply["download_ready"], false);
    assert_eq!(
        text(&st, "SELECT status FROM identity_job WHERE id = ?1", &job).await,
        "cancelled",
        "取消必须落到库里"
    );

    // worker 不再领它；重复取消是 409（已经离开队列）；链接 403
    assert_eq!(st.run_account_jobs().await.unwrap(), 0);
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/account/jobs/{job}/cancel"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "重复取消要如实拒绝");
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
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 取消之后再申请是一条新作业（那条 cancelled 不算"在排"）
    let (_, fresh) = request_export(&app, &at).await;
    assert_ne!(fresh["job_id"], job);
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_job WHERE user_id = ?1",
            &alice
        )
        .await,
        2
    );

    // 注销作业：撤销会话不可逆，所以取消必须被拒，且拒得一行不动。
    // 走 HTTP 时这个令牌已经被注销流程撤销 → 401（这就是"注销即失效"）；
    // 规则本体用库内面复核。
    let (uid2, at2, _) = login(&app, "xena", "dev-x").await;
    let (_, dbody) = request_delete(&app, &at2).await;
    let djob = dbody["job"]["job_id"].as_str().unwrap().to_string();
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/account/jobs/{djob}/cancel"),
            None,
            Some(&at2),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "注销之后这张令牌不该还能撤任何东西: {body}"
    );
    let err = st
        .cancel_account_job(&uid2, &djob)
        .await
        .expect_err("注销作业不可取消：凭证撤销没有回滚路径");
    assert!(
        err.to_string().contains("deletion cannot be cancelled"),
        "要给出可执行的理由: {err}"
    );
    assert_eq!(
        text(&st, "SELECT status FROM identity_job WHERE id = ?1", &djob).await,
        "queued",
        "被拒绝的取消一行都不该动"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM sessions WHERE user_id = ?1",
            &uid2
        )
        .await,
        0,
        "会话仍是撤销后的状态，没有被复活的半套"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM users WHERE id = ?1 AND deleted_at IS NOT NULL",
            &uid2
        )
        .await,
        1
    );
}

/// step-up 通行证：用途封闭、验证不可缺、单次消费。
#[tokio::test]
async fn step_up_ticket_is_single_use_and_never_mints_without_verification() {
    let st = platform();
    let app = app(st.clone());
    let (uid, at, _) = login(&app, "yuri", "dev-y").await;

    // 没令牌 → 401
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/step-up",
            Some(json!({"purpose": "account.export", "password": "pw"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 口令不对 → 401，且**一张证都没发**（发一张"验不过的证"是最坏形状）
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/step-up",
            Some(json!({"purpose": "account.export", "password": "wrong"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_step_up WHERE user_id = ?1",
            &uid
        )
        .await,
        0
    );

    // 凭证都没给 → 422（不当成验证通过）
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/step-up",
            Some(json!({"purpose": "account.export"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // 用途不在本卡名单里 → 422（device.revoke 归 #103，password.change 不走这里）
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/step-up",
            Some(json!({"purpose": "password.change", "password": "pw"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // 单次：一张 export 证只够一次导出
    let (status, _) = step_up(&app, &at, "account.export").await;
    assert_eq!(status, StatusCode::OK);
    let (status, first) = call(
        &app,
        req(
            "POST",
            "/api/account/export",
            Some(json!({"step_up_purpose": "account.export"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{first}");
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/export",
            Some(json!({"step_up_purpose": "account.export"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "通行证必须单次");
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_job WHERE user_id = ?1 AND kind = 'export'",
            &uid
        )
        .await,
        1,
        "第二次请求根本没进到排队环节"
    );

    // 口令闸门：这个端点是"Bearer + 猜口令"的预言机，连续猜错必须闸住。
    // 换个干净账号，免得和上面的单次消费断言抢同一个桶。
    let (uid2, at2, _) = login(&app, "yuri2", "dev-y2").await;
    for _ in 0..5 {
        let (status, _) = call(
            &app,
            req(
                "POST",
                "/api/account/step-up",
                Some(json!({"purpose": "account.export", "password": "nope"})),
                Some(&at2),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }
    // 第 6 次即使口令是对的，也已经在窗口里被封——闸的是"这个账号在被人猜"
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/step-up",
            Some(json!({"purpose": "account.export", "password": "pw"})),
            Some(&at2),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "口令闸门没闸住");
    // 被闸住时**不许**发证：库里仍然没有任何 step-up 行
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_step_up WHERE user_id = ?1",
            &uid2
        )
        .await,
        0
    );
}

/// 日志脱敏与最小权限（#114 的"涉及个人数据"证据）。
///
/// 订阅器是手写的，只用 `tracing` 本身——不为一件事往依赖树里塞
/// `tracing-subscriber`（那要走 integration-request 给 G00）。
#[tokio::test]
async fn logs_and_audit_never_carry_personal_values_or_credentials() {
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<String>>>);

    struct Collect<'a>(&'a mut String);

    impl tracing::field::Visit for Collect<'_> {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            use std::fmt::Write;
            let _ = write!(self.0, " {}={:?}", field.name(), value);
        }
    }

    impl tracing::Subscriber for Capture {
        fn enabled(&self, _m: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _v: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            // 本用例只关心事件文本；span 不进缓冲。
            tracing::span::Id::from_u64(0)
        }
        fn record(&self, _id: &tracing::span::Id, _v: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _a: &tracing::span::Id, _b: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut line = event.metadata().name().to_string();
            event.record(&mut Collect(&mut line));
            self.0.lock().unwrap().push(line);
        }
        fn enter(&self, _id: &tracing::span::Id) {}
        fn exit(&self, _id: &tracing::span::Id) {}
    }

    const PREF_VALUE: &str = "SECRET-PREF-VALUE-4f2a";
    const PASSWORD: &str = "SECRET-PASSWORD-9c1b";
    const SIGNATURE: &str = "SECRET-SIGNATURE-77ad";

    let capture = Capture::default();
    let _guard = tracing::subscriber::set_default(capture.clone());

    let st = platform();
    let app = app(st.clone());
    let (uid, at, token) = login(&app, "zed", "dev-z").await;

    // 个人数据从三条面各走一遍：偏好值、昵称/签名、口令验证
    put_prefs(
        &app,
        &at,
        json!({"patch": {"general.language": PREF_VALUE}}),
    )
    .await;
    call(
        &app,
        req(
            "PUT",
            "/api/profile",
            Some(json!({"signature": SIGNATURE})),
            Some(&at),
        ),
    )
    .await;
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/step-up",
            Some(json!({"purpose": "account.export", "password": PASSWORD})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "口令不对必须验不过，且不能把这条日志变绿"
    );

    // 作业失败路径也会打日志（worker 的 error 分支）
    let (_, body) = request_export(&app, &at).await;
    let job = body["job_id"].as_str().unwrap().to_string();
    st.db()
        .acquire()
        .execute(
            "UPDATE identity_job SET kind = 'deleet' WHERE id = ?1",
            params![job],
        )
        .await
        .unwrap();
    let _ = st.run_account_jobs().await;

    // 最小权限：导出文档取的是本人可见数据，凭据列一个都不进
    let doc = String::from_utf8(st.export_document(&uid).await.unwrap()).unwrap();
    for banned in [
        "pw_hash",
        "pw_salt",
        "totp_secret",
        "token_hash",
        "artifact",
    ] {
        assert!(!doc.contains(banned), "导出取到了凭据列 {banned}: {doc}");
    }
    assert!(
        doc.contains(&uid),
        "导出必须是这个人的数据，不是空壳: {doc}"
    );

    // 重复注销申请会打一条 warn（本卡唯一"看得见"的取消/拒绝日志路径）
    st.schedule_deletion(&uid).await.unwrap();
    let _ = st.schedule_deletion(&uid).await;

    let lines = capture.0.lock().unwrap().join("\n");
    for banned in [PREF_VALUE, PASSWORD, SIGNATURE, &token] {
        assert!(
            !lines.contains(banned),
            "日志里出现了敏感数据 {banned}:\n{lines}"
        );
    }

    // 审计表同样只有键名/字段名，没有值
    let audit = st.audit_of(&uid, 50).await.unwrap();
    let rendered = format!("{audit:?}");
    for banned in [PREF_VALUE, PASSWORD, SIGNATURE] {
        assert!(
            !rendered.contains(banned),
            "审计里出现了敏感数据 {banned}: {rendered}"
        );
    }
    assert!(
        rendered.contains("general.language"),
        "审计要真的记下了改动（不是空审计装样子）: {rendered}"
    );
    assert!(
        rendered.contains("profile.update"),
        "profile.update 必须有审计行: {rendered}"
    );
}
