//! #652 子域 E：群管理并发/顺序负向测试（SQLite 内存库，经真实 Platform/HTTP）。
//!
//! SQLite 写事务由进程内 `Mutex<Connection>` 串行，线程并发用于验证"多任务交错下
//! 终态一致、不出现半截状态/越界/删光管理员"；PG 行锁并发测试在 crate 内
//! `postgres_*` env-gated 单测中（CI `--test-threads=1` + `WXLIKE_TEST_PG_URL`）。
//!
//! 覆盖：
//! * `decide_join_request` approve/reject 竞态与幂等（任务 1）；
//! * `join_by_token` rejected 不可回退、pending 并发幂等（任务 2）；
//! * `add_members` 成员上限并发突破与整批回滚（任务 3）；
//! * `remove_member` 并发删光最后管理员与权限矩阵（任务 4）。

use std::sync::{Arc, Barrier};
use std::thread;

use crate::common::{app, call, platform, req, signup, PlatformRelExt};
use axum::http::StatusCode;
use serde_json::Value;
use wxlike_platform::storage::{params, OptionalExt as _};
use wxlike_platform::PlatformState;

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("rt")
        .block_on(f)
}

const MAX_MEMBERS: i64 = 1_000;

// ---------------------------------------------------------------------------
// 直接 SQL 夹具（与 tests/groups/main.rs 的 seed_users 同一路径：测试库直插）。
// ---------------------------------------------------------------------------

async fn seed_user(state: &PlatformState, id: &str) {
    let c = state.db().acquire();
    c.execute(
        "INSERT INTO users(id, name, pw_salt, pw_hash, pw_rounds, avatar, signature, created_at)
         VALUES(?1, ?1, 'x', 'x', 1, '', '', 0)",
        params![id],
    )
    .await
    .unwrap();
}

async fn seed_member(state: &PlatformState, gid: &str, uid: &str, role: &str) {
    let c = state.db().acquire();
    c.execute(
        "INSERT INTO group_members(group_id, user_id, role, my_remark, joined_at)
         VALUES(?1, ?2, ?3, '', 1)",
        params![gid, uid, role],
    )
    .await
    .unwrap();
}

async fn seed_join_request(state: &PlatformState, gid: &str, uid: &str, status: &str) {
    let c = state.db().acquire();
    c.execute(
        "INSERT INTO group_join_requests(group_id, user_id, status, requested_at)
         VALUES(?1, ?2, ?3, 1)",
        params![gid, uid, status],
    )
    .await
    .unwrap();
}

async fn set_approval(state: &PlatformState, gid: &str, on: bool) {
    let c = state.db().acquire();
    c.execute(
        "UPDATE groups SET approval = ?2 WHERE id = ?1",
        params![gid, if on { 1 } else { 0 }],
    )
    .await
    .unwrap();
}

async fn seed_invite(state: &PlatformState, gid: &str, token: &str, owner: &str, now_ms: i64) {
    let c = state.db().acquire();
    c.execute(
        "INSERT INTO group_invites(token, group_id, created_by, expires_at)
         VALUES(?1, ?2, ?3, ?4)",
        params![token, gid, owner, now_ms + 3_600_000],
    )
    .await
    .unwrap();
}

async fn member_count(state: &PlatformState, gid: &str) -> i64 {
    let c = state.db().acquire();
    c.query_row(
        "SELECT COUNT(*) FROM group_members WHERE group_id = ?1",
        params![gid],
        |r| r.get(0),
    )
    .await
    .unwrap()
}

async fn admin_count(state: &PlatformState, gid: &str) -> i64 {
    let c = state.db().acquire();
    c.query_row(
        "SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND role = 'admin'",
        params![gid],
        |r| r.get(0),
    )
    .await
    .unwrap()
}

async fn member_exists(state: &PlatformState, gid: &str, uid: &str) -> bool {
    let c = state.db().acquire();
    c.query_row(
        "SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND user_id = ?2",
        params![gid, uid],
        |r| r.get::<_, i64>(0),
    )
    .await
    .unwrap()
        > 0
}

async fn join_request_status(state: &PlatformState, gid: &str, uid: &str) -> Option<String> {
    let c = state.db().acquire();
    c.query_row(
        "SELECT status FROM group_join_requests WHERE group_id = ?1 AND user_id = ?2",
        params![gid, uid],
        |r| r.get::<_, String>(0),
    )
    .await
    .optional()
    .expect("read join request status")
}

