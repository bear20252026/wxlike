# 包3 · 四能力后端契约核对与客户端 Unavailable 占位 blocker 账

- 仓库：`/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 分支 / HEAD：`build/prefill-server` @ `66d9278`（只读审计，未做任何 git 写操作）
- 审计日期：2026-12-13（Asia/Shanghai）
- 方法：只认代码与契约文件，逐条给 `文件:行号`；**不把"有 UI 壳 / 有域服务 / 有测试"当成"后端契约已上线"**。
- 结论口径：
  - **CONTRACT_PRESENT**：server 组合根真实挂载 route + DTO/信令处理 + 鉴权（可被命令复验）。
  - **PARTIAL**：存在部分契约（如固定金额票据 / 呼叫生命周期），但任务所指能力的关键半边缺失。
  - **ABSENT**：无 route / 无 DTO / 无信令，客户端必须显式 `Unavailable(capability, reason)`，禁止假 Ready、禁止硬编码码值。

> 客户端既有占位形态（照抄，不新造枚举）：
> Dart 侧 `G13FailureKind.unavailable`（`apps/mobile/lib/features/content/g13/core.dart:73`）
> 与工厂 `G13Failure.upstreamNotWired(String port, [String? detail])`（`core.dart:98-103`，
> 机器码 `UPSTREAM_NOT_WIRED`）；各端口的 `Unavailable*Port` 实现集中在
> `apps/mobile/lib/features/content/g13/unavailable_ports.dart`。
> Rust 侧同形态为 `StoreError::Unavailable(String)`（`crates/client-core/src/ports/store.rs:75`）、
> `SecretError::Unavailable`（`ports/secrets.rs:58`）、`NotificationError::Unavailable`
> （`ports/notification.rs:30`）。本包未改 Rust 客户端（`crates/ffi/src/client/**` 在禁止清单）。

---

## 0. 总表

| 能力 | 后端契约判定 | 关键证据 | 客户端占位（已存在，非假 Ready） | 缺口性质 |
|---|---|---|---|---|
| 付款码（付款人出示动态码，商户扫） | **ABSENT**（方向相反，仅有权益票码与"付款人扫商户票"） | `crates/features/commerce/src/http.rs:24-70`（动作表无付款码签发）；`entitlements.rs:378-393`；`http.rs:300-303` | `UnavailableCommercePort.paymentCode` `unavailable_ports.dart:322-325`；`PayPage` 付款段 `pay_page.dart:70` | 缺付款人动态码签发 + 商户扫码扣款契约 |
| 收款码（个人/任意金额收款码） | **PARTIAL**：固定金额订单票据真实存在；个人/任意金额可复用收款码 **ABSENT** | 固定金额：`http.rs:27,263-285`、`contracts/domains/commerce/actions.yaml:68-77`、`payments/intents.rs:235-269`；个人码缺失：`apps/desktop-web/src/win/pages/money/ReceiveCodePage.tsx:4-8` | 同一 `paymentCode(kind:'receive')` 走 `UnavailableCommercePort`；桌面端 `ReceiveCodePage.tsx` 无真实 ticket 时不画假码 | 缺 `collection.code` 类个人/任意金额收款码 action 与 FFI 绑定 |
| location（会话内发位置 / 实时共享） | **PARTIAL**：附近的人/粗网格 presence **CONTRACT_PRESENT**；会话内发位置 + 实时位置共享 **ABSENT** | 附近：`server/src/discovery_mount.rs:114-121`、`server/src/discovery_mount/geo.rs:15-93`；会话共享未挂载：`crates/features/discovery/src/location_share.rs:175-232`（server 零引用）；无 location 消息类型：`apps/mobile-android/.../LocationBlocker.kt:6-8` | `UnavailableLocationPort` `unavailable_ports.dart:509-544`；`LocationPort` `ports.dart:372-394`；Android `LocationBlocker.kt:13-27` | 缺 location 消息类型/落库同步 + 实时位置广播通道 |
| WebRTC（音视频媒体协商/媒体面） | **PARTIAL**：1v1 呼叫生命周期信令 **CONTRACT_PRESENT**；WebRTC SDP/ICE 协商与媒体面 **ABSENT** | 生命周期：`crates/platform/src/call_signaling.rs:29-36`、`domain/call_signaling.rs`、`storage/migrate/core.rs:140`；媒体缺失：无 sdp/candidate 路由、`server/src` 不依赖 `wxlike-rtc`、`server/src/calls_mount.rs:4-7,110-116` 全 501 | `UnavailableCallPort` `unavailable_ports.dart:178-247`；`CallPort` `ports.dart:138-146`；`call_page.dart:29-47` 失败走 SnackBar | 缺 SDP/ICE 信令路由、SFU/媒体面、TURN 凭据与原生 WebRTC 栈 |

> 说明：`apps/mobile/lib/main.dart:169-183` 的生产组合根 `ProductionRoot` 当前只接
> account/messaging/identity/attachment 端口，**尚未把 g13 的 commerce/location/calls 端口挂进
> `WxlikeMobileApp`**；`unavailablePorts()`（`unavailable_ports.dart:563-579`）目前仅在本文件内被引用。
> 因此这些 g13 页面在主壳里既未被假数据填充，也尚未进入生产导航；挂载到主壳属于独立集成步骤，
> 不在本包允许改动范围。**"未挂主壳"不等于"能力 Ready"**，本表以后端契约为准。

---

## 1. 付款码（付款人出示动态付款码）—— ABSENT

### 1.1 后端事实（file:line）

1. commerce 动作分发表 `crates/features/commerce/src/http.rs:24-70` 共 43 个 action，
   **没有** `payment.payer-code` / `payment.code.issue` / `payment.code.charge` 之类的
   "付款人出示码、商户扫"动作。与"码"相关的只有：
   - `entitlement.barcode`（`http.rs:62` 分发，handler `http.rs:705-709`）：
     调 `Commerce::ticket_barcode`，返回 `{format, value}`。
   - `payment.qr.pay`（`http.rs:30`，handler `http.rs:300-303`）：`pay_with_ticket(actor, ticket)`。
2. `ticket_barcode` 语义是**权益票证码**，不是支付工具付款码：
   `crates/features/commerce/src/entitlements.rs:378-393`
   - 仅允许 `EntitlementKind::Ticket`（`:380-384`），否则 `BadInput("barcode is only available for tickets")`；
   - 输出固定 `format = "wxlike.ticket.v1"`，`value = "wx1.{entitlement.id}.{hmac16}"`（`:389-392`）；
   - 结构注释明确"只含权益 ID 与短签名，**无用户凭据**"（`entitlements.rs:128`）。
3. `payment.qr.pay` 的方向是**付款人扫商户票**，与微信"付款码"方向相反：
   - 契约 `contracts/domains/commerce/actions.yaml:99-107`：`scope: "扫描方为付款人"`，
     参数 `{ ticket }`，`confirmation: "票据内签名与 intent 现状态逐字段比对"`；
   - 领域实现 `crates/features/commerce/src/payments/intents.rs:235-238`
     `pay_with_ticket` → `verify_ticket`（`:244-269`，7 段签名票据
     `v1.intent.amount.currency.payee_hash.expires.sig`）→ `pay_payment_intent`。
   - 即：现有链路是"商户/收款方生成固定金额票据 → 付款人扫码核销"，**不是**
     "付款人设备生成轮换动态码 → 商户扫码扣款"。

### 1.2 客户端占位（已存在，禁止改成假 Ready）

- 端口契约：`CommercePort.paymentCode({required String kind, required String idempotencyKey})`
  `apps/mobile/lib/features/content/g13/ports.dart:238`（注释 `:236-237`：标准可扫码收/付款码载荷，码图由平台桥渲染）。
- 显式不可用实现：`UnavailableCommercePort.paymentCode`
  `apps/mobile/lib/features/content/g13/unavailable_ports.dart:322-325` → `_fail('commerce.paymentCode')`
  → `G13Failure.upstreamNotWired`（`core.dart:98-103`，`kind=unavailable`）。
- 页面：`apps/mobile/lib/features/commerce/pay_page.dart:31-35` 调 `paymentCode(kind: _kind)`，
  付款段 `:70`（`ButtonSegment(value: 'pay', label: Text('付款码'))`）；
  页面不自行画码，`qrBuilder == null` 时显示"二维码渲染未接入"（`pay_page.dart:96-110`），
  无硬编码码值。

### 1.3 缺什么 / 怎么补（后端 + 客户端）

1. 后端新增"付款人动态码"契约（建议动作 `payment.payer-code.issue` 与商户侧
   `payment.code.charge`）：
   - 签发：绑定付款人钱包/支付工具、金额上限或免密额度、短 TTL（如 60s）、一次性 nonce、
     HMAC 签名、防重放（服务端 nonce 存储 + 消费即失效）、频控与风控；
   - 扣款：商户扫码后服务端校验码签名/有效期/状态，创建并执行 payment intent，
     幂等键 + 商户侧对账；错误码沿用 `CommerceError` 既有风格（注意 `server/src/commerce_mount.rs`
     对 `CommerceError` 穷尽 match，新增变体需同步 server，本包不改 server）。
   - 契约落 `contracts/domains/commerce/actions.yaml`（params/result/scope/idempotency/errors）。
2. FFI：`crates/ffi/src/types/**` 加 record/字段映射（本包仅被允许改 red packet record，
   付款码 FFI 属后续包），`crates/ffi/src/client/**` 由包2 负责（本包禁止改）。
3. Dart：新增真实 `CommercePort` 实现替换 `UnavailableCommercePort`，`PayPage` 付款段接真实载荷，
   码图仍由平台桥按标准 QR 渲染；未接通前保持 `Unavailable`，不得用静态字符串/示例码填充。
4. 测试：服务端单测覆盖"过期/重放/非本人/余额不足/重复扣款"，客户端测试覆盖失败面板与不画假码。

---

## 2. 收款码（个人 / 任意金额收款码）—— PARTIAL（固定金额票据在，个人码缺）

### 2.1 已存在的真实半边：固定金额订单收款票据

- 路由：`POST /api/v1/commerce/actions/{action}` 挂载于 `server/src/commerce_mount.rs:102`
  （`assemble` `:55`，会话鉴权 `commerce_action` `:124`）。
- `payment.create` 动作：`crates/features/commerce/src/http.rs:27` 分发，
  handler `payment_create` `http.rs:263-285`：`create_payment_intent(...)` 返回
  `(intent, ticket)`，响应含 `"intent"` 与 `"ticket"`（`:282-285`）。
- 契约：`contracts/domains/commerce/actions.yaml:68-77`
  `result: { intent, ticket }`，`confirmation: "二维码票据绑定 intent/金额/币种/收款人/过期/nonce"`，
  `notes: 默认 15 分钟过期；票据可被扫描方代付`，`platform: [server]`。
- 核销：`payment.qr.pay` → `pay_with_ticket`（见 §1.1）。

> 这是"**指定金额 + 指定收款方**的订单/充值票据"，可渲染成商户收款码，但**不是**
> 微信式"个人收款码"（任意金额、可反复扫、收款人固定、金额由付款人输入）。

### 2.2 缺失的半边：个人 / 任意金额可复用收款码

- 桌面端已做过同一审计并诚实占位：`apps/desktop-web/src/win/pages/money/ReceiveCodePage.tsx:4-8`
  原文：后端**没有** `qrcode.personal` / `collection.code` 等个人收款码 ticket action；
  现有 `payment.create` 是指定金额/收款方的订单支付 intent，不能作为"任意金额扫码收款"的个人码；
  无真实 ticket 时码区显示明确占位，**不画假二维码**。
- `payment.create` 入参强制 `amount` 与 `payee_id`（`actions.yaml:69`；
  handler `http.rs:277-281`，`payee` 默认 actor、`amount = money(...)` 必填），
  且 `platform: [server]`（`actions.yaml:75`），不具备"付款人自填金额"的个人码语义。
- 全仓 Rust 源码检索 `收款码 / collect_qr / receive_money / merchant_qr / collection_qr / payee_code`
  无对应 action/route（命中均为 `.collect()` 迭代器噪声）。

### 2.3 客户端占位

- Dart：`PayPage` 的"收款码"段复用 `paymentCode(kind: 'receive')`（`pay_page.dart:71`），
  未绑定时同样落到 `UnavailableCommercePort.paymentCode`（`unavailable_ports.dart:322-325`）。
- 桌面 Web：`ReceiveCodePage.tsx` 无 ticket 时不渲染假码（`ReceiveCodePage.tsx:4-8` 与码区占位）。
- Android：`apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/cards/CardsPageLogic.kt`
  与 `pages/PagesE.kt` 出现"付款码/收款码"入口（只读核对，本包禁止改 Android 页面视觉）。

### 2.4 缺什么 / 怎么补

1. 后端新增个人收款码契约（建议 `collection.code.create` / `collection.code.get`）：
   - 绑定收款方身份（可含昵称/头像脱敏，服务端签发，不接受客户端自报头像为权威）；
   - 支持"固定金额"与"任意金额（付款人输入）"两种模式、可复用次数/有效期/过期、
     一次性 nonce 与签名；码载荷可被 `payment.qr.pay` 或新 `collection.pay` 核销；
   - 收款码本身不携带支付凭据，扫码后走标准 payment intent 状态机与幂等。
2. 契约与 FFI：`actions.yaml` 补 action；`crates/ffi` 增加 record/映射（后续包）；
   Dart 真实 `CommercePort` 绑定 `kind:'receive'`，替换 Unavailable。
3. 测试：服务端单测覆盖"任意金额/固定金额/过期/伪造签名/重复使用/收款方自付禁止"，
   客户端测试断言无 ticket 时不出现可扫假码。

---

## 3. location —— PARTIAL（附近的人真实；会话发位置/实时共享缺失）

### 3.1 已存在的真实契约：附近的人 / 粗网格 presence

- 路由装配：`server/src/discovery_mount.rs:109-130`
  - `POST /api/v1/nearby/opt-in`（`:114`）
  - `POST/GET/DELETE /api/v1/nearby/presence`（`:115-118`，发布/读自己状态/撤回）
  - `POST /api/v1/nearby`（`:119`，附近的人）
  - `POST /api/v1/nearby/block`（`:120`）、`POST /api/v1/nearby/report`（`:121`）
- handler：`server/src/discovery_mount/geo.rs:15-93`（opt-in `:16`、publish `:38`、
  presence `:64`、revoke `:78`、nearby `:93`）；域服务 `wxlike_discovery::geo::GeoService`
  （`discovery_mount.rs:32,62,89`）。
- 隐私口径：位置默认关闭、显式 opt-in、nearby 只回粗网格与距离档、永不回精确坐标
  （`discovery_mount.rs:10-11` 模块注释；`geo.rs` 实现）。

### 3.2 缺失的半边：会话内"发送位置"与"实时位置共享"

- 域服务存在但**未挂 server**：`crates/features/discovery/src/location_share.rs:175`
  `LocationShareService<C, L: PlatformLocationPort>`、`impl` `:182`（start/stop/active 等），
  测试 `crates/features/discovery/tests/location_share.rs`；但在 `server/src` 全量检索
  `location_share / LocationShare / share_start / /api/v1/location` **零命中**，
  即没有 HTTP route/DTO 装配，也没有 `PlatformLocationPort` 的生产实现注入。
- 消息层无 location 类型：Android 阻塞说明 `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/feature/media/LocationBlocker.kt:6-8`
  明确"服务端当前没有 location 消息类型（`msg.send` 仅支持 text/image/voice 等）"。
- 实时共享缺长连接广播/会话级订阅与过期机制（`LocationBlocker.kt:21-23`）。

### 3.3 客户端占位

- Dart 端口：`LocationPort` `apps/mobile/lib/features/content/g13/ports.dart:372-394`
  （`currentPlace :372`、`places :374`、`sendLocation :380`、`startSharing :386`、`stopSharing`、`activeShares :394`）。
- 显式不可用：`UnavailableLocationPort` `unavailable_ports.dart:509-544`，
  每个方法返回 `_fail('location.*')` 失败 Future（`:513-543`）。
- 页面：`apps/mobile/lib/features/discover/location/location_page.dart:49-51` 初始 `places`、
  `:82-83` 拉 `currentPlace/activeShares`，地图/导航由可选 `mapBuilder/navigate` 注入，
  注释明确"不拿 SVG 假装真实地点"（`location_page.dart:1-5`）。
- Android：`LocationBlocker.kt:13-27` 给出 `sendLocationBlockReason()` /
  `realtimeLocationBlockReason()` / `permissionDeniedReason()` 三段可展示原因，
  并有 `LocationBlockerTest.kt` 守护（只读，未改）。

### 3.4 缺什么 / 怎么补

1. `msg.send` 新增 `location` kind（纬度/经度/地址/坐标系/精度/POI），消息落库、
   history 与多端推送同步；聊天气泡渲染位置卡片（地图缩略图 + 点击导航）。
2. 实时位置共享：会话级位置订阅/广播（复用 WS/QUIC 长连接）、共享会话 TTL、
   显式停止与撤回、权限与隐私审计；把 `location_share.rs` 的 `LocationShareService`
   经 `server/src/discovery_mount.rs`（或新 mount）挂成真实 route + DTO，并提供
   `PlatformLocationPort` 生产实现。
3. 客户端：Dart 真实 `LocationPort`（FFI/HTTP + 定位权限）替换 Unavailable；
   Android 解除 `LocationBlocker` 前必须有服务端契约与真机验证。
4. 测试：服务端覆盖坐标校验/越权/过期/撤回/多端同步；客户端覆盖失败面板与"不使用假坐标"。

---

## 4. WebRTC —— PARTIAL（呼叫生命周期信令在；WebRTC 媒体协商/媒体面缺）

### 4.1 已存在的真实契约：1v1 呼叫生命周期 HTTP 信令

- 路由：`crates/platform/src/call_signaling.rs:29-36`
  - `POST /api/call/invite`（`:31`，body `InviteBody{callee_id, conv_id?, kind?}` `:38-45`）
  - `POST /api/call/{id}/accept`（`:32`）、`/decline`（`:33`）、`/hangup`（`:34`）
  - `GET /api/call/ice`（`:35`，诚实 ICE/TURN 配置探测）
- handler 鉴权 + 状态机错误映射：`call_signaling.rs:47-110`
  （非法转移 → 400 `ILLEGAL_CALL_TRANSITION` `:105-107`）。
- 域层：`crates/platform/src/domain/call_signaling.rs`（`CallSessionView`、
  `ILLEGAL_TRANSITION_MARKER` `:33`）；仓储 SQL `crates/platform/src/domain/repo/call_signaling.rs`；
  建表 `call_session_signaling` `crates/platform/src/storage/migrate/core.rs:140`。
- 挂载：`crates/platform/src/lib.rs:522` `.merge(call_signaling::routes())`，
  随 `Platform::router` 经 `server/src/feature_apps.rs:83` 进入运行中的 server。
- ICE 探测诚实：`GET /api/call/ice` 在缺 `WXLIKE_TURN_URL`/`WXLIKE_TURN_SECRET` 时精确返回
  `{"enabled":false,"reason":"turn_not_configured"}`，不编造 turn 地址/凭据
  （`call_signaling.rs:112-136`）。

### 4.2 缺失的半边：WebRTC SDP/ICE 协商与媒体平面

1. **无 SDP/ICE candidate 信令路由**：在 `crates/platform/src` 全量检索
   `sdp / ice_candidate / candidate / createOffer / createAnswer / RTCPeerConnection`
   无任何通话协商命中（仅 `content_index.rs` 的 `candidates` 搜索噪声）。
   `/api/call/*` 只做呼叫状态机，不交换 offer/answer/ICE。
2. **server 不依赖 `wxlike-rtc`**：`server/src` 检索 `wxlike_rtc / webrtc` 零命中；
   `crates/rtc`（如 `crates/rtc/src/token/media.rs`、`src/compat.rs`）未被 server 组合根引用。
3. **G09 媒体动作面全部诚实 501**：`server/src/calls_mount.rs:4-7` 模块头明示
   "媒体平面（LiveKit sidecar / SFU / str0m 冷备 / 录制管线 / TURN 凭据）在本构建未装配：
   路由真实挂载、先鉴权与参数校验，再诚实返回 501 稳定码，不伪造接通"。
   - `call_invite` → 501 `CALL_MEDIA_PLANE_NOT_CONFIGURED`（`calls_mount.rs:110-116`）；
   - `call_state` → 501 `CALL_PLANE_NOT_CONFIGURED`（`:127-132`）；
   - `call_control`（accept/reject/cancel/end/hangup）→ 501（`:144-150`）；
   - 密钥轮换 `:162-168`、录制 `:180-186`、设备选择 `:206-212`、录制同意/停止 `:224-248`、
     直播观看 `:260-266` 均为 501。
   - 注意：`/api/calls*`（G09 媒体动作面，501）与 `/api/call/*`（platform 生命周期，真实）
     是两套并存路由，不要把前者的 501 误判为"整个通话域无契约"，也不要把后者的生命周期
     误判为"WebRTC 已打通"。

### 4.3 客户端占位

- 端口：`CallPort` `apps/mobile/lib/features/content/g13/ports.dart:138-146`
  （`start :138`、`answer :144`、`hangUp :146`，另有 mute/speaker/camera/flip 等）。
- 显式不可用：`UnavailableCallPort` `unavailable_ports.dart:178-247`，
  `current/updates/start/answer/hangUp/.../releaseMedia` 全部返回失败 Future/错误流。
- 页面：`apps/mobile/lib/features/calls/call_page.dart:29-47` `startCall` 捕获
  `G13Failure` 并以 SnackBar 展示，不伪造接通；`CallPage` 状态全部来自 `ports.calls`
  （`call_page.dart:66-88`）。

### 4.4 缺什么 / 怎么补

1. 选定媒体平面（LiveKit sidecar / SFU / str0m 冷备之一）并在 `server` 组合根装配；
2. 新增 WebRTC 信令路由与 DTO：`/api/call/{id}/offer`、`/answer`、`/candidate`（或经 WS 信令通道），
   服务端做会话鉴权、状态机校验、SDP/ICE 透传与过期清理；
3. 配置真实 TURN：`WXLIKE_TURN_URL` + `WXLIKE_TURN_SECRET`，接通 `GET /api/turn/credentials`
   短期凭据签发（`call_signaling.rs:117` 已留端点说明）；
4. 原生客户端接入 WebRTC（Android/iOS/桌面）与 `crates/rtc`，实现媒体面、设备选择、
   录制/直播（当前 G09 501 项）；
5. 真机/模拟器端到端冒烟（见 `artifacts/agent-reports/p3-smoke-blocked.txt`，本机无设备），
   覆盖主叫/被叫/接听/挂断/弱网/ICE 重启/录制同意；未完成前客户端保持 `Unavailable`。

---

## 5. 复现审计命令（只读，可复验）

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill
# 动作表（付款码/收款码相关 action 是否存在）
sed -n '24,70p' crates/features/commerce/src/http.rs
# 权益票码语义（非付款码）
sed -n '378,393p' crates/features/commerce/src/entitlements.rs
# 付款人扫商户票方向
sed -n '235,269p' crates/features/commerce/src/payments/intents.rs
# 附近的人真实路由 vs 会话位置共享未挂载
sed -n '109,130p' server/src/discovery_mount.rs
grep -RIn "location_share" server/src || echo "server 未挂载 location_share"
# 呼叫生命周期真实路由 vs WebRTC 媒体面 501
sed -n '29,36p' crates/platform/src/call_signaling.rs
grep -RInE "sdp|ice_candidate|createOffer|createAnswer" crates/platform/src || echo "无 SDP/ICE 协商"
sed -n '1,11p;110,116p' server/src/calls_mount.rs
# 客户端 Unavailable 占位
sed -n '322,325p;509,544p;178,247p' apps/mobile/lib/features/content/g13/unavailable_ports.dart
```

## 6. 边界与未做事项

- 本包**未修改** `crates/ffi/src/client/**`、`apps/mobile-android` 页面视觉/版本号、
  `scripts/quality-gate.py`、`.github/**`、`ci/**`、`crates/mcp/tests/tools_list_snapshot.rs`。
- 本机未安装 `dart`/`flutter`（`which dart flutter` 为空），故未跑 `flutter analyze/test`；
  客户端结论基于静态代码核对（占位类与页面调用链均在），不声称 Dart 编译通过。
- 四能力均**未**用假数据填 Ready、**未**硬编码码值冒充可用；已存在的 `Unavailable` 占位保持原样。
