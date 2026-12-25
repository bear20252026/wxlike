# G07 发现域（二维码 / 识物翻译 / 位置摇一摇 / 服务目录 / 出行生活 / 名片）实现计划与交付清单

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 范围：`crates/features/discovery/**`、`crates/service-catalog/**`、`crates/vision/**`、
> `crates/translation/**`、`apps/desktop-web/src/features/discover/**`、
> `integration-requests/G07/**`、`docs/plan/discovery.md`，以及**仅新建**
> `ui/src-tauri/src/core_bridge/domains/discover.inc`。
> 不 reset、不覆盖他人改动、不 commit、不 push；不改 `dispatch.inc`、`support_state.inc`、
> `apps/desktop-web/src/shell/**`、根 `Cargo.toml`、`server/src/lib.rs`、`crates/api/**`、
> `server/src/*_mount.rs`、`contracts/lock-policy*`、`scripts/**`、其他组 crate。
>
> 契约唯一真相：`contracts/domains/discovery/actions.yaml`、
> `contracts/domains/services/actions.yaml`；共享注册协议：
> `desktop-bridge-contract.md`「七、全量交付的文件所有权与注册协议」。

## 0. 本次落地结论（先看）

- **Rust 四 crate 在 HEAD（985d08d）已成型并通过 `cargo check` / `cargo test`**，本次会话
  **未改 Rust 源码**（逐模块核验，避免破坏绿色构建）：
  - `wxlike-discovery`：QR 编解码/安全深链/支付确认令牌、地理网格/附近、摇一摇匹配节流去重、
    实时位置共享、可撤销名片码；
  - `wxlike-service-catalog`：供应商目录、报价单、统一订单状态机（下单/履约/取消/退款/查询恢复/幂等）、
    缴费公益、机酒演出医疗、零售、游戏 provider adapter；
  - `wxlike-vision`：识物/OCR/语音 adapter trait + 同意/数据删除编排，无模型无密钥时诚实 `NOT_SUPPORTED`；
  - `wxlike-translation`：翻译 adapter trait + 同意/数据删除编排，无密钥时诚实 `NOT_SUPPORTED`。
- **服务端组合根已在工作树接线**（`server/src/stack/mod.rs:229/235/236`，他人 WIP 但已存在）：
  - `discover_mount::assemble` → `/api/services`、`/api/quotes`、`/api/orders*`（G07-04）；
  - `discovery_mount::assemble` → `/api/v1/scan*`、`/api/v1/qr`、`/api/v1/nearby/*`、
    `/api/v1/shake/*`（G07-01、G07-03）；
  - `ai_mount::assemble` → `/api/v1/recognition/*`、`/api/v1/translation*`（G07-02，无供应商时 503）。
- **本次新增桌面端闭环**：
  - `ui/src-tauri/src/core_bridge/domains/discover.inc`（**新建碎片，待 R1 include/注册**）：
    `g07_discover_domain_router` 覆盖 `qr.* / ocr.* / translate.* / location.* / services.* /
    discover.* / card.*` 共 78 个 action 登记项；已挂端点走认证出口透传，未装配组显式
    `NOT_IMPLEMENTED` 并写明缺口；
  - `apps/desktop-web/src/features/discover/actions.ts`：七前缀 action id 唯一来源、
    `DiscoverActionError`、core dispatch 客户端与 `setDiscoverDispatcher` 注入点、
    购物/游戏/应用路由表 `APP_ROUTES` + 外链白名单校验 + G08 `mini.*` 借用登记；
  - `VisionPanel.tsx`（识物/OCR/语音/翻译 + 授权）、`NearbyPanel.tsx`（附近/摇一摇/POI/共享入口）、
    `ServiceHubPanel.tsx`（出行/酒店/电影/医疗/缴费/公益/购物/游戏入口）、
    `ContactCardPanel.tsx`（名片码生成/解析/轮换/撤销/保存分享）、`DiscoverHub.tsx`（标签聚合）；
  - `ServicesPage.tsx` **增量**挂载 `<DiscoverHub />`（旧 HTTP 切片、testid、流程全部保留）。
- **自检（真实 exit code）**：
  - `cargo check -p wxlike-discovery -p wxlike-service-catalog -p wxlike-vision -p wxlike-translation`
    → **exit 0**（仅 unused-dependency 警告，不影响构建）；
  - `cargo test -p …`（同上四包）→ **exit 0，112 passed / 0 failed**；
  - `npx tsc --noEmit`（apps/desktop-web）→ **exit 0**；
  - `vitest run src/features/discover` → discover 自身 **9/9 通过**；同文件内 4 个
    `MiniAppsPage` 用例失败，属他人 G08 WIP（`features/mini/MiniAppsPage.tsx`、`model.ts`
    工作树已改 +701/-164，新增 `mini/actions.ts` 等），与本次改动无关，仅报告不修改。

