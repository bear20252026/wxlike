//! 由内联 `#[cfg(test)] mod tests` 外迁的单元测试；同 crate，`super::*` 可见生产项。

use super::*;
use crate::testing::db;

fn patch_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn local_prefs_never_touch_the_db() {
    let conn = db();
    let mut local = LocalPrefs::default();
    local.apply(&serde_json::json!({"theme": "dark", "font_scale": 1.15}));
    assert_eq!(local.theme, "dark");
    assert!((local.font_scale - 1.15).abs() < f32::EPSILON);
    let rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM identity_pref", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 0, "本地偏好不得落服务端库");
}

#[test]
fn patch_is_field_level_and_syncs_incrementally() {
    let conn = db();
    let head = head_seq_with(&crate::sqlport::SqliteExec(&conn), "u1").unwrap();
    assert_eq!(head, 0);
    patch(
        &conn,
        "u1",
        &patch_of(&[("notify.dm", "off")]),
        "dev-a",
        1_000,
    )
    .unwrap();
    let after_first = head_seq_with(&crate::sqlport::SqliteExec(&conn), "u1").unwrap();
    patch(
        &conn,
        "u1",
        &patch_of(&[("privacy.discover_by_phone", "off")]),
        "dev-b",
        2_000,
    )
    .unwrap();
    let delta = since_with(&crate::sqlport::SqliteExec(&conn), "u1", after_first, 100).unwrap();
    assert_eq!(delta.len(), 1);
    assert_eq!(delta[0].key, "privacy.discover_by_phone");
    assert_eq!(delta[0].device_id, "dev-b");

    let prefs = get_with(&crate::sqlport::SqliteExec(&conn), "u1").unwrap();
    assert!(!prefs.get_bool("notify.dm", true));
    assert!(!prefs.get_bool("privacy.discover_by_phone", true));
    assert!(
        prefs.get_bool("notify.group", true),
        "未设置的键用产品默认值"
    );
}

#[test]
fn patch_is_idempotent_and_validated() {
    let conn = db();
    let p = patch_of(&[("general.language", "zh-CN")]);
    let a = patch(&conn, "u1", &p, "dev-a", 1_000).unwrap();
    let b = patch(&conn, "u1", &p, "dev-a", 2_000).unwrap();
    assert_eq!(a.values, b.values);
    assert!(
        matches!(
            patch(&conn, "u1", &patch_of(&[("theme", "dark")]), "dev-a", 3_000),
            Err(IdError::BadInput("pref key"))
        ),
        "主题是本地偏好，不能走服务端通道"
    );
    assert!(matches!(
        patch(
            &conn,
            "u1",
            &patch_of(&[("notify.dm", "o\u{7}ff")]),
            "dev-a",
            3_000
        ),
        Err(IdError::BadInput("pref value"))
    ));
}

#[test]
fn export_job_lifecycle_and_single_use_link() {
    let conn = db();
    let job = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();
    assert_eq!(job.status, JobStatus::Queued);
    let again = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_100).unwrap();
    assert_eq!(again.id, job.id, "重复申请不重复打包");
    let claimed = claim_with(&crate::sqlport::SqliteExec(&conn), 1_200)
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, job.id);
    assert!(
        claim_with(&crate::sqlport::SqliteExec(&conn), 1_300)
            .unwrap()
            .is_none(),
        "同一条不会被取两次"
    );
    finish_with(
        &crate::sqlport::SqliteExec(&conn),
        &job.id,
        "/tmp/export.zip",
        4_096,
        1_400,
    )
    .unwrap();

    let link = export_link_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_500).unwrap();
    assert_eq!(
        redeem_link_with(&crate::sqlport::SqliteExec(&conn), &link, 1_600).unwrap(),
        "/tmp/export.zip"
    );
    assert!(matches!(
        redeem_link_with(&crate::sqlport::SqliteExec(&conn), &link, 1_700),
        Err(IdError::Unauthorized(_))
    ));
    let stale = export_link_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_800).unwrap();
    assert!(matches!(
        redeem_link_with(
            &crate::sqlport::SqliteExec(&conn),
            &stale,
            1_800 + EXPORT_LINK_TTL_MS + 1
        ),
        Err(IdError::Unauthorized(_))
    ));
}

#[test]
fn link_is_scoped_to_owner() {
    let conn = db();
    let job = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();
    claim_with(&crate::sqlport::SqliteExec(&conn), 1_100).unwrap();
    finish_with(
        &crate::sqlport::SqliteExec(&conn),
        &job.id,
        "/tmp/x.zip",
        1,
        1_200,
    )
    .unwrap();
    assert!(matches!(
        export_link_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u2", 1_300),
        Err(IdError::Forbidden(_))
    ));
}