async fn roster_ids(app: &axum::Router, token: &str, gid: &str) -> Vec<String> {
    let (_, body) = call(
        app,
        req("GET", &format!("/api/groups/{gid}"), None, Some(token)),
    )
    .await;
    body["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["user_id"].as_str().unwrap().to_string())
        .collect()
}

async fn join_by_token_http(
    app: &axum::Router,
    token: &str,
    user_token: &str,
) -> (StatusCode, Value) {
    call(
        app,
        req(
            "POST",
            &format!("/api/groups/join/{token}"),
            None,
            Some(user_token),
        ),
    )
    .await
}

/// 建群（owner 由 HTTP 注册，群经领域 API 直建，避免好友夹具噪音）。
/// 返回 (state, app, group_id, owner_id, owner_token)。
async fn setup_group() -> (PlatformState, axum::Router, String, String, String) {
    let state = platform();
    let app = app(state.clone());
    let (owner, owner_tok) = signup(&app, "owner").await;
    let gid = state.create_group(&owner, "并发测试群", &[]).await.unwrap();
    (state, app, gid, owner, owner_tok)
}

// ---------------------------------------------------------------------------
// 任务 1：decide_join_request 审批/拒绝竞态与幂等。
// ---------------------------------------------------------------------------

#[tokio::test]
async fn decide_approve_then_reject_is_409_and_keeps_member() {
    let (state, app, gid, owner, owner_tok) = setup_group().await;
    seed_user(&state, "cand").await;
    seed_join_request(&state, &gid, "cand", "pending").await;

    state
        .decide_join_request(&gid, &owner, "cand", true)
        .await
        .unwrap();
    assert_eq!(member_count(&state, &gid).await, 2, "批准后成员行存在");

    // 已 approved 再 reject：明确 409，不得把申请改成 rejected 而成员仍在。
    let err = state
        .decide_join_request(&gid, &owner, "cand", false)
        .await
        .unwrap_err();
    assert!(format!("{err:?}").contains("Blocked"), "got {err:?}");
    assert_eq!(
        join_request_status(&state, &gid, "cand").await.as_deref(),
        Some("approved")
    );
    assert!(roster_ids(&app, &owner_tok, &gid)
        .await
        .contains(&"cand".to_string()));

    // 重复 approve 幂等：不报错、成员不重复。
    state
        .decide_join_request(&gid, &owner, "cand", true)
        .await
        .unwrap();
    assert_eq!(member_count(&state, &gid).await, 2);
}

#[tokio::test]
async fn decide_reject_then_admin_approve_recovers() {
    let (state, _app, gid, owner, _owner_tok) = setup_group().await;
    seed_user(&state, "cand").await;
    seed_join_request(&state, &gid, "cand", "pending").await;

    state
        .decide_join_request(&gid, &owner, "cand", false)
        .await
        .unwrap();
    assert_eq!(
        join_request_status(&state, &gid, "cand").await.as_deref(),
        Some("rejected")
    );
    assert_eq!(member_count(&state, &gid).await, 1, "驳回不写成员");

    // 管理员显式重新批准 rejected：允许（用户自行 token 入群仍被拒，见任务 2）。
    state
        .decide_join_request(&gid, &owner, "cand", true)
        .await
        .unwrap();
    assert_eq!(
        join_request_status(&state, &gid, "cand").await.as_deref(),
        Some("approved")
    );
    assert_eq!(member_count(&state, &gid).await, 2);
}

#[tokio::test]
async fn decide_concurrent_approve_reject_terminal_state_is_consistent() {
    let (state, _app, gid, owner, _owner_tok) = setup_group().await;
    seed_user(&state, "cand").await;
    seed_join_request(&state, &gid, "cand", "pending").await;

    let barrier = Arc::new(Barrier::new(2));
    let s1 = state.clone();
    let b1 = barrier.clone();
    let g1 = gid.clone();
    let o1 = owner.clone();
    let h1 = thread::spawn(move || {
        b1.wait();
        block_on(s1.decide_join_request(&g1, &o1, "cand", true))
    });
    let s2 = state.clone();
    let b2 = barrier.clone();
    let g2 = gid.clone();
    let o2 = owner.clone();
    let h2 = thread::spawn(move || {
        b2.wait();
        block_on(s2.decide_join_request(&g2, &o2, "cand", false))
    });
    let r1 = h1.join().unwrap();
    let r2 = h2.join().unwrap();

    // 允许 Ok 或"reject 撞已 approved"的 Blocked；不得出现 Storage/NotFound 等半截错误。
    for r in [&r1, &r2] {
        if let Err(e) = r {
            let dbg = format!("{e:?}");
            assert!(
                dbg.contains("Blocked"),
                "unexpected concurrent error: {dbg}"
            );
        }
    }

    let members = member_count(&state, &gid).await;
    let status = join_request_status(&state, &gid, "cand")
        .await
        .expect("request row");
    match status.as_str() {
        "approved" => assert_eq!(members, 2, "approved 必须有成员行"),
        "rejected" => assert_eq!(members, 1, "rejected 必须无成员行（owner 之外）"),
        other => panic!("unexpected terminal status {other}"),
    }
}

// ---------------------------------------------------------------------------
// 任务 2：join_by_token 覆盖 rejected / 并发重复。
// ---------------------------------------------------------------------------

#[tokio::test]
async fn token_join_rejected_never_reopens_pending() {
    let (state, app, gid, owner, owner_tok) = setup_group().await;
    set_approval(&state, &gid, true).await;
    seed_invite(
        &state,
        &gid,
        "tokrej01",
        &owner,
        wxlike_core::types::now_ms() as i64,
    )
    .await;
    let (cand, cand_tok) = signup(&app, "cand").await;

    // 首次 token 入群 → pending。
    let (st, body) = join_by_token_http(&app, "tokrej01", &cand_tok).await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["state"].as_str(), Some("pending"));

    // 管理员驳回。
    state
        .decide_join_request(&gid, &owner, &cand, false)
        .await
        .unwrap();
    assert_eq!(
        join_request_status(&state, &gid, &cand).await.as_deref(),
        Some("rejected")
    );

    // 被拒后重复 token 入群：永远 403，状态不回退。
    for _ in 0..3 {
        let (st, body) = join_by_token_http(&app, "tokrej01", &cand_tok).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "rejected token join must be 403: {body}"
        );
    }
    assert_eq!(
        join_request_status(&state, &gid, &cand).await.as_deref(),
        Some("rejected")
    );
    assert!(!roster_ids(&app, &owner_tok, &gid).await.contains(&cand));
}

