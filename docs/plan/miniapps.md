# G08 小程序域（包格式/供应链 · 隔离运行 · 权限 broker · 目录/撤销 · 示例工具链）实现计划与交付清单

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 范围（G08 独占写权限）：`crates/container/**`、`crates/dpage/**`、`crates/features/miniapps/**`、
> `packages/mini-sdk/**`、`apps/desktop-web/src/features/mini/**`、`integration-requests/G08/**`、
> `docs/plan/miniapps.md`，以及**仅新建** `ui/src-tauri/src/core_bridge/domains/mini.inc`。
> 不 reset、不覆盖他人改动、不 commit、不 push；不改 `dispatch.inc`、`support_state.inc`、
> `apps/desktop-web/src/shell/**`、根 `Cargo.toml`、`server/src/lib.rs`、`crates/api/**`、
> `contracts/lock-policy*`、`scripts/**`。
>
> 契约唯一真相：`contracts/domains/miniapps/mini-package.v1.json`、`mini-host.v1.json`、
> `mini-catalog.v1.json`。共享注册协议：`desktop-bridge-contract.md`「## 七、全量交付的文件所有权与注册协议」。
> 基线 HEAD：`985d08d`（工作树已有大量他人未提交改动，本轮只改上述白名单路径）。

## 0. 本次落地结论（先看）

- 五张 PARTIAL 卡的**本地 Rust 能力均为真实代码**，不是内存假装：包结构/签名校验与
  无信任根 fail-closed 验签门面、JS 能力收敛 + cpu/内存/时长/存储/网络/桥调用预算、
  宿主逐项权限 broker 与契约错误码、目录最近/收藏/撤销墓碑的本地文件持久化、4 个离线示例与
  批量构建校验脚本。
- 桌面面板 `apps/desktop-web/src/features/mini/**` 已改为**只经 core_dispatch 走 `mini.*`**：
  新增 `actions.ts` 集中 17 个 action id 与 `CoreMiniPorts` 客户端；`MiniAppsPage.tsx` 覆盖
  目录搜索/推荐/最近、详情、收藏、安装、权限申请、运行态、撤回授权、卸载清数据。
- 桥侧新增**待注册碎片** `ui/src-tauri/src/core_bridge/domains/mini.inc`（当前不被 include、
  不参与编译），含 17 个提案臂、`g08_mini_router` 与 `G08_MINI_ACTIONS` 清单。
- **自检（真实 exit code，见第 5 节）**：
  - `cargo check -p wxlike-container -p wxlike-dpage -p wxlike-miniapps` → **exit 0**；
  - `cargo check -p wxlike-container -p wxlike-miniapps --tests` → **exit 0**（只编译测试代码，未跑 `cargo test`）；
  - `cd apps/desktop-web && npx tsc --noEmit` → **exit 0**（0 error）；
  - `node packages/mini-sdk/scripts/build-examples.mjs` → **exit 0**（4/4 示例 pack+inspect）。
- **明确未接通（诚实 NOT_IMPLEMENTED，不伪造）**：真实发布信任根/签名密钥与发布服务、
  桌面 WebView 内的 OS 级沙箱与 guest 传输、ui crate 对容器/目录 crate 的桥内接线、
  服务端审核目录/安装台账/最近同步/下架事件/真实支付。详见第 4 节。

## 1. G08 卡片 → 实现映射

### G08-01 包格式、签名与发布供应链（`crates/features/miniapps/src/packages/`）

- **包结构校验**：`format.rs`/`manifest.rs` 校验清单必填字段（`app_id/name/version/entry/min_host`）、
  semver 严格 `major.minor.patch`、`app_id` 形态与长度、文件白名单（resources 路径/保留资源/
  单文件与整包大小上限、权限数量上限）；`open()` 只做结构解封，不做签名通过判定。
- **签名验证**：`trust.rs` 的 `TrustStore`（ed25519 公钥/证书链、key_id、有效期、撤销、
  防重放），`format.rs::verify` 对清单字节做 detached 签名校验；外键/签名不符/过期/撤销分别报错。