## 1. G07 九张卡 → 实现映射

| 卡 | 域实现（crate/模块） | 服务端挂载 | 桥动作（domains/discover.inc） | UI | 测试 | 无供应商/未装配时 |
|---|---|---|---|---|---|---|
| G07-01 二维码解码与安全深链 | `discovery/src/qr/{codec,scanner,wire,render,camera,mod}.rs` | `discovery_mount.rs`：`POST /api/v1/scan`、`/api/v1/scan/confirm`、`POST /api/v1/qr` | `qr.scan.decode`、`qr.scan.confirm_external`、`qr.scan.approve_payment`、`qr.render` | `ScanPanel.tsx`（既有，摄像头+解码+历史） | `tests/qr_scan.rs`（10） | 外链非白名单 403；支付码一次性 nonce 消费；无摄像头权限明确提示 |
| G07-02 识物/OCR/翻译/语音 | `vision/src/{service,ports}.rs`、`translation/src/{service,ports}.rs` | `ai_mount.rs`：`/api/v1/recognition/jobs`、`/consent`、`/data`；`/api/v1/translation`、`/consent`、`/data` | `ocr.vision.identify/ocr`、`ocr.speech.transcribe`、`ocr.vision.consent.*`、`ocr.vision.data.delete`；`translate.text/consent.* /data.delete` | `VisionPanel.tsx` | `vision/tests/vision.rs`（9）、`translation/tests/translation.rs`（10） | 无模型/无密钥 → 服务端 503 `DEPENDENCY_UNAVAILABLE`，桥映射为 `NOT_IMPLEMENTED`/依赖不可用；**不编造识别/译文** |
| G07-03 位置附近与摇一摇 | `discovery/src/geo.rs`、`matching.rs` | `discovery_mount.rs`：`/api/v1/nearby/{opt-in,presence,block,report}`、`/api/v1/shake/{start,join,proposals/confirm,cancel}` | `location.geo.*`、`location.match.*` | `NearbyPanel.tsx` | `geo_matching.rs`（6） | 未授权不发布；摇一摇节流/去重/提案一次性过期 |
| G07-04 服务目录/报价/统一订单 | `service-catalog/src/{catalog,quote,order/*,store,payment}.rs` | `discover_mount.rs` + `http.rs`：`GET /api/services`、`GET /api/quotes`、`POST/GET /api/orders`、`GET /api/orders/{id}`、`POST /api/orders/{id}/refund` | `services.catalog.list/get`、`services.quote.create/get`、`services.order.create/list/get/refund`、`services.order.fulfill/cancel/query` | `ServicesPage.tsx`（既有目录/报价/下单/退款）+ `ServiceHubPanel.tsx` | `service-catalog/tests/{http,orders,store_recovery}.rs`（15+15+9） | 生产空供应商+显式拒绝支付端口：报价/下单 501 `BLOCKED_EXTERNAL`，不放假价；支付只经 G06 |
| G07-05 缴费/公益 | `service-catalog/src/providers/utilities.rs` | **HTTP 动作面未挂**（域内就绪） | `services.utilities.bill_lookup/pay_bill/donate`（桥显式 `NOT_IMPLEMENTED`） | `ServiceHubPanel.tsx`（缴费/公益入口） | `tests/utilities.rs`（10） | 无供应商沙箱凭据 → 不放假账单/假捐赠受理；账单 HMAC 验签+金额绑定+收款方一致 |
| G07-06 出行/酒店/电影/医疗 | `service-catalog/src/providers/reservations.rs` | **HTTP 动作面未挂**（域内就绪） | `services.reservations.search/hold/confirm/profile.*/cancel`（桥 `NOT_IMPLEMENTED`） | `ServiceHubPanel.tsx`（出行/酒店/电影/医疗入口） | `tests/reservations.rs`（7） | 无真实供应商/医疗授权 → 不放假票/假号源；库存预占 TTL、敏感资料加密+审计、Saga 补偿 |
| G07-07 购物/游戏/应用路由 | `service-catalog/src/providers/{retail,games}.rs` | **HTTP 动作面未挂**（域内就绪） | `services.retail.*`、`services.games.*`（桥 `NOT_IMPLEMENTED`）；游戏启动借用 G08 `mini.host.launch` | `ServiceHubPanel.tsx` + `actions.ts` `APP_ROUTES`/`resolveAppRoute`/`checkExternalDeepLink` | `tests/retail.rs`（6）、`tests/games.rs`（6） | 零售无供应商不放假购物车/结算；游戏无验签包不上架；**缺失小程序运行时时指向 G08 mini action，不重复实现运行时** |
| G07-08 位置消息/POI/导航/实时共享 | `discovery/src/location_share.rs`（+ `geo.rs` POI 模型） | **server 挂载未挂**；POI/导航依赖外部 adapter | `location.poi.search`、`location.navigate`、`location.share.start/join/update/latest/leave/stop`（桥 `NOT_IMPLEMENTED`） | `NearbyPanel.tsx`（POI/共享入口） | `location_share.rs`（7） | 无地图供应商 → POI `NOT_IMPLEMENTED`（不返回静态附近）；导航属 G13-06 受限 OS 深链；实时共享依赖 G03 会话授权与 TTL |
| G07-09 个人名片二维码 | `discovery/src/contact_qr.rs`（+ `qr/render.rs`） | **server 挂载未挂**（`/api/v1/contact-cards` 待 G00） | `card.create/render/resolve/rotate/revoke_all/request_friend/save/share`（桥 `NOT_IMPLEMENTED`） | `ContactCardPanel.tsx` | `contact_qr.rs`（7） | 签名 wire+过期+轮换/全撤销；好友申请走 G02、保存分享走 G04 MediaPort；未装配不生成可扫描假名片 |

