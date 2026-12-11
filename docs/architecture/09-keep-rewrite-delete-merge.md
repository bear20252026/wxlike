# 09 · 保留 / 重写 / 删除 / 合并 清单

> 决策对象是**模块与资产**，不是单条 bug。判定依据：`07-issue-register.md` 的 IR 条目 + `08-target-architecture.md` 的不变量。
> 每条都给"为什么"和"风险"，因为 Phase 2 要按这张表开 PR。

图例：**KEEP** 保留（可能小改）｜**REWRITE** 在原位重写（接口/边界变）｜**DELETE** 删除｜**MERGE** 合并进另一处后原处消失。

---

## 1. 桌面前端（`apps/desktop-web`，21,631 行 / 100 文件）

| 资产 | 决策 | 理由（证据） | 目标位置 |
|---|---|---|---|
| `src/shell/core-contract.ts` 的 `ACTIONS` | **REWRITE**（改为生成物） | 现在是手写常量且 `ActionId = string`，契约闸门形同虚设（`01 D-03/D-04`） | 由 `contracts/actions.yaml` 生成到 `win/contract/actions.gen.ts` |
| `src/shell/adapters/*`（selectCore/tauri-core/fixture/unavailable/wasm） | **KEEP** | 适配器分层本身正确，`core-client.ts:54-58` 的 fake 注入是可测试性资产 | 原位，补类型 |
| `src/shell/cursor-store.ts`、`lock-policy` | **KEEP** | 游标补发与锁策略是少见的"做对了的"部分（`02 §1`） | 原位 |
| `src/shell/platform/port.ts` | **KEEP + 扩展** | 已有 `PlatformPort` 形状，缺 `menu`/`dragDrop`/`window`（`01 §7.5`） | `win/platform/port.ts` |
| `src/win/service/app-service.ts`（1,765 行） | **REWRITE → 拆域** | 上帝对象 + `WinBridgeApi` 追加类双轨；10+ 处页面绕过 Provider（`01 D-01/D-26`） | `win/service/domains/{auth,conversation,message,contact,group,settings,platform,storage,favorite,moment,discover,search,media}.ts` |
| `WinBridgeApi` 追加类 | **MERGE** 进域 service | 同一能力两套入口，且注释允许页面直连（`01 D-01`） | 并入 `service/domains/*`，类删除 |
| 6 个 `*-api.ts`（favorites/moments/discover/search/media） | **MERGE** 进域 service | 裸 `getWinCoreClient().call`，绕过 service 与错误映射（`01 D-02`） | 同上 |
| `src/win/pages/**`（约 44 视图） | **KEEP 结构 / REWRITE 状态层** | 视觉与交互是 0.4.x 的成果；问题在状态与数据获取（`01 §3`） | 每页保留视图，抽出 `<domain>-view-model.ts` |
| `src/win/ui.tsx`（仅 `EmptyState`） | **REWRITE → ui/ 组件集** | 缺 `AsyncView`/`ErrorBoundary`/`Modal(focus trap)`/`Menu`/`Toast`（`01 D-20/D-21`） | `win/ui/{async-view,error-boundary,modal,menu,toast,row}.tsx` |
| `src/win/shell.tsx` + `conversation-list.tsx` | **KEEP + 迁入 shell/** | 会话列表是少有的三态范本（`01 §7.1`） | `win/shell/` |
| `src/win/conversation-draft.ts`（DOM 桥） | **DELETE** | `cancelled=false` 永不置位 → 跨会话串稿竞态（`01 D-08`） | 草稿走 `service.conversation.saveDraft` |
| `src/win/data.ts`（fixture）+ `discover/fixtures.ts` | **MERGE 进 `win/demo/`** 并从生产 import 图移除 | 真实路径用 fixture 下标映射（`context-menu.tsx:73-91` 右键真实会话跳 `/chats/cN`，`01 D-09`） | `win/demo/`，仅 fake core 注入可达 |
| `src/win/macos/*`（context-menu/integration/host/MacSheet） | **REWRITE → `win/platform/macos/`** | 平台逻辑与页面耦合；`mac:menu` 被 `main.tsx:115` 与 `integration.tsx:93` 双订阅（`01 D-10`） | `win/platform/macos/`，`MacSheet` 能力上移通用 `Modal` |
| `windows/` 平台实现 | **NEW**（不是保留） | 目录根本不存在，差异散落 14 文件（`01 D-24`） | `win/platform/windows/`，不支持项返回 `UNSUPPORTED` |
| `src/win/bridge.ts`（窗口控制） | **MERGE** 进 `WindowPort` | 与 `win_control` 命令面重复（`01 D-11`、`02 R-05`） | `win/platform/window-port.ts` |
| `src/win/window-size.ts`、`use-auth-window-sync.ts` | **KEEP** | 0.4.3 刚做对的两档尺寸（已验证 `[已修复]`） | 原位，补多显示器/DPI 用例 |
| `src/win/theme.tsx` + CSS | **KEEP + 补 token** | 主题是 token 化的，但有 24 个零字面量 CSS 前缀（`06 §8`） | 原位，删死前缀 |
| 死依赖（4 个零引用 npm 包）、死事件 `wx:new-chat` | **DELETE** | `06 §3.1` 机械核对 | — |

**桌面域结论**：视图层保留，**数据层与状态层整体重写**，平台层收敛为一个 port + 三 adapter，fixture 全部赶出生产 import 图。

---

## 2. Rust 宿主与桥（`ui/src-tauri`，14,114 行 / 65 文件）

| 资产 | 决策 | 理由（证据） | 目标位置 |
|---|---|---|---|
| `core_bridge/dispatch.inc`（133 臂，单一入口） | **KEEP + 生成化** | 单一路由是正确设计；问题在"名单与实现不符"（`02 §1`、`R-12`） | 臂表由 `actions.yaml` 生成 |
| `contracts/lock-policy.json` → `build.rs` 编译期 codegen | **KEEP** | 编译期锁策略是强资产（`02 §1`） | 扩展覆盖 `win_control` |
| `support_state.inc` 的 `IMPLEMENTED_ACTIONS`（428 条手写） | **DELETE → 运行时探针** | 手写名单与实现漂移（`mini.host.*`、秘密聊天登记 IMPL 实为 NotImpl） | `capability_probe.rs`（见 `08 §2.3`） |
| `win.rs` 的 `win_control` 命令面 | **MERGE** 进 `platform.window.*` | 绕过锁/目录/信封的第二命令面（`R-05`） | `dispatch` 内 `platform.window.*` 臂 |
| `platform.inc:865-890` 路径式 `file.read_chunk` | **REWRITE → 句柄令牌** | 任意路径读（`R-04`，已复核） | `file.open` → `handle`；`read_chunk(handle)` |
| `store.rs` schema + `LocalStore::append` | **KEEP 逻辑 / REWRITE 约束** | 7 条写入路径都汇聚到 `append`（做对了），但唯一性只在应用层（`R-01`，已复核） | 唯一索引 + 版本化迁移（`08 §5.2`） |
| 迁移机制（`user_version` 仅 0→1、备份要求 schema 相等） | **REWRITE** | 无法演进（`R-17`） | `migrations/NNN_*.sql` |
| `messaging_http.rs` 的 `Ok(None) → QUIC` 回退 | **REWRITE** | 两通道幂等键不通，双发窗口（`R-03`） | outbox 单键 + 先查后发（`08 §5.3`） |
| `relations.inc` 中 `member.remove` 复制 `kick` handler | **MERGE** 回 `kick` | 为绕 `catalog_drift` 共享白名单复制逻辑，且校验已漂移（`R-11`） | 共享处理器 + 白名单白名单化（改测试而非改业务） |
| `secrets`（AEAD） | **KEEP** | 已有加密层，问题在 Android 侧落 `secrets.tsv` 明文（`A-12`） | 原位；生产路径换钥匙串 |
| 事件游标补发 `event_loop` | **KEEP** | 跨重启补发是资产 | 原位；补事件契约版本化 |
| `call://rtc` 事件（3 发射点、0 订阅） | **DELETE 或接 UI**（二选一，Phase 2 定） | 孤儿事件（`R-15`） | — |
| `tests/catalog_drift.rs` | **REWRITE → 四方 + 行为** | 只做静态名单对账（`R-21`、`06 RC-8`） | `tests/contract_drift.rs` |
| `tests/bridge_no_fake_success.rs` | **KEEP + 推广** | 唯一"行为契约"测试，模式正确（`06 §9.3`） | 扩到全部 `implemented` action |

**Rust 域结论**：主干（单路由、锁策略、AEAD、游标）全部保留；**能力登记表与存储约束是必须换掉的两块地基**。

---

## 3. 服务端（`server/` 8,443 行 + `crates/`）

| 资产 | 决策 | 理由（证据） | 目标位置 |
|---|---|---|---|
| `mount_common.rs` 的 actor 注入 + session 表 | **KEEP** | actor 只信 session、不信 body（`03 §4`，正面范式） | 原位；扩到全部 mount |
| `history/handlers.rs` 的 `authorize_conv` 主链路 | **KEEP** | 发送 handler 确实调成员校验（`handlers.rs:191`，主控复核） | 原位；抽成三原语守卫 |
| 通用 `idempotency` 表（裸 `key` PK） | **REWRITE** | 无 user 维度、无 TTL、跨用户可重放（`S-04/S-17`） | `(user_id, key)` + `request_hash` + TTL + 事务内占位 |
| 钱包/红包幂等（业务事务后落库） | **REWRITE** | 崩溃/并发可双扣（`S-05/S-06`，已复核） | 事务内 `INSERT ... ON CONFLICT`（`08 §6.2`） |
| 两套 seq（会话 seq / 全局 rowid） | **MERGE** 成一套 | 空信箱回退把 rowid 当 seq（`S-07`） | 会话内 `next_seq` 事务递增，响应带 seq |
| 归档 + 信箱镜像（非事务、失败仅 `eprintln`） | **REWRITE** | `S-03` | 同事务 + 失败可见 |
| 占位端点（`POST /api/mini-installs` 501、本地 JSON 冒充目录） | **KEEP 诚实 501 / DELETE 假实现** | 501 是诚实行为；"本地文件冒充目录列表"是假成功（`03 §7`） | 能力状态进 `capabilities.json`；删除假实现 |
| `official.publisher.*`（`crates/features/content/src/http.rs:93-104`） | **KEEP** | 旧结论"服务端无公众号路由"**作废**（主控复核） | 原位，补桌面接线 |
| 群改名 / 群二维码 | **NEW**（缺路由） | `PUT /api/groups/{id}` 405、二维码无接口（`03 §6`） | Phase 2.F，见外部阻塞 |
| 匿名 `GET /api/profile/{id}` | **REWRITE**（收敛字段或强制登录） | 弱口 `S-01` | 原位 |
| API 版本化 | **NEW** | 无 `/api/v1` 前缀（`08 §6.5`） | 新路由带版本，旧路径别名 |

---

## 4. Android（`apps/mobile-android`）

> 前提：v2 全部 32 个 kt **只在用户未跟踪工作区**（`wxlike-audit`，HEAD `7e0ec8f`=0.4.1），main 上没有。0.4.1→0.4.3 之间 `apps/mobile-android`、`crates/ffi`、`crates/types` **零改动**（主控复核），所以 WIP 可平移到 main，rebase 风险低。

| 资产 | 决策 | 理由（证据） | 目标位置 |
|---|---|---|---|
| v2 视觉层（44 页 Compose） | **KEEP** | 设计还原是成果 | 原位 |
| `WxNav`（手写栈 + `remember`） | **REWRITE** | 无 `rememberSaveable`/`SavedStateHandle`，进程重建丢栈（`A-02`） | `Navigation-Compose` 或带 saveable 的栈 |
| 44 页的状态持有方式 | **REWRITE** | 仅 `ChatsPage` 有完整三态；零 ViewModel（`A-01/A-03`） | `Screen → ViewModel(StateFlow<UiState<T>>)` |
| `ChatsPage` 修复 + `ChatsPageStateTest`（8 例） | **KEEP** | 0.4.3 唯一完整状态机，是范式样板（`A-28`） | 原位，作为其它页的迁移模板 |
| `WxMock.kt`（19 个 demo val）+ `wxPerson()/buildDemo*` | **MERGE 进 `preview/`** 并从生产引用移除 | 真实路径回退 demo 人名（`A-05`：未知 id 静默取 `wxPeople.first()`） | `ui/preview/`，仅 `@Preview` 可达 |
| 旧 `ui/` 包（main 上的旧三屏） | **DELETE**（v2 入库后） | 新旧同编译、旧屏仍进 APK（`A-22`） | — |
| `WxStateBanner`（空实现）/`WxStubPage`（零调用） | **DELETE** | 死组件误导后来者（`A-25`） | — |
| `WxQrPlaceholder`（伪随机矩阵） | **REWRITE** | 不可扫描的假二维码（`A-18`） | 真 QR 编码 + 轮询 |
| `MePage` 硬编码身份 | **REWRITE** | 登录后仍显示 `wxlike_00000000`（`A-06`） | 接 `session()` |
| 钱包/存储/通话假数据 | **DELETE 假数 / 改 `Unavailable`** | `A-07/A-08/A-20` | 能力表驱动 |
| `CoreRepository`（FFI 薄门面） | **KEEP + 拆** | 本身只是 `WxlikeCore` 门面，问题在上层用法 | 保持门面，上层加 Repository 域 |
| `AppContainer.close()`/`WxlikeCore.close()`（无调用方） | **REWRITE 生命周期** | 容器与协程作用域不绑生命周期（`A-27`） | 绑 `Application`/`ViewModel.onCleared` |
| 旧 `apps/mobile/ios` 与 `apps/mobile-ios` 双轨 | **MERGE 单轨** | 双 iOS 轨道（`06 §3.1`） | 保留一条 |

---

## 5. CI / 发布 / 质量

| 资产 | 决策 | 理由（证据） | 目标位置 |
|---|---|---|---|
| `ci/jobs/build/gate.py`（解释性 skip、fail-closed） | **KEEP** | 设计严谨：未解释的 skip 判红（`05 §1`） | 原位，扩 needs |
| `check_pins.py` + `disabled-jobs.json` 退役台账 | **KEEP** | `if:false` 必须登记，防假门禁 | 原位 |
| `ci/jobs/compose.py` + `generated/ci.yml` | **KEEP** | 生成式工作流，避免手改漂移 | 原位 |
| `docs/patches/ci-*.patch`（2 个未合入） | **DELETE** | 补丁未合入且已与现行测试冲突（`05 C-03`） | 能力直接进 `compose.py` |
| `push → quick` 死分支 | **DELETE** | `ci.yml` 无 push 触发（`05 C-02`，主控复核触发只有 3 个） | — |
| `mobile-android` / `mobile-ios` / `ingest-image` | **MERGE 进 gate**（或删 ingest） | 不在 `gate.needs`，失败不红（`C-01`，主控复核） | gate.needs 扩到 26 |
| `flutter`/`android`/`ios` 退役 job | **DELETE job，保留台账条目** | 已 `if:false`，只是占位 | — |
| `scripts/quality-gate.py`（行数/函数/复杂度） | **KEEP + 补规则** | 现有规则会诱导"拆文件过关"；缺重复代码检测（`05 §8`） | 加重复块检测与"新增文件数"观察 |
| 版本六源 | **MERGE 到 `version.json` 生成** | 仅 5 个有检查，漏 `Cargo.toml:3`/`Cargo.lock:9121`（`C-09`） | `scripts/version-sync.mjs` |
| `win-sign.ps1` / `mac-sign-notarize.sh`（零 workflow 引用） | **MERGE 进 release** | 签名脚本存在但没接（`C-05/C-06`） | release job 显式 step + 无证书显式 `-unsigned` |
| `evidence/*` 人工整理 | **REWRITE 自动化** | 现在靠人写（`C-08`） | CI 产出 `SHA256SUMS` + run id |

---

## 6. 文档资产

| 资产 | 决策 | 理由 |
|---|---|---|
| `docs/win-action-matrix.md`（82 项） | **KEEP 但改为生成物** | 手工表会漂移；A45/B15/C9/L12/演示1 已由脚本复核（`03 §6`） |
| `docs/win-real-demo-inventory.md`（50 项） | **KEEP 降级为历史** | 与 `07-issue-register.md` 重叠 |
| `docs/ci-triggers.md` | **REWRITE** | 描述与实际触发不符（无 push/tag） |
| `docs/old-ui-retirement.md`（`:9,133,147` 指针失效） | **REWRITE** | 文档口径与代码不一致（`06 L-11`） |
| `docs/legacy-ui-manifest.txt`（117 行） | **DELETE**（归档进 ADR） | 已 0 残留，核对完成 |
| `docs/architecture/*`（本轮 7 份） | **KEEP** | Phase 2 的施工图 |

---

## 7. 汇总

| 决策 | 数量（主要资产） | 说明 |
|---|---|---|
| KEEP | 18 | 骨架正确：单路由、锁策略、AEAD、游标、actor 注入、ChatsPage 状态机、gate 解释性 skip |
| REWRITE | 19 | 集中在**数据/状态/契约/存储约束/幂等**五块地基 |
| DELETE | 10 | 补丁、死代码、假数据、双轨残留 |
| MERGE | 12 | 双轨归一：双命令面、双 service、双 Android、双 iOS、六源版本 |

一句话：**视图保留、地基重写、双轨合并、假货清除。**