- **本轮新增验签门面（fail-closed）**：`packages/release.rs`
  - `TrustRoot::{Unconfigured, Configured(TrustStore)}`；`ReleaseService::verify` 在
    `Unconfigured` 时直接返回 `MiniError::TrustRootNotConfigured`（core code `NOT_IMPLEMENTED`，
    中文 message 含“未配置发布信任根”），**绝不默认放行**；`Configured` 才委托 `verify()` 并产出
    `ReleaseVerification{app_id,version,digest,trust_root_id,status,reason}`。
  - `MiniError::code()`（`error.rs`）把 `TrustRootNotConfigured` 映射为 `NOT_IMPLEMENTED`，
    `user_message()` 给宿主可读中文原因；`TrustStore::root_key_id()` 提供根标识。
  - `ReleaseService::install/update` 复用 `Installer` 崩溃安全事务（暂存→水印→原子激活→
    旧版本保留），`rollback` 走 operational pin（**不降水位线**，回滚只选已安装完整旧版本，
    防降级攻击），`current` 读当前激活版本。
- **升级与回滚语义**：单调版本水印阻止降级；升级敏感能力增量由 G08-04 catalog 升级确认门
  （`upgrade.rs` 的 `requires_confirmation/sensitive_added`）把关；pin 回滚不降低水印。
- **明确 NOT_IMPLEMENTED**：本离线构建**无真实发布信任根/签名私钥/发布服务**，
  `mini.release.verify` 在桥内（`domains/mini.inc`）与 `ReleaseService` 未配置根时都显式
  `NOT_IMPLEMENTED「未配置发布信任根」`；包体二进制流式下载/安装（当前 `Installer` 读整包字节）、
  服务端发布分发与 CI 签名密钥托管（见 `G08-05.yaml` 的 `mini-cli-distribution`）待 G00/CI。

### G08-02 跨端隔离运行与预算（`crates/container/src/`）

- **JS 引擎能力收敛（fail-closed）**：`engine.rs` 的 `FORBIDDEN_GLOBALS`
  （`require/module/exports/process/Deno/Bun/NodeJS/fs/child_process/nativeHandle/__wxNative/wxNative`），
  `forbidden_globals()` 探测全局对象，`ensure_converged()` 在构造时校验；`BoaEngine::new()`
  若发现违禁全局则把失败写入 `bridge_error`，引擎不可用而非暴露文件系统直通/原生句柄。
  guest 侧只暴露受控 `wxhost` 桥（`install_bridge`），无通用原生句柄。
- **预算超限必须终止并给原因**：`host/budget.rs` 在既有 cpu/内存/存储/网络/桥调用之外，
  **本轮新增墙钟时长维度** `duration_millis`（desktop 30s / web 15s / mobile 10s）与
  `charge_duration()`；`host/mod.rs::run_persisted` 在 cpu 计费后检查时长，超限即
  `terminate` 并返回 `HostError::BudgetExceeded("duration")`，其余维度分别回
  `"cpu"/"memory"/"storage"/"network"/"bridge calls"`，不允许静默放过。预算按每次启动独立计量。
- **生命周期**：`MiniHost` 提供 launch/pause/resume/terminate/status 与持久化会话；
  无限循环/超内存/cpu=0 等既有测试断言保持不变（本轮仅增量字段与时长检查）。
- **明确 NOT_IMPLEMENTED**：生产桌面 WebView 的 OS 级沙箱（`profile.webview_data_dir/csp/origin`、
  无 same-origin iframe）与 guest 传输由 G11/G13 接线（见 `G08-02.yaml`）；Wasmtime 为可选
  桌面/Android 依赖（显式版本白名单，本轮未链接）；真实 JS 引擎在桌面 WebView 内的能力收敛
  需与 `engine.rs` 的 Boa 守卫对齐验证。

### G08-03 宿主权限 broker 与能力 SDK（`crates/container/src/broker/`、`packages/mini-sdk/`）