> 说明：G07-01/02/03/04 的服务端 HTTP 面已在当前工作树由组合根装配（见第 0 节），
> 桥碎片对这些端点做真实透传；G07-05/06/07/08/09 的**域逻辑与测试已在 crate 内**，
> 但 HTTP 动作面/外部端口尚未装配，桥按硬规则 2 显式 `NOT_IMPLEMENTED`，不伪造成功。

## 2. 真实接口与诚实降级策略

1. **桥不直连任何地图/支付/AI SDK**：所有外部调用经 `authed_json`/`call_platform`
   走认证 Rust 核心会话，Bearer 不出 Rust；前端不持有供应商密钥。
2. **无供应商即明确错误**：
   - 服务端无模型/密钥：vision/translation 回 503 `DEPENDENCY_UNAVAILABLE`；
   - 服务端无供应商沙箱凭据：service-catalog 回 501 `BLOCKED_EXTERNAL`；
   - 桥碎片对未装配动作组直接回 `BridgeError::NotImpl`，文案写明缺口与依赖组；
   - 前端 `discoverCall` 把 `{ok:false}` 折成 `DiscoverActionError`，面板用
     `discoverErrorText` 原样展示中文原因，**不本地编造识别/翻译/报价/票/POI/名片**。
3. **安全深链不允许无确认执行敏感跳转**：`qr.scan.decode` 只产出“待确认动作”；
   外链必须经 `qr.scan.confirm_external`（服务端 https + 域名白名单复核，非白名单 403）；
   支付码经 `qr.scan.approve_payment`（confirm_token 绑定 actor/金额/币种/收款人，单次有效）。
   前端 `checkExternalDeepLink` 仅为前置提示，桥侧二次校验才是安全边界。
4. **订单不重复造账本**：下单/取消/履约/退款全部走既有 `service-catalog` OrderService
   与 G06 PaymentPort（当前组合根注入 `UnwiredPayment` 显式拒绝），本域不自建余额/账本。
5. **位置隐私**：附近/摇一摇/共享均需显式 opt-in；发布带 TTL，撤销即清；
   摇一摇匹配有节流、去重与一次性提案；实时共享 seq 单调、断网不伪造、停止即清。
6. **名片最小披露**：二维码只含 opaque capability（服务端存 SHA-256 哈希）+ HMAC 签名 +
   过期时间，不承载完整资料；轮换使旧码立即失效，可全量撤销。

## 3. 桥碎片注册步骤（待 R1，本代理无权改 dispatch.inc / support_state.inc）

文件：`ui/src-tauri/src/core_bridge/domains/discover.inc`（**新建，当前未被 include，
不参与编译**；已用 /tmp 桩 crate 对其做真实类型检查，`cargo check` exit 0）。

1. `ui/src-tauri/src/core_bridge.rs` 的 include 序列追加：
   ```rust
   include!("core_bridge/domains/discover.inc");
   ```
