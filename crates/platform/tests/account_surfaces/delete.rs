//! delete：由 account_surfaces.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use std::sync::{Arc, Mutex};

use super::*;
use wxlike_platform::AccountFundsGate;

/// 测试用资金闸：用内部 Mutex 模拟 commerce/ledger 的可用/锁定读数，
/// 可在"余额非零被拒 → 结清后重试成功"之间切换（#684 注销资金闸迁移）。
struct FakeFundsGate {
    available: Mutex<i64>,
    locked: Mutex<i64>,
}

impl FakeFundsGate {
    fn new(available: i64, locked: i64) -> Arc<Self> {
        Arc::new(Self {
            available: Mutex::new(available),
            locked: Mutex::new(locked),
        })
    }

    fn set(&self, available: i64, locked: i64) {
        *self.available.lock().unwrap() = available;
        *self.locked.lock().unwrap() = locked;
    }
}

#[async_trait::async_trait]
impl AccountFundsGate for FakeFundsGate {
    async fn available_minor(&self, _user_id: &str) -> wxlike_platform::Result<i64> {
        Ok(*self.available.lock().unwrap())
    }

    async fn locked_minor(&self, _user_id: &str) -> wxlike_platform::Result<i64> {
        Ok(*self.locked.lock().unwrap())
    }
}

