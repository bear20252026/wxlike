//! 群二维码/邀请加入判定平台方法（供 `POST /api/v1/qr` 的 group target 复用）。
//!
//! 覆盖：存在性、解散、public/private、是否已是成员、是否需要审批、
//! 综合 `joinable` 与便捷方法 `may_join_by_qr`。discovery_mount 不在本代理
//! 修改范围，这里只保证群侧权威判定可被复用。

use super::*;
// #684 3B-2f：GroupMembership 门面 trait 已迁到 server relations_mount；
// 经根模块 `use common::PlatformRelExt` 提供的扩展方法调用。

#[tokio::test]
async fn qr_joinability_matrix() {
    let (state, app, _rec) = mk_app().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, _) = signup(&app, "bob").await;
    let (stranger, _) = signup(&app, "carol").await;
    let id = create(&app, &at, "g", std::slice::from_ref(&bob)).await;

    // 陌生人：群存在、未解散、public、非成员、审批关 → 可凭邀请加入
    let j = state.group_qr_joinability(&id, &stranger).await.unwrap();
    assert!(j.exists);
    assert!(!j.dissolved);
    assert_eq!(j.visibility, "public");
    assert!(!j.already_member);
    assert!(!j.approval_required);
    assert!(j.joinable);
    assert!(state.may_join_by_qr(&id, &stranger).await.unwrap());

    // 已是成员 → 不可再"加入"
    let j = state.group_qr_joinability(&id, &bob).await.unwrap();
    assert!(j.already_member);
    assert!(!j.joinable);
    assert!(!state.may_join_by_qr(&id, &bob).await.unwrap());

    // 开启审批：仍 joinable，但 approval_required=true（token 入群转 pending）
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/approval"),
            Some(json!({ "on": true })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let j = state.group_qr_joinability(&id, &stranger).await.unwrap();
    assert!(j.approval_required);
    assert!(j.joinable);

    // 改为 private：可见性回显 private（QR 签发侧据此决定是否允许生成）
    let (status, _) = call(
        &app,
        req(
            "PUT",
            &format!("/api/groups/{id}/visibility"),
            Some(json!({ "visibility": "private" })),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let j = state.group_qr_joinability(&id, &stranger).await.unwrap();
    assert_eq!(j.visibility, "private");

    // 解散后不可加入
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/groups/{id}/dissolve"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let j = state.group_qr_joinability(&id, &stranger).await.unwrap();
    assert!(j.dissolved);
    assert!(!j.joinable);
    assert!(!state.may_join_by_qr(&id, &stranger).await.unwrap());

    // 不存在的群：exists=false、joinable=false，不报错
    let j = state
        .group_qr_joinability("gnope", &stranger)
        .await
        .unwrap();
    assert!(!j.exists);
    assert!(!j.joinable);
    assert_eq!(j.visibility, "");

    let _ = alice;
}
