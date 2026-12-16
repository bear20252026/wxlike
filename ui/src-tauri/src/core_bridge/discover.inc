// ---------------------------------------------------------------------------
// 发现域（D6 逐域退役）：服务目录控制面经认证桥。
//
// 服务端是 G07（crates/service-catalog，组合根 discover_mount 装配，与平台同
// sessions 鉴权）。前端旧路径 /api/services、/api/quotes、/api/orders* 由消费侧
// 路由层映射到这里的 discover.* action，桥再打到服务端真实端点：
//   discover.services     → GET  /api/services            （{items} 信封透传）
//   discover.quote        → GET  /api/quotes?service_id=  （Quote 投影透传）
//   discover.order_create → POST /api/orders              （ServiceOrder 透传）
//   discover.order_get    → GET  /api/orders/{id}         （ServiceOrder 透传）
//   discover.orders       → GET  /api/orders              （{items} 信封透传）
//   discover.order_refund → POST /api/orders/{id}/refund  （ServiceOrder 透传）
//
// 识图/翻译（/api/vision*，multipart + 外部 AI）没有核心提供者，在消费侧显式
// 阻塞，不在本桥伪造。凭据口径与钱包/通话/视频/内容/文件域相同：authed_json
// 是唯一认证出口，Bearer 不出 Rust。无供应商凭据时服务端诚实回 501，桥如实
// 映射成 NOT_IMPLEMENTED，不伪造价格/订单。
// ---------------------------------------------------------------------------

fn discover_id(req: &CoreRequest, field: &str) -> Result<String, BridgeError> {
    param_path_id(&req.params, field)
}

/// 服务目录：→ {items:[ServiceEntry]}。空目录就是空数组（管理后台未配置）。
fn act_discover_services<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    authed_json(state, "GET", "/api/services", None, None)
}

/// 报价：service_id 必填 → Quote（price_minor/currency/expires_at）。
fn act_discover_quote<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let service_id = param_str(&req.params, "service_id")?;
    let path = format!("/api/quotes?service_id={service_id}");
    authed_json(state, "GET", &path, None, None)
}

/// 下单：{service_id, quote_id} + 幂等键 → ServiceOrder。
fn act_discover_order_create<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let params = &req.params;
    let body = json!({
        "service_id": param_str(params, "service_id")?,
        "quote_id": param_str(params, "quote_id")?,
    });
    authed_json(state, "POST", "/api/orders", Some(&body), req.idempotency_key.as_deref())
}

/// 查单：order_id → ServiceOrder。
fn act_discover_order_get<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = discover_id(req, "order_id")?;
    authed_json(state, "GET", &format!("/api/orders/{id}"), None, None)
}

/// 订单列举：→ {items:[ServiceOrder]}（只含当前用户自己的）。
fn act_discover_orders<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    authed_json(state, "GET", "/api/orders", None, None)
}

/// 退款：order_id + 幂等键 → ServiceOrder。
fn act_discover_order_refund<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = discover_id(req, "order_id")?;
    authed_json(state, "POST", &format!("/api/orders/{id}/refund"), None, req.idempotency_key.as_deref())
}

// ===== 合并自 domains/discover.inc（B1 双套域碎片收口，符号不重叠）=====