- **声明式 scopes 与逐项裁决**：`Broker` 对每次调用校验 origin、会话、request_id 重放、
  授权记录、用户确认、支付收据与审计；缺权限返回 `NotGranted(scope)`，**不静默降级**。
- **本轮新增契约错误码映射**：`broker/mod.rs::BrokerError::code()` 映射 mini-host.v1 x-errors
  （`unknown_app/origin_mismatch/session_closed/session_mismatch/replayed/not_granted/denied/
  cancelled/invalid_call/budget/host/port`）；`guest_message()` 给 guest 安全中文文案
  （缺权限明确“权限未授予…未静默降级”，拒绝/取消/预算分别措辞），详细 `Display` 仅进宿主日志。
- **能力 SDK 一一对应**：`packages/mini-sdk` 由 `scripts/generate.mjs` 从三份契约生成
  `src/generated.js|d.ts`；8 个 typed 方法与 broker scope 一一对应：
  `storage.get/set/remove→storage`、`network.request→network`、`camera.capture→camera`、
  `location.get→location`、`file.pick→file`、`pay.request→payment`。支付结果仅
  `{reference,status:settled|pending|sandbox}`，不回传订单令牌/内部交易号；file 不回传宿主路径、
  location 仅两位小数、audit 不含 payload（既有测试锁定）。
- **明确 NOT_IMPLEMENTED**：guest WebView 内唯一桥 `mini.host.request` 的 shell 填充
  app/origin/session 由 G11/G13 实现（`G08-03.yaml`）；真实扣款 PaymentPort 由 G06 提供；
  broker 接入 tauri 桥的本地会话见 `domains/mini.inc` 的 `mini.host.*` 提案（当前 NotImpl）。

### G08-04 目录、最近使用与升级撤销（`crates/features/miniapps/src/catalog/`）

- **审核目录**：`source.rs` 的 `CatalogSource`（审核源）、`data.rs` 安装台账/数据擦除、
  `upgrade.rs` 升级计划与敏感能力确认、`takedown.rs` 下架、`recent.rs` 最近存储 trait。
- **最近使用排序与持久化（本轮新增）**：`catalog/persistence.rs::FileRecentStore`
  实现 `RecentStore`，`recents.json` 原子写（同目录 tmp+fsync+rename），`touch/upsert/list/remove`
  按 `last_used` 降序、`launches` 单调累加；重启后最近使用仍在。
- **收藏与撤销墓碑持久化（本轮新增）**：`FileCatalogState` 写 `catalog-state.json`
  （`favorites` 与 `withdrawn: BTreeMap<app_id, Option<BTreeSet<version>>>`）；
  `Catalog::with_files(source, dir)` 构造器加载快照填充收藏/墓碑并以 `FileRecentStore` 接管最近；
  `set_favorite`、`apply_takedown`、`uninstall` 成功后 `persist_state()` 落盘，失败回
  `CatalogError::Persistence`（不吞错）。
- **撤销后不可启动并明确提示**：下架/撤销写入墓碑后，`authorize_launch` 持续返回
  `CatalogError::Revoked`（重启后依旧），`CatalogError::user_message()` 给中文“已被下架或撤销，
  无法启动；如已卸载请重新安装”；下架同时清最近/收藏并阻断 launch/restore/install。
- **卸载清数据**：`uninstall` 需 `Confirm`，经 `DataWiper` 清 storage 键/字节并返回
  `{app_id,version,wiped:{storage_keys,bytes}}`；升级敏感能力需 `Confirm`，否则拒绝。
- **明确 NOT_IMPLEMENTED**：服务端审核目录、按账号安装台账、最近使用跨端同步、风险下架事件流
  分别由 G01/G02/G04 提供（`G08-04.yaml`）；当前 `with_files` 是**本机文件持久化**，
  `RecentSync` 跨设备同步后端未接（同步状态 `local_only/synced/degraded` 已预留）。

### G08-05 可运行示例与开发工具链（`packages/mini-sdk/`）

- **4 个可运行示例**：`examples/{notes,shop,game,weather}/`（`index.js` + `mini.template.json`，
  app_id `com.wxlike.demo.notes/shop/game/weather`，channel `dev`，version `1.0.0`，min_host `0.1.0`）。