#[tokio::test]
async fn delete_refuses_without_confirm_or_step_up_and_changes_nothing() {
    let st = platform();
    let app = app(st.clone());
    let (uid, tok, _r) = login(&app, "henry", "dev-h").await;

    // 没有 confirm：一个带 Bearer 的脚本不该能把账号抹掉
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/account/delete",
            Some(json!({"step_up_purpose": "account.delete"})),
            Some(&tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // 有 confirm 但没通行证（也没顺手带口令）：注销只认 step-up 一条通道
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/account/delete",
            Some(json!({"confirm": true, "password": "pw"})),
            Some(&tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // 通行证用途写错 → 422，且**不该把别的有效通行证吃掉**
    let (status, _) = step_up(&app, &tok, "account.export").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/delete",
            Some(json!({"confirm": true, "step_up_purpose": "account.delete"})),
            Some(&tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "没领过 delete 证就是没领");
    // 那张 export 证仍然有效：下一次导出照样能成
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/export",
            Some(json!({"step_up_purpose": "account.export"})),
            Some(&tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "错用途的尝试不该消耗通行证");

    // 三次尝试都没动过注销本身：没有注销作业、没落标记、会话还能认证
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_job WHERE user_id = ?1 AND kind = 'delete'",
            &uid
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM users WHERE id = ?1 AND deleted_at IS NULL",
            &uid
        )
        .await,
        1
    );
    assert_eq!(
        call(&app, req("GET", "/api/me", None, Some(&tok))).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn delete_revokes_sessions_and_closes_the_account() {
    let st = platform();
    let app = app(st.clone());
    let (alice, at, refresh) = login(&app, "iris", "dev-i1").await;
    // 同一账号第二台设备（register 已经建过一条会话，所以至少 3 条）
    let (_, at2, _) = login(&app, "iris", "dev-i2").await;
    let before = count(
        &st,
        "SELECT COUNT(*) FROM sessions WHERE user_id = ?1",
        &alice,
    )
    .await;
    assert!(before >= 3, "登录两台设备后应有多条会话: {before}");

    let (status, body) = request_delete(&app, &at).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    assert_eq!(body["job"]["kind"], "delete");
    assert_eq!(body["job"]["status"], "queued");
    assert_eq!(body["revoked_sessions"].as_i64().unwrap(), before);
    assert_eq!(body["login_revoked"], true);

    // 撤销不是"标记一下"，是**行真的没了**（ADR-10 选 DB session 的全部意义）
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM sessions WHERE user_id = ?1",
            &alice
        )
        .await,
        0,
        "注销必须真的把会话行删掉"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_refresh WHERE user_id = ?1 AND revoked_at IS NULL",
            &alice
        )
        .await,
        0,
        "刷新链必须一并作废"
    );

    // **两个令牌都不再认证**——这才是"撤销会话"的可观察定义
    for tok in [&at, &at2] {
        assert_eq!(
            call(&app, req("GET", "/api/me", None, Some(tok))).await.0,
            StatusCode::UNAUTHORIZED,
            "注销后这个令牌必须失效"
        );
    }
    // 刷新链也断了：不然一次撤销等于没撤销
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/sessions/refresh",
            Some(json!({"refresh_token": refresh})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 重新登录：账号已经注销，口令正确也不给会话
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/login",
            Some(json!({"name": "iris", "password": "pw", "device_id": "dev-i3"})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "注销后不能再登录");

    // 库里的会话行确实清零，标记确实落下了
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM sessions WHERE user_id = ?1",
            &alice
        )
        .await,
        0
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM users WHERE id = ?1 AND deleted_at IS NOT NULL",
            &alice
        )
        .await,
        1
    );

    // 第二次申请：令牌早死了 → 401；直接调也只会得到 409，且不会多排一条作业
    let (status, _) = call(
        &app,
        req(
            "POST",
            "/api/account/delete",
            Some(json!({"confirm": true, "password": "pw"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let err = st.schedule_deletion(&alice).await.unwrap_err();
    assert!(
        err.to_string().contains("already scheduled"),
        "重复注销必须明确拒绝而不是静默重做: {err}"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_job WHERE user_id = ?1 AND kind = 'delete'",
            &alice
        )
        .await,
        1,
        "重复申请不能排出第二条清理作业"
    );

    // 第二道防线：即使别的实例留下了一条会话行，它也不能认证
    let stale = "cafe00000000000000000000000000000000000000000000000000000000beef";
    st.db()
        .acquire()
        .execute(
            "INSERT INTO sessions(token, user_id, created_at, expires_at) VALUES(?1, ?2, 1, 999999999999)",
            params![wxlike_platform::token_digest(stale), alice],
        )
        .await.unwrap();
    assert_eq!(
        call(&app, req("GET", "/api/me", None, Some(stale))).await.0,
        StatusCode::UNAUTHORIZED,
        "已注销账号的任何会话都不该认证成功"
    );
}

#[tokio::test]
async fn delete_purge_makes_the_data_unreachable_for_everyone() {
    let st = platform();
    // #684：真实装配的注销资金闸默认 fail-closed；本用例验证非钱包域清理，
    // 显式注入零余额闸表示钱包已结清。
    inject_zero_funds_gate(&st);
    let app = app(st.clone());
    let (alice, at, _) = login(&app, "judy", "dev-j").await;
    let (bob, bt, _) = login(&app, "kate", "dev-k").await;
    // bob 主动加 alice，alice 接受：注销后这段关系要从双方都消失
    befriend(&app, &bt, &alice, &at).await;

    put_prefs(&app, &at, json!({"patch": {"notify.group": "off"}})).await;
    // #682 PR2.4 B3：旧 `/api/moments` 写/feed 路由已删除（朋友圈迁到
    // `/api/v1/content/actions/moment.*`）。注销清理 worker 直接删平台旧表
    // moments/content_index（account.rs PURGE_DELETES），故这里用 harness 直接 SQL
    // 播种一条 alice 的朋友圈及其检索索引，等价旧路由写入的两行；断言不弱化。
    st.db()
        .acquire()
        .execute(
            "INSERT INTO moments (id, author, text, media, visibility, deleted, created_at) \
             VALUES ('m-judy-1', ?1, '周末去爬山', '[]', 'friends', 0, 1700000000000)",
            params![alice],
        )
        .await
        .expect("seed moment");
    st.db()
        .acquire()
        .execute(
            "INSERT INTO content_index \
             (doc_id, kind, owner, audience, group_name, title, body, created_at, updated_at) \
             VALUES ('idx-judy-1', 'moment', ?1, 'friends', '', '周末去爬山', '周末去爬山', \
                      1700000000000, 1700000000000)",
            params![alice],
        )
        .await
        .expect("seed content_index");

    // 前提成立：alice 名下确有一条未删朋友圈 + 一条检索索引（后面才谈得上清掉）。
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM moments WHERE author = ?1 AND deleted = 0 AND text = '周末去爬山'",
            &alice
        ).await,
        1,
        "播种前提没成立：alice 的朋友圈行缺失"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM content_index WHERE owner = ?1",
            &alice
        )
        .await,
        1,
        "内容得有检索索引，后面才谈得上清掉"
    );

    let (status, body) = request_delete(&app, &at).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let job = body["job"]["job_id"].as_str().unwrap().to_string();

    assert_eq!(st.run_account_jobs().await.unwrap(), 1);
    assert_eq!(
        text(&st, "SELECT status FROM identity_job WHERE id = ?1", &job).await,
        "done"
    );

    // 别人的视角：内容、关系都不在了。旧 `/api/moments/feed` 已删，改用库内断言
    // （清理 worker 物理删除 moments/content_index 行），强度不低于 HTTP feed 断言。
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM moments WHERE author = ?1 AND text = '周末去爬山'",
            &alice
        )
        .await,
        0,
        "清理后 alice 的朋友圈行仍在"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM content_index WHERE owner = ?1",
            &alice
        )
        .await,
        0,
        "清理后检索索引仍在"
    );
    let (_, friends) = call(&app, req("GET", "/api/friends", None, Some(&bt))).await;
    assert!(
        !friends.to_string().contains(&alice),
        "关系域没清干净: {friends}"
    );
    // 只影响这一个人：bob 的会话与数据不受牵连
    assert_eq!(
        call(&app, req("GET", "/api/me", None, Some(&bt))).await.0,
        StatusCode::OK,
        "注销 alice 不该动 bob 的会话"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM sessions WHERE user_id = ?1",
            &bob
        )
        .await,
        2,
        "bob 的两条会话（注册 + 登录）都该还在"
    );

    // 逐域核对（八域 + 偏好本体）
    for (label, sql) in [
        (
            "sessions",
            "SELECT COUNT(*) FROM sessions WHERE user_id = ?1",
        ),
        (
            "device_keys",
            "SELECT COUNT(*) FROM prekey_bundles WHERE user_id = ?1",
        ),
        (
            "messages",
            "SELECT COUNT(*) FROM contact_log WHERE user_id = ?1",
        ),
        (
            "relations",
            "SELECT COUNT(*) FROM friends WHERE user_id = ?1",
        ),
        ("content", "SELECT COUNT(*) FROM moments WHERE author = ?1"),
        (
            "search_index",
            "SELECT COUNT(*) FROM content_index WHERE owner = ?1",
        ),
        (
            "preferences",
            "SELECT COUNT(*) FROM identity_pref WHERE user_id = ?1",
        ),
    ] {
        assert_eq!(
            count(&st, sql, &alice).await,
            0,
            "{label} 域还有残留: {sql}"
        );
    }

    // 用户行本身被匿名化，口令材料一个字节都不留
    assert_eq!(
        text(&st, "SELECT name FROM users WHERE id = ?1", &alice).await,
        format!("deleted-{alice}")
    );
    assert_eq!(
        text(&st, "SELECT pw_hash FROM users WHERE id = ?1", &alice).await,
        ""
    );
    // 作业摘要按域记了清掉的行数，八个契约域都在
    let artifact = text(&st, "SELECT artifact FROM identity_job WHERE id = ?1", &job).await;
    for domain in wxlike_identity::preferences::PURGE_DOMAINS {
        assert!(
            artifact.contains(domain),
            "作业摘要缺域 {domain}: {artifact}"
        );
    }
}