// ---------------------------------------------------------------------------
// G07 发现域桥碎片（qr.* / ocr.* / translate.* / location.* / services.* /
// discover.* / card.*）—— 由 DISCOVER 代理独占新建，R1 串行注册。
//
// 本文件是 **include 碎片**，当前不被 core_bridge.rs include（注册协议见
// desktop-bridge-contract.md「七、全量交付的文件所有权与注册协议」）。
// R1 注册时需要三步（本代理无权改 dispatch.inc / support_state.inc /
// core_bridge.rs / support_state.inc）：
//
// 1. core_bridge.rs 的 include 序列加：
//      include!("core_bridge/domains/discover.inc");
// 2. dispatch.inc::route_for 加前缀臂（head 取第一段，family 任意）：
//      ("qr", _)        => g07_discover_domain_router::<R>,
//      ("ocr", _)       => g07_discover_domain_router::<R>,
//      ("translate", _) => g07_discover_domain_router::<R>,
//      ("location", _)  => g07_discover_domain_router::<R>,
//      ("services", _)  => g07_discover_domain_router::<R>,
//      ("card", _)      => g07_discover_domain_router::<R>,
//    discover.* 已由顶层 discover.inc 的 discover_router 注册（6 条旧臂）；
//    若 R1 选择把 discover 头也并入本碎片，则把 ("discover", _) 改指本路由
//    （本文件末尾已含 discover.* 臂），并移除旧 discover_router 避免双注册。
// 3. support_state.inc::IMPLEMENTED_ACTIONS 追加本文件末尾 G07_DISCOVER_ACTIONS
//    清单（78 个 action_id），capabilities 才会如实上报；未登记前前端收到
//    NOT_IMPLEMENTED。
//
// 数据通路（与 server/src/{discovery,ai,discover}_mount.rs 已挂路由对齐）：
//   前端 core_dispatch("<prefix>.<action>", params)
//     → 本碎片经认证出口 authed_json/call_platform 打到服务端真实端点：
//       qr.*        → /api/v1/scan、/api/v1/scan/confirm、/api/v1/qr
//       ocr.*       → /api/v1/recognition/*（无供应商时服务端诚实 503）
//       translate.* → /api/v1/translation*（无供应商时诚实 503）
//       location.*  → /api/v1/nearby/*、/api/v1/shake/*（G07-03 已挂）
//       services.*  → /api/services、/api/quotes、/api/orders*（G07-04 已挂）
//       card.*      → G07-09 服务端挂载待 G00 装配（域内 ContactQrService 已就绪）
//   桥不直连任何地图/支付/AI SDK，Bearer 不出 Rust。
//
// 诚实口径（desktop-bridge-contract.md 硬规则 2）：
// * 已挂端点：原样透传 params/幂等键，服务端 4xx/5xx 经 status_error 分类，
//   不把失败折成成功；
// * 域内已实现但组合根尚未挂 HTTP 动作面的组（缴费/机酒/零售/游戏 provider、
//   位置共享/POI/导航、名片码）：本碎片显式回 NOT_IMPLEMENTED 并写明缺口，
//   绝不返回假报价/假票/假 POI/假名片；
// * 无真实供应商凭据时服务端回 501 BLOCKED_EXTERNAL / 503
//   DEPENDENCY_UNAVAILABLE，桥如实映射，不伪造成功 payload。
//
// 与既有顶层 discover.inc 的关系：discover.inc（已注册）只覆盖 discover.*
// 六个旧控制面动作（discover.services/quote/order_*）。本碎片**不重复定义**
// act_discover_* 函数，全部使用 g07_ 前缀，R1 合并 include 时无符号冲突。
// ---------------------------------------------------------------------------

/// 统一的“域已实现但桥/服务端尚未接通”错误：明确缺口，不伪装成功。
fn g07_not_impl(action: &str, why: &str) -> BridgeError {
    BridgeError::NotImpl(format!(
        "{action} 暂不可用：{why}。G07 域实现与测试已在 crates 内（真实 adapter trait、\
         状态机与幂等），待组合根装配 HTTP 动作面或供应商凭据；本桥不返回伪造结果。"
    ))
}

/// GET 透传（无 body、无幂等键）。
fn g07_get(state: &AppState, path: &str) -> Result<Value, BridgeError> {
    authed_json(state, "GET", path, None, None)
}

/// DELETE 透传（无 body）。
fn g07_delete(state: &AppState, path: &str) -> Result<Value, BridgeError> {
    authed_json(state, "DELETE", path, None, None)
}

