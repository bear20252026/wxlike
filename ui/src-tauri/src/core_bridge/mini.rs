use super::*;

// ---------------------------------------------------------------------------
// 小程序域（D6 逐域退役）：目录/授权/卸载控制面经认证桥。
//
// 服务端是 G08（server/mini_mount，与平台同 sessions 鉴权）。前端旧路径
// /api/miniapps*、/api/mini-grants*、/api/mini-installs/{id} 由消费侧路由层
// 映射到这里的 mini.* action：
//   mini.list      → GET    /api/miniapps                 （{items} 信封透传）
//   mini.releases  → GET    /api/miniapps/{id}/releases   （{items} 信封透传）
//   mini.grants    → GET    /api/mini-grants[?app_id=]    （{items} 信封透传）
//   mini.grant     → POST   /api/mini-grants              （MiniGrant 透传）
//   mini.revoke    → DELETE /api/mini-grants/{app_id}     （204 → {}）
//   mini.uninstall → DELETE /api/mini-installs/{app_id}   （204 → {}）
//
// install（POST /api/mini-installs）依赖包体二进制下载 + sha256 校验，包体下载
// 同样是二进制：两者没有 JSON 流式核心提供者，在消费侧显式阻塞，不在本桥伪造。
// 凭据口径与其余已迁移域相同：authed_json 是唯一认证出口，Bearer 不出 Rust。
// ---------------------------------------------------------------------------

pub(crate) fn mini_id(req: &CoreRequest, field: &str) -> Result<String, BridgeError> {
    param_path_id(&req.params, field)
}

/// 小程序目录：→ {items:[MiniAppRecord]}（含当前用户 installed_version）。
pub(crate) fn act_mini_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    authed_json(state, "GET", "/api/miniapps", None, None)
}

/// 某应用的发布版本：app_id → {items:[MiniAppRelease]}。
pub(crate) fn act_mini_releases<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = mini_id(req, "app_id")?;
    authed_json(
        state,
        "GET",
        &format!("/api/miniapps/{id}/releases"),
        None,
        None,
    )
}

/// 当前用户的授权：app_id 可选 → {items:[MiniGrant]}。
pub(crate) fn act_mini_grants<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let mut path = String::from("/api/mini-grants");
    if let Some(app_id) = req.params.get("app_id").and_then(Value::as_str) {
        if !app_id.is_empty() {
            path.push_str(&format!("?app_id={app_id}"));
        }
    }
    authed_json(state, "GET", &path, None, None)
}

/// 授予/更新授权：{app_id, scopes} → MiniGrant。
pub(crate) fn act_mini_grant<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let params = &req.params;
    let body = json!({
        "app_id": param_str(params, "app_id")?,
        "scopes": params.get("scopes").cloned().unwrap_or(json!([])),
    });
    authed_json(
        state,
        "POST",
        "/api/mini-grants",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 撤回授权：app_id → 204 → {}。
pub(crate) fn act_mini_revoke<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = mini_id(req, "app_id")?;
    authed_json(
        state,
        "DELETE",
        &format!("/api/mini-grants/{id}"),
        None,
        req.idempotency_key.as_deref(),
    )
}

/// 卸载：app_id → 204 → {}（同时撤权）。
pub(crate) fn act_mini_uninstall<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = mini_id(req, "app_id")?;
    authed_json(
        state,
        "DELETE",
        &format!("/api/mini-installs/{id}"),
        None,
        req.idempotency_key.as_deref(),
    )
}

// ===== 合并自 domains/mini.inc（B1 双套域碎片收口，符号不重叠）=====