#[tokio::test]
async fn token_join_pending_is_idempotent_under_concurrency() {
    let (state, app, gid, owner, _owner_tok) = setup_group().await;
    set_approval(&state, &gid, true).await;
    seed_invite(
        &state,
        &gid,
        "tokpend01",
        &owner,
        wxlike_core::types::now_ms() as i64,
    )
    .await;
    // signup 返回服务端生成的 user_id（非显示名 "cand2"），后续 SQL 必须绑定该 id。
    let (cand, cand_tok) = signup(&app, "cand2").await;

    let mut handles = Vec::new();
    for _ in 0..8 {
        let app = app.clone();
        let tok = cand_tok.clone();
        handles.push(tokio::spawn(async move {
            join_by_token_http(&app, "tokpend01", &tok).await
        }));
    }
    let mut pending = 0usize;
    for h in handles {
        let (st, body) = h.await.unwrap();
        assert_eq!(st, StatusCode::OK, "{body}");
        if body["state"].as_str() == Some("pending") {
            pending += 1;
        }
    }
    assert!(pending >= 1, "至少一个请求落到 pending");
    // 只有一条申请行、没有成员行（审批开）。
    let c = state.db().acquire();
    let req_rows: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM group_join_requests WHERE group_id = ?1 AND user_id = ?2",
            params![gid, cand],
            |r| r.get(0),
        )
        .await
        .unwrap();
    assert_eq!(req_rows, 1, "并发 token 入群不得产生重复申请行");
    assert_eq!(member_count(&state, &gid).await, 1, "审批开时不应直接入群");
}

// ---------------------------------------------------------------------------
// 任务 3：成员上限并发突破。
// ---------------------------------------------------------------------------

#[tokio::test]
async fn add_members_concurrent_never_exceeds_cap() {
    let (state, _app, gid, owner, _owner_tok) = setup_group().await;

    // owner 已占 1 个名额；再塞 997 个成员 → 998，距上限 2。
    for i in 0..997 {
        let uid = format!("cap{i:04}");
        seed_user(&state, &uid).await;
        seed_member(&state, &gid, &uid, "member").await;
    }
    assert_eq!(member_count(&state, &gid).await, 998);

    // 8 个新用户并发各加 1 人：只允许成功到 1000。
    let mut new_users = Vec::new();
    for i in 0..8 {
        let uid = format!("new{i:02}");
        seed_user(&state, &uid).await;
        new_users.push(uid);
    }
    let barrier = Arc::new(Barrier::new(8));
    let mut handles = Vec::new();
    for uid in new_users {
        let s = state.clone();
        let b = barrier.clone();
        let g = gid.clone();
        let o = owner.clone();
        handles.push(thread::spawn(move || {
            b.wait();
            block_on(s.add_members(&g, &o, &[uid]))
        }));
    }
    let mut ok = 0usize;
    let mut cap_err = 0usize;
    for h in handles {
        match h.join().unwrap() {
            Ok(n) => {
                assert_eq!(n, 1);
                ok += 1;
            }
            Err(e) => {
                let dbg = format!("{e:?}");
                assert!(dbg.contains("group member limit exceeded"), "got {dbg}");
                cap_err += 1;
            }
        }
    }
    assert_eq!(ok, 2, "998 + 2 到上限");
    assert_eq!(cap_err, 6, "其余并发请求被上限拒绝");
    assert_eq!(member_count(&state, &gid).await, MAX_MEMBERS);
}