/// POST 透传：params 原样作为 JSON body；`inject` 用于补服务端动作面需要的
/// 固定字段（如 vision 的 kind）。写动作幂等键同时走信封头（authed_json 负责）。
fn g07_post(
    state: &AppState,
    path: &str,
    req: &CoreRequest,
    inject: Option<(&str, Value)>,
) -> Result<Value, BridgeError> {
    let mut body = req.params.clone();
    if let Some(obj) = body.as_object_mut() {
        if let Some((key, value)) = inject {
            obj.insert(key.to_string(), value);
        }
    }
    authed_json(
        state,
        "POST",
        path,
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 域路由：qr/ocr/translate/location/services/card（及可选 discover）全部臂。
/// 签名与 dispatch.inc 里其它 `act_*` 完全一致（四个参数），R1 可直接在
/// `route_for` 的前缀臂里引用本函数。
fn g07_discover_domain_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    match req.action_id.as_str() {
        // ================= G07-01 二维码解码与安全深链 =================
        // 解码只返回“待确认动作”，不自动执行链接；支付码一次性 nonce 在服务端消费。
        "qr.scan.decode" => g07_post(state, "/api/v1/scan", req, None),
        // 用户显式确认外链：服务端复核 https + 域名白名单，不在白名单 → 403。
        "qr.scan.confirm_external" => g07_post(state, "/api/v1/scan/confirm", req, None),
        // 支付二次确认：confirm_token 绑定 actor/intent/金额/币种/收款人，单次有效。
        "qr.scan.approve_payment" => g07_post(state, "/api/v1/scan/confirm", req, None),
        // 服务端签发 wire 渲染 PNG（支持前景/背景色与 logo，遮挡 ≤1/5）。
        "qr.render" => g07_post(state, "/api/v1/qr", req, None),

        // ================= G07-02 识物 / OCR / 语音 / 翻译 =================
        // 识物：无供应商时服务端 503 DEPENDENCY_UNAVAILABLE，绝不返回样例标签。
        "ocr.vision.identify" => {
            g07_post(state, "/api/v1/recognition/jobs", req, Some(("kind", json!("identify"))))
        }
        "ocr.vision.ocr" => {
            g07_post(state, "/api/v1/recognition/jobs", req, Some(("kind", json!("ocr"))))
        }
        "ocr.speech.transcribe" => {
            g07_post(state, "/api/v1/recognition/jobs", req, Some(("kind", json!("transcribe"))))
        }
        "ocr.vision.consent.grant" => {
            g07_post(state, "/api/v1/recognition/consent", req, None)
        }
        "ocr.vision.consent.revoke" => g07_delete(state, "/api/v1/recognition/consent"),
        "ocr.vision.data.delete" => g07_delete(state, "/api/v1/recognition/data"),

        "translate.text" => g07_post(state, "/api/v1/translation", req, None),
        "translate.consent.grant" => g07_post(state, "/api/v1/translation/consent", req, None),
        "translate.consent.revoke" => g07_delete(state, "/api/v1/translation/consent"),
        "translate.data.delete" => g07_delete(state, "/api/v1/translation/data"),

        // ================= G07-03 位置、附近与摇一摇 =================
        "location.geo.opt_in" => g07_post(state, "/api/v1/nearby/opt-in", req, None),
        "location.geo.publish" => g07_post(state, "/api/v1/nearby/presence", req, None),
        "location.geo.revoke" => g07_delete(state, "/api/v1/nearby/presence"),
        "location.geo.nearby" => g07_post(state, "/api/v1/nearby", req, None),
        "location.geo.block" => g07_post(state, "/api/v1/nearby/block", req, None),
        "location.geo.report" => g07_post(state, "/api/v1/nearby/report", req, None),

        "location.match.start" => g07_post(state, "/api/v1/shake/start", req, None),
        "location.match.join" => {
            let ticket_id = param_path_id(&req.params, "ticket_id")?;
            g07_post(
                state,
                &format!("/api/v1/shake/{ticket_id}/join"),
                req,
                None,
            )
        }
        "location.match.confirm" => {
            let proposal_id = param_path_id(&req.params, "proposal_id")?;
            g07_post(
                state,
                &format!("/api/v1/shake/proposals/{proposal_id}/confirm"),
                req,
                None,
            )
        }
        "location.match.cancel" => {
            let ticket_id = param_path_id(&req.params, "ticket_id")?;
            g07_delete(state, &format!("/api/v1/shake/{ticket_id}/cancel"))
        }

        // ================= G07-08 位置消息 / POI / 导航 / 实时共享 =================
        // POI 真实检索依赖地图供应商 adapter（PoiPort）；未配凭据 → 显式不可用，
        // 不返回静态附近列表。坐标系必须随坐标传递（WGS84/GCJ02/BD09 不混算）。
        "location.poi.search" => Err(g07_not_impl(
            "location.poi.search",
            "POI 供应商适配器（PoiPort）未装配，WXLIKE_POI_PROVIDER_CREDENTIAL 缺失",
        )),
        // 导航经受限 OS 深链/真实导航组件（G13-06），桥不直接拉起外部 App。
        "location.navigate" => Err(g07_not_impl(
            "location.navigate",
            "受限 OS 导航深链/导航组件属 G13-06 PlatformPort，桌面桥不直接调起地图 App",
        )),
        // 实时位置共享：LocationShareService 域内已实现（显式加入/seq/TTL/断网拒绝
        // 伪造/停止即清），但 server 挂载与 G03 会话授权集尚未装配。
        "location.share.start"
        | "location.share.join"
        | "location.share.update"
        | "location.share.latest"
        | "location.share.leave"
        | "location.share.stop" => Err(g07_not_impl(
            req.action_id.as_str(),
            "实时位置共享 HTTP 动作面待 G00 装配（LocationShareService 已在 \
             crates/features/discovery/src/location_share.rs，依赖 G03 会话授权）",
        )),

        // ================= G07-04 服务目录、报价与统一订单 =================
        "services.catalog.list" => g07_get(state, "/api/services"),
        // 服务端当前只挂列表路由；单卡详情由列表投影，详情路由待 G00 装配。
        "services.catalog.get" => Err(g07_not_impl(
            "services.catalog.get",
            "服务端仅挂载 GET /api/services 列表，单卡详情路由待 G00 装配",
        )),
        // 报价：服务端挂载为 GET /api/quotes?service_id=（供应商实价 + TTL）。
        "services.quote.create" => {
            let service_id = param_str(&req.params, "service_id")?;
            g07_get(state, &format!("/api/quotes?service_id={service_id}"))
        }
        "services.quote.get" => Err(g07_not_impl(
            "services.quote.get",
            "报价读取路由未单独挂载；报价在 quote.create 回执中带 TTL，过期需重新报价",
        )),
        "services.order.create" => g07_post(state, "/api/orders", req, None),
        "services.order.list" => g07_get(state, "/api/orders"),
        "services.order.get" => {
            let order_id = param_path_id(&req.params, "order_id")?;
            g07_get(state, &format!("/api/orders/{order_id}"))
        }
        "services.order.refund" => {
            let order_id = param_path_id(&req.params, "order_id")?;
            g07_post(state, &format!("/api/orders/{order_id}/refund"), req, None)
        }
        // 履约/取消/查询恢复：OrderService 状态机域内已实现（下单/履约/取消/退款/
        // ORDER-01 查询恢复/幂等），HTTP 动作臂与 G06 支付端口待组合根装配。
        "services.order.fulfill"
        | "services.order.cancel"
        | "services.order.query" => Err(g07_not_impl(
            req.action_id.as_str(),
            "订单状态机 HTTP 动作臂待 G00 装配（OrderService 已在 \
             crates/service-catalog/src/order，支付只经 G06 PaymentPort）",
        )),

        // ================= G07-05 缴费 / 公益（utilities provider）=================
        // 账单 HMAC 验签、金额绑定、收款方一致、捐赠机构授权均在域内实现并有测试；
        // 供应商沙箱凭据与 HTTP 动作面未装配前保持 BLOCKED_EXTERNAL，不放假账单。
        "services.utilities.bill_lookup"
        | "services.utilities.pay_bill"
        | "services.utilities.donate" => Err(g07_not_impl(
            req.action_id.as_str(),
            "缴费/公益供应商动作面待 G00 装配与沙箱凭据（utilities.rs 域实现已就绪，\
             未接供应商时保持 BLOCKED_EXTERNAL，不返回假账单/假捐赠受理）",
        )),

        // ================= G07-06 出行 / 酒店 / 电影 / 医疗（reservations）=================
        // 库存预占 TTL、供应商最终确认、敏感资料 ChaCha20Poly1305 加密+审计、
        // Saga 补偿均在域内实现；真实供应商/医疗授权未接入前不放假票/假号源。
        "services.reservations.search"
        | "services.reservations.hold"
        | "services.reservations.confirm"
        | "services.reservations.profile.seal"
        | "services.reservations.profile.open"
        | "services.reservations.profile.delete"
        | "services.reservations.cancel" => Err(g07_not_impl(
            req.action_id.as_str(),
            "机酒演出医疗预订动作面待 G00 装配与供应商/医疗机构授权（reservations.rs \
             域实现已就绪，无真实机构联调前不验收、不放假票/假号源）",
        )),

        // ================= G07-07 购物 / 游戏 / 应用路由 =================
        // 零售购物车/实价复核/结算在域内实现；HTTP 动作面待装配。
        "services.retail.search"
        | "services.retail.cart.add"
        | "services.retail.cart.remove"
        | "services.retail.checkout" => Err(g07_not_impl(
            req.action_id.as_str(),
            "零售 provider 动作面待 G00 装配（retail.rs 域实现已就绪，支付经 G06）",
        )),
        // 游戏：验签上架/授权/launch ticket/云存档/外链净化在域内实现；真实可玩
        // 小程序由 G08 签名分发，launch 运行时指向 G08 mini.* action，本桥不重复实现。
        "services.games.list"
        | "services.games.purchase"
        | "services.games.launch"
        | "services.games.save.write"
        | "services.games.save.read"
        | "services.games.save.delete"
        | "services.games.external_link" => Err(g07_not_impl(
            req.action_id.as_str(),
            "游戏 provider 动作面待 G00 装配与 G08 验签端口；启动运行时走 G08 \
             mini.* 动作（不重复实现小程序运行时），无验签包不得上架",
        )),

        // ================= G07-09 个人名片二维码 =================
        // opaque capability + HMAC 签名 wire、四样式对比度、轮换/全撤销、扫码→G02
        // 好友申请、保存/分享经 G04 MediaPort：ContactQrService 域内已实现并有测试；
        // server 挂载与 G02/G04 端口未装配前不返回假名片/假媒体 id。
        "card.create"
        | "card.render"
        | "card.resolve"
        | "card.rotate"
        | "card.revoke_all"
        | "card.request_friend"
        | "card.save"
        | "card.share" => Err(g07_not_impl(
            req.action_id.as_str(),
            "名片码 HTTP 动作面待 G00 装配（contact_qr.rs 域实现已就绪；好友申请走 \
             G02、相册保存/分享走 G04 MediaPort，二维码不授予读取全部资料权限）",
        )),

        // ================= discover.*（旧控制面，已由顶层 discover.inc 注册）=================
        // 仅在 R1 选择把 discover 头并入本碎片时启用；与顶层 discover.inc 的
        // act_discover_* 打到同一组 /api/services* 端点，行为一致。
        // 第八轮注册冲突处理：以下 6 条 discover.* 与顶层 discover.inc 的旧
        // discover_router 臂同一 action id。按"保留旧实现"原则，旧 discover_router
        // 仍由 route_for 的 ("discover", _) 命中；碎片内这 6 条重复臂注释停用，
        // 避免同一 id 两边各定义一份（G07_DISCOVER_ACTIONS 清单里仍保留其名，仅作登记参考）。
        // "discover.services" => g07_get(state, "/api/services"),
        // "discover.quote" => {
        //     let service_id = param_str(&req.params, "service_id")?;
        //     g07_get(state, &format!("/api/quotes?service_id={service_id}"))
        // }
        // "discover.order_create" => g07_post(state, "/api/orders", req, None),
        // "discover.order_get" => {
        //     let order_id = param_path_id(&req.params, "order_id")?;
        //     g07_get(state, &format!("/api/orders/{order_id}"))
        // }
        // "discover.orders" => g07_get(state, "/api/orders"),
        // "discover.order_refund" => {
        //     let order_id = param_path_id(&req.params, "order_id")?;
        //     g07_post(state, &format!("/api/orders/{order_id}/refund"), req, None)
        // }

        // translate.local.* 是桌面进程内直连混元的数据面（非本碎片的服务端代理），
        // 兜底委托给 translate_local_router；它只接 7 个 translate.local.* 臂，
        // 其余 action 仍由该 router 诚实回 unrouted，行为与旧的 Err(unrouted) 一致。
        _ => translate_local_router(app, state, core, req),
    }
}

/// R1 注册到 support_state.inc::IMPLEMENTED_ACTIONS 的完整清单（78 个）。
/// 仅作登记参考；support_state.inc 由 R1 独占修改，本文件不直接改它。
#[allow(dead_code)]
const G07_DISCOVER_ACTIONS: &[&str] = &[
    // G07-01
    "qr.scan.decode",
    "qr.scan.confirm_external",
    "qr.scan.approve_payment",
    "qr.render",
    // G07-02 vision
    "ocr.vision.identify",
    "ocr.vision.ocr",
    "ocr.speech.transcribe",
    "ocr.vision.consent.grant",
    "ocr.vision.consent.revoke",
    "ocr.vision.data.delete",
    // G07-02 translation
    "translate.text",
    "translate.consent.grant",
    "translate.consent.revoke",
    "translate.data.delete",
    // G07-03 geo + shake
    "location.geo.opt_in",
    "location.geo.publish",
    "location.geo.revoke",
    "location.geo.nearby",
    "location.geo.block",
    "location.geo.report",
    "location.match.start",
    "location.match.join",
    "location.match.confirm",
    "location.match.cancel",
    // G07-08 location share / poi / nav
    "location.poi.search",
    "location.navigate",
    "location.share.start",
    "location.share.join",
    "location.share.update",
    "location.share.latest",
    "location.share.leave",
    "location.share.stop",
    // G07-04 catalog / quote / order
    "services.catalog.list",
    "services.catalog.get",
    "services.quote.create",
    "services.quote.get",
    "services.order.create",
    "services.order.list",
    "services.order.get",
    "services.order.fulfill",
    "services.order.cancel",
    "services.order.refund",
    "services.order.query",
    // G07-05 utilities
    "services.utilities.bill_lookup",
    "services.utilities.pay_bill",
    "services.utilities.donate",
    // G07-06 reservations
    "services.reservations.search",
    "services.reservations.hold",
    "services.reservations.confirm",
    "services.reservations.profile.seal",
    "services.reservations.profile.open",
    "services.reservations.profile.delete",
    "services.reservations.cancel",
    // G07-07 retail
    "services.retail.search",
    "services.retail.cart.add",
    "services.retail.cart.remove",
    "services.retail.checkout",
    // G07-07 games
    "services.games.list",
    "services.games.purchase",
    "services.games.launch",
    "services.games.save.write",
    "services.games.save.read",
    "services.games.save.delete",
    "services.games.external_link",
    // discover.* 旧控制面（顶层 discover.inc 已注册，此处仅登记备查）
    "discover.services",
    "discover.quote",
    "discover.order_create",
    "discover.order_get",
    "discover.orders",
    "discover.order_refund",
    // G07-09 contact card
    "card.create",
    "card.render",
    "card.resolve",
    "card.rotate",
    "card.revoke_all",
    "card.request_friend",
    "card.save",
    "card.share",
];