- **`mini` CLI**（`crates/features/miniapps/src/bin/mini.rs` + `toolchain.rs`）：
  `pack/sign/inspect/dev-serve`，离线打包、dev 签名、回读校验、loopback dev server。
- **本轮新增离线批量构建/校验脚本**：`scripts/build-examples.mjs`（npm script `build:examples`）。
  优先用 `target/debug/mini`，否则 `cargo run -p wxlike-miniapps --bin mini --`；对 4 个示例依次
  `pack` 到 `dist/` 并 `inspect`，断言 app_id/version/digest、blob 非空、入口资源已密封；
  无 cargo 时退化为 Node 侧模板结构校验。**实测 exit 0，4/4 通过**（产物在 `packages/mini-sdk/dist/`）。
- **明确 NOT_IMPLEMENTED**：glass-easel 组件层 vendor 决策（`borrow-glass-easel.yaml`，待 G17 审查）、
  CI 打包与离线发布密钥签名（`G08-05.yaml`）、四端原生 shell 集成运行（G11/G13/G17）。

## 2. 桌面面板 `apps/desktop-web/src/features/mini/**`（只走 core_dispatch）

- **`actions.ts`（本轮新建，action id 唯一来源）**：
  - `MINI_ACTIONS` 冻结 17 个 id：`mini.catalog.search/recommend/recent/favorite/install/upgrade/uninstall`、
    `mini.host.request/launch/pause/resume/terminate/status`、`mini.release.verify/install/update/rollback`
    （旧控制面 `mini.grants/grant/revoke/uninstall` 保留兼容）。
  - `MiniActionError`（code/requestId/retryable）、`dispatchMini(dispatch, actionId, params, idem?)`
    把 `{ok:false}` 折成错误；`isMiniUpstreamMissing` 识别 NOT_IMPLEMENTED/DEPENDENCY_UNAVAILABLE/OFFLINE/404/501。
  - `CoreMiniPorts implements MiniPanelPorts`：同时实现旧 `MiniPorts`（list/releases/install/grants/
    grant/revoke/uninstall）与新增目录/运行态/发布方法；`createCoreMiniPorts(core)` 适配 `CoreHandle`，
    `createDispatchMiniPorts(dispatch)` 适配 `useCoreAction()` 返回值；`hostDeviceId()` 生成稳定宿主 device_id。
- **`model.ts`（增量）**：新增 `MiniCategory/MiniDecision/MiniCatalogEntry/MiniRecentView/
  MiniUpgradePlan/MiniUninstallReport/MiniInstallResult/MiniRuntimeState/MiniHostRequest/MiniHostResult/
  MiniReleaseVerification/MiniCatalogPorts/MiniPanelPorts`；**未给既有 `MiniPorts` 加必填成员**
  （`grants-dialog.test.tsx` 的 fakePorts 字面量不受影响）。
- **`MiniAppsPage.tsx`（重写）**：目录搜索（关键词+分类）、推荐、最近使用、收藏、详情弹窗、
  安装/更新、权限申请（`mini.grant` 申请全部能力 + 复用 `GrantsDialog` 走 `mini.grants`）、
  运行态区（启动/暂停/继续/终止 + state/budget/错误/撤销提示）、撤回授权（`mini.revoke`）、
  卸载清数据（`mini.catalog.uninstall` 二次确认并显示清除量）。保留 `miniapps-page`、
  `miniapp-<app_id>`、`install-dialog`、`revoke-dialog`、`dot-menu-trigger` 等稳定 testid 与
  `MiniAppsPage` 命名导出；无 `AppProvider` 时由 `CoreBoundary` 降级为明确提示而非白屏。
- **`api.ts` 刻意保留未改**：`lib/core-transport.test.ts` 守卫把它作为“已迁移域 features/mini”
  的 census 来源（解析 6 条 `/api/miniapps*` 路由），且 `GrantsDialog.tsx` 依赖其 `isUpstreamMissing`；
  新面板不再使用 `MiniAppApi`/REST，统一走 `actions.ts`。