#[tokio::test]
async fn add_members_oversized_batch_rolls_back_whole() {
    let (state, _app, gid, owner, _owner_tok) = setup_group().await;
    // owner + 998 = 999；一批 5 人 → 1004 超限，整批回滚。
    for i in 0..998 {
        let uid = format!("batch{i:04}");
        seed_user(&state, &uid).await;
        seed_member(&state, &gid, &uid, "member").await;
    }
    assert_eq!(member_count(&state, &gid).await, 999);
    let ids: Vec<String> = (0..5).map(|i| format!("over{i}")).collect();
    for u in &ids {
        seed_user(&state, u).await;
    }
    let err = state.add_members(&gid, &owner, &ids).await.unwrap_err();
    assert!(format!("{err:?}").contains("group member limit exceeded"));
    assert_eq!(
        member_count(&state, &gid).await,
        999,
        "超限批次不得半批落库"
    );
}

#[tokio::test]
async fn add_members_non_manager_actor_is_forbidden_and_writes_nothing() {
    let (state, _app, gid, _owner, _owner_tok) = setup_group().await;
    // owner 建群；直接 SQL 造一名 admin、一名普通成员与若干待加入用户。
    seed_user(&state, "a1").await;
    seed_user(&state, "m1").await;
    for u in ["newu", "newu2", "newu3", "newu4"] {
        seed_user(&state, u).await;
    }
    seed_member(&state, &gid, "a1", "admin").await;
    seed_member(&state, &gid, "m1", "member").await;

    // admin 合法加人成功（验证合法 owner/admin 的行为与返回类型不变）。
    let added = state
        .add_members(&gid, "a1", &["newu".to_string()])
        .await
        .unwrap();
    assert_eq!(added, 1);
    assert!(member_exists(&state, &gid, "newu").await);

    // 事务外检查通过后、进入事务前被降权为普通成员：add_members 必须 403 且不写入。
    // 事务内复查由 groups/core.rs 的 assert_manager_in_tx 单测确定性覆盖。
    {
        let c = state.db().acquire();
        c.execute(
            "UPDATE group_members SET role = 'member' WHERE group_id = ?1 AND user_id = 'a1'",
            params![gid],
        )
        .await
        .unwrap();
    }
    let err = state
        .add_members(&gid, "a1", &["newu2".to_string()])
        .await
        .unwrap_err();
    assert!(
        format!("{err:?}").contains("Forbidden"),
        "demoted admin must be Forbidden: {err:?}"
    );
    assert!(
        !member_exists(&state, &gid, "newu2").await,
        "降权后不得写入新成员"
    );

    // 普通成员 actor 同样 403。
    let err = state
        .add_members(&gid, "m1", &["newu3".to_string()])
        .await
        .unwrap_err();
    assert!(
        format!("{err:?}").contains("Forbidden"),
        "plain member must be Forbidden: {err:?}"
    );
    assert!(!member_exists(&state, &gid, "newu3").await);

    // 被移除的 actor（已无成员行）同样 403。
    {
        let c = state.db().acquire();
        c.execute(
            "DELETE FROM group_members WHERE group_id = ?1 AND user_id = 'a1'",
            params![gid],
        )
        .await
        .unwrap();
    }
    let err = state
        .add_members(&gid, "a1", &["newu4".to_string()])
        .await
        .unwrap_err();
    assert!(
        format!("{err:?}").contains("Forbidden"),
        "removed actor must be Forbidden: {err:?}"
    );
    assert!(!member_exists(&state, &gid, "newu4").await);
}

// ---------------------------------------------------------------------------
// 任务 4：remove_member 末位管理员并发 + 权限矩阵。
// ---------------------------------------------------------------------------