// ---------------------------------------------------------------------------
// G08 小程序域桥侧处理器碎片（desktop-bridge-contract.md 第七节注册协议）。
//
// 所有权：本文件由 G08 域代理**新建**，当前**不被** core_bridge.rs include、
// 也不参与 cargo 编译（domains/ 目录是待 R1 串行注册的碎片区，与 G06 commerce.inc、
// G09 calls.inc 同口径）。G08 不修改 dispatch.inc、support_state.inc、
// core_bridge.rs、shell/**、根 Cargo.toml、server/src/lib.rs。
//
// 签名与 dispatch.inc 现有 `act_*` 完全一致：
//   fn act_g08_mini_xxx<R: tauri::Runtime>(app, state, core, req) -> Result<Value, BridgeError>
//
// 与已注册旧控制面的关系（**不重复定义**）：
//   dispatch.inc::mini_router + core_bridge/mini.inc 已实现并注册：
//     mini.list / mini.releases / mini.grants / mini.grant / mini.revoke / mini.uninstall
//   本碎片只补 G08 契约新增的三组 action（共 17 个）：
//     mini.catalog.*  （mini-catalog.v1：目录/最近/收藏/安装/升级/卸载）
//     mini.host.*     （mini-host.v1：访客能力 broker + 生命周期/预算）
//     mini.release.*  （mini-package.v1：验签/安装/升级/回滚供应链）
//
// 诚实口径（禁止伪造连通 / 假签名通过 / 假沙箱）：
// * catalog.* 优先走既有认证出口 authed_json 到规划中的服务端 mini-catalog 挂载；
//   服务端未挂载时 404/501 由 status_error 如实回错，桥不折成空成功。桌面离线目录
//   （wxlike-miniapps::Catalog + catalog/persistence.rs 的 recents.json /
//   catalog-state.json）是另一条本地接线方案，需 R1/G00 让 ui crate 依赖
//   wxlike-miniapps 并在 AppState 持有 Catalog，届时把下列 act 体替换为本地调用。
// * host.* 是本地容器能力（wxlike-container::MiniHost / Broker / 预算与 JS 能力
//   收敛），在 ui crate 接入 wxlike-container 会话前一律 BridgeError::NotImpl，
//   绝不返回假运行态/假授权；缺权限由 broker 回 not_granted（不静默降级）。
// * release.verify 在本构建无发布信任根时必须回 NOT_IMPLEMENTED「未配置发布信任根」
//   （对应 wxlike-miniapps::MiniError::TrustRootNotConfigured），**禁止默认放行**；
//   install/update/rollback 待 Installer 事务接入后实现，未接入前 NotImpl。
//
// 待 R1 注册（详见 docs/plan/miniapps.md「待注册」）：
//   1. core_bridge.rs 的 include 序列加：
//        include!("core_bridge/domains/mini.inc");
//   2. dispatch.inc::mini_router 的 match 增加下列 17 个臂（或在 mini_router 末尾
//      委托 `g08_mini_router(app, state, core, req)`，注意不要与旧 6 臂重复）；
//   3. support_state.inc::IMPLEMENTED_ACTIONS 追加本文件末尾 G08_MINI_ACTIONS 清单，
//      capabilities 才会如实上报；未登记前前端收到未知 action / NOT_IMPLEMENTED；
//   4. shell/core-contract.ts 的 ACTIONS 与 lib/domain-registry.ts 登记这 17 个
//      action_id 及 params/data 形状（前端 actions.ts 已集中定义）；
//   5. 若走本地容器/目录方案，ui/src-tauri/Cargo.toml 增加 wxlike-container /
//      wxlike-miniapps 依赖（根 workspace members 已含二者，无需改根 Cargo.toml），
//      并在 AppState/CoreState 注入 Catalog、ReleaseService、MiniHost 会话。
// ---------------------------------------------------------------------------

/// 可选字符串参数；缺失/空串返回 None（不替调用方编默认值）。
pub(crate) fn g08_mini_opt_str(params: &Value, field: &str) -> Option<String> {
    params
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// 把可选 query 拼到路径上（只拼白名单字段，值由 serde_json 透传，不做字符串拼接注入）。
pub(crate) fn g08_mini_with_query(mut path: String, params: &Value, fields: &[&str]) -> String {
    let mut first = path.contains('?');
    for field in fields {
        if let Some(value) = params.get(*field) {
            if value.is_null() {
                continue;
            }
            let rendered = match value {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            if rendered.is_empty() {
                continue;
            }
            path.push(if first { '&' } else { '?' });
            first = true;
            path.push_str(field);
            path.push('=');
            path.push_str(&g08_mini_percent_encode(&rendered));
        }
    }
    path
}

/// 最小内置 query 转义：仅放行 unreserved 字符，其余按 UTF-8 字节百分号编码，
/// 避免 `&`/`#`/空格注入 query。R1 注册时可替换为 ui crate 已有的 percent-encoding。
pub(crate) fn g08_mini_percent_encode(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '-' | '_' | '.' | '~' => c.to_string(),
            _ => format!("%{:02X}", c as u32),
        })
        .collect()
}

// ===== G08-04 目录 / 最近使用 / 收藏 / 安装升级卸载 ===========================

/// 目录搜索：GET /api/miniapps/catalog/search?query=&category=&limit=。
pub(crate) fn act_g08_mini_catalog_search<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let path = g08_mini_with_query(
        "/api/miniapps/catalog/search".to_string(),
        &req.params,
        &["query", "category", "limit"],
    );
    authed_json(state, "GET", &path, None, None)
}