2. `dispatch.inc::route_for` 增加前缀臂（head 取第一段，family 任意）：
   ```rust
   ("qr", _)         => g07_discover_domain_router::<R>,
   ("ocr", _)        => g07_discover_domain_router::<R>,
   ("translate", _)  => g07_discover_domain_router::<R>,
   ("location", _)   => g07_discover_domain_router::<R>,
   ("services", _)   => g07_discover_domain_router::<R>,
   ("card", _)       => g07_discover_domain_router::<R>,
   ```
   `discover.*` 已由顶层 `discover.inc` 的 `discover_router` 注册（6 条旧臂，
   `discover.services/quote/order_create/order_get/orders/order_refund`）。
   若 R1 选择把 `discover` 头也并入本碎片，可把 `("discover", _)` 改指
   `g07_discover_domain_router`（碎片末尾已含同构 `discover.*` 臂），并移除旧
   `discover_router` 避免双注册；**推荐保留旧路由、只新增六个前缀臂**。
3. `support_state.inc::IMPLEMENTED_ACTIONS` 追加碎片末尾 `G07_DISCOVER_ACTIONS`
   清单（**78 个 action_id**，分组求和：qr 4 + ocr 6 + translate 4 +
   location 18〔geo 6 + match 4 + poi/nav 2 + share 6〕+ services 32
   〔catalog 2 + quote 2 + order 7 + utilities 3 + reservations 7 +
   retail 4 + games 7〕+ discover 6 + card 8 = 78；注册时以文件常量实际条目为准），
   capabilities 才会如实上报；未登记前前端收到 `NOT_IMPLEMENTED`。
4. 注册后 R1 需在 `ui/src-tauri` 跑 `cargo check` 确认 include 合并无符号冲突
   （碎片全部使用 `g07_` 前缀，不重复定义 `act_discover_*`）。

## 4. 前端注入与跨命名空间借用（待 W1 / shell）

- `apps/desktop-web/src/features/discover/actions.ts` 暴露 `setDiscoverDispatcher`；
  shell/store 或 W1 在 core 会话就绪后调用
  `setDiscoverDispatcher(coreDispatcher(core))`（与 commerce/mini 同范式）。
  未注入时 `discoverCall` 本地抛 `NOT_IMPLEMENTED`，面板显示“待注册”，不发 raw IPC。
- 面板只通过 `discoverCall` 走 `DISCOVER_ACTIONS` 中的 action id；不新增 `invoke/fetch`。
- **跨命名空间借用登记**：游戏/应用启动借用 G08 `mini.catalog.search` /
  `mini.host.launch`（见 `APP_ROUTES` 与 `resolveAppRoute`）。按契约跨命名空间借用须在
  G08 注册清单同步登记；G07 不重复实现小程序运行时。G08 运行时未就绪时前端路由解析
  返回 `MINI_RUNTIME_MISSING` 并提示指向 G08，实际能否启动以 core_dispatch 回执为准。
- UI 挂载：`DiscoverHub` 已增量挂进 `ServicesPage.tsx`（`#/discover` 既有路由），
  **无需改 `apps/desktop-web/src/shell/**`**；标签页懒加载，挂载不自动发请求。

## 5. 自检记录（真实命令与 exit code）

| 检查 | 命令（工作目录 wxlike-audit） | 结果 |
|---|---|---|
| Rust 编译 | `cargo check -p wxlike-discovery -p wxlike-service-catalog -p wxlike-vision -p wxlike-translation` | **exit 0**（仅 unused 依赖警告） |
| Rust 测试 | `cargo test -p wxlike-discovery -p wxlike-service-catalog -p wxlike-vision -p wxlike-translation` | **exit 0，112 passed / 0 failed** |
| 前端类型 | `npx tsc --noEmit`（apps/desktop-web） | **exit 0** |
| 前端测试 | `npx vitest run src/features/discover` | discover 自身 **9/9 通过**；同文件 4 个 `MiniAppsPage` 用例失败（他人 G08 WIP，见第 0 节），仅报告 |
| 桥碎片语法 | /tmp 桩 crate `cargo check` include `domains/discover.inc` | **exit 0**（仅桩 dead-code 警告） |

> 说明：`cargo check` 警告来自四 crate `Cargo.toml` 中未被当前代码引用的依赖
> （如 `thiserror`/`tokio` 等历史声明），不影响编译与测试；是否清理由后续维护决定，
> 本次为避免无关 churn 未改 `Cargo.toml`。

## 6. 剩余具体缺口（按依赖组，均非本代理独占写范围）