#[tokio::test]
async fn remove_member_concurrent_last_two_admins_keeps_one() {
    let (state, _app, gid, owner, _owner_tok) = setup_group().await;
    for a in ["adm1", "adm2"] {
        seed_user(&state, a).await;
        seed_member(&state, &gid, a, "admin").await;
    }
    assert_eq!(admin_count(&state, &gid).await, 2);

    let barrier = Arc::new(Barrier::new(2));
    let s1 = state.clone();
    let b1 = barrier.clone();
    let g1 = gid.clone();
    let o1 = owner.clone();
    let h1 = thread::spawn(move || {
        b1.wait();
        block_on(s1.remove_member(&g1, &o1, "adm1"))
    });
    let s2 = state.clone();
    let b2 = barrier.clone();
    let g2 = gid.clone();
    let o2 = owner.clone();
    let h2 = thread::spawn(move || {
        b2.wait();
        block_on(s2.remove_member(&g2, &o2, "adm2"))
    });
    let r1 = h1.join().unwrap();
    let r2 = h2.join().unwrap();
    let mut ok = 0;
    let mut last_admin_err = 0;
    for r in [&r1, &r2] {
        match r {
            Ok(()) => ok += 1,
            Err(e) => {
                let dbg = format!("{e:?}");
                assert!(dbg.contains("last admin"), "got {dbg}");
                last_admin_err += 1;
            }
        }
    }
    assert_eq!(ok, 1, "恰好移除一名 admin");
    assert_eq!(last_admin_err, 1, "另一名被最后管理员保护拒绝");
    assert_eq!(admin_count(&state, &gid).await, 1, "不得删光管理员");
    // 初始 owner+adm1+adm2=3；并发移除恰一名 admin 成功，终态 owner + 剩余 1 名 admin = 2。
    assert_eq!(member_count(&state, &gid).await, 2, "owner + 剩余 admin");
}

#[tokio::test]
async fn remove_member_permission_matrix() {
    let (state, _app, gid, owner, _owner_tok) = setup_group().await;
    seed_user(&state, "a1").await;
    seed_user(&state, "a2").await;
    seed_user(&state, "m1").await;
    seed_user(&state, "m2").await;
    seed_user(&state, "outsider").await;
    seed_user(&state, "selfleave").await;
    seed_member(&state, &gid, "a1", "admin").await;
    seed_member(&state, &gid, "a2", "admin").await;
    seed_member(&state, &gid, "m1", "member").await;
    seed_member(&state, &gid, "m2", "member").await;
    seed_member(&state, &gid, "selfleave", "member").await;

    // admin 不能移除另一个 admin（403）。
    let err = state.remove_member(&gid, "a1", "a2").await.unwrap_err();
    assert!(format!("{err:?}").contains("Forbidden"), "got {err:?}");

    // owner 先删 a2，再删 a1 时 a1 是最后一名 admin → 拒绝。
    state.remove_member(&gid, &owner, "a2").await.unwrap();
    let err = state.remove_member(&gid, &owner, "a1").await.unwrap_err();
    assert!(format!("{err:?}").contains("last admin"), "got {err:?}");

    // 普通成员不能踢人（403）。
    let err = state.remove_member(&gid, "m1", "m2").await.unwrap_err();
    assert!(format!("{err:?}").contains("Forbidden"), "got {err:?}");

    // 非成员 actor → 404（不泄露存在性）。
    let err = state
        .remove_member(&gid, "outsider", "m1")
        .await
        .unwrap_err();
    assert!(format!("{err:?}").contains("NotFound"), "got {err:?}");

    // 目标不存在 → 404。
    let err = state
        .remove_member(&gid, &owner, "ghost")
        .await
        .unwrap_err();
    assert!(format!("{err:?}").contains("NotFound"), "got {err:?}");

    // 成员移除自己 = 退群：走 leave_group，成功且成员行删除。
    state
        .remove_member(&gid, "selfleave", "selfleave")
        .await
        .unwrap();
    // 初始 6 人（owner/a1/a2/m1/m2/selfleave）；a2 与 selfleave 各删 1 → 4。
    assert_eq!(member_count(&state, &gid).await, 4);
}

#[tokio::test]
async fn missing_group_decide_and_leave_return_forbidden() {
    let state = platform();

    // 群不存在：decide_join_request 旧 assert_manager 语义为 403（而非 404）。
    let err = state
        .decide_join_request("nosuchgroup", "owner", "cand", true)
        .await
        .unwrap_err();
    assert!(format!("{err:?}").contains("Forbidden"), "got {err:?}");

    // 群不存在：leave_group 旧 role_of 语义为 403（而非 404）。
    let err = state.leave_group("nosuchgroup", "owner").await.unwrap_err();
    assert!(format!("{err:?}").contains("Forbidden"), "got {err:?}");
}