/// 推荐目录：GET /api/miniapps/catalog/recommend?limit=。
pub(crate) fn act_g08_mini_catalog_recommend<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let path = g08_mini_with_query(
        "/api/miniapps/catalog/recommend".to_string(),
        &req.params,
        &["limit"],
    );
    authed_json(state, "GET", &path, None, None)
}

/// 最近使用：GET /api/miniapps/catalog/recent?limit=（{entries,sync}）。
pub(crate) fn act_g08_mini_catalog_recent<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let path = g08_mini_with_query(
        "/api/miniapps/catalog/recent".to_string(),
        &req.params,
        &["limit"],
    );
    authed_json(state, "GET", &path, None, None)
}

/// 收藏/取消收藏：POST /api/miniapps/catalog/favorite {app_id,favorite}。
pub(crate) fn act_g08_mini_catalog_favorite<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let body = json!({
        "app_id": param_str(&req.params, "app_id")?,
        "favorite": req.params.get("favorite").and_then(Value::as_bool).unwrap_or(false),
    });
    authed_json(
        state,
        "POST",
        "/api/miniapps/catalog/favorite",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 目录安装：POST /api/miniapps/catalog/install {app_id,version,device_id}。
/// 包体二进制下载/验签由 G08-01 供应链负责；服务端未挂载时如实 404/501。
pub(crate) fn act_g08_mini_catalog_install<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let body = json!({
        "app_id": param_str(&req.params, "app_id")?,
        "version": param_str(&req.params, "version")?,
        "device_id": param_str(&req.params, "device_id")?,
    });
    authed_json(
        state,
        "POST",
        "/api/miniapps/catalog/install",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 升级（含敏感能力确认）：POST /api/miniapps/catalog/upgrade
/// {app_id,version,device_id,decision:confirm|deny|cancel}。
pub(crate) fn act_g08_mini_catalog_upgrade<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let body = json!({
        "app_id": param_str(&req.params, "app_id")?,
        "version": param_str(&req.params, "version")?,
        "device_id": param_str(&req.params, "device_id")?,
        "decision": param_str(&req.params, "decision")?,
    });
    authed_json(
        state,
        "POST",
        "/api/miniapps/catalog/upgrade",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 卸载并清数据（二次确认）：POST /api/miniapps/catalog/uninstall
/// {app_id,device_id,decision} → {app_id,version,wiped:{storage_keys,bytes}}。
pub(crate) fn act_g08_mini_catalog_uninstall<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let body = json!({
        "app_id": param_str(&req.params, "app_id")?,
        "device_id": param_str(&req.params, "device_id")?,
        "decision": param_str(&req.params, "decision")?,
    });
    authed_json(
        state,
        "POST",
        "/api/miniapps/catalog/uninstall",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

// ===== G08-02 / G08-03 宿主运行态与权限 broker（本地容器，待接线） ==========

/// 访客能力调用：mini.host.request {app_id,session_id,request_id,method,scope,params,origin}。
/// 目标：wxlike-container Broker 逐项裁决（缺权限 not_granted，不静默降级），
/// 经 JS 能力收敛守卫与 cpu/内存/时长预算；ui crate 接入容器会话前显式 NotImpl。
pub(crate) fn act_g08_mini_host_request<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.host.request（app_id={app_id}）：桌面桥尚未接入 wxlike-container 访客 broker/会话；\
         待 ui crate 依赖 wxlike-container 并在 CoreState 注入 Broker 后实现。\
         缺权限必须回 not_granted，禁止静默降级或默认放行"
    )))
}

/// 启动小程序运行时：mini.host.launch {app_id,device_id} → MiniRuntimeState。
pub(crate) fn act_g08_mini_host_launch<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.host.launch（app_id={app_id}）：wxlike-container MiniHost 生命周期/预算尚未接入桌面桥；\
         启动前须过目录撤销墓碑（revoked 拒绝启动）与 JS 能力收敛"
    )))
}

pub(crate) fn act_g08_mini_host_pause<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.host.pause（app_id={app_id}）：MiniHost 会话控制未接入桌面桥"
    )))
}

pub(crate) fn act_g08_mini_host_resume<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.host.resume（app_id={app_id}）：MiniHost 会话控制未接入桌面桥"
    )))
}

pub(crate) fn act_g08_mini_host_terminate<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.host.terminate（app_id={app_id}）：MiniHost 终止/预算超限终止未接入桌面桥"
    )))
}

pub(crate) fn act_g08_mini_host_status<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.host.status（app_id={app_id}）：MiniHost 运行态/预算快照未接入桌面桥"
    )))
}

// ===== G08-01 发布验签 / 安装 / 升级 / 回滚（供应链） ========================

