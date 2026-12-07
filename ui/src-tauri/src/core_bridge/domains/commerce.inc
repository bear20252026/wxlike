// ---------------------------------------------------------------------------
// G06 商业域桥碎片（commerce.*）—— 由 COMMERCE 代理独占新建，R1 串行注册。
//
// 本文件是 **include 碎片**，当前不被 core_bridge.rs include（注册协议见
// desktop-bridge-contract.md「七、全量交付的文件所有权与注册协议」）。
// R1 注册时需要三步（本代理无权改 dispatch.inc / support_state.inc / core_bridge.rs）：
//
// 1. core_bridge.rs 的 include 序列加：
//      include!("core_bridge/domains/commerce.inc");
// 2. dispatch.inc::route_for 加前缀臂（head="commerce"，family 任意）：
//      ("commerce", _) => commerce_router::<R>,
// 3. support_state.inc::IMPLEMENTED_ACTIONS 追加本文件末尾 COMMERCE_ACTIONS 清单
//    （44 个 action_id），capabilities 才会如实上报；未登记前前端收到 NOT_IMPLEMENTED。
//
// 数据通路（与 server/src/commerce_mount.rs 对齐）：
//   前端 core_dispatch("commerce.<action>", params)
//     → 本碎片 POST /api/v1/commerce/actions/<action>（body = params 原样）
//     → server commerce_action（会话鉴权 + audience 闸门）
//     → wxlike_commerce::http::dispatch（44 个动作，真实账本/状态机/幂等）。
//
// 诚实口径：
// * 所有 commerce.* 动作都走认证出口 authed_json/call_platform，Bearer 不出 Rust；
// * 无真实支付供应商时服务端回 PROVIDER_NOT_CONFIGURED / PROVIDER_UNAVAILABLE（502），
//   本碎片统一翻译成 NOT_IMPLEMENTED「未接入支付渠道」，绝不把沙箱/失败折成成功；
// * 读动作（balance/statement/get/list）服务端也统一是 POST 动作面，故全部 POST；
// * 幂等键同时放信封头（Idempotency-Key，authed_json 负责）与 body.idempotency_key
//   （http::dispatch 从 JSON body 读取），两处都给，避免只走一处被服务端判缺键。
//
// 与既有 wallet.* 的关系：dispatch.inc 的 wallet_router + wallet.inc 已实现旧钱包面
// （wallet.balance.get / wallet.ledger.page / wallet.transfer / wallet.redpacket.*），
// 本碎片**不重复定义**这些 act_wallet_*，只补 G06 契约的 commerce.* 新动作面。
// ---------------------------------------------------------------------------

/// commerce.* 统一入口：把 action 后缀透传给服务端通用动作面。
///
/// 签名与 dispatch.inc 里其它 `act_*` 完全一致（四个参数），R1 可直接在
/// `commerce_router` 的 match 臂里引用。
fn act_commerce_action<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let suffix = req
        .action_id
        .strip_prefix("commerce.")
        .ok_or_else(|| BridgeError::Validation("commerce action 前缀错误".into()))?;
    commerce_call(state, suffix, req)
}