1. **R1 桥注册**：`domains/discover.inc` 尚未被 `core_bridge.rs` include、
   `route_for` 未挂六前缀臂、`IMPLEMENTED_ACTIONS` 未登记 78 项；注册前桌面端
   `discoverCall` 本地 `NOT_IMPLEMENTED`。
2. **W1/shell 前端注入**：`setDiscoverDispatcher(coreDispatcher(core))` 尚未在
   shell 启动序列调用；`DISCOVER_ACTIONS` 尚未并入 `shell/core-contract.ts` 的
   `ACTIONS` 类型目录（该文件属 shell/**，本代理只读）。
3. **G07-05/06/07 HTTP 动作面**：`utilities.rs`/`reservations.rs`/`retail.rs`/`games.rs`
   域逻辑与测试齐备，但 `server/src/*_mount.rs`（禁改）未挂 provider 动作路由；
   需 G00 组合根装配 + 供应商沙箱凭据。
4. **G07-08**：`location_share.rs` 未挂 server 路由；实时共享依赖 G03 会话授权集；
   `location.poi.search` 需地图供应商 `PoiPort` 凭据；`location.navigate` 属 G13-06
   受限 OS 导航深链/导航组件。
5. **G07-09**：`contact_qr.rs` 未挂 `/api/v1/contact-cards`；`card.request_friend`
   依赖 G02 `FriendRequestPort`，`card.save/share` 依赖 G04 `MediaPort`。
6. **G07-02 真实模型**：vision/translation adapter trait 已定义，需接入真实
   识物/OCR/语音/翻译供应商与密钥（`WXLIKE_*_API_KEY` 仅 secret reference）；
   接入前保持诚实 503/`NOT_SUPPORTED`。
7. **G07-04 支付与订单动作**：组合根当前注入 `UnwiredPayment`（显式拒绝），
   真实扣款/退款需 G06 `PaymentPort` 适配器；订单 `fulfill/cancel/query` HTTP 臂待装配
   （OrderService 状态机与 ORDER-01 查询恢复已在 crate 内）。
8. **外部物理阻塞**：`PRINTED_QR_PHYSICAL_DEVICE_SCAN`（实体二维码/摄像头真机扫码）
   需真机验收；相机取景/闪光灯属 G13-06 PlatformPort。
9. **集成请求文档同步**：`integration-requests/G07/G07-0{1..9}.yaml` 写于 2026-12-02，
   其中 G07-01/02/03/04 的 `route_mounts` 标注 `PENDING_G00_ASSEMBLY`，当前工作树已由
   `server/src/stack/mod.rs` 装配对应路由；后续可由 G07 owner 回写 yaml 状态与 CI URL。

## 7. 本次文件清单

**新增（本代理独占写）**
- `ui/src-tauri/src/core_bridge/domains/discover.inc`（桥碎片，待 R1 注册）
- `apps/desktop-web/src/features/discover/actions.ts`
- `apps/desktop-web/src/features/discover/VisionPanel.tsx`
- `apps/desktop-web/src/features/discover/NearbyPanel.tsx`
- `apps/desktop-web/src/features/discover/ServiceHubPanel.tsx`
- `apps/desktop-web/src/features/discover/ContactCardPanel.tsx`
- `apps/desktop-web/src/features/discover/DiscoverHub.tsx`
- `docs/plan/discovery.md`（本文件）

**修改（本代理独占写范围，增量、保留旧行为）**
- `apps/desktop-web/src/features/discover/ServicesPage.tsx`：新增 `DiscoverHub` 导入与
  页面末尾挂载；既有 `ScanPanel`、服务格子、报价/下单/退款、testid 与流程不变。

**未改（只读核验）**：`crates/features/discovery/**`、`crates/service-catalog/**`、
`crates/vision/**`、`crates/translation/**`（HEAD 已成型，`cargo check`/`cargo test` 绿）；
`dispatch.inc`、`support_state.inc`、`shell/**`、根 `Cargo.toml`、`server/src/lib.rs`、
`crates/api/**`、`server/src/*_mount.rs`、`contracts/lock-policy*`、`scripts/**`、其他组 crate。

## 8. 回滚

- 前端：删除 `DiscoverHub` 挂载与 6 个新增 ts/tsx 文件、还原 `ServicesPage.tsx` 即可，
  不影响既有 HTTP 切片与测试。
- 桥：删除 `domains/discover.inc`（未被 include，删除无副作用）；R1 若已注册，移除
  `route_for` 六前缀臂与 `IMPLEMENTED_ACTIONS` 登记项。
- 数据：本域不写账本、不做迁移；名片/位置/共享记录为域内内存/sidecar，回滚不产生
  不可变资金事实。