/// 验签：mini.release.verify {app_id,version,manifest_digest,signature}。
/// 本构建无发布信任根 → 必须 NOT_IMPLEMENTED「未配置发布信任根」，禁止默认放行；
/// 接入 wxlike-miniapps::ReleaseService 后委托 verify()，无根时其内部即回该错误。
pub(crate) fn act_g08_mini_release_verify<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.release.verify（app_id={app_id}）：未配置发布信任根（无真实发布密钥/发布服务），\
         验签显式不可用（NOT_IMPLEMENTED），禁止默认放行；接入 ReleaseService+TrustRoot 后委托 verify"
    )))
}

/// 安装已验签包：mini.release.install（Installer 崩溃安全事务 + 原子激活）。
pub(crate) fn act_g08_mini_release_install<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.release.install（app_id={app_id}）：wxlike-miniapps Installer 包体二进制安装尚未接入桌面桥"
    )))
}

/// 升级：mini.release.update（单调水位线防降级，敏感能力增量走 catalog 确认）。
pub(crate) fn act_g08_mini_release_update<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.release.update（app_id={app_id}）：Installer 升级事务尚未接入桌面桥"
    )))
}

/// 回滚：mini.release.rollback {app_id}（仅选已安装完整旧版本写 pin，不降水位线）。
pub(crate) fn act_g08_mini_release_rollback<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let app_id = param_str(&req.params, "app_id")?;
    Err(BridgeError::NotImpl(format!(
        "mini.release.rollback（app_id={app_id}）：Installer pin 回滚尚未接入桌面桥"
    )))
}

/// G08 小程序新增动作总路由（仅含旧 mini_router 未覆盖的 17 个 id）。
/// R1 可在 dispatch.inc::mini_router 末尾委托本函数，或把各臂直接并入 match。
pub(crate) fn g08_mini_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        // G08-04 目录
        "mini.catalog.search" => act_g08_mini_catalog_search(app, state, core, req),
        "mini.catalog.recommend" => act_g08_mini_catalog_recommend(app, state, core, req),
        "mini.catalog.recent" => act_g08_mini_catalog_recent(app, state, core, req),
        "mini.catalog.favorite" => act_g08_mini_catalog_favorite(app, state, core, req),
        "mini.catalog.install" => act_g08_mini_catalog_install(app, state, core, req),
        "mini.catalog.upgrade" => act_g08_mini_catalog_upgrade(app, state, core, req),
        "mini.catalog.uninstall" => act_g08_mini_catalog_uninstall(app, state, core, req),
        // G08-02/03 宿主
        "mini.host.request" => act_g08_mini_host_request(app, state, core, req),
        "mini.host.launch" => act_g08_mini_host_launch(app, state, core, req),
        "mini.host.pause" => act_g08_mini_host_pause(app, state, core, req),
        "mini.host.resume" => act_g08_mini_host_resume(app, state, core, req),
        "mini.host.terminate" => act_g08_mini_host_terminate(app, state, core, req),
        "mini.host.status" => act_g08_mini_host_status(app, state, core, req),
        // G08-01 供应链
        "mini.release.verify" => act_g08_mini_release_verify(app, state, core, req),
        "mini.release.install" => act_g08_mini_release_install(app, state, core, req),
        "mini.release.update" => act_g08_mini_release_update(app, state, core, req),
        "mini.release.rollback" => act_g08_mini_release_rollback(app, state, core, req),
        _ => Err(BridgeError::NotImpl(format!(
            "g08 mini 碎片未登记 action：{}（需 R1 在 dispatch mini_router / IMPLEMENTED_ACTIONS 注册）",
            req.action_id
        ))),
    }
}

/// 待 R1 追加到 support_state.inc::IMPLEMENTED_ACTIONS 的 action_id 清单。
/// 旧 6 个 mini.* 已在 dispatch.inc 注册，不在此重复。
pub(crate) const G08_MINI_ACTIONS: &[&str] = &[
    // G08-04 目录 / 最近 / 收藏 / 安装升级卸载
    "mini.catalog.search",
    "mini.catalog.recommend",
    "mini.catalog.recent",
    "mini.catalog.favorite",
    "mini.catalog.install",
    "mini.catalog.upgrade",
    "mini.catalog.uninstall",
    // G08-02/03 宿主运行态与权限 broker
    "mini.host.request",
    "mini.host.launch",
    "mini.host.pause",
    "mini.host.resume",
    "mini.host.terminate",
    "mini.host.status",
    // G08-01 发布验签 / 安装 / 升级 / 回滚
    "mini.release.verify",
    "mini.release.install",
    "mini.release.update",
    "mini.release.rollback",
];