#[test]
fn delete_revokes_every_session_first() {
    let conn = db();
    let reg = crate::device::Registration {
        platform: "ios".into(),
        ..Default::default()
    };
    crate::device::register_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        "dev-aaaa1111",
        &reg,
        1_000,
    )
    .unwrap();
    let grant = crate::session::open_default(
        &conn,
        "u1",
        "dev-aaaa1111",
        crate::Audience::User,
        "",
        1_000,
    )
    .unwrap();
    crate::step_up::grant_default_with(
        &crate::sqlport::SqliteExec(&conn),
        "u1",
        &grant.sid,
        "account.delete",
        1_000,
    )
    .unwrap();
    let job = request_delete_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_100).unwrap();
    assert_eq!(job.kind, JobKind::Delete);
    assert!(crate::session::authenticate_with(
        &crate::sqlport::SqliteExec(&conn),
        &grant.access_token,
        crate::Audience::User,
        1_200
    )
    .is_err());
    assert!(
        crate::refresh::find_with(&crate::sqlport::SqliteExec(&conn), &grant.refresh_token)
            .unwrap()
            .unwrap()
            .revoked_at
            .is_some()
    );
    assert_eq!(
        list_with(&crate::sqlport::SqliteExec(&conn), "u1")
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn fail_marks_reason() {
    let conn = db();
    let job = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();
    claim_with(&crate::sqlport::SqliteExec(&conn), 1_100).unwrap();
    fail_with(
        &crate::sqlport::SqliteExec(&conn),
        &job.id,
        "storage unavailable",
        1_200,
    )
    .unwrap();
    let after = job_by_id(&conn, &job.id);
    assert_eq!(after.status, JobStatus::Failed);
    assert!(after.error.contains("storage"));
}

#[test]
fn cancel_only_stops_a_queued_export() {
    let conn = db();
    let job = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();

    // 别人的作业与不存在同形
    assert!(matches!(
        cancel_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u2", 1_050),
        Err(IdError::NotFound("job"))
    ));

    let after = cancel_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_100).unwrap();
    assert_eq!(after.status, JobStatus::Cancelled);
    // 取消之后 worker 再也领不到它
    assert!(claim_with(&crate::sqlport::SqliteExec(&conn), 1_200)
        .unwrap()
        .is_none());
    // 重复取消：已经离开队列，如实拒绝，不"再成功一次"
    assert!(matches!(
        cancel_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_300),
        Err(IdError::Conflict("job already left the queue"))
    ));
    // 排队状态没被"复活"
    assert_eq!(job_by_id(&conn, &job.id).status, JobStatus::Cancelled);
    // 取消之后再申请是一条新作业（那条不算在排）
    let fresh = request_export_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_400).unwrap();
    assert_ne!(fresh.id, job.id);
}

#[test]
fn cancel_refuses_a_delete_because_revocation_is_irreversible() {
    let conn = db();
    let job = request_delete_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000).unwrap();
    assert!(matches!(
        cancel_with(&crate::sqlport::SqliteExec(&conn), &job.id, "u1", 1_100),
        Err(IdError::Conflict("deletion cannot be cancelled"))
    ));
    // 拒绝不改状态：它仍然在排，等 worker 清理
    assert_eq!(job_by_id(&conn, &job.id).status, JobStatus::Queued);
    // 已经 running 的导出同样不能取消（正在写产物）
    let exp = request_export_with(&crate::sqlport::SqliteExec(&conn), "u2", 1_500).unwrap();
    // 队首是上面那条 delete 作业（requested_at 更早），先领走它再领导出
    claim_with(&crate::sqlport::SqliteExec(&conn), 1_600)
        .unwrap()
        .expect("领走 delete");
    let claimed = claim_with(&crate::sqlport::SqliteExec(&conn), 1_700)
        .unwrap()
        .expect("领走 export");
    assert_eq!(claimed.id, exp.id);
    assert!(matches!(
        cancel_with(&crate::sqlport::SqliteExec(&conn), &exp.id, "u2", 1_800),
        Err(IdError::Conflict("job already left the queue"))
    ));
}