#[tokio::test]
async fn delete_purge_refuses_a_non_empty_wallet_and_rolls_back() {
    let st = platform();
    // #684：注销资金闸走唯一账本端口；测试用可切换的 FakeFundsGate 模拟
    // commerce/ledger 读数（初始可用 700，模拟未结清余额）。
    let gate = FakeFundsGate::new(700, 0);
    st.set_account_funds_gate(gate.clone());
    let app = app(st.clone());
    let (alice, at, _) = login(&app, "liam", "dev-l").await;
    put_prefs(&app, &at, json!({"patch": {"notify.dm": "off"}})).await;
    // #682 PR2.4 B3：旧 `/api/moments` 路由已删，直接 SQL 播种一条朋友圈（不能是空播种），
    // 并在注销前断言它确实存在；下方“失败回滚保留 1 行 / 重试成功清零”的强断言保持不变。
    st.db()
        .acquire()
        .execute(
            "INSERT INTO moments (id, author, text, media, visibility, deleted, created_at) \
             VALUES ('m-liam-1', ?1, '还有钱没花', '[]', 'friends', 0, 1700000000000)",
            params![alice],
        )
        .await
        .expect("seed moment");
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM moments WHERE author = ?1 AND text = '还有钱没花'",
            &alice
        )
        .await,
        1,
        "注销前播种的朋友圈必须真实存在"
    );
    // 资金闸初始可用余额 700（见上方 FakeFundsGate），模拟未结清钱包。

    let (_, body) = request_delete(&app, &at).await;
    let job = body["job"]["job_id"].as_str().unwrap().to_string();

    // 静默销毁余额是不可接受的"清理成功"
    let err = st.run_account_jobs().await.unwrap_err();
    assert!(
        err.to_string().contains("wallet not empty"),
        "应当被余额拦下: {err}"
    );
    assert_eq!(
        text(&st, "SELECT status FROM identity_job WHERE id = ?1", &job).await,
        "failed"
    );
    assert!(
        text(&st, "SELECT error FROM identity_job WHERE id = ?1", &job)
            .await
            .contains("wallet"),
        "用户得能看到为什么没清: {job}"
    );

    // 关键：整个清理是一个事务，没做成就是**一行都没动**
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM moments WHERE author = ?1",
            &alice
        )
        .await,
        1,
        "失败的清理不该留下半截状态"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_pref WHERE user_id = ?1",
            &alice
        )
        .await,
        1
    );

    // 资金结清（可用/锁定均归零）→ 重试通道排出一条**新**作业（旧的已经 failed，不会被再领走）
    gate.set(0, 0);
    let (retry, revoked) = st.schedule_deletion(&alice).await.unwrap();
    assert_ne!(retry.id, job, "重试要排一条新作业");
    assert_eq!(revoked, 0, "重试不该再撤一遍会话");
    assert_eq!(st.run_account_jobs().await.unwrap(), 1);

    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM moments WHERE author = ?1",
            &alice
        )
        .await,
        0,
        "重试之后才真的清干净"
    );
    assert_eq!(
        count(
            &st,
            "SELECT COUNT(*) FROM identity_job WHERE user_id = ?1 AND kind = 'delete'",
            &alice
        )
        .await,
        2,
        "一条失败 + 一条成功"
    );
}