/// 域路由：`commerce.*` 全部臂。R1 在 route_for 加 `("commerce", _) => commerce_router::<R>`。
fn commerce_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        // G06-01 账本与资金账户
        "commerce.balance.get" => act_commerce_action(app, state, core, req),
        "commerce.statement.page" => act_commerce_action(app, state, core, req),
        // G06-02 支付意图 / 绑卡 / 回调查询
        "commerce.payment.create" => act_commerce_action(app, state, core, req),
        "commerce.payment.pay" => act_commerce_action(app, state, core, req),
        "commerce.payment.get" => act_commerce_action(app, state, core, req),
        "commerce.payment.qr.pay" => act_commerce_action(app, state, core, req),
        "commerce.payment.refresh" => act_commerce_action(app, state, core, req),
        "commerce.card.bind" => act_commerce_action(app, state, core, req),
        "commerce.card.list" => act_commerce_action(app, state, core, req),
        "commerce.card.unbind" => act_commerce_action(app, state, core, req),
        // G06-03 充值 / 提现 / 退款 / 对账
        "commerce.topup.create" => act_commerce_action(app, state, core, req),
        "commerce.topup.get" => act_commerce_action(app, state, core, req),
        "commerce.topup.confirm" => act_commerce_action(app, state, core, req),
        "commerce.withdrawal.create" => act_commerce_action(app, state, core, req),
        "commerce.withdrawal.get" => act_commerce_action(app, state, core, req),
        "commerce.withdrawal.refresh" => act_commerce_action(app, state, core, req),
        "commerce.refund.create" => act_commerce_action(app, state, core, req),
        "commerce.refund.refresh" => act_commerce_action(app, state, core, req),
        "commerce.reconcile.run" => act_commerce_action(app, state, core, req),
        "commerce.reconcile.list" => act_commerce_action(app, state, core, req),
        "commerce.reconcile.resolve" => act_commerce_action(app, state, core, req),
        // G06-04 转账 / 红包
        "commerce.transfer.prepare" => act_commerce_action(app, state, core, req),
        "commerce.transfer.create" => act_commerce_action(app, state, core, req),
        "commerce.transfer.accept" => act_commerce_action(app, state, core, req),
        "commerce.transfer.reject" => act_commerce_action(app, state, core, req),
        "commerce.transfer.expire" => act_commerce_action(app, state, core, req),
        "commerce.transfer.get" => act_commerce_action(app, state, core, req),
        "commerce.redpacket.create" => act_commerce_action(app, state, core, req),
        "commerce.redpacket.claim" => act_commerce_action(app, state, core, req),
        "commerce.redpacket.expire" => act_commerce_action(app, state, core, req),
        "commerce.redpacket.get" => act_commerce_action(app, state, core, req),
        // G06-05 会员卡 / 券 / 票证 / 订单
        "commerce.entitlement.rule.publish" => act_commerce_action(app, state, core, req),
        "commerce.entitlement.issue" => act_commerce_action(app, state, core, req),
        "commerce.entitlement.claim" => act_commerce_action(app, state, core, req),
        "commerce.entitlement.get" => act_commerce_action(app, state, core, req),
        "commerce.entitlement.token" => act_commerce_action(app, state, core, req),
        "commerce.entitlement.redeem" => act_commerce_action(app, state, core, req),
        "commerce.entitlement.barcode" => act_commerce_action(app, state, core, req),
        "commerce.order.create" => act_commerce_action(app, state, core, req),
        "commerce.order.pay" => act_commerce_action(app, state, core, req),
        "commerce.order.fulfil" => act_commerce_action(app, state, core, req),
        "commerce.order.cancel" => act_commerce_action(app, state, core, req),
        "commerce.order.get" => act_commerce_action(app, state, core, req),
        "commerce.order.payment" => act_commerce_action(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

/// 组装动作面请求体：params 原样作为 JSON body；写动作的幂等键同时补进 body。
fn commerce_params(req: &CoreRequest) -> Value {
    let mut body = req.params.clone();
    if let Some(key) = req.idempotency_key.as_deref().filter(|k| !k.trim().is_empty()) {
        if let Some(obj) = body.as_object_mut() {
            if !obj.contains_key("idempotency_key") {
                obj.insert("idempotency_key".to_string(), Value::String(key.to_string()));
            }
        }
    }
    body
}

/// 调通用动作面并做 commerce 专属错误翻译。
///
/// 与 [`authed_json`] 的区别：这里要先看服务端稳定错误标签，把"供应商未配置/
/// 不可达"显式翻成 NOT_IMPLEMENTED「未接入支付渠道」，其余状态码仍走
/// [`status_error`] 的统一分类（401/403/404/409/429/5xx）。
fn commerce_call(state: &AppState, action: &str, req: &CoreRequest) -> Result<Value, BridgeError> {
    require_session(state)?;
    let path = format!("/api/v1/commerce/actions/{action}");
    let body = commerce_params(req);
    let (status, value) = call_platform(
        state,
        "POST",
        &path,
        Some(&body),
        req.idempotency_key.as_deref(),
    )?;
    if status.is_success() {
        return Ok(value);
    }
    let label = value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if matches!(label, "PROVIDER_NOT_CONFIGURED" | "PROVIDER_UNAVAILABLE") {
        return Err(BridgeError::NotImpl(format!(
            "未接入支付渠道（{label}）：本地开发服务端当前仅挂沙箱供应商，\
             真实支付/提现/退款通道尚未接入（G16 取证），不会真实扣款或出款"
        )));
    }
    Err(status_error(status, value, &path))
}

/// R1 注册到 support_state.inc::IMPLEMENTED_ACTIONS 的完整清单（44 个）。
/// 仅作登记参考；support_state.inc 由 R1 独占修改，本文件不直接改它。
#[allow(dead_code)]
const COMMERCE_ACTIONS: &[&str] = &[
    "commerce.balance.get",
    "commerce.statement.page",
    "commerce.payment.create",
    "commerce.payment.pay",
    "commerce.payment.get",
    "commerce.payment.qr.pay",
    "commerce.payment.refresh",
    "commerce.card.bind",
    "commerce.card.list",
    "commerce.card.unbind",
    "commerce.topup.create",
    "commerce.topup.get",
    "commerce.topup.confirm",
    "commerce.withdrawal.create",
    "commerce.withdrawal.get",
    "commerce.withdrawal.refresh",
    "commerce.refund.create",
    "commerce.refund.refresh",
    "commerce.reconcile.run",
    "commerce.reconcile.list",
    "commerce.reconcile.resolve",
    "commerce.transfer.prepare",
    "commerce.transfer.create",
    "commerce.transfer.accept",
    "commerce.transfer.reject",
    "commerce.transfer.expire",
    "commerce.transfer.get",
    "commerce.redpacket.create",
    "commerce.redpacket.claim",
    "commerce.redpacket.expire",
    "commerce.redpacket.get",
    "commerce.entitlement.rule.publish",
    "commerce.entitlement.issue",
    "commerce.entitlement.claim",
    "commerce.entitlement.get",
    "commerce.entitlement.token",
    "commerce.entitlement.redeem",
    "commerce.entitlement.barcode",
    "commerce.order.create",
    "commerce.order.pay",
    "commerce.order.fulfil",
    "commerce.order.cancel",
    "commerce.order.get",
    "commerce.order.payment",
];