/// 同步游标语义（阶段二客户端同步引擎的域内依据）：
/// * `since` 严格大于（`seq > since`），升序返回，不含游标所在行；
/// * 同一 `since` 重放结果完全一致（只读、幂等）；
/// * 推进到 head 后返回空，客户端据此判断"已追平"；
/// * 分页时下一页游标取本页最后一条 `seq`，不能直接跳 head（否则漏页）。
#[test]
fn sync_cursor_is_exclusive_ascending_replayable_and_pageable() {
    let conn = db();
    let exec = crate::sqlport::SqliteExec(&conn);
    patch(&conn, "u1", &patch_of(&[("notify.dm", "off")]), "d1", 1_000).unwrap();
    patch(
        &conn,
        "u1",
        &patch_of(&[("notify.group", "on")]),
        "d1",
        2_000,
    )
    .unwrap();
    patch(
        &conn,
        "u1",
        &patch_of(&[("notify.preview", "off")]),
        "d2",
        3_000,
    )
    .unwrap();

    let all = since_with(&exec, "u1", 0, 100).unwrap();
    assert_eq!(all.len(), 3);
    assert_eq!(all.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![1, 2, 3]);

    // 严格排他：since=1 只返回 seq 2、3。
    let after_one = since_with(&exec, "u1", 1, 100).unwrap();
    assert_eq!(
        after_one.iter().map(|r| r.seq).collect::<Vec<_>>(),
        vec![2, 3]
    );

    // 幂等重放：同一 since 再读一次，结果不变。
    let replay = since_with(&exec, "u1", 1, 100).unwrap();
    assert_eq!(replay.len(), 2);
    assert_eq!(replay.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![2, 3]);

    // 追平：head=3，since=3 → 空。
    let head = head_seq_with(&exec, "u1").unwrap();
    assert_eq!(head, 3);
    assert!(since_with(&exec, "u1", head, 100).unwrap().is_empty());

    // 分页：limit=2 取 seq1、2；下一页游标必须是最后一条 seq=2（不是 head=3）。
    let page = since_with(&exec, "u1", 0, 2).unwrap();
    assert_eq!(page.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![1, 2]);
    let next_since = page.last().unwrap().seq;
    assert_eq!(next_since, 2);
    let next_page = since_with(&exec, "u1", next_since, 2).unwrap();
    assert_eq!(next_page.iter().map(|r| r.seq).collect::<Vec<_>>(), vec![3]);
}

/// 偏好是 upsert-only：同一 key 改成不同值会产生**新 seq** 并替换值，旧值不保留；
/// 相同值重复提交幂等不推进。本端口没有删除接口，"删除"在在线 HTTP 面的表达以
/// platform `/api/preferences/sync` 实现为准（见报告同步游标语义表），不臆造墓碑。
#[test]
fn same_key_update_advances_seq_and_replaces_value() {
    let conn = db();
    let exec = crate::sqlport::SqliteExec(&conn);
    patch(&conn, "u1", &patch_of(&[("notify.dm", "off")]), "d1", 1_000).unwrap();
    let first_head = head_seq_with(&exec, "u1").unwrap();
    patch(&conn, "u1", &patch_of(&[("notify.dm", "on")]), "d2", 2_000).unwrap();
    let second_head = head_seq_with(&exec, "u1").unwrap();
    assert!(second_head > first_head, "值变更必须推进 seq");

    let delta = since_with(&exec, "u1", first_head, 10).unwrap();
    assert_eq!(delta.len(), 1);
    assert_eq!(delta[0].key, "notify.dm");
    assert_eq!(delta[0].value, "on");

    let current = get_with(&exec, "u1").unwrap();
    assert!(current.get_bool("notify.dm", false), "最新值应为 on/true");

    // 相同值重复提交：合并后的全量结果一致（结果幂等，见
    // `patch_is_idempotent_and_validated`）。注意本参考端口的 SQLite 适配层
    // 对重复 patch 仍会重写一行并分配新 seq（值不变但产生一条变更流）；
    // 在线 `/api/preferences/sync` 的权威游标/幂等口径以 platform 实现为准，
    // 阶段二客户端不得把"重复提交产生的新 seq"误当成真实字段变更。
    let repeated = patch(&conn, "u1", &patch_of(&[("notify.dm", "on")]), "d2", 3_000).unwrap();
    let merged = get_with(&exec, "u1").unwrap();
    assert_eq!(
        repeated.values.get("notify.dm").map(String::as_str),
        Some("on")
    );
    assert!(merged.get_bool("notify.dm", false));
}

fn job_by_id(conn: &Connection, id: &str) -> Job {
    job_with(&crate::sqlport::SqliteExec(conn), id)
        .unwrap()
        .unwrap()
}

#[path = "../../tests/common/pg.rs"]
mod pg;

/// #684 3B-2b：偏好字段补丁与导出作业生命周期在真实 PostgreSQL 上的 parity。
#[test]
fn postgres_preferences_patch_and_export_job_lifecycle() {
    let Some(()) = pg::with_pg(|exec| {
        let user = pg::unique_tag("pg-pref");
        pg::seed_user(exec, &user, 1_000);
        let mut patch = std::collections::BTreeMap::new();
        patch.insert("notify.dm".to_string(), "false".to_string());
        let prefs = patch_with(exec, &user, &patch, "dev-pg", 1_000).expect("patch on pg");
        assert!(!prefs.get_bool("notify.dm", true));

        let job = request_export_with(exec, &user, 1_100).expect("export job on pg");
        assert!(matches!(job.status, crate::preferences::JobStatus::Queued));
        let fetched = job_with(exec, &job.id)
            .expect("job row")
            .expect("job exists");
        assert_eq!(fetched.kind, crate::preferences::JobKind::Export);

        let cancelled = cancel_with(exec, &job.id, &user, 1_200).expect("cancel on pg");
        assert!(matches!(
            cancelled.status,
            crate::preferences::JobStatus::Cancelled
        ));
        pg::cleanup_user(exec, &user);
    }) else {
        return;
    };
}