- **`GrantsDialog.tsx` 未改**：仍为只读授权面板（`mini.grants`），撤权由卡片菜单承担。

## 3. 桥侧注册提案 `ui/src-tauri/src/core_bridge/domains/mini.inc`（新建，待 R1）

- 当前**不被 `core_bridge.rs` include、不参与 cargo 编译**（与 G06 `commerce.inc`、G09 `calls.inc` 同协议）。
- 内容：`act_g08_mini_catalog_*`（经 `authed_json` 代理规划中的服务端 catalog 挂载，404/501 如实回错）、
  `act_g08_mini_host_*`（本地容器未接线前显式 `BridgeError::NotImpl`，含缺权限不降级/预算/撤销口径）、
  `act_g08_mini_release_*`（verify 显式“未配置发布信任根”，install/update/rollback 待 Installer 接线）、
  `g08_mini_router`（仅 17 个新 id，不重复旧 6 臂）、`G08_MINI_ACTIONS` 清单。
- 注册步骤与 owner 见 `integration-requests/G08/desktop-core-dispatch-registration.yaml`。

## 4. 待注册 / 未接通清单（「待注册」）

1. **R1/G00**：`ui/src-tauri/src/core_bridge.rs` 增加 `include!("core_bridge/domains/mini.inc");`。
2. **R1**：`dispatch.inc::mini_router` 追加 17 个臂或委托 `g08_mini_router`（勿重复旧 6 臂）。
3. **R1**：`support_state.inc::IMPLEMENTED_ACTIONS` 追加 `G08_MINI_ACTIONS`（17 项）。
4. **G11/R1**：`apps/desktop-web/src/shell/core-contract.ts` 的 `ACTIONS` 与
   `lib/domain-registry.ts` 登记 17 个 `mini.*` id 及 params/data 形状（前端 `actions.ts` 已集中定义）。
5. **G00/G11**：若走桌面本地方案，`ui/src-tauri/Cargo.toml` 增加 `wxlike-miniapps`/`wxlike-container`
   路径依赖（根 workspace members 已含，无需改根 `Cargo.toml`），并在 `AppState/CoreState` 注入
   `Catalog::with_files`、`ReleaseService`、`MiniHost/Broker` 会话，把桥碎片 NotImpl 臂替换为本地调用。
6. **G01/G02/G04/G06（可选 server 代理方案）**：审核目录、安装台账、最近同步、下架事件、
   `mini.host.request` 的 PaymentPort 与发布信任根/发布服务（对应 `G08-01/03/04.yaml`）。
7. **G11/G13/G17**：桌面/移动 WebView guest 传输、OS 沙箱 profile、四端示例集成运行（`G08-02/03/05.yaml`）。

> 在第 1–4 项注册完成前，前端 `MiniAppsPage` 派发 `mini.*` 会收到未知 action/NOT_IMPLEMENTED，
> 面板显示“核心动作尚未在桌面桥注册（待 R1 注册 domains/mini.inc）”，不展示伪造目录或假成功。

## 5. 自检与复现（真实 exit code）

```bash
# 仅查 G08 自有 crate（未用 --all-targets，未跑 cargo test）
export PATH="$HOME/.cargo/bin:$PATH"
cargo check -p wxlike-container -p wxlike-dpage -p wxlike-miniapps   # exit 0
cargo check -p wxlike-container -p wxlike-miniapps --tests          # exit 0（测试代码可编译）

# 前端类型检查（一次 exit 0）
cd apps/desktop-web && npx tsc --noEmit                              # exit 0, 0 error

# 离线示例构建/校验（不依赖外部服务）
cd packages/mini-sdk && node scripts/build-examples.mjs             # exit 0, 4/4
```

- `cargo check` 仅有一条**既有** workspace 警告（`x25519-dalek` 未使用，根 `Cargo.toml` 第 27 行，
  非本轮引入，且根 `Cargo.toml` 禁止 G08 修改）。
