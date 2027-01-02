//! 写操作（D3）：`/api/op/{op}` 的准入、授权、载荷归一、上游转发与拒绝留痕。

use axum::extract::{Path, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::accounts::{OpRecord, OpStatus, Session};
use crate::auth::AdminAuth;
use crate::auth::{self, ModerationMode, Op};
use crate::error::{AdminError, Result};
use wxlike_platform::extract::ApiJson;

use super::reads::to_value;
use super::Shared;

/// 留痕 detail 的截断标记。上游响应体是"回显"，可以截；
/// 判定字段（op / target / status）本身永不截。
const CAP_MARKER: &str = "…(截断)";

/// 一次操作的请求体。形状由目录里的 `payload` 决定，多余的键忽略。
#[derive(Clone, Debug, Default, Deserialize)]
struct OpBody {
    #[serde(default)]
    target: Option<String>,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    action: Option<serde_json::Value>,
    #[serde(default)]
    duration_ms: Option<u64>,
    #[serde(default)]
    mode: Option<String>,
}

#[derive(Serialize)]
pub(super) struct OpReply {
    op: &'static str,
    capability: &'static str,
    target: Option<String>,
    actor: String,
    /// 上游原样回显（工单流转后的 Ticket、对账报告等）。
    result: serde_json::Value,
    /// 本次留痕是否落库成功。false 必须让运维看到——留痕失败等于操作失去追责链。
    logged: bool,
}

/// ADR-28：前段（准入/授权/载荷/拒绝留痕）与后段（结果留痕）各自整段进
/// 阻塞池；上游转发的 await 留在 async。拒绝留痕与错误转述语义不变。
pub(super) async fn run_op(
    State(app): State<Shared>,
    incoming: AdminAuth,
    Path(op_id): Path<String>,
    body: ApiJson<serde_json::Value>,
) -> Result<Json<OpReply>> {
    let raw = body.0;
    let svc = app.clone();
    let prepared = run_op_prepare(&svc, &incoming, &op_id, &raw).await?;
    let (session, op, target, payload, label) = prepared;

    let outcome = execute_op(&app, op, target.as_deref(), payload, &session.actor).await;

    // 先分类留痕，再把**原始错误**抛出去：平台拒绝的理由（409 非法流转 / 404 没有
    // 这条工单）必须原样到达操作者，不能被 adminx 二次加工成"上游失败"。
    let (status, detail, result) = classify_outcome(&outcome);
    let rec = OpRecord {
        account_id: session.account_id.clone(),
        actor: session.actor.clone(),
        op: op.id.to_string(),
        capability: op.capability.as_str().to_string(),
        target: target.clone().unwrap_or_default(),
        upstream: label,
        status,
        detail,
        mfa: session.mfa,
    };
    let logged = svc.accounts.log_op(&rec).await.is_ok();
    if !logged {
        tracing::error!(op = %op.id, "留痕写入失败：这次操作将无法追责");
    }
    let (outcome, op, target, session, result) = (outcome, op, target, session, result);

    match outcome {
        Ok(_reply) => Ok(Json(OpReply {
            op: op.id,
            capability: op.capability.as_str(),
            target,
            actor: session.actor,
            result,
            logged,
        })),
        Err(err) => Err(err),
    }
}

/// #683：按目录 op id 进程内直调平台领域 API（不再转发 HTTP）。
async fn execute_op(
    app: &Shared,
    op: &'static Op,
    target: Option<&str>,
    payload: Option<serde_json::Value>,
    actor: &str,
) -> Result<serde_json::Value> {
    let platform = app
        .platform()
        .cloned()
        .ok_or_else(|| AdminError::upstream(0, "连不上平台（未装配进程内平台句柄）"))?;
    // 与旧 HTTP 面同一条信任边界：平台静态管理令牌必须匹配（不匹配即 403）。
    if !wxlike_platform::AdminAccess::admin_ok(
        platform.as_ref(),
        Some(app.config().platform_token.as_str()),
    ) {
        return Err(AdminError::upstream(403, "platform admin token refused"));
    }
    let target = target.unwrap_or_default().to_string();
    let actor = actor.to_string();
    let payload = payload.unwrap_or(serde_json::Value::Null);
    let op_id = op.id;
    let platform = platform.clone();
    let target = target.clone();
    let actor = actor.clone();
    let payload = payload.clone();
    let as_json = |value: serde_json::Value| -> Result<serde_json::Value> { Ok(value) };
    use wxlike_platform::{AdminOpsDesk, ModerationDesk, ReportDesk};
    match op_id {
        "report.triage" => {
            let note = payload.get("note").and_then(|v| v.as_str()).unwrap_or("");
            let ticket = platform
                .triage_report(&target, &actor, note)
                .await
                .map_err(map_platform_err)?;
            as_json(serde_json::to_value(ticket)?)
        }
        "report.act" => {
            let action = action_from_payload(&payload)?;
            let note = payload.get("note").and_then(|v| v.as_str()).unwrap_or("");
            let ticket = platform
                .act_on_report(&target, &actor, action, note)
                .await
                .map_err(map_platform_err)?;
            as_json(serde_json::to_value(ticket)?)
        }
        "report.close" => {
            let note = payload.get("note").and_then(|v| v.as_str()).unwrap_or("");
            let ticket = platform
                .close_report(&target, &actor, note)
                .await
                .map_err(map_platform_err)?;
            as_json(serde_json::to_value(ticket)?)
        }
        "report.reject" => {
            let note = payload.get("note").and_then(|v| v.as_str()).unwrap_or("");
            let ticket = platform
                .reject_report(&target, &actor, note)
                .await
                .map_err(map_platform_err)?;
            as_json(serde_json::to_value(ticket)?)
        }
        "moderation.release" => {
            let item = platform
                .release_moderated(&target, &actor)
                .await
                .map_err(map_platform_err)?;
            as_json(serde_json::to_value(item)?)
        }
        "moderation.reject" => {
            let rejected = platform
                .reject_moderated(&target, &actor)
                .await
                .map_err(map_platform_err)?;
            Ok(serde_json::json!({"rejected": rejected}))
        }
        "moderation.mode" => {
            let mode = payload.get("mode").and_then(|v| v.as_str()).unwrap_or("");
            platform
                .moderation_mode_direct(mode, &actor)
                .await
                .map_err(|err| AdminError::upstream(err.status.as_u16(), err.message))
        }
        other => Err(AdminError::bad_input(format!(
            "目录里 {other:?} 没有进程内实现"
        ))),
    }
}

fn map_platform_err(err: wxlike_platform::PlatformError) -> AdminError {
    AdminError::upstream(err.status().as_u16(), err.to_string())
}

fn action_from_payload(payload: &serde_json::Value) -> Result<wxlike_report::Action> {
    let mut action = payload.clone();
    if let Some(map) = action.as_object_mut() {
        map.remove("note");
    }
    crate::accounts::parse_action(&action)
}

/// 上游结果 → 留痕三件套：状态、给运维看的一句话、工单上要回显的结构。
fn classify_outcome(outcome: &Result<serde_json::Value>) -> (OpStatus, String, serde_json::Value) {
    match outcome {
        Ok(body) => (OpStatus::Ok, echo(body), body.clone()),
        Err(AdminError::Upstream { status: 0, detail }) => (
            OpStatus::TransportError,
            detail.clone(),
            serde_json::Value::Null,
        ),
        Err(AdminError::Upstream { status, detail }) => (
            OpStatus::UpstreamError,
            format!("platform {status}: {detail}"),
            serde_json::Value::Null,
        ),
        Err(other) => (OpStatus::Denied, other.to_string(), serde_json::Value::Null),
    }
}

/// [`run_op_prepare`] 的结论：会话、目录条目、目标、载荷、上游路径、留痕标签。
/// 命名成一个类型而不是裸六元组——它要在阻塞池边界上来回搬，读的人得看得懂。
type PreparedOp = (
    Session,
    &'static Op,
    Option<String>,
    Option<serde_json::Value>,
    String,
);

/// 目标形状不合法：先留痕再原样返回（含路径穿越尝试）。
async fn target_denied(
    app: &Shared,
    session: &Session,
    op_id: &str,
    err: AdminError,
) -> AdminError {
    log_denied(
        app,
        session,
        op_id,
        auth::get(op_id)
            .map(|o| o.capability.as_str())
            .unwrap_or("unknown"),
        None,
        &err.to_string(),
    )
    .await;
    err
}

/// 授权被拒：留一条 `Denied` 记录，再映射成 HTTP 错误。
async fn authorize_denied(
    app: &Shared,
    session: &Session,
    op_id: &str,
    deny: auth::Deny,
    target: Option<&str>,
) -> AdminError {
    let capability = auth::get(op_id)
        .map(|o| o.capability.as_str())
        .unwrap_or("unknown");
    let detail = deny.to_string();
    let rec = OpRecord {
        account_id: session.account_id.clone(),
        actor: session.actor.clone(),
        op: op_id.to_string(),
        capability: capability.to_string(),
        target: target.unwrap_or_default().to_string(),
        upstream: String::new(),
        status: OpStatus::Denied,
        detail,
        mfa: session.mfa,
    };
    if let Err(err) = app.accounts.log_op(&rec).await {
        tracing::error!(op = %op_id, %err, "留痕写入失败（被拒的操作也记不上）");
    }
    tracing::warn!(actor = %session.actor, op = %op_id, deny = %deny, "写操作被拒");
    match deny {
        auth::Deny::UnknownOp(_) | auth::Deny::MissingTarget(_) | auth::Deny::MissingNote(_) => {
            AdminError::bad_input(deny.to_string())
        }
        auth::Deny::RoleLacks { .. } => AdminError::Forbidden(deny.to_string()),
        auth::Deny::NeedsMfa { .. } => AdminError::MfaRequired(deny.to_string()),
    }
}

/// 载荷不合法：留痕后返回 422。
async fn payload_denied(
    app: &Shared,
    session: &Session,
    op: &auth::Op,
    target: Option<&str>,
    err: AdminError,
) -> AdminError {
    log_denied(
        app,
        session,
        op.id,
        op.capability.as_str(),
        target,
        &err.to_string(),
    )
    .await;
    err
}

/// [`run_op`] 的同步前段：准入 → 目标校验 → 授权 → 载荷。整段在阻塞池里跑。
/// 每一步被拒都留痕（含路径穿越尝试），拒绝结论原样返回。
async fn run_op_prepare(
    app: &Shared,
    incoming: &AdminAuth,
    op_id: &str,
    raw: &serde_json::Value,
) -> Result<PreparedOp> {
    // 静态令牌在这里给 403（它写不出可追责的留痕），而且早于 body 解析。
    let session = incoming.writer()?.clone();
    let body = parse_op_body(raw)?;
    // 目标 id 的形状校验在转发之前：它会被拼进上游 URL 的路径段。
    let target = match body
        .target
        .as_deref()
        .map(crate::target::check_target)
        .transpose()
    {
        Ok(target) => target,
        Err(err) => return Err(target_denied(app, &session, op_id, err).await),
    };
    let has_target = target.is_some();

    let op = match auth::authorize(op_id, session.role, session.mfa, has_target) {
        Ok(op) => op,
        Err(deny) => {
            return Err(authorize_denied(app, &session, op_id, deny, target.as_deref()).await)
        }
    };

    // 参数按目录声明的形状取；缺了就 422，不猜默认值
    let payload = match build_payload(op, &body) {
        Ok(payload) => payload,
        Err(err) => return Err(payload_denied(app, &session, op, target.as_deref(), err).await),
    };
    let path = op.path.replace("{id}", target.as_deref().unwrap_or(""));
    let label = format!("{} {}", op.method.as_str(), path);
    Ok((session, op, target, payload, label))
}

async fn log_denied(
    app: &Shared,
    session: &Session,
    op_id: &str,
    capability: &str,
    target: Option<&str>,
    why: &str,
) {
    let rec = OpRecord {
        account_id: session.account_id.clone(),
        actor: session.actor.clone(),
        op: op_id.to_string(),
        capability: capability.to_string(),
        target: target.unwrap_or_default().to_string(),
        upstream: String::new(),
        status: OpStatus::Denied,
        detail: why.to_string(),
        mfa: session.mfa,
    };
    if let Err(err) = app.accounts.log_op(&rec).await {
        tracing::error!(op = %op_id, %err, "留痕写入失败（被拒的操作也记不上）");
    }
}

/// 把 JSON 体转成 [`OpBody`]。`note`/`target` 的空串按"没填"处理。
fn parse_op_body(raw: &serde_json::Value) -> Result<OpBody> {
    if raw.is_null() {
        return Ok(OpBody::default());
    }
    if !raw.is_object() {
        return Err(AdminError::bad_input(
            "请求体必须是 JSON 对象：{\"target\":…, \"note\":…, \"action\":…, \"mode\":…}",
        ));
    }
    let mut body: OpBody = serde_json::from_value(raw.clone())
        .map_err(|e| AdminError::bad_input(format!("请求体形状不对: {e}")))?;
    body.target = body
        .target
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    body.note = body
        .note
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    Ok(body)
}

/// 目录里的 `payload` 决定发什么给平台。三种形状，没有第四种。
fn build_payload(op: &Op, body: &OpBody) -> Result<Option<serde_json::Value>> {
    match op.payload {
        "empty" => Ok(None),
        "note" => Ok(Some(
            serde_json::json!({ "note": required_note(op, body)? }),
        )),
        "action+note" => Ok(Some(build_action_payload(required_note(op, body)?, body)?)),
        "mode" => {
            let raw = body.mode.as_deref().ok_or_else(|| {
                AdminError::bad_input("moderation.mode 需要 mode：pre_review | post_review")
            })?;
            let mode: ModerationMode =
                serde_json::from_value(serde_json::json!(raw)).map_err(|_| {
                    AdminError::bad_input(format!(
                        "mode={raw:?} 不认识（只能是 pre_review 或 post_review）"
                    ))
                })?;
            Ok(Some(serde_json::json!({ "mode": mode.as_str() })))
        }
        other => Err(AdminError::bad_input(format!(
            "目录里 {other:?} 这种载荷 adminx 还没实现"
        ))),
    }
}

/// 字符串写法：`{"action":"mute","duration_ms":N}`。
fn tag_action(tag: &str, ms: Option<u64>) -> serde_json::Value {
    let mut map = serde_json::Map::new();
    map.insert("action".into(), serde_json::Value::String(tag.to_string()));
    if let Some(ms) = ms {
        map.insert("duration_ms".into(), serde_json::json!(ms));
    }
    serde_json::Value::Object(map)
}

/// 对象写法：已带 `action` 键就原样，`{"mute":{...}}` 这种包一层。
fn object_action(
    mut map: serde_json::Map<String, serde_json::Value>,
    ms: Option<u64>,
) -> serde_json::Value {
    if let Some(ms) = ms {
        map.entry("duration_ms").or_insert(serde_json::json!(ms));
    }
    if map.contains_key("action") {
        serde_json::Value::Object(map)
    } else {
        serde_json::json!({ "action": serde_json::Value::Object(map) })
    }
}

/// 把客户端两种 action 写法归一到内部标签枚举的原生形状。
fn normalize_action(body: &OpBody) -> Result<serde_json::Value> {
    match (&body.action, body.duration_ms) {
        (Some(serde_json::Value::String(tag)), ms) => Ok(tag_action(tag, ms)),
        (Some(serde_json::Value::Object(inner)), ms) => Ok(object_action(inner.clone(), ms)),
        (Some(other), _) => Err(AdminError::bad_input(format!(
            "action 只能是字符串或对象，收到 {other}"
        ))),
        (None, _) => Err(AdminError::bad_input(
            "report.act 需要 action：warn / mute{duration_ms} / ban / remove_content / none",
        )),
    }
}

/// 平铺的 mute 时长也可能写在外层 body 上（表单习惯），补进来。
fn attach_duration(merged: &mut serde_json::Value, ms: Option<u64>) {
    let (Some(ms), Some(map)) = (ms, merged.as_object_mut()) else {
        return;
    };
    if map.get("action").is_some() {
        map.entry("duration_ms").or_insert(serde_json::json!(ms));
    }
}

/// `action+note` 载荷：归一成平台 `Action` 的平铺形状，再补 note。
fn build_action_payload(note: String, body: &OpBody) -> Result<serde_json::Value> {
    // 归一成 `wxlike_report::Action` 的原生形状（内部标签枚举）：
    // {"action":"mute","duration_ms":60000}。客户端既可以把 action 写成
    // 字符串（配 duration_ms），也可以直接写整个对象。缺时长就报错，不猜。
    let mut merged = normalize_action(body)?;
    attach_duration(&mut merged, body.duration_ms);
    let action = crate::accounts::parse_action(&merged)?;
    // 转发给平台时用**平铺**形状：`Action` 是内部标签枚举，
    // 序列化出来就是 `{"action":"mute","duration_ms":60000}`。
    // 以前这里包了一层 `{"action": {...}}`，导致平台收到的是嵌套的
    // `{"action":{"action":"mute"}}`——同一个键出现两次。
    let mut payload = match to_value(action)? {
        serde_json::Value::Object(map) => map,
        other => {
            return Err(AdminError::bad_input(format!(
                "action 序列化后应当是对象，得到 {other}"
            )))
        }
    };
    payload.insert("note".into(), serde_json::Value::String(note));
    Ok(serde_json::Value::Object(payload))
}

fn required_note(op: &Op, body: &OpBody) -> Result<String> {
    if !op.needs_note {
        return Ok(String::new());
    }
    match body.note.as_deref() {
        Some(n) if !n.is_empty() => {
            if n.chars().count() > 512 {
                return Err(AdminError::bad_input("note 超过 512 字符"));
            }
            Ok(n.to_string())
        }
        _ => Err(AdminError::bad_input(
            auth::Deny::MissingNote(op.id.to_string()).to_string(),
        )),
    }
}

/// 上游响应的回显：留痕里要能看到结论，但不能无限长。
fn echo(value: &serde_json::Value) -> String {
    let text = value.to_string();
    let limit = crate::accounts::DETAIL_MAX_CHARS;
    if text.chars().count() <= limit {
        return text;
    }
    let keep: String = text
        .chars()
        .take(limit - CAP_MARKER.chars().count())
        .collect();
    format!("{keep}{CAP_MARKER}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::OPS;

    #[tokio::test]
    async fn echo_caps_without_losing_the_marker() {
        let big = serde_json::json!({"mismatches": (0..2_000).map(|i| format!("u{i}")).collect::<Vec<_>>()});
        let text = echo(&big);
        assert!(text.chars().count() <= crate::accounts::DETAIL_MAX_CHARS);
        assert!(text.ends_with(CAP_MARKER), "截断必须留痕");
        let small = echo(&serde_json::json!({"ok": true}));
        assert_eq!(small, "{\"ok\":true}");
        assert_eq!(echo(&serde_json::Value::Null), "null");
    }

    #[tokio::test]
    async fn op_body_parsing_treats_blank_strings_as_absent() {
        let body = parse_op_body(&serde_json::json!({"target": "  ", "note": " 有依据 "})).unwrap();
        assert_eq!(body.target, None);
        assert_eq!(body.note.as_deref(), Some("有依据"));
        assert!(parse_op_body(&serde_json::json!("x")).is_err());
        assert!(parse_op_body(&serde_json::Value::Null)
            .unwrap()
            .note
            .is_none());
        // 未知键忽略，不该 422
        assert!(parse_op_body(&serde_json::json!({"whatever": 1})).is_ok());
    }

    #[tokio::test]
    async fn payload_builder_matches_the_catalog_declaration() {
        // 目录里每条的 payload 种类都必须能被 build_payload 处理，
        // 否则"加了目录忘了实现"会变成一个 422 的谜。
        for op in OPS {
            let body = match op.payload {
                "empty" => OpBody::default(),
                "note" => OpBody {
                    note: Some("依据".into()),
                    ..Default::default()
                },
                "action+note" => OpBody {
                    note: Some("依据".into()),
                    action: Some(serde_json::json!("warn")),
                    ..Default::default()
                },
                "mode" => OpBody {
                    mode: Some("pre_review".into()),
                    ..Default::default()
                },
                other => panic!("目录里出现了未实现的载荷种类 {other}"),
            };
            let out = build_payload(op, &body).unwrap_or_else(|e| panic!("{}: {e}", op.id));
            match op.payload {
                "empty" => assert_eq!(out, None),
                "note" => assert_eq!(out.unwrap()["note"], "依据"),
                "action+note" => {
                    let v = out.unwrap();
                    // 平铺：action 就是那个字符串，不是再包一层的对象
                    assert_eq!(v["action"], "warn");
                    assert_eq!(v["note"], "依据");
                }
                _ => assert_eq!(out.unwrap()["mode"], "pre_review"),
            }
        }
    }

    #[tokio::test]
    async fn mute_needs_its_duration_and_act_needs_a_note() {
        let op = auth::get("report.act").unwrap();
        let no_note = OpBody {
            action: Some(serde_json::json!("warn")),
            ..Default::default()
        };
        let err = build_payload(op, &no_note).unwrap_err();
        assert!(err.to_string().contains("note"), "{err}");
        let mute_no_ms = OpBody {
            note: Some("广告".into()),
            action: Some(serde_json::json!("mute")),
            ..Default::default()
        };
        assert!(build_payload(op, &mute_no_ms).is_err(), "mute 缺时长不许猜");
        let mute = OpBody {
            note: Some("广告".into()),
            action: Some(serde_json::json!("mute")),
            duration_ms: Some(60_000),
            ..Default::default()
        };
        let sent = build_payload(op, &mute).unwrap().unwrap();
        // 平铺：action 是字符串，时长与 note 在顶层
        assert_eq!(sent["action"], "mute");
        assert_eq!(sent["duration_ms"], 60_000);
        assert_eq!(sent["note"], "广告");
        // 客户端直接写整个对象时，也要归一成平铺（不是再包一层）
        let nested = OpBody {
            note: Some("广告".into()),
            action: Some(serde_json::json!({"action": "ban"})),
            ..Default::default()
        };
        let sent = build_payload(op, &nested).unwrap().unwrap();
        assert_eq!(sent["action"], "ban");
        assert!(sent.get("note").is_some());
    }

    #[tokio::test]
    async fn mode_values_are_the_platforms_serde_words() {
        let op = auth::get("moderation.mode").unwrap();
        let bad = OpBody {
            mode: Some("pre-review".into()),
            ..Default::default()
        };
        let err = build_payload(op, &bad).unwrap_err();
        assert!(err.to_string().contains("pre_review"), "{err}");
        assert!(build_payload(op, &OpBody::default()).is_err());
    }
}
