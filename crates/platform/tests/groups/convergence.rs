//! 方向 3（#571）收敛回归：`repo/groups.rs` 读模型下沉到
//! `wxlike_relations::group::*_via` 后，HTTP 面的等价行为必须保持。
//!
//! 覆盖：
//! * `/api/groups/mine` 汇总（JOIN + 成员数相关子查询，经 `group_summary_via`）；
//! * 群资料 / 全量名单（`group_header_via` / `group_members_via`）；
//! * 解散软删后读模型保留（summary / 名单仍在，解散排除只发生在入群闸门）；
//! * 成员端点权限不变（非成员 403，而非空列表）；
//! * 死游标空页（`group_members_page_via` 的游标缺失 → 空页）。
//!
//! all_muted / approval / announcement 的 HTTP 往返与权限由
//! `tests/groups_admin/suite.rs` 覆盖（同一批 via 端口）；成员分页 / 排序由
//! `cache_idempotency_paging.rs` 覆盖；解散入群闸门由 `qr_joinability.rs` 覆盖。

use super::*;

#[tokio::test]
async fn mine_summary_and_group_info_roundtrip_through_converged_reads() {
    let (_state, app, _rec) = mk_app().await;
    let (alice, ta) = signup(&app, "alice").await;
    let (bob, _tb) = signup(&app, "bob").await;
    let (carol, _tc) = signup(&app, "carol").await;

    let g1 = create(&app, &ta, "team-one", std::slice::from_ref(&bob)).await;
    let g2 = create(&app, &ta, "team-two", &[bob.clone(), carol.clone()]).await;

    // /api/groups/mine 走 group_summary_via：成员数相关子查询 + 我的角色。
    let (status, body) = call(&app, req("GET", "/api/groups/mine", None, Some(&ta))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mine = body.as_array().expect("mine array");
    let find = |gid: &str| {
        mine.iter()
            .find(|g| g["id"].as_str() == Some(gid))
            .unwrap_or_else(|| panic!("group {gid} missing from /mine: {body}"))
    };
    let g1row = find(&g1);
    assert_eq!(g1row["owner_uid"], json!(alice));
    assert_eq!(g1row["my_role"], json!("owner"));
    assert_eq!(g1row["member_count"], json!(2), "alice + bob");
    let g2row = find(&g2);
    assert_eq!(g2row["member_count"], json!(3), "alice + bob + carol");
    assert_eq!(g2row["my_role"], json!("owner"));

    // 群资料 + 全量名单走 group_header_via / group_members_via。
    let (status, info) = call(
        &app,
        req("GET", &format!("/api/groups/{g1}"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{info}");
    assert_eq!(info["name"], json!("team-one"));
    assert_eq!(info["owner_uid"], json!(alice));
    assert_eq!(info["dissolved"], json!(false));
    assert_eq!(info["visibility"], json!("public"));
    let members = info["members"].as_array().expect("members array");
    assert_eq!(members.len(), 2);
    assert!(members
        .iter()
        .any(|m| m["user_id"] == json!(bob) && m["role"] == json!("member")));

    // 显式 limit 走分页端口（limit 足够大时与全量一致）。
    let page = members_page(&app, &ta, format!("/api/groups/{g1}/members?limit=100")).await;
    assert_eq!(page.len(), 2);
}

#[tokio::test]
async fn dissolved_group_reads_are_retained_but_member_endpoint_stays_guarded() {
    let (_state, app, _rec) = mk_app().await;
    let (_alice, ta) = signup(&app, "alice").await;
    let (bob, tb) = signup(&app, "bob").await;
    let (_carol, tc) = signup(&app, "carol").await;
    let gid = create(&app, &ta, "old-team", std::slice::from_ref(&bob)).await;

    // 群主解散（软删：group_meta.dissolved_at，成员行保留）。
    let (status, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{gid}/dissolve"),
            None,
            Some(&ta),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "dissolve: {body}");

    // 汇总读模型不做 dissolved 过滤：解散后仍在 /mine（平台历史口径，
    // 解散排除发生在入群 / 扫码闸门，而非群列表）。
    let (status, mine) = call(&app, req("GET", "/api/groups/mine", None, Some(&ta))).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert!(
        mine.as_array()
            .unwrap()
            .iter()
            .any(|g| g["id"].as_str() == Some(&gid)),
        "dissolved group stays in /mine summary: {mine}"
    );

    // 群主仍可读群资料：dissolved=true，名单保留（group_meta_via / group_members_via）。
    let (status, info) = call(
        &app,
        req("GET", &format!("/api/groups/{gid}"), None, Some(&ta)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{info}");
    assert_eq!(info["dissolved"], json!(true));
    assert_eq!(info["members"].as_array().unwrap().len(), 2);

    // 成员仍可列名单（list_members 只校验成员身份，不拦解散态）。
    let (status, members) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{gid}/members"),
            None,
            Some(&tb),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{members}");
    assert_eq!(members.as_array().unwrap().len(), 2);

    // 非成员拿 403 而不是空列表（权限不变，防止下沉时把 NotFound/空集折成 200）。
    let (status, _) = call(
        &app,
        req(
            "GET",
            &format!("/api/groups/{gid}/members"),
            None,
            Some(&tc),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = call(
        &app,
        req("GET", &format!("/api/groups/{gid}"), None, Some(&tc)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 死游标（游标用户不在群里）→ 空页，不从头返回（group_members_page_via）。
    let page = members_page(
        &app,
        &ta,
        format!("/api/groups/{gid}/members?after_user=ghost"),
    )
    .await;
    assert!(
        page.is_empty(),
        "dead cursor must yield an empty page: {page:?}"
    );
}