- 本轮**未运行 `cargo test`**（任务明确禁止）；既有 Rust 测试断言未改签名/语义，`--tests` 编译通过。
- 本轮**未运行 vitest**。`apps/desktop-web/src/features/discover/discover.test.tsx`（并行 G11 测试，
  位于禁止修改的 `discover/` 目录）仍按旧 REST fixture 断言 `<MiniAppsPage/>` 的旧行为
  （`GET /api/miniapps`、`miniapp-<id>`、install/revoke 弹窗）；面板迁移到 core_dispatch 后，
  该并行测试的运行时用例需由其 owner 改为 core fixture / 注册 `mini.*` 后重写，**本轮按约束未改测试期望**。

## 6. 本轮改动文件清单

**Rust（`crates/`）**
- `crates/features/miniapps/src/packages/error.rs`（`TrustRootNotConfigured`、`code()`、`user_message()`）
- `crates/features/miniapps/src/packages/trust.rs`（`root_key_id()`）
- `crates/features/miniapps/src/packages/mod.rs`（`pub mod release` + re-export）
- `crates/features/miniapps/src/packages/release.rs`（**新建**：`TrustRoot/ReleaseService/verify_without_trust_root`）
- `crates/features/miniapps/src/catalog/persistence.rs`（**新建**：`FileRecentStore/FileCatalogState` + 单测）
- `crates/features/miniapps/src/catalog/mod.rs`（`persistence` 模块、`with_files`、`Persistence` 变体、落盘钩子、`user_message`）
- `crates/container/src/host/budget.rs`（墙钟时长预算常量/字段/`charge_duration`）
- `crates/container/src/host/mod.rs`（`run_persisted` 时长超限终止）
- `crates/container/src/engine.rs`（`FORBIDDEN_GLOBALS/ensure_converged` fail-closed）
- `crates/container/src/broker/mod.rs`（`BrokerError::code()/guest_message()`）

**前端（`apps/desktop-web/src/features/mini/`）**
- `actions.ts`（**新建**）、`model.ts`（增量类型）、`MiniAppsPage.tsx`（重写）；`api.ts`/`GrantsDialog.tsx` 未改。

**工具链 / 桥 / 注册 / 文档**
- `packages/mini-sdk/scripts/build-examples.mjs`（**新建**）、`packages/mini-sdk/package.json`（`build:examples` script）
- `ui/src-tauri/src/core_bridge/domains/mini.inc`（**新建**，待 R1 注册，不参与编译）
- `integration-requests/G08/desktop-core-dispatch-registration.yaml`（**新建**）
- `docs/plan/miniapps.md`（本文件，**新建**）

## 7. 剩余具体代码缺口

1. **桥注册（阻塞前端真实连通）**：第 4 节 1–4 项；注册前面板只能显示“待注册”。
2. **ui crate 本地接线**：`wxlike-container`/`wxlike-miniapps` 依赖与 `AppState/CoreState` 注入，
   把 `mini.host.*`/`mini.release.*`/本地 `mini.catalog.*` 臂从 NotImpl 换成真实调用与会话生命周期。
3. **发布信任根**：接入真实发布者证书/密钥与 `TrustRoot::Configured`，`mini.release.verify` 才会
   从 NOT_IMPLEMENTED 转为 `verified`；在此之前禁止任何默认放行。
4. **桌面/移动 guest 传输与 OS 沙箱**：G11/G13 的 WebView profile、唯一 `mini.host.request` 桥、
   iframe sandbox/CSP 与 guest 能力收敛联调。
5. **服务端面**：G01 审核目录、G02 安装台账/最近同步、G04 下架事件、G06 PaymentPort、发布服务。
6. **供应链增强**：包体二进制流式安装、跨设备最近同步后端、CI 离线签名与 glass-easel 组件层决策落地。
7. **并行测试迁移**：`discover.test.tsx` 的 4 个 `MiniAppsPage` 用例需在 core_dispatch + `mini.*`
   注册后由其 owner 更新 fixture 与断言（本轮受“禁止改测试期望/禁改 discover 目录”约束未动）。
