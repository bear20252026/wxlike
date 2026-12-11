# 06 · 横切 QA / 安全 / 技术债只读审计（跨端系统性缺陷）

- 审计基线：`origin/main` = `9fe3a6d`（0.4.3，PR #479）；审计树 `wt/audit-044`，分支 `audit/base`，工作树仅 `docs/architecture/` 未跟踪（并行审计产物），无代码改动。
- 审计时间：2026-12-11。方式：**纯静态只读**（`rg`/`wc`/`find`/`sed`/只读 Python 启发式扫描）；未改任何代码、未 commit/push、未跑 `npm run build`/`vitest`/`cargo`/`gradle`。
- 范围：**跨端横切**——桌面 Web（`apps/desktop-web/src`）、Tauri/Rust 桥（`ui/src-tauri/src`）、服务端（`server/src`）、Android（main 树 `apps/mobile-android` + 只读 WIP 树 `/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/.../ui/v2`，HEAD `7e0ec8f`/0.4.1，**未跟踪 WIP，只读**）。不重复 01 桌面 UI、02 Tauri 桥、04 Android v2、05 CI 的域内登记；本报告只做**同一类错误在多端重复出现、修复只修一处、虚假实现、一致性、安全边界、可访问性、技术债量化、测试盲区、根因聚类**。
- 严重度：**P0**=数据/安全/崩溃；**P1**=功能不可用或架构级根因；**P2**=体验与维护性；**P3**=整洁度。
- 状态标记：**[仍存在]**=本次在 `9fe3a6d`（或注明的 WIP 树）确认；**[已修复]**=本次确认修复落点（文件:行）；**[未验证]**=无证据，写明原因。
- 与并行报告的关系：桌面域内细节见 `01-desktop-win-ui.md`（D-01…D-28），桥域见 `02-tauri-bridge.md`（R-01…R-24），Android 域见 `04-android-v2.md`（A-01…A-28），CI 见 `05-ci-release-quality.md`。本报告 Q 编号为横切登记，引用 D/R/A 编号避免重复展开。

---

## 0. 核心判断：这是"分散的 bug"还是"同几个架构缺陷的不同表现"

**结论：主要是 8 个架构根因（第 10 节 RC-1…RC-8）在四端的重复表现，而非 34 个孤立 bug。** 证据链：

1. **同一缺陷类在 ≥3 个端同构出现**：三态未建模（桌面 ≥14 个视图、Android 41/44 页、Rust 51 处 NOT_IMPLEMENTED、服务端 12 处桩）、错误吞噬（桌面 `catch` 140 行/3 处空箭头、Android `runCatching` 13 处、Rust `let _ =` 185 处/`unwrap_or_default` 128 处、服务端 `let _ =` 15 处）、假成功（桌面 48 处 NOT_IMPLEMENTED + 假 toast、Android 假余额/假通话/伪 QR/吞登出、Rust 桩登记为 IMPLEMENTED、服务端则诚实 501 形成对照）。
2. **"修复只修一处"已有实证**：Android ChatsPage 白屏三件套在 WIP 树修成完整状态机（`wxlike-audit/.../pages/ChatsPage.kt:213-250`，A-28 **[已修复]**），但其余 43 页仍命中同一范式（A-03/A-04/A-05）；桌面 `storage.cache.clear` 曾假删、0.4.2 改真删 `<data_dir>/cache/`（01 §5 引述），但同类"桩当能力"在 Rust `support_state.inc:1180-1185` 与 Android `PagesE.kt:458` 仍在；群成员"+"假 toast 已在桌面接真（`apps/desktop-web/src/win/pages/chat/members.tsx:176-196`，01 §8.11 **[已修复]**），Android 同类 toast 仍有 176 处（`rg -c "toast\("` WIP v2）。
3. **补丁债五条判定在本仓全部命中**（第 4.2 节逐条给"只修这一处，下次从哪冒出来"）：①错误层级加分支（D-08 DOM 桥、R-11 复制 handler）；②同一事实多份真值（D-12 demo/real 双 JSX、C-06 字段投影、RC-3 契约矩阵）；③双轨并存（D-11 三套传输、R-05 双命令面、A-22 新旧 Android 同编译、双 iOS 目录）；④假数据/假成功（D-09/D-14/A-07/A-18/A-20/R-12）；⑤为过测试复制逻辑（R-11 注释明言为绕共享 handler 白名单复制 kick）。
4. **正面事实同样跨端存在**（避免"全是问题"的误判）：服务端 actor 只信 session 表（`server/src/mount_common.rs:13-21`）、Rust 桥生产代码 `unwrap/expect/panic` 实测 0（第 5.4 节）、桌面 CSP 双交集有静态测试（`apps/desktop-web/src/host-config.test.ts:23-64`）、桥"禁止假成功"有 17 条真 HTTP 行为测试（`ui/src-tauri/tests/bridge_no_fake_success.rs:150-848`）、桌面登出有显式会话边界（`apps/desktop-web/src/win/service/app-service.ts:729-739`）。**这些正确范式没有被沉淀为跨端共享契约/组件，是问题反复复发的机制原因。**

---

## 1. 跨端同构缺陷矩阵（核心产出）

> 行=缺陷类，列=端。格内=**处数（本次静态计数口径）+ 代表 `file:line`**。计数均为只读 `rg`/`wc` 实测；"—"表示该端不适用或未发现系统性命中。计数口径写在每格括号内，避免把测试代码/合法用法误算为缺陷。

### 1.1 主矩阵

| 缺陷类 ＼ 端 | 桌面 Web（`apps/desktop-web/src`） | Android（main + WIP v2） | Rust/Tauri 桥（`ui/src-tauri/src`） | 服务端（`server/src`） |
|---|---|---|---|---|
| **① 三态未建模**（loading/empty/failed/retry 缺失或不统一） | **≥14 个页面视图缺统一三态**（01 §3 表 28 行中 14 行"无/部分"）；无统一 `AsyncState/ErrorBoundary`（D-20）。代表 `win/pages/settings/settings-real.tsx:510-541`（自启无 loading/重试）、`win/pages/articles.tsx:17-30`（纯占位）、`win/pages/overlays.tsx:225-245`（通知浮层"未接入"占位） | **41/44 个 v2 Composable 无三态**（A-03）；仅 `ChatsPage.kt:213-250` 完整；`ChatPage` 仅局部（`PagesA.kt:108,140-162`）；15 个设置二级页全静态（04 §2.5） | 桥无 UI 状态模型；`NOT_IMPLEMENTED` 全量 **51 处**（`rg -c` 全 `ui/src-tauri/src`）；`IMPLEMENTED_ACTIONS` 428 条名实不符（R-12，`core_bridge/support_state.inc:717,944-945`） | 服务端无 UI 三态；`todo!/unimplemented!/NOT_IMPLEMENTED` **12 处**，多为诚实 501（`calls_mount.rs:35-50`、`providers_mount.rs`、`discover_mount.rs`）——**[已具备]** 缺凭据诚实阻塞的对照范式 |
| **② demo/假数据兜底** | 12 组 demo/fixture（01 §5）；`win/demo.ts:1-40` 开关、`win/data.ts:1-153` 静态打包；**真实路径污染 3 处**：`win/macos/context-menu.tsx:15-16,73-91`（DOM 下标→fixture id+假 toast，D-09）、`win/shell.tsx:77,88,105`（常驻假红点/硬编码 Avatar"Bear"，D-14）、`win/pages/settings/settings-real.tsx:724-729,735`（`DEFAULT_PLUGIN_STATE` 合并写回，D-17） | WIP v2 `WxMock.kt` **19 个顶层 val**（04 §4.2）；`WxMock/wx*` 引用 **190 处**（`rg -c "WxMock\|wx[A-Z]"`）；`toast(` **176 处**；代表 `pages/MePage.kt:119-121`（硬编码 `wxlike_00000000`）、`pages/PagesE.kt:71,458`（假余额 12,860.24）、`pages/StoragePage.kt:48,108-184`（硬编码容量）、`pages/PagesA.kt:189`（标题回退 `wxPerson`） | 假投影 2 处：`core_bridge/domains/relations.inc:219-227`（固定 `is_friend:true,blocked:false`）、`:736-743`（`online:false`，R-10） | 生产代码**未发现**业务假字段；演示水龙头 `routes/dev.rs:102-119` 双门控（`WXLIKE_DEV_FAUCET=1` + `WXLIKE_ADMIN_TOKEN`）——**[已修复/已具备]** 诚实开关 |
| **③ 错误不渲染**（失败只写状态/吞掉，UI 不可见） | 错误码直显用户 `win/shell/conversation-list.tsx:350-353`；自启失败仅 `UnavailableNote` 无重试 `settings-real.tsx:540-541`；群设置重试缺失（01 §3 标"未验证"）；D-20 | `historyError` 只赋值不读取：`pages/PagesA.kt:126,160`（全文 3 处赋值无渲染，A-04）；后台刷新失败被状态机丢弃 `pages/ChatsPage.kt:151-155,240-250`（A-21） | append 错误被吞：`core_bridge/domains/messaging.inc:590-595`（`let _ = s.append`，R-02）；历史空 id 假成功注释 `support_session.inc:172-177`（R-22） | 错误响应统一稳定标签 `mount_common.rs:31-37`（**[已具备]**）；但具体失败原因仅入日志，客户端只能拿到分类码（设计如此，需客户端映射，见 Q-02） |
| **④ 错误吞噬**（catch/runCatching/let _/unwrap_or_default 无处理） | `win/` 内 `catch` 行 **140**；空箭头 catch **3 处** `win/bridge.ts:35-36`、`win/pages/contacts/contacts-real.tsx:471`；传输层吞成 `null` `win/platform.ts:80-82`、`win/bridge.ts:16-18`；`win/service/core-client.ts:118-120` 空 catch（有注释+ResumeCoordinator 兜底，D-25）；全 `src` `.catch(` **65**（含合法 Promise 链，需逐个人工区分） | `runCatching` **13 处**，其中无 `onFailure` **4+1 处**：`pages/PagesA.kt:145,146,153,154`、`pages/PagesD.kt:1491`（A-04/A-10）；`di/AppContainer.kt:69` `getOrNull()` 吞打开失败（04 §5.5） | `let _ =` **185 处**（`core_bridge/domains/*.inc` 占 **29**）；`unwrap_or_default()` **128 处**（取参场景 R-22）；**生产 `unwrap/expect/panic!` 实测 0**（25 处命中全在 `#[cfg(test)]` 内联模块，见 5.4） | `let _ =` **15 处**；`unwrap/expect` **24 处全在测试模块**（`media_mount.rs:430-531` 16、`web_static.rs:129-282` 7、`routes/dev.rs:213` 1 经核为测试向量）；`panic!` **2 处全在测试 helper** `web_static.rs:184,202` |
| **⑤ 假成功**（报成功但未做 / 桩当能力） | `NOT_IMPLEMENTED` **48 处**（`core-contract.ts`=9、`app-service.ts`=5、`tauri-core.ts`=5、`win/service/errors.ts`=5，与提示基线一致）；mac 菜单假 toast `macos/context-menu.tsx:79-132`（D-09）；demo 发送"已发送（本地演示态）" `pages/chat.tsx:207-215`（D-13）；STUBBED action 仍封装可调用 `app-service.ts:1734-1736`（D-05）。**[已修复]** 群成员"+" `members.tsx:176-196`、`storage.cache.clear` 0.4.2 真删（01 §5/§8.11） | 伪 QR 矩阵不可扫 `pages/PagesD.kt:563-586`（A-18）；假余额 `PagesE.kt:458`（A-07）；假通话计时 `PagesE.kt:682-725`（A-20）；登出吞错无条件 `nav.reset` `PagesD.kt:1489-1494`（A-10）；"先逛逛演示模式"常显 `PagesD.kt:410-417`（A-26） | 桩登记为 IMPLEMENTED `support_state.inc:717,944-945`（R-12）；`platform.file.read_chunk` 任意路径读且错误误分类为 NotImpl `platform.inc:865-890`（R-04）；`app.update.check` 恒 NOT_IMPLEMENTED 但 CI 开 updater 工件（R-20，`ci/jobs/desktop/tauri.release.override.json:5`） | **[已具备]** 生产面诚实 501：`calls_mount.rs:35-50`（媒体平面缺失）、`providers_mount.rs`、`discover_mount.rs`（无凭据阻塞）；未发现生产假成功（测试 mock 除外） |
| **⑥ 重复请求无取消 / 无缓存** | 全 `src` `AbortController` 仅 **2 处**；`useEffect(` **81** vs `return () =>` 清理 **50**；冷启动双 `restore()` `win/main.tsx:51-54` + `pages/login/real-login.tsx:257-264`（D-06）；切 Top Tab 卸载重挂 `main.tsx:184-210`（D-07）；设置页重复拉取 `pages/settings.tsx:423-426` + `pages/settings/use-preferences.ts:14-18` + `settings-real.tsx:360-364`（D-15）；消息 store 全局单份 loading/error `app-service.ts:893`（D-19） | `LaunchedEffect` **25 处且均带 key**（结构化取消本身正确，04 §5.3）；但无 ViewModel/缓存，切页重建重发 `pages/ChatsPage.kt:82-90`、`pages/PagesA.kt:140`（A-15）；阻塞 FFI 调用不随协程取消中断（04 §5.2） | 桥 dispatch 同步无取消语义；HTTP 发送传输失败回退 QUIC 可能双发 `messaging_http.rs:30-33` + `domains/messaging.inc:747-756`（R-03）；`relations.list` N+1 HTTP `relations.inc:758,766,714`（R-09） | 幂等键派生唯一 `history/model.rs:156-165`（**[已具备]**）；但 HTTP/QUIC 跨通道不共享键（R-03）；N+1 由客户端放大（R-09） |
| **⑦ 重复监听 / 订阅泄漏 / 事件无去重** | `addEventListener` **28** vs `removeEventListener` **25**（`win/`）；`mac:menu` 双订阅 `win/main.tsx:115-135` + `win/macos/integration.tsx:91-95`（D-10）；document capture 监听桥 `win/shell/conversation-draft.ts:43-56`（D-08）；`onHostEvent` 失败返回空解绑 `win/platform.ts:88-91`（D-25）。**[已具备]** `core-client.ts:110-125` subscribe 有 disposed 守卫与解绑 | Compose 生命周期自动取消（无传统泄漏）；但 `CoreGateway.events` 无 UI 收集方（04 C-12，`core/CoreGateway.kt:43-44`）；`AppContainer.close()`/`WxlikeCore.close()` 无 Android 生命周期调用方（A-27） | 全局快捷键重复注册 `platform.inc:211-227`（R-16）；自己发送重复 `message.created` 发射 `messaging.inc:815-822`（R-24）；`call://rtc` 三发射点零订阅 `callrtc/event_loop.rs:180,229,265`（R-15） | WS 鉴权失败仅日志 `routes/ws.rs:34,49`；多实例设备治理断开 `stack/hub.rs:81-83`（设计内）；无客户端监听概念 |
| **⑧ 绕过统一出口直连 / 双通道并存** | **9 个生产文件**裸 `getWinCoreClient()`（排除 service/ 与测试）：`pages/settings/settings-real.tsx:439,458,517,527,637`、`pages/favorites/favorites-api.ts:110,122,132,139,150`、`pages/moments/moments-api.ts:149,169,199,221,231,243,248,256,264,278,296`、`pages/discover/discover-api.ts:41,59,82`、`pages/discover/search-api.ts:50`、`pages/chat/media-api.ts:49,70,80,106`、`pages/chat/members.tsx:158`、`pages/chat/group-settings.tsx:93,145,167,182,203`、`win/bridge.ts`（传输自身）（D-01/D-02）；三套传输 `platform.ts`/`bridge.ts`/`shell/adapters/tauri-core.ts`（D-11） | `CoreGateway` 通用 action 通道在 UI 基本闲置，仅 `pendingJobCount()` 诊断（`data/CoreRepository.kt:116`，04 C-12）；UI 只走 UniFFI `WxlikeClient`，双通道并存 | 自定义 `core_dispatch` 与 Tauri 命令 `win_control` 双命令面 `lib.rs:175` + `win.rs:127-188`（R-05）；`commands.rs:63-256` 约 20 个旧命令未注册（R-21） | 统一 HTTP + WS/QUIC 多面属设计；dev 路由与主路由同栈挂载 `feature_apps.rs:115`（鉴权独立，正面） |

### 1.2 矩阵读数（跨端重复模式）

1. **错误处理是四端共同的最弱环**：④类在四端全部命中且计数最大（桌面 catch 140 行、Android runCatching 13、Rust `let _ =` 185、服务端 15）。但形态不同：桌面是"吞成 null/空 catch"，Android 是"只写 onSuccess"，Rust 是"`let _ =`/`unwrap_or_default` 取参"，服务端则用稳定错误标签收口（`mount_common.rs:31-37`）。**服务端的 `authed_json` 公共前置（`mount_common.rs:40-57`）证明"统一错误/鉴权前置"在本仓可行，但该模式没有反向沉淀到桌面/Android/Rust 桥。**
2. **"假成功"在客户端三端系统性存在，服务端反而是诚实标杆**：⑤类桌面/Android/Rust 均有"报成功但未做"，服务端生产面统一 501/401/409（`media_mount.rs:356-377` 错误映射、`mount_common.rs:31-37`）。说明问题不在"团队不会做诚实错误"，而在**客户端缺统一错误模型与能力状态契约**（RC-1/RC-2/RC-3）。
3. **三态缺失在 UI 端（桌面+Android）同构，Rust 以"桩登记"形式表现，服务端以"诚实 501"表现**：同一"能力未就绪"事实，四端四种表达（无状态/假数据/STUBBED 广告/501），用户可见性与误导程度依次不同（详见第 2 节）。
4. **"直连/双通道"是架构级根因的外显**：⑧类桌面 9 文件裸 client、Android 双通道闲置、Rust 双命令面、服务端多面（设计内）。客户端三端都存在"统一出口已建但页面/旧通道绕过"的现象，对应 RC-4（双轨追加式演进）。
5. **竞态/重复请求在桌面与 Android 表现为"重挂重发"，在 Rust/服务端表现为"幂等维度不足"**：⑥⑦类跨层呼应——桌面 `AbortController` 仅 2 处、Android 无 ViewModel 缓存、Rust HTTP→QUIC 歧义回退（R-03）、服务端幂等键不跨通道（R-03）。**前端取消语义与后端幂等维度是同一条"请求生命周期"链条的两端，当前各自为政（RC-5/RC-7）。**

### 1.3 计数口径、可比性与局限

- **计数命令**：桌面 `rg` 于 `apps/desktop-web/src`（`--glob '*.ts' --glob '*.tsx'`）；Rust 于 `ui/src-tauri/src`（排除 `tests.inc`/`tests/` 后另算生产）；服务端于 `server/src`；Android 于只读 WIP 树 `wxlike-audit/.../ui/v2`。所有数字可由相同 `rg -c`/`wc -l` 复现。
- **原始计数含合法用法**：如桌面 `.catch(`=65 含合法 Promise 链、Rust `let _ =`=185 含有意忽略（事件发射/清理）、`unwrap` 原始命中含 `#[cfg(test)]` 模块；正文已在 5.4 与矩阵格内区分生产/测试，**格内"处数"是规模信号而非精确缺陷数**，逐个人工判定见 01/02/04 域内报告。
- **跨端可比性**：桌面/Android 是 UI 层（三态、监听、取消），Rust/服务端是服务层（桩、幂等、panic）；"三态未建模"在服务端不适用，矩阵以"桩/诚实 501"作对照行，目的是识别**同一缺陷模式在不同层的形态**，而非横向排名谁更差。
- **静态局限**：未跑构建/测试，无法判定运行时可达性、动态拼接 CSS 类（L-03）、Android `IconButton` 与 `contentDescription` 精确配对（7.2）、Rust `unsafe` 安全审计（5.1）；这些已列入附录 A.2 [未验证]。

---

## 2. 「假成功 / 静默失败 / 占位」三类清单

> 标注 **[用户可见]**（用户在 UI 上能看到错误结果/假数据/假交互）或 **[仅内部]**（开发者/日志/契约层可见，终端用户无直接感知）。证据均带文件:行；域内细节引用 D/R/A 编号。

### 2.1 假成功（报成功但动作未发生 / 桩被当能力）

| # | 位置 | 现象 | 可见性 | 状态 |
|---|---|---|---|---|
| F-01 | `apps/desktop-web/src/win/macos/context-menu.tsx:79-132`（配合 `:73-91`） | 真实 macOS 右键菜单的置顶/删除/星标/收藏等点击只弹"演示态"toast，不调 service；且用 DOM 下标对 fixture 取 id 跳转 | **[用户可见]**（假 toast + 跳不存在的 `/chats/cN`） | **[仍存在]**（D-09，P1） |
| F-02 | `apps/desktop-web/src/win/pages/chat.tsx:207-215` | demo 发送 onSend 追加本地消息并 toast"已发送（本地演示态）"，而 DemoComposer 不调 onSend（`pages/chat/composer.tsx:24-35`） | **[用户可见]**（误导性"已发送"文案） | **[仍存在]**（D-13，P3） |
| F-03 | `apps/desktop-web/src/win/service/app-service.ts:1734-1736` | 封装 `appUpdateCheck` 调 Rust STUBBED `app.update.check`（`support_state.inc:1185`），生产零调用但方法可调用 | **[仅内部]**（UI 无入口；属死封装+桩广告） | **[仍存在]**（D-05/D-18，P2） |
| F-04 | `apps/desktop-web/src/win/service/app-service.ts:1706-1708` 附近 | `groupQrGet` 封装 STUBBED `relations.group.qr.get`（`support_state.inc:1182`），生产零调用 | **[仅内部]** | **[仍存在]**（D-05，P2） |
| F-05 | WIP `apps/mobile-android/.../ui/v2/pages/PagesD.kt:563-586` | 扫码登录用确定性伪随机矩阵 `WxQrPlaceholder` 冒充二维码，不可被另一台设备扫描；真实建票/轮询同时存在（`:720-776`） | **[用户可见]**（用户以为可扫码） | **[仍存在]**（A-18，P2） |
| F-06 | WIP `pages/PagesE.kt:71,80,458` | 钱包页硬编码 `wxWalletDemoBalance="12,860.24"` 并展示；资金写操作仅 toast（文件头 `:60-64` 自陈） | **[用户可见]**（虚构资产） | **[仍存在]**（A-07，P1） |
| F-07 | WIP `pages/PagesE.kt:682-725` | 视频通话页本地 `LaunchedEffect(Unit)` 无限 `delay` 假计时 + 硬编码"Anna Chen"，自陈"不会真实接通"（`:722`） | **[用户可见]**（假通话界面） | **[仍存在]**（A-20，P2） |
| F-08 | WIP `pages/PagesD.kt:1489-1494` | 登出 `runCatching { repo?.logout() }` 丢弃结果，无论成败 `nav.reset(LOGIN)`；服务端会话可能未注销 | **[用户可见]**（回到登录页但登出可能失败）+ **[仅内部]**（凭据/内存残留） | **[仍存在]**（A-10，P1） |
| F-09 | WIP `pages/PagesD.kt:410-417` | 登录页"先逛逛（演示模式）"在 core Ready 时仍常显；点击后 CompositionLocal 仍提供真实 repo，实际进真实 ChatsPage | **[用户可见]**（以为离线 demo，实际发真实请求） | **[仍存在]**（A-26，P3） |
| F-10 | `ui/src-tauri/src/core_bridge/support_state.inc:717,944-945` | `IMPLEMENTED_ACTIONS` 登记 428 条，其中 G08 容器 broker、秘密聊天等未接线域运行时返回 NOT_IMPLEMENTED；`core_capabilities`（`dispatch.inc:603`）把桩当能力广告 | **[仅内部]**（能力回执误导前端/测试），但可经 UI 点到死路 → 间接 **[用户可见]** | **[仍存在]**（R-12，P2） |
| F-11 | `ui/src-tauri/src/core_bridge/platform.inc:865-890` | `platform.file.read_chunk` 对任意 `path` 执行 `File::open`，无白名单/沙箱；打开失败却映射为 `BridgeError::NotImpl`（语义错误） | **[用户可见]**（webview 被注入时可读本机文件，R-04 P1） | **[仍存在]**（R-04，P1） |
| F-12 | `ui/src-tauri/src/core_bridge/support_session.inc:172-177`（注释记录历史 #293） | 空 id 曾导致 `remove("")` 假成功；现靠参数校验与 `bridge_no_fake_success.rs` 测试兜底 | **[仅内部]** | **[已修复]**（R-22 注释 + `ui/src-tauri/tests/bridge_no_fake_success.rs:762-848` 媒体 cancel 空 id 断言），但同类手搓 `unwrap_or_default` 取参仍有 128 处（Q-05） |
| F-13 | `apps/desktop-web/src/win/pages/chat/members.tsx:176-196` | 群成员"+"曾假 toast（桥无 member.add），0.4.2 接真 `relations.group.member.add` | **[用户可见]** | **[已修复]**（01 §8.11 核实） |
| F-14 | `ui/src-tauri/src/core_bridge/domains/storage.inc`（`storage.cache.clear`） | 曾假删缓存，0.4.2 改真删 `<data_dir>/cache/` | **[用户可见]** | **[已修复]**（01 §5 引述；本次未逐行复核删除落点，**[未验证]** 具体行） |
| F-15 | `server/src/calls_mount.rs:35-50`、`server/src/providers_mount.rs`、`server/src/discover_mount.rs` | 媒体/生活服务/发现供应商缺凭据时**诚实返回 501/阻塞**，不伪造接通 | **[用户可见]**（明确错误态） | **[已具备]**（正面范式，供客户端对齐） |

### 2.2 静默失败（错误被吞，用户与日志都可能无感知）

| # | 位置 | 现象 | 可见性 | 状态 |
|---|---|---|---|---|
| S-01 | `apps/desktop-web/src/win/platform.ts:80-82` | `invokeHost` catch 后 `return null`，宿主命令失败与"宿主不存在"不可区分 | **[仅内部]**（调用方多按 null 降级，部分 UI 无提示） | **[仍存在]**（D-11/D-20，P2） |
| S-02 | `apps/desktop-web/src/win/platform.ts:88-91` | `onHostEvent` 订阅失败返回空解绑 `() => {}`，事件静默丢失 | **[仅内部]**（页面长期无事件更新且无提示，D-25） | **[仍存在]**（P3） |
| S-03 | `apps/desktop-web/src/win/bridge.ts:16-18` | `invokeCmd` catch 吞成 `null`；`winControl` 再 `Boolean(res?.ok)`（`bridge.ts:41-43`）把失败变 `false`，调用方多数不检查 | **[用户可见]**（窗口控制静默无效）+ **[仅内部]** | **[仍存在]**（D-11，P2） |
| S-04 | `apps/desktop-web/src/win/bridge.ts:35-36` | 全屏切换 `requestFullscreen/exitFullscreen().catch(()=>{})` 空吞 | **[仅内部]**（全屏失败无提示，影响小） | **[仍存在]**（P3） |
| S-05 | `apps/desktop-web/src/win/pages/contacts/contacts-real.tsx:471` | `void svc.contact.list().catch(() => {})` 静默刷新好友列表 | **[仅内部]**（详情页好友数据不更新无提示） | **[仍存在]**（P3） |
| S-06 | `apps/desktop-web/src/win/service/core-client.ts:118-120` | `ensureCore()` 失败 `.catch(()=>{})`，注释称由 ResumeCoordinator 按 unavailable 全量重拉 | **[仅内部]**（有兜底设计，但无 UI 连接状态） | **[仍存在]**（D-25，P3；兜底链本次未读 ResumeCoordinator，**[未验证]** 其是否真触发） |
| S-07 | WIP `pages/PagesA.kt:145,146,153,154` | ChatPage `session()/conversations()/markRead()/history()` 的 `runCatching{}.onSuccess{}` 无 `onFailure` | **[用户可见]**（标题/已读/历史失败无提示，历史空白落 demo，A-04） | **[仍存在]**（P1） |
| S-08 | WIP `pages/PagesD.kt:1491` | 登出 `runCatching` 无 `onFailure`（同 F-08） | **[用户可见]** | **[仍存在]**（A-10，P1） |
| S-09 | WIP `di/AppContainer.kt:69`（04 §5.5） | `openCore()` 用 `runCatching{}.getOrNull()` 吞打开失败（注释称可选） | **[仅内部]**（核心打开失败退化为 repository=null，入口落 demo，A-11） | **[仍存在]**（P1） |
| S-10 | `ui/src-tauri/src/core_bridge/domains/messaging.inc:590-595` | `let _ = s.append(...)` 吞本地落库错误，发送成功回执与本地持久化失败脱钩 | **[仅内部]**（重启后消息可能缺失，R-02） | **[仍存在]**（P2） |
| S-11 | `ui/src-tauri/src/core_bridge/domains/*.inc`（29 处 `let _ =`）+ 全 `src` 185 处 | handler 内大量 `let _ =` 忽略 Result；部分为有意（事件发射/清理），部分吞写库/HTTP 错误，未逐个人工分类 | **[仅内部]** 为主，写库类可间接 **[用户可见]** | **[仍存在]**（Q-05，P2） |
| S-12 | `ui/src-tauri/src/core_bridge/support_session.inc:240-252` | 登出清 token/账号/水位，但未显式 stop recv/outbox 泵；在途泵回写竞态未证实 | **[仅内部]**（理论竞态，R-19） | **[仍存在]**（**[未验证]** 泵停止时序，P2 待证） |
| S-13 | `server/src/routes/ws.rs:34,49`、`server/src/platform_sessions.rs:21` | 鉴权 lookup 失败仅 `tracing::error!(error=%err)`，不向客户端回具体原因（设计为 401，正面）；但错误日志含 `%err` 可能带内部细节 | **[仅内部]** | **[仍存在]**（P3，见 5.5） |

### 2.3 占位（UI 先于能力上线 / 设计稿假数 / 死组件）

| # | 位置 | 现象 | 可见性 | 状态 |
|---|---|---|---|---|
| P-01 | `apps/desktop-web/src/win/pages/overlays.tsx:225-245`（NotificationLayer 真实态） | 路由 `?notify=1` 浮层真实态只显示"通知中心当前版本未接入"，与朋友圈内完整通知中心 `pages/moments/moments-notifications.tsx:33-40` 双轨（D-27） | **[用户可见]** | **[仍存在]**（P3） |
| P-02 | `apps/desktop-web/src/win/pages/overlays.tsx:166-185`（ImagePreview） | `?preview=1` 打开"由聊天组 G2 实现"的占位 sheet；全局预览未实现（D-28） | **[用户可见]** | **[仍存在]**（P3） |
| P-03 | `apps/desktop-web/src/win/pages/articles.tsx:17-30` | 文章页显式"未实现"占位（诚实阻塞，模式可参考） | **[用户可见]** | **[仍存在]**（P3，正面占位） |
| P-04 | `apps/desktop-web/src/win/pages/favorites/favorites-real.tsx:475`、`pages/articles.tsx:25`、`pages/discover/menu.tsx:25` | 无 value/onChange 的死搜索框、无条件 `<Badge dot/>` 红点（D-14） | **[用户可见]**（可点无反应/常驻红点） | **[仍存在]**（P2） |
| P-05 | WIP `pages/StoragePage.kt:48,108-184` | 硬编码"9.8 GB/4.0 GB/3.4 GB/807.7 MB/1.5 GB/189.2 MB"容量，清理无效果（A-08） | **[用户可见]** | **[仍存在]**（P2） |
| P-06 | WIP `pages/ChatHistoryPage.kt:57,97-105` | "清空"仅 toast"未实际清空" | **[用户可见]**（明确未实现，属诚实占位但功能缺失） | **[仍存在]**（P2） |
| P-07 | WIP `pages/ProfileEditPage.kt:41,57-145` | 个人资料页全部行 toast"演示模式"，不弹选图 | **[用户可见]** | **[仍存在]**（P2） |
| P-08 | WIP `components/WxComponents.kt:749-756,1003-1008` | `WxStateBanner` 空实现零调用、`WxStubPage` 零调用且注释"不应出现在最终包内"（A-25） | **[仅内部]**（死组件） | **[仍存在]**（P3） |
| P-09 | `apps/desktop-web/src/shell/models.ts` | 生产零消费，仅 fixture 测试适配器引用（`shell/adapters/fixture/fixture-data.ts`、`fixture-core.ts`） | **[仅内部]** | **[仍存在]**（D-23，P3） |
| P-10 | `apps/desktop-web/src/lib/`（`http.ts` 420 行、`core-transport.ts` 1223 行、`domain-registry.ts` 243 行，共约 1,886 行） | 生产 import 仅 lib 内部互引与自身测试；`core-transport.ts` 1223 行主要被 `core-transport.test.ts`（1325 行）引用（D-23） | **[仅内部]** | **[仍存在]**（P3；注意 `check-core-transport.mjs` 仍被该测试执行，见 3.2） |
| P-11 | `ui/src-tauri/src/commands.rs:63-256` | 约 20 个旧 `#[tauri::command]` 未在 `generate_handler!` 注册（`lib.rs:169-186` 仅 3 core + win + mac），与 `lib.rs:170`"Retired raw-IPC surface"注释矛盾（R-21） | **[仅内部]** | **[仍存在]**（P3） |
| P-12 | WIP `pages/PagesD.kt:1509-1540` | 设置页硬编码路由状态表 REAL 3 / PARTIAL 23 / DEMO 4，把"实现状态"当静态真值维护（A-03 关联） | **[仅内部]**（文档化的能力矩阵在 UI 内再维护一份） | **[仍存在]**（P2，RC-3） |

### 2.4 三类清单汇总（按编号粗分）

- **合计 40 条**：假成功 F-01…F-15（15）、静默失败 S-01…S-13（13）、占位 P-01…P-12（12）。
- **状态**：明确 **[已修复]/[已具备] 4 条**（F-12 空 id 假成功、F-13 群成员加人、F-14 缓存真删、F-15 服务端诚实 501）；其余 **36 条 [仍存在]**（含 P-03 诚实占位、P-08/P-09/P-10/P-11 内部死代码等 P3 项）。
- **可见性粗分**：**[用户可见] 约 22 条**（F-01/F-02/F-05/F-06/F-07/F-08/F-09/F-11、S-01/S-03/S-05/S-07/S-08/S-09/S-10、P-01/P-02/P-04/P-05/P-06/P-07 等），**[仅内部] 约 18 条**（F-03/F-04/F-10、S-02/S-04/S-06/S-11/S-12/S-13、P-08/P-09/P-10/P-11/P-12 等）；F-10/F-11 为"内部契约缺陷经 UI/安全面间接可见"，表内已注明。
- **跨端分布**：假成功在桌面（F-01…F-04、F-13/F-14）、Android（F-05…F-09）、Rust（F-10/F-11/F-12）均有，**服务端生产面为诚实标杆**（F-15）；静默失败四端均有（S-01…S-13）；占位集中在桌面浮层/死组件与 Android 演示页（P-01…P-12）。

---

## 3. 旧 UI 残留"清单外"核对（`docs/legacy-ui-manifest.txt` 117 行之外）

> 提示基线：manifest 117 条在 `9fe3a6d` 逐条 `[ -e ]` 核对 0 个 STILL-EXISTS。本次独立复核：`apps/desktop-web/src/features/` 在 git 中 **0 跟踪文件**（`git ls-files` 为空）、磁盘当前不存在；`apps/desktop-web/src/app.tsx`、`src/main.tsx` 均不存在（`git ls-files` 仅 `apps/desktop-web/src/win/main.tsx`）。**清单内残留：0，确认。** 以下为**清单外**发现。

### 3.1 死脚本 / 死依赖 / 死 CSS / 死事件

| # | 残留 | 证据 | 判定 |
|---|---|---|---|
| L-01 | **零引用 npm 依赖**：`dompurify`、`lucide-react`、`clsx`、`tailwind-merge` 在 `apps/desktop-web/src` 无任何 import（`rg -l "from 'dompurify'"` 等均 0；`lucide-react` 仅出现在 `shell/adapters/fixture/fixture-core.ts:1263` 的许可证元数据字符串，非 import） | `apps/desktop-web/package.json:24-35`（dependencies）；引用扫描见上 | **[仍存在]**（P3，死依赖；`qrcode` 存活于 `win/pages/login/real-login.tsx`） |
| L-02 | **Tailwind 配置空转**：`@tailwindcss/vite` 在 `vite.config.ts:5,102` 注册插件，但 `src/**/*.css` 无 `@import "tailwindcss"`/`@tailwind` 指令（`rg` 0 命中），无 `tailwind.config.*`；`tailwindcss` 依赖因此不产生样式 | `apps/desktop-web/vite.config.ts:5,102`；`package.json:31,44` | **[仍存在]**（P3，插件+依赖配置残留；需人工确认是否计划启用） |
| L-03 | **死 CSS 类（静态零字面量）**：`win/**/*.css` 共 535 个类选择器，38 个在 `win/**/*.ts/tsx` 与 `shell/**/*.ts` 中零字面量；剔除动态拼接修饰符（`wx-avatar--${size}` 前缀有 3 处、`wx-btn--` 10 处、`wx-dc-ic--` 3 处存活）后，**24 个前缀零命中**：`wx-composer`、`wx-drawer`、`wx-hstack`、`wx-vstack`、`wx-scroll`、`wx-hidden`、`wx-muted`、`wx-grow`、`wx-focus-ring`、`wx-caret`、`wx-menu__sep`、`wx-list--`、`wx-list__section`、`wx-header__sub`、`wx-mt-8`、`wx-pad-16`、`wx-placeholder-block`、`wx-unavailable-block`、`wx-setting__value`、`wx-storage-head__avatar`、`wx-chat__empty`、`wx-chat__watermark`、`contacts-head`、`fav-tag` | 扫描脚本为只读 Python（类名正则 vs TS/TSX 字面量）；代表定义 `win/pages/chat/chat.css`、`win/win.css`、`win/pages/contacts/contacts.css` | **[仍存在]**（P3；**[未验证]** 是否由 `win.html` 内联或运行时拼接引用，未跑构建） |
| L-04 | **死 DOM 事件** `wx:new-chat`：`win/main.tsx:126` 派发，全仓无 `addEventListener("wx:new-chat")`（01 D-10） | `win/main.tsx:123-131` | **[仍存在]**（P3） |
| L-05 | **孤儿原生事件** `call://rtc`：`callrtc/event_loop.rs:180,229,265` 发射，前端零监听（R-15） | `ui/src-tauri/src/callrtc/event_loop.rs` | **[仍存在]**（P2，事件契约无版本化） |
| L-06 | **未注册旧 IPC 命令面** `commands.rs`（见 P-11） | `ui/src-tauri/src/lib.rs:169-186` vs `commands.rs:63-256` | **[仍存在]**（R-21，P3） |
| L-07 | **旧 Android UI 树仍同 module 编译**：main 旧 `AppRoot` 与 WIP `WxV2Root` 并行，v2 不引用旧 `ui` 包但旧屏进 APK（A-22） | WIP `MainActivity.kt:11,25-30`、`ui/v2/WxNav.kt:18-20`、`app/build.gradle.kts:72-76` | **[仍存在]**（P2，迁移期双轨） |
| L-08 | **双 iOS 轨道**：Flutter 工程 `apps/mobile/ios/`（含 `Runner/AppDelegate.swift`、`Podfile`）与原生 Swift 脚手架 `apps/mobile-ios/`（34 文件，`WxlikeMobile/App.swift` 等）并存；CI 移动发布 job `if: false`（`ci/jobs/mobile-release/job.yml:7,157`），而 `apps/mobile-ios` 被 `.github/workflows/ci.yml`、`docs/mobile-native/*`、`docs/architecture/05-ci-release-quality.md`、`docs/adr/ADR-30-native-mobile-shells.md` 引用 | `ci/run-cross-builds.sh:118-119,162,167`（注释称 `apps/mobile/ios` 缺失，实际目录存在但云 job `if:false`，注释与现状漂移）；`apps/mobile-ios/` | **[仍存在]**（P2/P3，双轨+陈旧注释；05 报告应已覆盖 CI 侧，此处仅记跨端目录事实） |

### 3.2 文档口径：仍把旧 UI / 旧路径当现行

| # | 文档位置 | 问题 | 判定 |
|---|---|---|---|
| L-09 | `docs/old-ui-retirement.md:9,133,147` | 仍指引 `apps/desktop-web/src/features/DEPRECATED.md`（目录级废弃说明/机检命令），但 `src/features/**` 已在 0.4.2 整体删除（`docs/release-0.4.2.md:35`），该指针文件不存在 | **[仍存在]**（P3，退役文档未随删除更新指针；`docs/old-ui-retirement.md:7-147` 整体是"标记期"历史文档，建议顶部加"已执行删除，以下为历史记录"横幅） |
| L-10 | `docs/win-service-contract.md:375`、`docs/win-action-matrix.md:302` | 任务边界条款仍写"不得修改 `src/features/**`、`src/app.tsx`"作为现行约束；这些路径已删除。属 r2/r42 历史任务记录，但无"历史约束"横幅，新读者可能误判 | **[仍存在]**（P3，建议标注历史批次） |
| L-11 | `docs/architecture/01-desktop-win-ui.md:233`（D-23）与 `:562`（§8.8） | 01 报告称 `scripts/check-core-transport.mjs`"实测不存在"。**本次复核纠正**：该脚本存在于**仓库根** `scripts/check-core-transport.mjs`（非 `apps/desktop-web/scripts/`），且被 `apps/desktop-web/src/lib/core-transport.test.ts:957-962` 以 `path.join(ROOT,"scripts","check-core-transport.mjs")` 执行（ROOT 为 `apps/desktop-web/src/lib` 上四级=仓库根）；`core-contract.ts:250,262`、`lib/http.ts:44,323`、`lib/domain-registry.ts:14,218` 的注释引用路径与仓库根一致。**01 的"不存在"是按 `apps/desktop-web/scripts/` 相对路径误判，脚本本身存活且有测试** | **[已纠正/已具备]**（P3 文档勘误；脚本未接入 `package.json` scripts 与 `.github` 直接调用，仅经 `npm test` 间接执行——`rg "check-core-transport" .github ci apps/desktop-web/package.json` 无直接引用） |
| L-12 | `apps/desktop-web/src/host-config.test.ts:23,64` | 测试常量 `OLD_UI_CONFIG = ui/src-tauri/tauri.conf.old-ui.json` 并断言 `existsSync === false`——这是**防旧配置复活的守卫**，非残留 | **[已具备]**（正面，记录以免误删） |
| L-13 | `docs/release-0.4.2.md:48-54` | 给出 `git checkout legacy-ui-final -- apps/desktop-web/src/features/...` 恢复旧 UI 的示例；属发布历史文档，tag `legacy-ui-final`=`7e0ec8f`（0.4.1）仍可恢复（01 §1.1 引 `public/index.html:5-9`） | **[仍存在]**（P3，历史恢复手册，建议注明"仅用于考古，勿用于现行构建"） |
| L-14 | `README.md:475` | "旧 UI 的 tweb `SlicedArray` 适配代码已随 C-02 删除"——口径正确（历史说明），非残留 | **[已具备]** |

### 3.3 清单外残留小结

- **真正的死代码/死依赖**：L-01（4 个零引用 npm 包）、L-02（Tailwind 空转）、L-03（24 个零引用 CSS 前缀，待构建复核）、L-04/L-05/L-06（死事件/孤儿事件/未注册命令）、P-09/P-10/P-11（`shell/models.ts`、`src/lib` 1,886 行、`commands.rs` 20 命令）。
- **双轨迁移残留**：L-07（新旧 Android 同编译）、L-08（双 iOS 轨道 + CI 注释漂移）。
- **文档口径**：L-09/L-10/L-13 把已删路径当现行/恢复路径；L-11 是并行报告的一处误判，已纠正。
- **清单内 117 条**：本次独立复核 **0 残留**，与提示基线一致。

---

## 4. 问题登记表（Q-01 起，横切视角）

> 字段：`ID | 现象 | 根因 | 影响 | 严重度 | 证据(文件:行) | 补丁债 | 根治方式`。域内细节引用 D/R/A 编号；本表只登记**跨端系统性**问题与横切证据。补丁债判定五条：①错误层级加分支 ②同一事实多份真值 ③双轨实现并存 ④假数据/假成功 ⑤为过测试复制逻辑。"补丁债=是"的复发路径见 4.2。

| ID | 现象 | 根因 | 影响 | 严重度 | 证据（文件:行） | 补丁债 | 根治方式 |
|---|---|---|---|---|---|---|---|
| Q-01 | 四端均无统一异步状态模型：桌面 ≥14 视图缺三态、Android 41/44 页无状态机、Rust 51 处 NOT_IMPLEMENTED、服务端 12 处桩 | 缺跨端/跨层 `AsyncState<T>` 契约与统一错误模型，各端各写 loading/empty/error/retry | 同类白屏/假数据/错误不可见在新页面系统性复发；修复只能逐页打补丁（A-28 实证） | **P1** | 桌面 `01` §3；Android `04` §2（`ChatsPage.kt:213-250` 唯一完整）；Rust `rg -c NOT_IMPLEMENTED ui/src-tauri/src`=51；服务端 `server/src`=12 | 是（逐页补三态=错误层级加分支） | 定义跨端四态契约（Loading/Empty/Failed/Ready+retry+空态动作+错误码映射），桌面 `AsyncView/ErrorBoundary`、Android `UiState<T>`+ViewModel、Rust 能力回执按真实状态生成（Q-07） |
| Q-02 | 桌面无统一 ErrorBoundary/错误组件，错误码直显、重试语义不一 | 通用 `ui.tsx` 仅 `EmptyState`（`win/ui.tsx:299-308`），三态散在 discover 域 | 内部错误码直显用户；重试按钮行为/文案/可访问性不一致 | P2 | `win/shell/conversation-list.tsx:350-353`；`win/ui.tsx:299-308`；D-20 | 否（缺统一模型） | 建 `AsyncView/ErrorState/ErrorBoundary` 与 `ServiceError→用户文案` 映射；catch 必须落 store 错误态或显式降级注释 |
| Q-03 | Android v2 仅 ChatsPage 有完整状态机，其余 43 页命中同一范式；单页修复未沉淀 | 视觉还原优先、数据层未铺开；无 ViewModel/UI 状态层（A-01） | 白屏/假数据/错误不可见在其余页面持续存在 | **P1** | WIP `pages/ChatsPage.kt:213-250`（[已修复] 单页）；`pages/PagesA.kt:126,160`；A-03/A-28 | 是（单页补丁债） | 抽 `UiState<T>` 与通用三态组件，逐页迁移；ChatsPageStateTest 模式入库为契约测试（A-24） |
| Q-04 | Android 失败状态只写不渲染：`historyError`、后台刷新 `realError` 被丢弃 | 状态机只有首载 error 槽，无 refreshError；失败分支未接 UI | 弱网/历史失败时用户看到空白或旧 demo，无重试 | **P1** | WIP `pages/PagesA.kt:126,144-153,160`；`pages/ChatsPage.kt:151-155,240-250`（A-04/A-21） | 是（空失败分支） | `UiState.Failed` + `refreshError` 槽 + 重试；禁止无 `onFailure` 的 `runCatching` |
| Q-05 | 错误吞噬跨端同构：桌面 catch 140 行/空箭头 3、Android runCatching 13（4+1 无 onFailure）、Rust `let _=`185/`unwrap_or_default`128、服务端 `let _=`15 | 错误模型三层各自为政（前端 ServiceError/Android CoreFailure/Rust BridgeError+`From<String>`/服务端稳定字符串），无统一"失败必须可见/可观测"纪律 | 失败被静默，用户与排障都无证据；空参可落空操作（R-22） | **P1** | `win/platform.ts:80-82`、`win/bridge.ts:16-18`；WIP `PagesA.kt:145-154`、`PagesD.kt:1491`；`ui/src-tauri/src/core_bridge/support_state.inc:42-72`（启发式分类 R-13）、`support_params.inc:65-116`；`server/src/mount_common.rs:31-37`（正面） | 是（各端在错误层级加吞错分支） | 统一错误分层与稳定 code/redact；catch 必须落状态/日志；Rust 取参强制 `param_*` 助手并加静态扫描；Android 禁无 onFailure 的 runCatching |
| Q-06 | 传输层把宿主/桥失败吞成 `null`/`false`/空解绑，是假成功温床 | 动态 import + try/catch 降级在 `platform.ts`/`bridge.ts` 重复，错误语义 null vs ServiceError 不一致 | 窗口控制/事件订阅静默失效，调用方无法区分"不支持"与"失败" | P2 | `win/platform.ts:71-98`、`win/bridge.ts:10-43`；D-11/D-25 | 是（三套传输并存，见 Q-10） | 收敛单一 host/transport 模块，失败抛类型化错误；`invokeHost` 不返回 null 表示失败，改用 Result/ServiceError |
| Q-07 | 能力/桩被当真实能力广告：Rust 428 条 IMPLEMENTED 名实不符、桌面封装 STUBBED、Android 假余额/假通话/伪 QR | 能力矩阵靠人工登记，catalog_drift 只做静态名字对账不执行 handler（R-12）；客户端无 support 状态消费 | 用户点到死路/看到虚构资产；"页面能点=完成"假绿 | **P1** | `support_state.inc:717,944-945,1180-1185`；`app-service.ts:1734-1736`；WIP `PagesE.kt:458,682-725`、`PagesD.kt:563-586` | 是（登记口径补丁债 + 假数据） | 注册表拆 `ROUTED_ACTIONS`/`IMPLEMENTED_ACTIONS`（handler 无 NotImpl 分支+有测试）；能力回执按真实状态生成；未接入能力显式禁用+真实原因，禁止假数据 |
| Q-08 | 桌面 demo 视觉/默认值污染真实路径：mac 右键 fixture 下标+假 toast、常驻假红点/硬编码头像、插件默认值写回 | demo/real 双轨组件与 fixture 静态 import；真实组件混入演示基线 | 真实用户右键跳不存在的 fixture 会话、看到假红点/头像、无后端插件开关被持久化 | **P1** | `win/macos/context-menu.tsx:15-16,73-91,79-132`；`win/shell.tsx:77,88,105`；`settings-real.tsx:724-729,735`；D-09/D-14/D-17 | 是（DOM 下标对 fixture 兼容 hack + demo 默认值进真实路径） | 行渲染 `data-conv-id`；菜单接真实 service action；红点/头像绑定 store；无后端能力渲染"未实现"而非默认值 |
| Q-09 | Android v2 demo 兜底进真实路径：假身份/假余额/假容量/假通话/伪 QR/搜索结果跳真实会话 | 视觉 1:1 还原优先，数据层未铺开；`repo==null` 才 demo 的纪律只在 ChatsPage 执行 | 用户被假身份/资产/通话误导，demo id 与真实会话 id 混用 | **P1** | WIP `MePage.kt:119-121`、`PagesE.kt:71,458,682-725`、`StoragePage.kt:48,108-184`、`PagesA.kt:183-189`、`PagesC.kt:156-190,247`；A-05/A-06/A-07/A-08/A-18/A-19/A-20 | 是（假数据兜底掩盖未建模） | 未接能力显式"功能未开放"；标题/身份只来自真实响应；demo 结果不得进真实路由；QR 用真实可编码载荷 |
| Q-10 | 双轨/追加式实现长期并存：桌面 demo/real 双 JSX、三套传输、WinBridgeApi 追加类；Rust 双命令面、kick/remove 复制；Android 新旧 UI 同编译；双 iOS 轨道 | Wave 冻结/追加式演进，未做收敛与删除计划；"纯追加"绕过结构边界 | 双份维护、修复不同步、行为漂移、包体/认知成本 | **P1** | `pages/settings.tsx:150-390,462-467`、`win/platform.ts`/`bridge.ts`/`tauri-core.ts`；`app-service.ts:1526-1533,1617`；`win.rs:127-188` vs `platform.inc:102-133`；`relations.inc:498-522` vs `:322-364`；WIP `MainActivity.kt:11,25-30`；`apps/mobile/ios` vs `apps/mobile-ios` | 是（双轨/复制逻辑，五条中③⑤命中） | 单一出口/单一事实源；WinBridgeApi 并入域 store；传输收敛为 host/transport；kick/remove 共享 handler+白名单；Android 迁移后删旧树或拆 module；iOS 单轨 |
| Q-11 | 绕过统一出口直连：桌面 9 个生产文件裸 `getWinCoreClient()`；Android CoreGateway 通用通道闲置；Rust `win_control` 旁路锁/信封 | 临时页面数据层长期化；统一出口已建但 barrel 同时导出 raw client；第二命令面绕锁 | 错误处理/幂等/缓存/订阅各页自写；锁策略可被旁路 | **P1** | 见矩阵 1.1⑧；`win/service/app-service.ts:1526-1533`；WIP `data/CoreRepository.kt:116`；`ui/src-tauri/src/lib.rs:175`、`win.rs:127`；D-01/D-02/R-05/C-12 | 是（在错误层级加第二出口/第二命令面） | 裸 client 仅允许出现在 service/ 内；页面只持 VM hook；`win_control` 内部转调 dispatch 同款锁/校验/错误映射 |
| Q-12 | 契约/能力矩阵人工维护、三方漂移：前端 `ActionId=string` 闸门失效、幽灵 action、Rust 桩名实不符、FFI 字段裁剪、Android 缺整条链路 | 契约目录"shell 只读"冻结 + 新 action 字面量先行；无跨端生成/漂移测试 | 拼错 action 无编译错误；三方字段/语义不一致（unread=-1、last_message 缺失） | **P1** | `core-contract.ts:10`（`ActionId=string`）、`:199-201`（缺 qr poll）；`moments-api.ts` 裸字面量；`crates/ffi/src/types.rs:21-31`、`mappers.rs:105-116`；WIP `ChatsPage.kt:426`；D-03/D-04/R-12/C-06/C-07 | 是（同一事实多份真值 + 调用侧绕契约） | `ActionId=keyof typeof ACTIONS`；前端 ACTIONS↔Rust 臂↔FFI↔server 路由四方漂移测试；契约由单一源生成；`unread=-1` 等语义跨端固化 |
| Q-13 | 重复请求无取消/无缓存：桌面双 restore、切 Tab 重挂、设置重复拉取、AbortController 仅 2 处；Android 切页重发；Rust HTTP→QUIC 歧义回退双发 | 缺页面生命周期/缓存规范；前端无 generation guard 统一范式；后端幂等维度不跨通道 | 弱网重复请求/闪烁/无效认证前请求；歧义失败双发消息 | **P1** | `win/main.tsx:51-54,184-210`；`real-login.tsx:257-264`；`settings.tsx:423-426`；`rg AbortController apps/desktop-web/src`=2；WIP `ChatsPage.kt:82-90`；`messaging_http.rs:30-33`、`messaging.inc:747-756`；D-06/D-07/D-15/A-15/R-03 | 是（用 effect 跳转/页面本地 VM 绕过启动门控与 store 缓存） | 启动 boot gate 唯一 restore；列表进 store SWR；VM generation guard + AbortController；歧义失败先查服务端去重再决定回退；QUIC 携带同一 idempotency_key |
| Q-14 | 重复监听/事件无去重：mac:menu 双订阅、快捷键重复注册、自己发送重复 message.created、call://rtc 孤儿事件 | 事件订阅无单一 controller；注册无幂等替换；emit 无 `(type,agg,msg_id)` 去重 | 同一菜单动作触发两次、快捷键重复注册报"未实现"、重复气泡、孤儿事件误导排障 | P2 | `win/main.tsx:115-135` + `macos/integration.tsx:91-95`；`platform.inc:211-227`；`messaging.inc:815-822`；`callrtc/event_loop.rs:180,229,265`；D-10/R-15/R-16/R-24 | 是（两套菜单控制器/重复注册面并存） | 单一 platform menu controller；快捷键按 accelerator 幂等替换+登出清理；emit 短期去重或契约固化前端去重；孤儿事件接入 `core://event` 或删除 |
| Q-15 | 消息/会话真值三处不一致 + 本地库幂等缺陷：本地 store/前端内存/服务端；`local_messages` 无 `(conv,msg_id)` 唯一约束、首写胜出丢权威更新、消息 store 全局 loading | 本地 PK 设计缺陷 + 页面本地 VM 双真值 + 无跨进程锁；状态未按 conv 分桶 | 多实例/回显重复落库；撤回/编辑不更新；切会话 loading/error 串扰 | **P1** | `ui/src-tauri/src/storage/store.rs:79-95,499-508`（R-01/R-02）；`app-service.ts:893,911`（D-19）；`server/src/history/model.rs:156-165`；WIP `ChatsPage.kt:411-432`（A-14） | 否（需迁移/状态形状改造） | 部分唯一索引 + `ON CONFLICT DO UPDATE` 权威字段合并；message slice 按 conv 分桶 status；前端内存只作缓存、服务端为权威 |
| Q-16 | HTTP 与 QUIC 发送幂等键不跨通道，歧义失败可双发 | HTTP 键派生仅 HTTP 通道（`model.rs:156-165`），QUIC 分支不携带 | 服务端已收 HTTP、QUIC 再发一条重复消息 | **P1** | `server/src/history/model.rs:156-165`；`ui/src-tauri/src/core_bridge/domains/messaging.inc:747-756`；R-03 | 否（跨通道契约缺口） | QUIC 信封携带同一 idempotency_key，服务端统一幂等；歧义失败先查去重 |
| Q-17 | 离线冲突/权威更新无合并策略：同 msg_id 服务端权威行被"首写胜出"丢弃；outbox 仅键去重 | append 命中已存在即 `return Ok(())`，不合并字段；outbox `ON CONFLICT(key) DO UPDATE` 只覆盖队列元数据 | 撤回/编辑/seq 修正本地不更新，重启回显旧内容 | P2 | `store.rs:493-508`；`crates/client-native/src/store.rs:198`；R-02 | 否 | `ON CONFLICT(conv_id,msg_id) DO UPDATE` 仅更新权威字段（kind/seq/recall/updated_at），保留本地乐观态 |
| Q-18 | 登出清理跨端不一致：桌面有会话边界但桥错误被吞；Rust 不清消息、泵停止时序未证；Android 吞错无条件 reset 且 coreState 残留 | 登出被当成"导航动作"而非"会话状态迁移"；清理范围无跨端契约 | 服务端会话可能未注销、本地消息/凭据/内存残留、共享机器隐私 | **P1** | `app-service.ts:729-739`（桌面边界，[部分已具备]）；`support_session.inc:224-260`（R-18/R-19）；WIP `PagesD.kt:1489-1494`、`WxNav.kt:203-204`、`di/AppContainer.kt:41-54`；A-10 | 是（Android 用 runCatching 空结果绕开会话边界） | 统一登出状态机：先成功注销（失败提示保留现场）→ 停泵/断连/等在途 → 按账号 scope 清库/清内存 → 再导航；补登出竞态集成测试 |
| Q-19 | 多实例/多进程无单实例锁与跨进程唯一约束 | 无 single-instance 插件（`rg single-instance ui/src-tauri`=0，Cargo.toml 无依赖）；`local_messages` 仅进程内 Mutex | 多开同库重复落库、窗口/快捷键/事件重复 | **P1** | `ui/src-tauri/src/storage/store.rs:79-95,499-508`；`ui/src-tauri/Cargo.toml`（无 single-instance）；R-01 | 否 | 单实例插件或文件锁；DB 唯一约束 + `ON CONFLICT`；多实例窗口/快捷键注册幂等 |
| Q-20 | 安全：自定义 `core_dispatch` 命令不受 Tauri capabilities ACL 约束，`platform.file.read_chunk` 任意路径读 | capabilities 只管插件 IPC（`capabilities/default.json:6-10`），自定义命令须 Rust 侧自证；handler 无路径白名单 | webview 被 XSS/恶意页面注入即可读本机用户可读文件（分块 8MB） | **P0** | `ui/src-tauri/capabilities/default.json:6-10`；`platform.inc:277-290,865-890`；R-04 | 否（安全缺口） | 路径规范化+允许根目录白名单；只接受 `platform.file.pick` 签发句柄/令牌；capabilities 层无法覆盖自定义命令，必须 Rust 侧鉴权 |
| Q-21 | 安全：`win_control` 绕过锁策略/catalog/错误信封，与 `platform.window.*` 重复 | 第二命令面 `win.rs:127` 无锁检查；锁策略仅覆盖 core_dispatch（`lock-policy.json:12-15`） | 锁定态前端仍可 invoke 窗口控制；两套错误形状漂移 | P2 | `ui/src-tauri/src/win.rs:127-188`；`dispatch.inc:21-34`；`contracts/lock-policy.json:12-15`；R-05 | 是（复制命令面） | `win_control` 内部转调 dispatch 同款锁/校验/错误映射，或并入 `platform.window.*` |
| Q-22 | 安全：CSP 加固不全 + `withGlobalTauri:true` | `tauri.conf.json:33` 无显式 `script-src/object-src/base-uri/frame-ancestors`，`style-src 'unsafe-inline'`；`:10` 全局 Tauri 暴露 | 内联样式/全局 Tauri 扩大 XSS 面；CI updater 工件与桩矛盾 | P2 | `ui/src-tauri/tauri.conf.json:10,33`；`ci/jobs/desktop/tauri.release.override.json:5`；R-20 | 否 | 补 `script-src 'self'`、`object-src 'none'`、`base-uri 'self'`、`frame-ancestors 'none'`；评估关 `withGlobalTauri`；接 updater 或移除工件 |
| Q-23 | 安全：Android/Rust token 明文落盘，Android 无 Keystore 封装 | `CoreHandle::open` 走 `secrets.tsv` 明文后端（源码自警）；token/refresh 另落 client.db meta；Kotlin 无 security-crypto | root/备份/调试场景凭据可被读取 | **P1** | `crates/ffi/src/core_handle.rs:598-609`（自警注释）、`:616`（`open_with_secrets`）；`crates/ffi/src/client/mod.rs:1178-1184`；WIP `app/build.gradle.kts:112-138`（无 security-crypto）；A-12 | 否（跨域安全加固） | Android Keystore 加密包装或强制 `open_with_secrets` 内存后端；补安全测试；`allowBackup=false` 仅部分缓解（`AndroidManifest.xml:23`） |
| Q-24 | 安全：服务端信任边界正面但覆盖不全 | `actor_of` 只信 session 表（`mount_common.rs:17-21`），共享 `authed_json` 仅 commerce/discovery/ai 三 mount；其余 mount 鉴权未逐 handler 核对 | 若某 mount 自报 user_id 则越权（本次未发现，**[未验证]** 全覆盖） | P2 | `server/src/mount_common.rs:13-21,40-57`；`server/src/media_mount.rs:67-76,381-389`（owner 校验，正面）；`server/src/lib.rs:7-11`（history 成员校验） | 否 | 所有 mount 统一走 `actor_of/authed_json`；加"handler 内禁止从 body/query 取 user_id"静态扫描与越权测试 |
| Q-25 | 安全：附件路径——服务端 owner/范围校验正面，桌面读文件无沙箱（同 Q-20） | 服务端 upload_id 交 media 服务、mount 层鉴权+owner+大小/越界（`media_mount.rs:204-262,329-378`）；桌面 `read_chunk` 裸路径 | 服务端附件越权风险低；桌面本地文件读取 P0（见 Q-20） | **P0/P1** | `server/src/media_mount.rs:204-262,329-378`；`ui/src-tauri/src/core_bridge/platform.inc:865-890` | 否 | 服务端补 upload_id 路径穿越测试；桌面按 Q-20 沙箱 |
| Q-26 | 安全：IPC panic 面——生产 `unwrap/expect/panic` 实测 0（正面），残留 `app.state::<CoreState>()` 缺失 panic 与测试外 `Command` 面 | 生产代码纪律良好（锁中毒恢复 `unwrap_or_else(PoisonError::into_inner)`）；`app.state` 在状态缺失时 panic | 未来早期路径/状态未 manage 时崩溃；当前 `lib.rs:82` 无条件 manage 故安全 | P3 | `ui/src-tauri/src/lib.rs:82`（manage）；`platform.inc:385,433,451,707,782,801`（`app.state`）；02 §4.3 | 否 | `app.state` 改 `try_state` 并返回 BridgeError；补 panic 面静态扫描进 CI |
| Q-27 | 日志 PII：user_id/device_id 落结构化日志，secrets 错误带 `{e}`；未发现 token/phone/body 明文日志 | 服务端 `tracing::info!(user=%user_id)`（`routes/dev.rs:66`、`stack/hub.rs:82-83`）；桥 `eprintln!` 密钥错误带错误链（`platform.inc:399,439,463,596`） | 日志聚合/崩溃上报中标识符与错误细节泄露；token 值未发现落日志（正面） | P3 | `server/src/routes/dev.rs:66`；`server/src/stack/hub.rs:81-83`；`ui/src-tauri/src/core_bridge/platform.inc:399,439,463,596`；`rg "token\|password\|phone\|body" server/src` 仅命中错误对象 | 否 | 日志字段分级（user_id 哈希/脱敏）；secrets 错误不回传底层路径；统一 redact |
| Q-28 | 可访问性：桌面键盘/焦点/ARIA 缺口量化（见第 7 节） | 通用 Modal/Menu/Row/Toast 未实现键盘与焦点管理；MacSheet 模式未回灌 | 键盘用户无法操作行/浮层；弹窗不 trap focus | P2 | `win/ui.tsx:180-186,244-297,350-368`；D-21；计数见 §7.1 | 否（模式已存在未复用） | 通用组件补 ARIA/键盘/focus trap/Esc/aria-live；MacSheet 逻辑上移；Tabs 补方向键 |
| Q-29 | 可访问性：Android v2 零 semantics/Role，45 个非空 contentDescription 对 383 个点击面 | Compose 未用 `semantics`/`Role`；大量 `Modifier.clickable{toast}` 无标签 | TalkBack 用户无法识别演示按钮/行；无焦点顺序 | P2 | WIP `pages/StoragePage.kt:193`、`PrivacyPermissionsPage.kt:69,75`、`PagesA.kt:1381`；`rg semantics`=0；计数见 §7.2 | 否 | 可点击元素补 `contentDescription`/`Role.Button`/`semantics`；加 Compose UI 测试与 a11y 扫描 |
| Q-30 | 技术债：超大文件/上帝对象/超 60 行函数集中（见第 8 节） | 追加式堆叠（`app-service.ts` 1765 行含两类）、页面文件巨型化、WIP Android 单文件 1640 行 | 认知负荷高、合并冲突密集、"拆文件过关"风险 | P2 | `win/service/app-service.ts:1765`；`pages/contacts/contacts-real.tsx:812`；WIP `PagesD.kt:1640`、`PagesA.kt:1568`；§8 | 是（WinBridgeApi 追加绕过类边界） | 按域拆 service/domains；页面 VM/视图分离；拆分后复跑行数/函数闸门确认非拆文件过关 |
| Q-31 | 死代码/死依赖/死 CSS/死文档残留（见第 3 节） | 退役时"保留但无删除计划"；依赖与 CSS 无引用扫描；文档未随删除更新 | 包体/认知成本、失效注释误导、审计误判（L-11） | P3 | `apps/desktop-web/package.json:24-35`（4 零引用依赖）；`win/**/*.css` 24 前缀零字面量；`docs/old-ui-retirement.md:9,133,147`；`commands.rs:63-256` | 是（退役保留无 owner/删除条件） | 给保留模块加 `@deprecated`/保留期与删除 issue；CI 加死依赖/死 CSS 扫描；文档加历史横幅 |
| Q-32 | 测试盲区：跨端契约/竞态/安全/a11y/Android 测试近乎空白（见第 9 节） | 现有测试偏单端静态对账与主链路 E2E；跨端一致性、时序、安全、a11y 无自动化 | 回归集中在跨进程/时序/升级/越权/无障碍类缺陷 | **P1** | `ui/src-tauri/tests/` 19 文件；`server/tests/` 18 文件；桌面 27 测试文件；Android main 0 测试；§9 | 否 | 按 §9 清单补具体测试；跨端契约测试与安全/a11y 门禁 |
| Q-33 | 质量闸门只防"静态漂移"不防"行为真假"：catalog_drift 不执行 handler、check-core-transport 仅静态、Android 无 lint/测试门禁 | 闸门设计为静态名单/基线计数（05 报告详述 gate 聚合器）；缺运行时行为与跨端契约校验 | "登记为 IMPLEMENTED 但运行时 NotImpl"、"静态绿但假成功"可漏网（R-12） | **P1** | `ui/src-tauri/tests/catalog_drift.rs`（静态）；`scripts/check-core-transport.mjs`（静态允许名单）；WIP `app/build.gradle.kts`（无 lint/detekt）；R-12/A-24 | 是（为过静态守卫复制逻辑/登记口径） | catalog_drift 增"IMPL 但 handler 含 NotImpl"扫描；行为测试覆盖假成功（已有 `bridge_no_fake_success.rs` 范式，推广到全部 handler 族）；Android 入库测试+lint |
| Q-34 | 配置/文档口径漂移：01 误判脚本缺失、CI 注释与双 iOS 目录不符、设置页硬编码能力状态表 | 多份真值（代码/文档/CI 注释/UI 状态表）无同源校验 | 审计与维护者被错误口径误导；CI 注释失真 | P3 | `01-desktop-win-ui.md:233,562`（L-11 纠正）；`ci/run-cross-builds.sh:118-119,162,167`；WIP `PagesD.kt:1509-1540` | 是（同一事实多份真值） | 文档结论以脚本/测试为准并加复核日期；CI 注释与目录检查同源；UI 能力状态来自 `core_capabilities` 而非硬编码表 |

### 4.2 补丁债复发路径（五条判定 × "只修这一处，下次从哪冒出来"）

1. **为绕开具体报错在错误层级加分支**：典型 D-08（`conversation-draft.ts` 用 DOM 原生 setter+document 捕获监听补 Composer 缺 props，`win/shell/conversation-draft.ts:23-88`）。**只修这一处**：下次任何"组件缺 props/事件"都会在 shell/DOM 层再打桥（已有 D-09 右键菜单 DOM 下标、D-10 双菜单订阅同构）；**根治**在组件 props/VM 层。R-11（`relations.inc:498-522` 为绕共享 handler 白名单复制 kick）同理：只合并这两条臂，下一个"白名单只登记一个 fn"的共享处理器仍会被复制；**根治**是把共享 fn 登记进 `VETTED_SHARED_HANDLERS`（`catalog_drift.rs:74-84`）并补 `shared_handlers.rs` 行为测试。
2. **同一事实多份真值**：D-12（demo/real 双 JSX，`pages/settings.tsx:150-390`）、Q-12（ACTIONS/Rust 目录/FFI/服务端路由/Android 硬编码状态表 `PagesD.kt:1509-1540`）、C-06（同一 conv.list 服务端响应被 FFI mapper 裁剪、桌面/Android 各自投影）。**只修这一处**：修了桌面字段，Android FFI mapper 与服务端模型仍会漂移（A-14/C-06 已实证）；**根治**是单一契约源 + 四方漂移测试（Q-12）。
3. **双轨实现并存**：D-11（三套传输）、R-05（`win_control` vs `platform.window.*`）、A-22（新旧 Android 同编译）、L-08（双 iOS）。**只修这一处**：把其中一条轨的 bug 修好，另一条轨仍会复制同一 bug（如 `win_control` 绕锁 R-05 与 `platform.inc` 锁策略并存；Android v2 吞错范式复制旧 main 已废弃的 `invokeCmd` 吞错，04 §5.5）；**根治**是明确保留/删除/合并决策并设删除期限。
4. **假数据/假成功**：D-09/D-14（桌面 demo 污染）、A-07/A-18/A-20（Android 假余额/伪 QR/假通话）、R-12（桩登记 IMPLEMENTED）。**只修这一处**：把当前可见的假 toast/假数改成真，下一个未接入能力仍会用"设计稿假数/伪视觉"占位（Android 41 页范式即证据，A-03）；**根治**是统一能力状态契约（未接入=禁用+真实原因，禁止假数据）与"禁止假成功"行为测试推广（Q-07/Q-33）。
5. **为过测试复制逻辑**：R-11（复制 kick 以避开白名单）、Q-33（静态守卫基线只降不升，开发者复制旧模式以维持基线）。**只修这一处**：测试/守卫只覆盖被复制的那一条，新复制的 handler 不在扫描内（`catalog_drift.rs` 不做函数体重复扫描，R-11）；**根治**是守卫增加重复函数体/复制模式扫描，共享逻辑优先复用并登记白名单。

---

## 5. 安全专节

> 索引：两份「13 条」——① **Dependabot 13 条 npm 告警**（GitHub 安全页面口径，2 high/10 moderate/1 low，全部在 `apps/admin/package-lock.json`，状态 `修复中·依赖升级（PR 另出）`）；② **代码级 13 条漏洞**（Q-20…Q-27、S-01、S-04、S-05、S-06、C-11，逐条来源/证据 file:line/影响/修复/回归/状态）；另含 OSV 9 条 Rust 依赖卫生口径差异，见 [`../security/findings-13.md`](../security/findings-13.md)（基线 `b0d1985`，2026-12-11 复核；GitHub 安全页面 / OSV API / 审计 IR 三套口径不可相加）。

### 5.1 Capability 最小权限

- **[已具备]** 桌面 Tauri capabilities 最小授权：`ui/src-tauri/capabilities/default.json:6-10` 仅 `core:default`、`core:event:default`、`notification:default`，**不授** fs/shell/http/opener；描述明确"前端一切业务走 invoke 命令，由 Rust 侧执行"。
- **[仍存在] P0**：Tauri v2 中**自定义 `#[tauri::command]` 不受 capabilities ACL 约束**。`platform.file.read_chunk`（`ui/src-tauri/src/core_bridge/platform.inc:865-890`）对 `path` 直接 `std::fs::File::open(path)`，无规范化、无允许根目录、无句柄令牌；仅锁定态被 lock-policy 拒绝（`contracts/lock-policy.json:46-58`），解锁态 webview 一旦被 XSS/恶意页面注入即可分块（`PLATFORM_BLOB_MAX`，`platform.inc:878`）读取本机用户可读文件（如 `~/.ssh/id_rsa`）。capabilities 层无法覆盖该命令，**必须在 Rust 侧自证安全**（R-04/Q-20）。
- **[仍存在] P2**：`win_control` 是独立 Tauri 命令（`ui/src-tauri/src/lib.rs:175` 注册、`ui/src-tauri/src/win.rs:127-188` 实现），**不经 lock-policy/catalog/错误信封**；`contracts/lock-policy.json:12-15` 只覆盖 `platform.window.*` core action。锁定态前端仍可 invoke `win_control show/restore/resize/pin`（R-05/Q-21）。
- **[已具备]** 锁策略前后端同源：`contracts/lock-policy.json` 经 `scripts/lock-policy/validate.mjs` 校验并 codegen（`ui/src-tauri/build.rs:23-31,93-101`），Rust 总入口 `dispatch.inc:21-34,68-84` 执行 Allow/Deny/Locked 三态；`app.capabilities` 在 lock allow 列表（`lock-policy.json:11`）但实际命令是 `core_capabilities`（独立命令），属无害冗余/潜在漂移（02 §10.5，P3）。
- **[未验证]**：`ui/src-tauri/src/callrtc/` FFI/`unsafe` 与 WebRTC 资源释放未逐行审（02 附录 4）；`unsafe` 全仓 16 处（见 8.4），集中在 `crates/video/src/tools.rs:3`、`crates/features/media/src/processing/ffmpeg.rs:2`、`crates/dpage/src/lib.rs:2`、`crates/container/src/host/profile.rs:2`、`crates/admin/src/http/health.rs:2` 等，需安全复核。

### 5.2 CSP 与双 CSP 交集

- **[仍存在] P2**：`ui/src-tauri/tauri.conf.json:33` CSP 为 `default-src 'self'; img-src 'self' data: blob:; media-src 'self' data: blob:; style-src 'self' 'unsafe-inline'; connect-src ipc: http://ipc.localhost`。**缺显式 `script-src`（回退 `default-src 'self'`，尚可）、`object-src 'none'`、`base-uri 'self'`、`frame-ancestors 'none'`**；`style-src 'unsafe-inline'` 扩大 XSS 面；`:10` `withGlobalTauri: true` 全局暴露 Tauri API（R-20/Q-22）。
- **[已具备]** 双 CSP 交集有静态测试：`apps/desktop-web/src/host-config.test.ts:23-64` 经 `scripts/check-tauri-host.mjs` 断言主窗口 `url="win.html"`、`frontendDist`、`dist/index.html` 仅为跳转页，并对 `connect-src` 排序做等值断言（`host-config.test.ts:27-37`）；`OLD_UI_CONFIG` 断言旧配置文件不存在（`:64`，防复活）。
- **[仍存在] P3**：`apps/desktop-web/public/index.html:11` 仅 meta refresh 到 `/win.html`，**无 meta CSP**；CSP 仅由 Tauri 配置下发，纯 web 预览（`vite dev`）无同等防护（桌面本地工具，风险有限）。
- **[仍存在] P3**：`ci/jobs/desktop/tauri.release.override.json:5` 开 `createUpdaterArtifacts:true`，但 `Cargo.toml` 无 `tauri-plugin-updater` 依赖、`app.update.check` 恒 NOT_IMPLEMENTED（`support_state.inc:1185`），产出无法使用的 updater 工件，与桩能力矛盾（R-20）。

### 5.3 Token / 凭据存放

- **桌面 [已具备]**：系统钥匙串优先、不可用时 AEAD 文件兜底（`ui/src-tauri/src/core_bridge/platform.inc:381-472,543-628`），`data.storage` 如实报 `os_keychain/file/unknown/none`；锁口令 Argon2id+随机盐 PHC 落 `core_kv.lock_passcode_sha`（`storage.inc:45-77`），兼容旧裸 SHA-256（`support_session.inc:108-130`）。
- **Android [仍存在] P1**：Kotlin 侧不存 token（`apps/mobile-android/app/src/main/java/com/wxlike/mobile/data/ServerConfig.kt:21,52-54` 仅存 `base_url/device_id`，SharedPreferences `MODE_PRIVATE`），**无 `androidx.security:security-crypto`**（WIP `app/build.gradle.kts:112-138`）。凭据在 Rust 侧：
  - `CoreHandle::open` 走 `data_dir/secrets.tsv` **明文文件后端**，源码自警"仅适合开发/调试；生产壳应改用 `open_with_secrets` 注入 Android Keystore / iOS Keychain"（`crates/ffi/src/core_handle.rs:598-609`，打开时向 stderr 打明文警告 `:607-610`）；生产内存后端 `open_with_secrets` 在 `:616`。
  - 登录/兑换成功后 `access_token/refresh_token` 写入独立 SQLite `client.db` cache meta（`crates/ffi/src/client/mod.rs:1178-1184`）；`WxlikeClient(baseUrl,dbPath)` 用 `filesDir/wxlike-client.db`（WIP `WxlikeCore.kt:38-39,184-185`）。
  - Android `AppContainer` 同时打开 `WxlikeCore`（必需）与 `CoreGateway`（可选，`di/AppContainer.kt:65-72`），后者走 `CoreGateway.open(baseUrl,dataDir)`（`core/CoreGateway.kt:204-215`），**明文 secrets.tsv 路径在 Android 上可能被打开**（取决于 CoreHandle 默认后端，**[未验证]** 运行时实际后端，需跨域读 `CoreGateway.open` 与 `build_core_handle`）。
  - `AndroidManifest.xml:23` `android:allowBackup="false"` 降低备份泄露面，但不替代加密（A-12/Q-23）。
- **服务端 [已具备]**：Bearer 由 `Authed::bearer_from` 解析、`platform.lookup_token` 只认 sessions 表（`server/src/mount_common.rs:17-21`）；TURN 凭据改为 ≤1 小时 HMAC 短期签发（`server/src/routes/dev.rs:8-24,52-70`），替代历史进程级静态长期凭据（注释 `:8-16`）。

### 5.4 IPC handler panic 面

- **[已具备] 生产代码零 panic**：`ui/src-tauri/src` 非测试代码 `.unwrap()/.expect()/panic!/unreachable!/todo!()` 实测 **0 处**；全量 25 处 `.unwrap()/.expect()` 命中全部位于 `#[cfg(test)]` 内联模块——`lib.rs:212-244`（11）、`app_state/mod.rs:304-350`（7）、`callrtc/turn.rs:193-237`（7）；`core_bridge/tests.inc` 另有 79 处测试 unwrap（不计生产）。锁中毒用 `lock().unwrap_or_else(PoisonError::into_inner)` 恢复（`support_session.inc:161`、`support_persist.inc:78`、`app_state/local_store.rs:24-25`）。
- **服务端 [已具备]**：`server/src` 24 处 unwrap/expect 全在测试模块（`media_mount.rs:430-531` 16、`web_static.rs:129-282` 7、`routes/dev.rs:213` 经核为 HMAC 测试向量）；2 处 `panic!` 在 `web_static.rs:184,202` 测试 helper（`head/get` 断言）。生产 `panic!` 0。
- **[仍存在] P3 残留 panic 面**：`app.state::<CoreState>()`（`platform.inc:385,433,451,707,782,801`）在 Tauri v2 状态缺失时 panic；当前 `CoreState` 在 `lib.rs:82` 无条件 `manage` 故实际安全，未来早期路径需改 `try_state`（02 §4.3/Q-26）。FFI 边界用 `guard(|| ...)` 捕获（`crates/ffi/src/core_handle.rs:607`），Android 侧不直接 panic。
- **[未验证]**：`callrtc/`、`crates/net`、`crates/mq` 的 `unsafe`/FFI 与资源释放未逐行审（02 附录 4）。

### 5.5 日志 PII 与服务端信任边界

- **日志 PII [仍存在] P3**：服务端结构化日志记录 `user_id`/`device_id`（`server/src/routes/dev.rs:66` `tracing::info!(user=%user_id,...)`、`server/src/stack/hub.rs:81-83` `%user_id,%device_id`、`routes/ws.rs:34,49`、`platform_sessions.rs:21`）——属标识符，日志聚合/崩溃上报时应脱敏或分级；桥侧 `eprintln!` 密钥降级错误带 `{e}` 错误链（`platform.inc:399,439,463,596`），可能含底层路径但**未发现密钥值**；桌面 `win/` 生产代码 `console.log/debug/info` **0 处**（`rg` 实测）。
- **[已具备] 未发现 token/密码/请求体明文落日志**：`rg "token|password|phone|mobile|secret|body|authorization" server/src` 命中均为错误对象/鉴权逻辑而非日志输出；`support_http.inc:37-39` 注释明确 token 不入错误消息。
- **服务端信任边界 [已具备] 主路径**：`actor_of` 只从 Bearer + sessions 表取 actor，**不信请求体自报**（`server/src/mount_common.rs:13-21` 注释明示）；`authed_json` 一次拿齐 actor+payload，失败 401/400（`:40-57`）。历史/搜索授权在服务端强制：`GET /api/history/{conv_id}` 要求会话双方或群成员（`server/src/lib.rs:7-11`、`history/authorize_conv`）；媒体上传按 owner 过滤（`media_mount.rs:67-76,381-389`），分片越界/超限/摘要冲突分别 400/413/409（`media_mount.rs:204-262,329-378`）；dev 水龙头双门控（`WXLIKE_DEV_FAUCET=1` + `WXLIKE_ADMIN_TOKEN`，`routes/dev.rs:102-119`），TURN 端点未登录 401、缺 secret 501（`routes/dev.rs:52-64`）。
- **[仍存在] P2 覆盖缺口**：共享 `authed_json` 仅 commerce/discovery/ai 三 mount（`mount_common.rs:1-5` 注释）；calls/content/favorites/search/withdrawal/identity 等 mount 的鉴权未在本次逐 handler 核对（**[未验证]** 全覆盖），需补"handler 禁止从 body/query/path 取 user_id"静态扫描与越权测试（Q-24）。
- **附件路径**：服务端 upload_id 作为 Path 参数交 media 服务，mount 层不直接拼文件路径（`media_mount.rs:204-262,329-378`）；`crates/features/media/src/uploads.rs` 未发现 `Path::join` 字符串拼接（`rg` 零命中，疑为内容寻址存储，**[未验证]** 底层落盘路径消毒）；桌面侧本地文件读取见 Q-20（P0）。

---

## 6. 一致性与竞态专节

### 6.1 三处真值优先级（本地 store / 前端内存 / 服务端）

- **现状：三处真值无统一优先级契约，按端/按域各自为政。**
  1. **服务端为权威**（设计内）：消息幂等键 `(user,conv,key)` 派生 `msg_id=SHA256(key||user||conv)` 前 16 字节（`server/src/history/model.rs:156-165`）；历史/搜索授权在服务端（`server/src/lib.rs:7-11`）。
  2. **Rust 本地 store 为离线缓存/乐观态**：`local_messages`（`ui/src-tauri/src/storage/store.rs:79-95`）、outbox 队列（`crates/client-native/src/store.rs:198` `ON CONFLICT(key) DO UPDATE`）、事件 journal/游标（`support_persist.inc`）。但 `(conv_id,msg_id)` 仅**非唯一索引**（`store.rs:90-95`），append 命中即 `return Ok(())` 首写胜出（`store.rs:493-508`，R-01/R-02）。
  3. **前端内存/页面本地 VM 为第三份真值**：桌面 `DesktopAppService` 五域 store（`app-service.ts:452-1440`）+ `WinBridgeApi` 追加类（`:1617-1765`）+ 页面本地 VM（favorites/moments/discover/search/media，D-02）；Android v2 全部 `remember` 状态、无 ViewModel（A-01），`ChatsPage.kt:75-80` 的 `realItems/realError/refreshKey` 切页即丢。
- **冲突表现**：
  - 字段投影不一致：同一 `conv.list` 服务端响应，FFI `ConversationRow` 仅 6 字段（`crates/ffi/src/types.rs:21-31`）、mapper 裁剪（`crates/ffi/src/client/mappers.rs:105-116`），Android 合成 preview/`time=""`（WIP `ChatsPage.kt:411-432`，A-14），桌面投影更丰富（`app-service.ts:741,891`）。
  - 语义被抹平：`unread=-1`（未知）被 Android `coerceAtLeast(0)` 折叠成 0（WIP `ChatsPage.kt:426`；FFI 注释 `types.rs:26-28` 明确"不能显示 0"，A-13）；桌面侧对 `-1` 的处理**[未验证]**（04 附录 B.3）。
  - 状态维度缺失：桌面消息 store 全局单份 `loading/error`（`app-service.ts:893,911`），按 conv 分桶的数据但状态未分桶，切会话后发请求覆盖先发（D-19）。
- **根治方向（RC-5）**：明确"服务端权威、本地 store 为可重建缓存、前端内存仅为视图状态"三级优先级；本地写以 `(conv,msg_id)` 唯一约束 + `ON CONFLICT DO UPDATE` 权威字段合并；前端状态按聚合 id 分桶并带 generation guard。

### 6.2 离线冲突与歧义失败

- **Outbox 机制 [已具备]**：Android/桌面经 Rust client-native 持久 outbox，入队原子 `INSERT ... ON CONFLICT(key) DO UPDATE`（`crates/client-native/src/store.rs:198`）；桌面 QUIC 连不上不阻断登录、消息进 outbox 由泵补发（`support_session.inc:69-70` 注释）。
- **[仍存在] P1 跨通道双发**：HTTP 发送传输层错误（响应丢失）返回 `Ok(None)`，调用方无条件回退 QUIC（`messaging_http.rs:30-33`、`domains/messaging.inc:747-756`）；两通道 msg_id/幂等键不同，服务端幂等维度 `(user,conv,key)` 不跨通道（`server/src/history/model.rs:156-165`），可重复落库（R-03/Q-16）。
- **[仍存在] P2 权威更新被首写胜出丢弃**：撤回/编辑/seq 修正的服务端权威行在本地 append 命中已存在即跳过（`store.rs:493-508`；`messaging.inc:590-595` 吞错），重启后历史可能回显旧内容（R-02/Q-17）。
- **[仍存在] P2 离线状态对用户不可见**：Android v2 不渲染连接状态条/outbox 面板（旧 `ConnectionStatusBar.kt:31-43`、`OutboxPanel.kt:39-62` 未被 `WxApp` 引用，A-17），ChatPage 仅 toast 汇总 outbox（`PagesA.kt:314-334`）；桌面有事件连接但订阅失败被空 catch（`core-client.ts:118-120`，D-25）。
- **[未验证]**：outbox 泵的退避/重试上限、冲突合并细节在 `crates/client-native` 与 `app_state/hub.rs`，02 附录 2 标注未展开。

### 6.3 登出清理

- **桌面 [部分已具备]**：`DesktopAppService.logout()` 先 try 调 `identity.session.logout`（失败 catch 不阻断本地边界，`app-service.ts:729-739`），再 `beginSessionBoundary("logout")`；桥侧 `bridge_no_fake_success.rs:276-395` 真实验证"登出必须调服务端撤销并回查 401，否则保留本地会话"（`ui/src-tauri/tests/bridge_no_fake_success.rs:276-395`）。**残留**：桥 logout 错误被前端 catch 吞掉（注释称桥侧记录），用户无失败提示；Rust 侧登出已清 `auth_token/account/lock_passcode_sha` kv 与跨账号持久事件水位（`support_session.inc:240-252`，**[部分已具备]**），但**不清 `local_messages`**（R-18），recv/outbox 泵停止时序未证（R-19）。
- **Android [仍存在] P1**：UI 层 `runCatching { repo?.logout() }` 丢弃结果、无论成败 `nav.reset(LOGIN)`（WIP `PagesD.kt:1489-1494`）；`AppContainer.coreState` 保持 `Ready`、`repository` 继续被注入（`WxNav.kt:203-204`、`di/AppContainer.kt:41-54`）；`WxlikeCore._liveState` 残留（`core/WxlikeCore.kt:43-45`）；Kotlin 无内存缓存字段（委托 FFI），但 **Rust `client.logout()` 是否清 `client.db` meta/secrets/outbox 未跨域核实**（04 附录 B.2，Q-18）。
- **跨端契约缺口**：登出应是"先成功注销服务端会话 → 停泵/断连/等在途 → 按账号 scope 清本地消息/凭据/内存 → 再导航"的状态机；当前桌面有边界雏形、Android 完全是导航动作、Rust 清理范围不全（RC-5/RC-7）。

### 6.4 多实例

- **[仍存在] P1**：无单实例插件/依赖（`rg single-instance ui/src-tauri` 与 `ui/src-tauri/Cargo.toml` 均 0 命中）；`local_messages` 去重仅进程内 Mutex 下"先 SELECT 后 INSERT"，`(conv_id,msg_id)` 非唯一索引（`store.rs:79-95,499-508`，R-01）。多开/多进程同库可重复落库；窗口状态文件 `window-state.json` 非原子写（`win.rs:88`，R-07）；快捷键闭包随进程存活、重复注册（`platform.inc:211-227`，R-16）。
- **[已具备] 部分跨进程保护**：发送幂等 `send_dedupe` 有跨进程文件锁（`support_state.inc:690-694`，`tests.inc:369-465` 覆盖）；`WXLIKE_DATA_DIR` 可覆盖用于便携/e2e 隔离（`support_session.inc:24-30`）。但消息 append 与窗口/快捷键无同等保护（Q-19）。

---

## 7. 可访问性专节（量化计数）

> 口径：静态 `rg` 计数，**粗口径**（`onClick` 含 lambda 与测试；`contentDescription` 含 `=null` 装饰性图标）。精确的"可点击元素 × 有无标签"配对需 AST/运行时，**[未验证]**；以下数字用于量化缺口规模与定位代表行。

### 7.1 桌面 Web（`apps/desktop-web/src/win`，生产 ts/tsx）

| 指标 | 计数 | 说明/证据 |
|---|---|---|
| `onClick` 出现 | **299** | `rg -c "onClick" --glob '*.tsx'` |
| `<button>` 元素 | **153** | 原生按钮基数较好 |
| `aria-label` | **119** | 多在图标按钮；与 299 onClick 仍有差距 |
| `role="..."` | **83** | 部分为静态 role |
| `tabIndex` | **10** | 仅 10 处可键盘聚焦的非按钮元素 |
| `onKeyDown` | **12 处 / 11 个文件** | 仅 `conversation-list.tsx`、`macos/context-menu.tsx`、`settings-shared.tsx`、`moments-view.tsx`、`moments-real.tsx`、`favorites-real.tsx`、`contacts-view.tsx`、`contacts-real.tsx`、`members.tsx`、`group-settings.tsx`、`composer.tsx` |
| `aria-live` | **6** | Toast 未统一 `role="status"`（D-21） |
| `aria-modal` | **2** | 通用 Modal 无 `role=dialog/aria-modal`（`win/ui.tsx:244-280`） |
| 同行可点击 `div/article/li/span`（正则粗扫） | **5** | 多行 JSX 被低估；01 D-21 另列 `win/ui.tsx:180-186`（Row）、`win/shell.tsx:170-172`、`pages/overlays.tsx:307-313,475-483`、`favorites-real.tsx:127`、`contacts-real.tsx` 分组标题等 |

- **[仍存在] P2 结构性缺口（D-21/Q-28）**：
  1. 通用 `Row`（`win/ui.tsx:180-186`）、`Modal`（`:244-280` 无 role=dialog/aria-modal/Esc/focus trap）、`Menu`（`:282-297` 无 role=menu/键盘/Esc）、`Toast`（`:350-368` 无 `role=status/aria-live`）未实现键盘与焦点管理。
  2. 可点击 `div/article` 无 `role=button/tabIndex=0/onKeyDown`（代表 `favorites-real.tsx:127`、`contacts-real.tsx` 分组标题约 `:337`、`overlays.tsx:307-313,475-483`）。
  3. 搜索 Tabs 无方向键/`aria-controls`（`pages/discover/search-panel.tsx` role=tablist 处）。
  4. **[已具备] 正面范式**：macOS `MacSheet.tsx:73-113` 已实现 Esc/Tab trap/焦点还原，但未回灌通用组件（D-21）；`macos/context-menu.tsx` 有 onKeyDown（仅 mac 路径）。
- **测试盲区**：桌面 27 个测试文件中**无 a11y 测试**（无 jest-axe/键盘交互断言；01 §7.6 第 6 条为建议）。

### 7.2 Android v2（WIP `ui/v2`，只读树）

| 指标 | 计数 | 说明/证据 |
|---|---|---|
| `onClick`/`clickable` 相关 | **383**（`rg "clickable\|onClick"`）；其中 `Modifier.clickable` **7** 处、`IconButton` **29** 处 | 大量点击面为 `Modifier.clickable { toast(...) }` |
| `contentDescription` | **90** 总命中，其中非空字符串 **45**、`=null` 装饰性 **45** | `rg 'contentDescription = "'`=45 |
| `semantics`/`Role.`/`clearAndSetSemantics` | **0** | 无任何语义/角色标注 |
| 可点击但无标签代表 | `pages/StoragePage.kt:193`、`pages/PrivacyPermissionsPage.kt:69,75`、`pages/PagesA.kt:1381`（均 `Modifier.clickable { toast("演示模式") }`）、`pages/PagesD.kt:415`、`pages/PagesB.kt:446`、`pages/PagesE.kt:772` | 点击面无 `contentDescription`/`Role` |

- **[仍存在] P2（Q-29）**：45 个非空标签相对 383 个点击面覆盖率低，且**零 `semantics/Role`**；29 个 `IconButton` 未逐一配对 `contentDescription`（**[未验证]** 精确缺失数，需 AST）；演示 toast 行（`StoragePage.kt:193` 等）对 TalkBack 不可识别；无 Compose UI 测试/a11y 扫描（A-24）。
- **对照**：main 旧 Android 三屏（`apps/mobile-android/.../ui/`）同样无 a11y 测试（main 模块 0 测试，见第 9 节）。

### 7.3 跨端 a11y 结论

- 两端都"有标签基数但无统一键盘/焦点/语义契约"：桌面缺键盘与 focus trap（组件层），Android 缺 semantics/标签覆盖（Compose 层）；**共同根因是没有跨端可访问性验收标准与 CI 门禁**（RC-8），MacSheet 与 45 个 contentDescription 证明"能做"，但未沉淀为规范。

---

## 8. 技术债量化榜单

> 口径：`find apps crates server ui contracts packages -type f \( -name '*.ts' -o '*.tsx' -o '*.rs' -o '*.kt' \) -not -path '*/target/*' -not -path '*/node_modules/*' -not -path '*/generated/*' | xargs wc -l`；**含测试文件**（标 `[test]`）。WIP Android v2 在另一只读树，单列。函数长度为只读 Python 花括号配对启发式（含测试/JSX 嵌套，**未跑质量闸门**，仅作量级参考）。

### 8.1 最大源文件 Top 20（`9fe3a6d` 树）

| # | 行数 | 文件 | 备注 |
|---|---|---|---|
| 1 | 1765 | `apps/desktop-web/src/win/service/app-service.ts` | 桌面 God Object（五类 store + WinBridgeApi 追加类，D-01/D-24） |
| 2 | 1398 | `crates/features/identity/src/qr_login.rs` | 身份域 QR 登录 |
| 3 | 1397 | `apps/desktop-web/src/shell/adapters/fixture/fixture-core.ts` | `[test]` fixture 适配器（含许可证元数据） |
| 4 | 1325 | `apps/desktop-web/src/lib/core-transport.test.ts` | `[test]` |
| 5 | 1317 | `crates/ffi/src/client/mod.rs` | FFI client（token meta，Q-23） |
| 6 | 1223 | `apps/desktop-web/src/lib/core-transport.ts` | 生产零消费（仅自身测试，P-10/D-23） |
| 7 | 1158 | `crates/platform/src/domain/repo/sessions.rs` | 会话仓储 |
| 8 | 1123 | `server/src/identity_mount.rs` | 服务端身份路由 |
| 9 | 1119 | `crates/features/identity/src/session/mod.rs` | 会话域 |
| 10 | 1118 | `crates/client-core/src/runtime/router.rs` | 客户端运行时路由 |
| 11 | 1096 | `server/tests/commerce_actions.rs` | `[test]` |
| 12 | 1038 | `crates/ffi/src/core_handle.rs` | FFI 句柄（secrets 自警 :598-609） |
| 13 | 1020 | `crates/features/identity/src/login_challenge.rs` | 登录挑战 |
| 14 | 1015 | `ui/src-tauri/tests/win_shell_e2e.rs` | `[test]` |
| 15 | 1006 | `crates/features/identity/src/preferences.rs` | 偏好 |
| 16 | 1001 | `crates/platform/src/storage.rs` | 平台存储 |
| 17 | 998 | `crates/features/identity/src/refresh.rs` | token 刷新 |
| 18 | 995 | `crates/admin/src/read/mod.rs` | 管理读模型 |
| 19 | 989 | `ui/src-tauri/tests/catalog_drift.rs` | `[test]` 静态漂移守卫 |
| 20 | 979 | `crates/rtc/src/token/livekit/mod.rs` | RTC token |

紧随其后：`crates/admin/src/auth.rs` 962、`crates/net/src/offline.rs` 939、`ui/src-tauri/tests/bridge_no_fake_success.rs` 931 `[test]`、`crates/platform/src/domain/repo/friend.rs` 917、`apps/mobile-android/app/src/main/java/com/wxlike/mobile/MainActivity.kt` 907（main 旧 Android 单 Activity 承载全部旧屏，A-22）。

### 8.2 规模聚合

- **>800 行文件：37 个**；**>600 行：103 个**（同一 find 口径）。
- **超 60 行函数（启发式）：317 个**（含测试）；生产代码代表 Top：`contacts-real.tsx:450 RealContactsDetail` 363 行、`pages/chat/messages.tsx:218 RealMessageList` 363、`pages/login/use-qr-login.ts:40 useQrLogin` 256、`pages/chat/members.tsx:136 RealMembersPanel` 254、`pages/miniapps.tsx:124 MiniAppsReal` 232、`pages/moments/moments-real.tsx:182 MomentsCoverReal` 217、`contacts-real.tsx:217 RealContactsListBody` 213、`pages/chat.tsx:43 ChatContent` 191、`pages/favorites/favorites-real.tsx:176 FavoriteDetailModal` 184。
- **WIP Android v2（只读树，未跟踪）Top**：`pages/PagesD.kt` **1640**、`pages/PagesA.kt` **1568**、`components/WxIcons.kt` 1195、`components/WxComponents.kt` 1008、`pages/PagesE.kt` 803、`pages/PagesB.kt` 707、`pages/PagesC.kt` 639、`components/WxButtons.kt` 627、`pages/PagesF.kt` 593（04 §2.6 已列）。
- **`any` 类型**：桌面 `apps/desktop-web/src` 全量 `\bany\b` = **0**（代码以 `unknown`/契约类型为主，正面；`rg ": any|as any|<any>"` 亦 0）。
- **`unsafe`（Rust）**：`crates`+`ui/src-tauri/src`+`server/src` 共 **16 处**，Top 文件 `crates/video/src/tools.rs:3`、`crates/features/media/src/processing/ffmpeg.rs:2`、`crates/dpage/src/lib.rs:2`、`crates/container/src/host/profile.rs:2`、`crates/admin/src/http/health.rs:2`（其余分散；需安全复核，Q-26/5.1）。
- **死导出/死模块**：`apps/desktop-web/src/shell/models.ts`（仅 fixture 测试适配器引用，P-09）、`apps/desktop-web/src/lib/` 约 1,886 行生产零消费（P-10）、`ui/src-tauri/src/commands.rs:63-256` 约 20 个未注册命令（P-11/R-21）、Android v2 `WxStateBanner`/`WxStubPage` 零调用（P-08/A-25）。
- **重复块（跨端/跨文件）**：Rust `relations.inc` kick/remove 复制（R-11，`relations.inc:322-364` vs `:498-522`）；桌面 demo/real 双 JSX（D-12，`settings.tsx:150-390` 与 `settings-real.tsx`）；三套传输（D-11）；Android v2 44 页重复 `WxScaffold`/`WxTopBar`/`toast` 范式（04 §2.6）；服务端各 mount 重复 `authed_json` 前置（`mount_common.rs:40-57` 已抽公共，正面，但仅 3 mount 使用，Q-24）。
- **注释/文档债**：`docs/old-ui-retirement.md` 失效指针（L-09）、`ci/run-cross-builds.sh:118-119,162` 陈旧注释（L-08）、`01` 报告 D-23 路径误判（L-11）。

### 8.3 债务结构判断

- 债务集中在**追加式 God Object 与双轨页面**（桌面 `app-service.ts`/`settings.tsx`、Android `PagesA/D/E`），与 RC-4（双轨演进）、RC-1（无统一状态模型）直接相关；**单纯拆文件不能根治**（01 D-26 已指出"拆文件过关"风险，质量闸门 `scripts/quality-gate.py` 有 >60 行函数 0 容忍，但本次未运行，**[未验证]** 闸门当前是否全绿）。
- 测试文件占 Top20 中 5 席（fixture-core、core-transport.test、commerce_actions、win_shell_e2e、catalog_drift），说明**测试资产集中在静态/主链路**，与第 9 节盲区一致。

---

## 9. 测试盲区清单（具体到文件与行为）

> 现有资产：桌面 27 个测试文件（`find apps/desktop-web/src -name '*.test.*'`，其中 `win/` 20 个）；Rust 桥 `ui/src-tauri/tests/` 19 个集成测试 + `core_bridge/tests.inc`（79 处测试 unwrap）；服务端 `server/tests/` 18 个；Android main 模块 **0 个测试**（`find apps/mobile-android/app/src -path '*test*' -name '*.kt'`=0），WIP v2 仅 `ChatsPageStateTest.kt` 等 8 个未跟踪测试（04 §8.2）。以下为**关键路径 × 有无测试 × 缺哪个具体测试**。

### 9.1 跨端契约与一致性（最高优先）

| 盲区 | 现有测试 | 缺失的具体测试（文件/行为） |
|---|---|---|
| 前端 ACTIONS ↔ Rust dispatch 臂漂移 | `ui/src-tauri/tests/catalog_drift.rs`（Rust 侧静态名单/基线，`catalog_drift.rs:1-120`）；`apps/desktop-web/src/lib/core-transport.test.ts:957-962`（脚本静态） | **前端 `ActionId` 字面量 vs `dispatch.inc` 实际臂**的运行时/静态双向测试：枚举 `core-contract.ts` ACTIONS 与 `dispatch.inc` 臂，断言每个前端 action 有臂且无 `NotImpl` 分支；当前 `ActionId=string`（`core-contract.ts:10`）使拼错无编译错误（Q-12） |
| Rust 能力回执 ↔ 真实 handler 行为 | `bridge_no_fake_success.rs`（仅 login/logout/switch/media upload/qr cancel 4 族，`:150-848`） | 对 `core_capabilities` 登记的 428 条逐族做"IMPL 但 handler 返回 NOT_IMPLEMENTED"扫描/行为测试（R-12）；覆盖 `relations.group.qr.get`、`app.update.check`、G08 broker 等已知桩（`support_state.inc:1180-1185`） |
| FFI 类型 ↔ 服务端响应字段 | 无（`crates/ffi` 无跨端契约测试） | `conv.list`/`message.history` 服务端 JSON → `ConversationRow`/`MessageRow` mapper 快照测试，锁定 `unread=-1`、`last_message` 缺失、`time` 字段（`crates/ffi/src/types.rs:21-31`、`mappers.rs:105-116`；A-13/A-14） |
| 跨通道幂等（HTTP/QUIC） | `server/tests/send_quote_of.rs`、`ws_gateway.rs`（单通道） | 同一 `idempotency_key` 经 HTTP 与 QUIC 各发一次，断言服务端只落一条（R-03/Q-16）；歧义失败（HTTP 响应丢失）后客户端回退 QUIC 的去重行为测试 |
| 三处真值合并 | 无 | `local_messages` 唯一约束迁移 + 并发 append 测试：同 `(conv,msg_id)` 不同 seq/recall 字段，断言 `ON CONFLICT DO UPDATE` 权威字段合并（R-02/Q-15/Q-17）；多进程同库 append（R-01/Q-19） |
| 登出跨端清理 | `bridge_no_fake_success.rs:276-395`（服务端撤销+401 回查，桌面桥侧） | 桌面 `app-service.logout` 失败分支（桥 logout reject 时是否仍清本地边界）；Rust 登出后 `local_messages`/outbox/泵状态（R-18/R-19）；Android `PagesD.kt:1489-1494` 失败时不得 `nav.reset` 的 Compose 测试（A-10/Q-18） |

### 9.2 桌面 Web（`apps/desktop-web/src/win`）

| 盲区 | 缺失的具体测试（行为） |
|---|---|
| 启动/恢复竞态 | `main.tsx:51-54` 与 `real-login.tsx:257-264` 双 `restore()` 并发：断言只发一次 `session.restore`、后到结果不覆盖（D-06/Q-13） |
| Tab 切换重挂 | `main.tsx:184-210` 切 Top Tab 卸载/重挂：断言列表不重复请求、滚动/草稿保留（D-07/D-08） |
| 消息 store 分桶状态 | `app-service.ts:893,911` 全局 loading/error：切会话时旧 conv 请求不得覆盖新 conv 状态（D-19/Q-15）；generation guard 取消 |
| 订阅生命周期 | `main.tsx:115-135` + `macos/integration.tsx:91-95` 双 `mac:menu` 订阅：断言菜单动作只触发一次（D-10/Q-14）；`platform.ts:88-91` 订阅失败返回空解绑时 UI 有降级（D-25） |
| 错误渲染/重试 | `settings-real.tsx:510-541` 自启失败、`conversation-list.tsx:350-353` 错误码直显：断言 Failed 态+重试按钮+用户文案（D-20/Q-02）；`contacts-real.tsx:471` 静默 refresh 失败可观测 |
| 安全：IPC 路径/锁 | `platform.inc` 侧测试在 Rust（见 9.3）；桌面侧补 `win_control` 锁定态拒绝（R-05/Q-21）与 CSP 静态交集已有 `host-config.test.ts`（[已具备]），但缺运行时 CSP 违规上报断言 |
| 可访问性 | 无 jest-axe/键盘测试：`win/ui.tsx:180-186,244-297,350-368` Row/Modal/Menu/Toast 的 Esc/focus trap/role/aria-live（D-21/Q-28）；`favorites-real.tsx:127`、`overlays.tsx:307-313` 可点击 div 键盘可达 |
| 假成功回归 | 群成员 add（`members.tsx:176-196`，[已修复]）与 `storage.cache.clear`（[已修复]）应有"成功回执=真实副作用"测试，防止回退为假 toast/假删（01 §8.11）；mac 右键菜单（`context-menu.tsx:79-132`）接真实 action 后的端到端断言（D-09） |
| 多实例/窗口状态 | `win.rs:88` 窗口状态原子写、`platform.inc:211-227` 快捷键重复注册幂等（R-07/R-16/Q-14/Q-19） |

### 9.3 Rust/Tauri 桥（`ui/src-tauri`）

| 盲区 | 缺失的具体测试（行为） |
|---|---|
| 自定义 IPC 沙箱 | `platform.file.read_chunk`（`platform.inc:865-890`）：越权路径（`../`、绝对路径、符号链接、未授权根）必须拒绝；错误分类不得为 NotImpl（R-04/Q-20）；`platform.file.save` 路径与对话框句柄 |
| `win_control` 锁旁路 | `win.rs:127-188` 在 locked 态调用应被拒并返回统一错误信封（R-05/Q-21） |
| 登出泵竞态 | `support_session.inc:224-260` 登出时 recv/outbox 泵停止/在途回写：断言无 token 残留写、无僵尸泵（R-19/Q-18） |
| 消息落库失败 | `messaging.inc:590-595` append 错误不得被 `let _ =` 吞成成功回执（R-02/S-10）；落库失败时发送回执应失败或标记 pending |
| 事件去重/孤儿事件 | `messaging.inc:815-822` 自发消息重复 `message.created` 去重（R-24）；`callrtc/event_loop.rs:180,229,265` `call://rtc` 无订阅方时的行为（R-15） |
| 快捷键生命周期 | `platform.inc:211-227` 重复注册同一 accelerator 的替换/报错；登出后快捷键清理（R-16） |
| 备份原子性/迁移 | `support_persist.inc` 备份写临时文件+rename、损坏 DB 隔离（02 §8 第 7 条）；`support_state.inc:690-694` 跨进程 send_dedupe 锁已有测试（[已具备]），补崩溃恢复 |
| 能力/桩行为 | 全部 `STUBBED` action 被调用时返回稳定 NotImpl 且不产生副作用（`bridge_no_fake_success.rs` 范式推广，Q-07/Q-33） |

### 9.4 服务端（`server/src`，现有 18 个集成测试）

| 盲区 | 缺失的具体测试（行为） |
|---|---|
| 越权/信任边界全覆盖 | 逐 mount（calls/content/favorites/search/withdrawal/identity 等）补"body/query 自报 user_id 被忽略、仅 session actor 生效"负向测试（Q-24）；`media_mount.rs:67-76,381-389` 非 owner 访问/上传 403（现有 `media_mount.rs` 测试偏上传流程，补越权） |
| 附件路径穿越 | `upload_id`/对象键含 `../`、绝对路径、超长、空字节的拒绝测试（`media_mount.rs:204-262,329-378`；底层 media crate 路径消毒 **[未验证]**，Q-25） |
| 幂等跨通道 | 见 9.1（HTTP/QUIC 同 key）；`history/model.rs:156-165` 键派生碰撞/大小写/规范化 |
| dev 水龙头门控 | `routes/dev.rs:102-119`：缺 `WXLIKE_DEV_FAUCET`、缺/错 admin token、生产 profile 下均不可用（现有 `ops_gating.rs`/`secret_enforcement.rs` 可复用，补 faucet 专项） |
| TURN 凭据 | `routes/dev.rs:8-24,52-70` 过期/篡改/跨用户凭据拒绝（现有 `turn_credentials.rs` 覆盖签发，补鉴权消费侧） |
| WS 多实例/治理断开 | `routes/ws.rs:34,49` 鉴权失败不泄露内部错误；`stack/hub.rs:81-83` 设备被治理断开后重连行为 |
| 优雅停机 | 现有 `graceful_shutdown.rs`（[已具备]）；补在途媒体分片/上传中断的可恢复性（`media_mount.rs` 分片状态机） |

### 9.5 Android（main 0 测试；WIP v2 8 个未跟踪测试）

| 盲区 | 缺失的具体测试（行为） |
|---|---|
| 状态机推广 | 41 个无三态页面（A-03）：以 `ChatsPageStateTest.kt`（`ChatsPage.kt:213-250`）为模板，补 ChatPage `historyError` 渲染/重试（`PagesA.kt:126,160`，Q-04）、ChatsPage 后台刷新失败（`ChatsPage.kt:151-155,240-250`） |
| 登出/401/刷新 | `PagesD.kt:1489-1494` 登出失败不得导航；token 过期 refresh 失败的登录跳转（A-10/Q-18）；`WxlikeCore` 401 回调（`core/WxlikeCore.kt`） |
| 假数据回归 | 伪 QR 可扫描性（`PagesD.kt:563-586`，A-18）、假余额/假通话（`PagesE.kt:458,682-725`）在真实 repo 下不得出现（Q-09） |
| 竞态/生命周期 | `ChatsPage.kt:82-90` 切页重建重发、`PagesA.kt:140` 历史请求与切换会话的 generation 取消（A-15/Q-13）；`AppContainer.close()` 无调用方（A-27） |
| 可访问性 | Compose UI 测试：`StoragePage.kt:193`、`PrivacyPermissionsPage.kt:69,75`、`PagesA.kt:1381` 等可点击元素有 `contentDescription`/`Role`（Q-29） |
| 安全 | `secrets.tsv` 明文后端在 Android 运行时是否被选中（`core_handle.rs:598-609`/`CoreGateway.open`，Q-23）；`allowBackup=false` 与 Keystore 封装（A-12） |
| 构建/门禁 | WIP v2 未接入 CI（`app/build.gradle.kts` 无 lint/detekt/test 任务门禁，A-24/Q-33）；main 旧模块 0 测试 |

### 9.6 测试盲区总判断

- **最大盲区是"跨端行为契约"与"时序/安全/无障碍"三类**：现有测试以单端静态对账（catalog_drift/check-core-transport）和主链路 E2E（win_shell_e2e、bridge_no_fake_success、server 18 件）为主，**没有任何测试横跨桌面↔Rust↔FFI↔服务端的同一契约**，也没有竞态、越权、a11y、登出清理的自动化（Q-32）。
- `bridge_no_fake_success.rs`（17 个 `#[tokio::test]`，`:150-848`）证明"禁止假成功"可被写成**真实 HTTP 行为测试**，但只覆盖 4 个 handler 族，未泛化为全 handler 扫描（Q-33）。

---

## 10. 根因聚类（主控目标架构骨架，最重要章节）

> 8 个根因覆盖本报告 Q-01…Q-34 与 01/02/04 域内 D/R/A 编号。每个根因给出：挂载问题数（Q 编号 + 域内编号）、影响端数、典型证据、目标架构骨架建议。**判断：当前 34 条横切问题中绝大多数是这 8 个根因的症状；按根因治理可一次消除多端重复 bug，按症状逐页修补会持续复发（见 4.2 复发路径）。**

### RC-1 缺统一异步状态模型（三态 / 错误 / 重试 / 空态）

- **挂载**：Q-01、Q-02、Q-03、Q-04、Q-07、Q-28、Q-29（7 条 Q）；域内 D-20/D-27/D-28、A-03/A-04/A-21/A-25、R-12、F-01…F-15、P-01…P-08。
- **影响端**：**4 端**（桌面 ≥14 视图、Android 41/44 页、Rust 以 51 处 NOT_IMPLEMENTED/桩登记表现、服务端以诚实 501 作对照）。
- **证据**：桌面无统一 `AsyncState`（`win/ui.tsx:299-308` 仅 EmptyState）；Android 仅 `ChatsPage.kt:213-250` 完整；Rust `support_state.inc:717,944-945` 桩当能力；服务端 `calls_mount.rs:35-50` 诚实 501。
- **目标架构骨架**：
  1. 跨端定义同一状态语义 `Idle|Loading|Ready<T>|Empty|Failed<E>|Refreshing` + `retry()` + 空态动作 + 错误码→用户文案映射（契约放 `contracts/`，四端生成/共享）。
  2. 桌面 `AsyncView/ErrorBoundary/useAsyncResource`（替代各页手写 loading/error）；Android `UiState<T>` + ViewModel（替代 `remember` 散态）；Rust 能力回执按"handler 真实实现 + 行为测试"生成，未实现即 `Unavailable` 而非 `IMPLEMENTED`。
  3. 验收：新页面必须用统一组件；静态扫描禁止页面内裸 `catch` 不落状态（Q-05）。

### RC-2 错误模型三层各自为政（前端 ServiceError / Android CoreFailure / Rust BridgeError+From<String> / 服务端稳定字符串）

- **挂载**：Q-05、Q-06、Q-18、Q-24、Q-26、Q-27（6 条 Q）；D-11/D-20/D-25、A-04/A-10/A-11、R-13/R-14/R-22、S-01…S-13。
- **影响端**：**4 端**。
- **证据**：Rust `BridgeError` 靠 `From<String>` 与启发式分类（`support_state.inc:42-72`、`support_params.inc:65-116`）；桌面传输层吞成 `null/false`（`platform.ts:80-82`、`bridge.ts:16-18,41-43`）；Android `runCatching` 无 `onFailure`（`PagesA.kt:145-154`、`PagesD.kt:1491`）；服务端 `mount_common.rs:31-37` 已统一标签（正面范式）。
- **目标架构骨架**：
  1. 统一错误码枚举（线格式已有雏形：`contracts/common/envelope.schema.json` 事件信封、`crates/types/src/error.rs:451,472,665-669` 的 wire code 映射；需四端同源）+ 稳定 `{code,message,retriable,details?}` 信封；Rust 禁止 `From<String>` 兜底分类，改显式 `BridgeError` 变体。
  2. 错误处理纪律：catch 必须三选一——落 UI 错误态、落结构化日志（redact）、显式降级注释；禁止空 catch/吞成 null 表示失败。
  3. 日志分级与 PII redact（Q-27）；IPC panic 面改 `try_state`（Q-26）。

### RC-3 能力 / 契约矩阵靠人工维护，无单一事实源与行为校验

- **挂载**：Q-07、Q-12、Q-33、Q-34（4 条 Q）；D-03/D-04/D-05、R-12/R-21、C-01…C-12、A-14/A-22、F-10、P-12。
- **影响端**：**4 端 + CI**（桌面 ACTIONS、Rust dispatch/registry、FFI types/mappers、服务端 routes、Android 硬编码状态表）。
- **证据**：`ActionId=string`（`core-contract.ts:10`）闸门失效；`IMPLEMENTED_ACTIONS` 428 条名实不符（`support_state.inc:717,944-945`）；FFI 字段裁剪（`types.rs:21-31`、`mappers.rs:105-116`）；Android `PagesD.kt:1509-1540` 再维护一份 REAL/PARTIAL/DEMO 计数。
- **关键事实（避免误判）**：`contracts/` 并非空壳——`contracts/common/envelope.schema.json`（事件信封 v1，含 seq/msg_id/Unknown 收敛规则）、`contracts/common/contract-versions.json`、8 个域 `contract.json` + 4 个 `actions.yaml` 存在，且被 `tools/contract-versions/check_versions.py`、`tools/entry-ledger/validate_ledger.py`、`packages/mini-sdk/scripts/generate.mjs` 与 `integration-requests/` 消费；但 `ui/src-tauri/tests/catalog_drift.rs` **不引用 `contracts/`**（`rg contracts` 0 命中），桌面 `core-contract.ts` ACTIONS 与 Rust `dispatch.inc`/FFI 也不由其生成。即**契约文档/SDK 生成与客户端运行时注册表是两套真值**，这正是 RC-3 的核心：不是"没有契约"，而是"契约没有成为运行时单一源"。
- **目标架构骨架**：
  1. 单一契约源（action 名、参数 schema、错误码、能力状态、字段投影）→ 生成桌面 TS 类型、Rust 臂注册表、FFI 类型、服务端路由清单、Android 模型。
  2. 四方漂移测试（前端字面量 ↔ Rust 臂 ↔ FFI ↔ server 路由）+ "IMPL 但 handler 含 NotImpl"行为扫描（升级 `catalog_drift.rs`）。
  3. 能力状态由 `core_capabilities` 运行时回执驱动 UI，禁止 UI 硬编码能力矩阵（删 `PagesD.kt:1509-1540` 静态表）。

### RC-4 双轨 / 追加式演进无收敛（demo/real、三套传输、双命令面、新旧 Android、双 iOS、死模块保留）

- **挂载**：Q-08、Q-09、Q-10、Q-11、Q-30、Q-31（6 条 Q）；D-01/D-02/D-09/D-11/D-12/D-14/D-17/D-23/D-24、R-05/R-10/R-11/R-21、A-22/A-25、L-01…L-08、P-08…P-11。
- **影响端**：**4 端**（桌面最密集，Android/Rust/移动端目录均有）。
- **证据**：桌面 demo/real 双 JSX（`settings.tsx:150-390`）、三套传输（`platform.ts`/`bridge.ts`/`tauri-core.ts`）、9 文件裸 client（矩阵 1.1⑧）；Rust `win_control` 旁路（`win.rs:127-188`）+ kick/remove 复制（`relations.inc:322-364,498-522`）；Android 新旧 UI 同编译（WIP `MainActivity.kt:11,25-30`）；`apps/mobile/ios` 与 `apps/mobile-ios` 双轨（L-08）。
- **目标架构骨架**：
  1. 每个双轨点必须有"保留/合并/删除"决策、owner 与删除期限；迁移期用 feature flag 而非双份 JSX/双命令面长期并存。
  2. 统一出口：页面只依赖 VM hook/单一 transport；裸 `getWinCoreClient()` 收敛进 `service/`；`win_control` 并入 `platform.window.*` 同款锁/信封。
  3. 死代码/死依赖/死 CSS/未注册命令纳入 CI 引用扫描与保留期台账（Q-31）；Android 迁移完成后删旧 `ui/` 或拆 module；iOS 单轨。

### RC-5 真值源 / 幂等 / 一致性无跨层契约（三处真值、离线冲突、登出、多实例）

- **挂载**：Q-15、Q-16、Q-17、Q-18、Q-19（5 条 Q）；D-19、R-01/R-02/R-03/R-18/R-19、A-10/A-13/A-14/A-17、S-10/S-12、F-08。
- **影响端**：**4 端**（桌面 store/内存、Rust 本地库/outbox/泵、服务端幂等/会话、Android 内存/FFI）。
- **证据**：`local_messages` 非唯一索引+首写胜出（`store.rs:79-95,493-508`）；HTTP→QUIC 歧义回退可双发（`messaging_http.rs:30-33`、`messaging.inc:747-756`）；登出清理范围不一致（`app-service.ts:729-739` vs `support_session.inc:224-260` vs `PagesD.kt:1489-1494`）；无单实例锁（Q-19）。
- **目标架构骨架**：
  1. 明确三级真值优先级：服务端权威 → 本地 store（可重建缓存，唯一约束+权威字段合并）→ 前端内存（仅视图态，按聚合 id 分桶+generation guard）。
  2. 统一幂等键跨 HTTP/QUIC/WS 通道；歧义失败先查去重再回退；outbox 泵有退避/上限/可观测。
  3. 统一登出状态机（注销→停泵断连→按账号 scope 清库清内存→导航），跨端集成测试；多实例单实例锁或跨进程唯一约束。

### RC-6 安全边界靠单点自觉（IPC 沙箱、锁旁路、CSP、凭据、信任边界、附件、日志）

- **挂载**：Q-20、Q-21、Q-22、Q-23、Q-24、Q-25、Q-27（7 条 Q）；R-04/R-05/R-20、A-12、5.1–5.5。
- **影响端**：**4 端**（桌面 webview、Rust IPC、服务端、Android 凭据）。
- **证据**：`platform.file.read_chunk` 裸路径（`platform.inc:865-890`）；`win_control` 绕锁（`win.rs:127-188`）；CSP 缺项+`withGlobalTauri`（`tauri.conf.json:10,33`）；Android `secrets.tsv` 明文自警（`core_handle.rs:598-609`）；服务端 actor 主路径正确但覆盖未逐核（`mount_common.rs:13-21`）。
- **目标架构骨架**：
  1. 自定义 IPC 命令在 Rust 侧统一鉴权中间件（capabilities 管不到自定义命令）：路径白名单/句柄令牌、锁策略、统一错误信封、panic 兜底。
  2. CSP 补全 + 评估关闭 `withGlobalTauri`；凭据统一走系统钥匙串/Keystore/Keychain，废弃明文 `secrets.tsv` 生产路径。
  3. 服务端所有 mount 强制 `actor_of/authed_json`，静态扫描禁止 body/query 自报 user_id；附件路径穿越与越权测试；日志 redact 分级。

### RC-7 生命周期 / 竞态无统一编排（请求取消、订阅、监听、泵、快捷键、窗口）

- **挂载**：Q-13、Q-14、Q-18、Q-19（4 条 Q）；D-06/D-07/D-08/D-10/D-15/D-19/D-25、R-06/R-07/R-15/R-16/R-19/R-24、A-15/A-27、S-02。
- **影响端**：**4 端**（桌面 effect/监听、Android 协程/容器、Rust 泵/快捷键/事件、服务端 WS/Hub）。
- **证据**：桌面 `AbortController` 仅 2 处、81 useEffect vs 50 清理；`mac:menu` 双订阅（`main.tsx:115-135`+`integration.tsx:91-95`）；快捷键重复注册（`platform.inc:211-227`）；自发消息重复事件（`messaging.inc:815-822`）；`call://rtc` 孤儿事件（`event_loop.rs:180,229,265`）；Android `AppContainer.close()` 无调用方（A-27）。
- **目标架构骨架**：
  1. 前端统一 `useAsyncResource`（AbortController/generation/cleanup）与单一事件订阅 controller（幂等注册、自动解绑、失败可见）。
  2. Rust 侧事件总线去重（`(type,agg,msg_id)`）、快捷键按 accelerator 幂等替换、窗口状态原子写、登出停泵有 join/超时。
  3. Android 用 ViewModel + 结构化并发 + `onCleared` 关闭 Core；容器生命周期绑定 Application/Activity。

### RC-8 质量闸门只防静态漂移，不防行为真假；缺跨端契约、竞态、安全、a11y 门禁

- **挂载**：Q-28、Q-29、Q-31、Q-32、Q-33（5 条 Q）；D-21/D-23/D-26、R-12/R-21、A-24、05 报告 gate 聚合器。
- **影响端**：**4 端 + CI**。
- **证据**：`catalog_drift.rs` 只做名单/基线静态对账（`catalog_drift.rs:1-120`）；`check-core-transport.mjs` 静态允许名单（`scripts/check-core-transport.mjs`，经 `core-transport.test.ts:957-962` 执行）；Android main 0 测试、WIP v2 未接 CI；无 a11y/越权/竞态/跨通道幂等测试（第 9 节）；`bridge_no_fake_success.rs` 证明行为测试可行但未推广。
- **目标架构骨架**：
  1. 闸门分层：静态契约漂移（已有）+ 运行时行为契约（假成功/桩副作用/错误信封）+ 跨端契约快照 + 安全负向测试 + a11y 扫描 + 竞态/幂等测试。
  2. 测试资产向"关键路径 × 跨端"倾斜（第 9 节清单）；Android 入库测试与 lint/detekt；死代码/死依赖/死 CSS 引用扫描；文档口径与脚本同源校验（L-11 勘误机制）。
  3. 补丁债评审：命中 4.2 五条之一的 PR 必须回答"只修这一处下次从哪冒出来"，并在根因层补测试/契约。

### 10.1 根因—问题—端覆盖汇总

| 根因 | 挂载 Q 数 | 影响端数 | 主要症状域 |
|---|---|---|---|
| RC-1 统一异步状态模型缺失 | 7 | 4 | 三态/假数据/错误不可见 |
| RC-2 错误模型三层各自为政 | 6 | 4 | 吞错/错误码漂移/日志 |
| RC-3 契约矩阵人工维护 | 4 | 4+CI | 幽灵 action/桩广告/字段漂移 |
| RC-4 双轨追加式演进无收敛 | 6 | 4 | 双 JSX/三传输/双命令面/双 Android/双 iOS |
| RC-5 真值/幂等/一致性无契约 | 5 | 4 | 重复落库/双发/登出/多实例 |
| RC-6 安全边界靠单点自觉 | 7 | 4 | IPC 沙箱/凭据/CSP/越权/附件 |
| RC-7 生命周期竞态无编排 | 4 | 4 | 重复请求/监听/泵/快捷键 |
| RC-8 闸门防静态不防行为 | 5 | 4+CI | 假成功漏网/测试盲区/a11y |

> 注：Q 编号可同时挂多个 RC（如 Q-18 登出同时属 RC-5/RC-7）；上表按主根因计一次。**8 个根因合计覆盖全部 34 条 Q 与 01/02/04 域内绝大多数 D/R/A 条目。** 主控做目标架构时，建议按 RC-3（契约单一源）→ RC-1/RC-2（状态与错误模型）→ RC-5（一致性/登出/幂等）→ RC-6（安全）→ RC-7（生命周期）→ RC-4（收敛双轨）→ RC-8（门禁）的依赖顺序推进：契约与模型是其余治理的地基，双轨收敛（RC-4）与门禁（RC-8）可并行。

---

## 11. 跨域接口事实（只读核实，供主控架构对齐）

1. **桌面 ↔ Rust 桥**：前端经 `invoke("core_dispatch",{action,payload})` 走单一自定义命令（`apps/desktop-web/src/win/service/tauri-core.ts`、`ui/src-tauri/src/lib.rs:175` 注册），另有 3 个 Tauri 命令 `core_handle`/`win_control`/`mac_menu`（`lib.rs:169-186`）；返回信封 `{ok:boolean,code?:string,message?:string,data?:unknown}`（`dispatch.inc:21-34`）；action 名在前端为 `ActionId=string`（`core-contract.ts:10`），Rust 侧 `dispatch.inc` 大 match + `support_state.inc` 注册表（428 条）；锁策略 `contracts/lock-policy.json` 经 `build.rs:23-31` codegen，`dispatch.inc:21-34,68-84` 执行。
2. **Rust ↔ Android（WIP v2）**：UI 主通道为 UniFFI 生成的 `WxlikeClient`（`crates/ffi`，WIP `core/WxlikeCore.kt:38-45,184-185`），另有通用 `CoreGateway` action 通道（`core/CoreGateway.kt:43-44,204-215`）但 UI 基本闲置（仅 `data/CoreRepository.kt:116` 诊断）；FFI 行模型为裁剪 DTO（`crates/ffi/src/types.rs:21-31`、`mappers.rs:105-116`）；凭据后端 `CoreHandle::open` 默认 `secrets.tsv` 明文（`core_handle.rs:598-609`），生产应走 `open_with_secrets`（`:616`）。
3. **Rust ↔ 服务端**：HTTP（`crates/net`/`messaging_http.rs`）+ QUIC（`messaging.inc:747-756` 歧义回退）+ WebSocket（`server/src/routes/ws.rs`）；服务端 Bearer session 鉴权（`mount_common.rs:17-21`），消息幂等键 `SHA256(key||user||conv)`（`server/src/history/model.rs:156-165`）；媒体分片上传/断点续传（`server/src/media_mount.rs:204-262,329-378`），TURN 短期 HMAC 凭据（`routes/dev.rs:8-24,52-70`）。
4. **服务端 ↔ 桌面/Android**：REST 统一错误标签 `{error:{code,message}}`（`mount_common.rs:31-37`）；缺能力诚实 501（`calls_mount.rs:35-50` 等）；历史/搜索服务端成员授权（`server/src/lib.rs:7-11`）；WS 事件经 `stack/hub.rs` 广播，设备治理断开（`hub.rs:81-83`）。
5. **数据目录与存储**：`WXLIKE_DATA_DIR` 可覆盖（`support_session.inc:24-30`）；Rust 侧 `local_messages`/outbox/事件 journal/`window-state.json`/`secrets.tsv`/`core_kv`（`storage/store.rs:79-95`、`support_persist.inc`、`win.rs:88`、`core_handle.rs:598-609`）；Android 侧 `filesDir/wxlike-client.db`（WIP `WxlikeCore.kt:38-39`）+ SharedPreferences `base_url/device_id`（`ServerConfig.kt:21,52-54`）。
6. **事件总线**：桌面 `onHostEvent`/`core.subscribe`（`platform.ts:88-91`、`core-client.ts:110-125`）；Rust `core://event` emit（`messaging.inc:815-822`）与孤儿 `call://rtc`（`callrtc/event_loop.rs:180,229,265`）；Android `CoreGateway.events` 无 UI 收集（C-12）。
7. **版本与基线**：审计树 `9fe3a6d`=0.4.3（PR #479，工作树干净，仅 `docs/architecture/` 未跟踪并行产物）；Android WIP 树 `wxlike-audit` HEAD `7e0ec8f`=0.4.1，含用户 16 项改动 + Android v2 全部 32 个 kt + `ChatsPageStateTest` + junit 依赖，**全部未跟踪/未提交，本次只读**；旧 UI 恢复 tag `legacy-ui-final`=`7e0ec8f`（`docs/release-0.4.2.md:48-54`）。
8. **测试资产分布**：桌面 27 个测试文件（`win/` 20）；Rust 桥 19 个集成测试 + `tests.inc`；服务端 18 个集成测试；Android main 0 测试、WIP v2 8 个未跟踪测试；`bridge_no_fake_success.rs` 为行为型假成功守卫（17 个 tokio 测试，`:150-848`），`catalog_drift.rs`/`check-core-transport.mjs` 为静态契约守卫。
9. **CI 门禁**：main 分支唯一必检上下文 `gate`（05 报告实测分支保护）；移动发布 job `if:false`（`ci/jobs/mobile-release/job.yml:7,157`），`apps/mobile-ios` 被 `ci.yml` 引用而 `apps/mobile/ios` 为 Flutter 轨道（L-08）；桌面 CSP/host 配置有 `host-config.test.ts` 静态交集测试。
10. **可访问性基线**：桌面 299 onClick / 153 button / 119 aria-label / 12 onKeyDown 文件 / 6 aria-live / 2 aria-modal；Android v2 383 点击面 / 90 contentDescription（45 非空）/ 0 semantics-Role（第 7 节）。

---

## 12. 横切治理验收指标（建议，供主控排期；非代码改动）

> 以下为**验收口径建议**，不代表本次已实施；指标基线均来自本报告实测计数，供目标架构落地后回归对比。

| 根因 | 建议指标 | 目标态 | 基线（本次实测） | 证据 |
|---|---|---|---|---|
| RC-1 统一状态模型 | 桌面/Android 页面使用统一三态组件比例；页面内裸 `catch` 不落状态数 | 新页面 100%；裸 catch 0（白名单除外） | 桌面 ≥14 视图缺三态、Android 41/44 页；桌面 `catch` 140 行 | §1.1①、Q-01…Q-04 |
| RC-2 错误模型 | 空 catch / 无 `onFailure` 的 `runCatching` / `From<String>` 兜底分类数 | 0（显式白名单+注释） | 桌面空箭头 catch 3、Android 4+1、Rust `From<String>` 启发式 | Q-05/Q-06、§5.4 |
| RC-3 契约单一源 | 四方契约漂移测试；"IMPL 但 handler 返回 NotImpl" 数 | 漂移 0；桩广告 0 | `ActionId=string`；428 条登记名实不符；`catalog_drift` 不引用 `contracts/` | Q-07/Q-12/Q-33、RC-3 |
| RC-4 双轨收敛 | 长期并存双轨点（demo/real、三传输、双命令面、新旧 Android、双 iOS） | 清单内全部有删除/合并期限 | 8 类（L-01…L-08、Q-10） | §3、Q-10/Q-30/Q-31 |
| RC-5 一致性 | 跨通道幂等、登出清理、多实例唯一约束关键路径测试覆盖 | 关键路径 100% 自动化 | HTTP/QUIC 不共享键；登出三端不一致；无单实例锁 | Q-15…Q-19、§6 |
| RC-6 安全 | 自定义 IPC 路径白名单/越权负向测试；明文凭据生产路径；CSP 缺项 | P0 清零；凭据走 Keystore/钥匙串；CSP 补全 | `read_chunk` 裸路径；`secrets.tsv` 明文；CSP 缺 4 项 | Q-20…Q-25、§5 |
| RC-7 生命周期 | effect 清理率、订阅解绑、快捷键幂等、泵停止 join | 泄漏扫描 0；重复注册 0 | 81 useEffect/50 清理；mac:menu 双订阅；快捷键重复注册 | Q-13/Q-14、§6.4 |
| RC-8 门禁 | 行为型假成功测试覆盖 handler 族；a11y 计数基线；>800 行文件数；零引用依赖 | 全 handler 族；a11y 只升不降；大文件/死依赖只降不升 | 仅 4 族；桌面 299 onClick/12 onKeyDown、Android 0 semantics；37 个 >800 行；4 个零引用依赖 | §7/§8/§9、Q-32/Q-33 |

**推进顺序建议**（与 10.1 一致）：RC-3 契约单一源 → RC-1/RC-2 状态与错误模型 → RC-5 一致性/登出/幂等 → RC-6 安全 → RC-7 生命周期 → RC-4 双轨收敛 → RC-8 门禁固化；RC-4 与 RC-8 可并行启动（死代码/死依赖/死 CSS 清理与测试盲区补点不依赖契约重构）。

---

## 附录 A：方法、口径与未验证项

### A.1 方法与纪律

- 全程只读：仅使用 `rg/wc/find/sed/git log/git ls-files/git status` 与只读 Python 正则/花括号配对扫描；**未修改任何代码、未 commit/push、未运行 build/test/gradle/cargo**；`wxlike-audit` 树仅 `sed/rg` 读取，未写入。
- 计数口径：矩阵格内均标注命令范围（如 `rg -c` 全 `ui/src-tauri/src`、`find ... | xargs wc -l`）；`catch`/`let _ =`/`unwrap` 等原始计数含合法用法与测试代码，正文已区分生产/测试（如 5.4 生产 unwrap=0）。
- 行号复核：Android 关键证据复核 4 条（`PagesA.kt:189`、`MePage.kt:119-121`、`PagesD.kt:1489-1494`、`ChatsPage.kt:426`，与 A4 一致）；其余 Android 行号引自 `04-android-v2.md`（A-01…A-28）并经本次 `rg/sed` 抽样核对。

### A.2 明确 [未验证] 项（无证据，不臆断）

1. `crates/callrtc`、`crates/net`、`crates/mq` 的 `unsafe`/FFI 与资源释放（02 附录 4）；`crates/features/media` 底层落盘路径消毒（5.5）。
2. 服务端 calls/content/favorites/search/withdrawal/identity 等 mount 鉴权逐 handler 覆盖（Q-24）；`authed_json` 仅 3 mount 共享。
3. Android 运行时 `CoreHandle` 实际后端（明文 `secrets.tsv` vs `open_with_secrets`），需跨域读 `CoreGateway.open`/`build_core_handle`（Q-23）。
4. 桌面 `ResumeCoordinator` 对 `core-client.ts:118-120` 失败兜底是否真实触发（S-06）；桌面侧 `unread=-1` 处理（04 附录 B.3）。
5. 死 CSS 类是否由 `win.html` 内联或运行时拼接引用（L-03）；`scripts/quality-gate.py` 当前是否全绿（8.3，未运行）。
6. Rust 登出后 recv/outbox 泵停止时序与在途回写竞态（R-19/S-12）；outbox 退避/重试上限（6.2）。
7. 桌面 `storage.cache.clear` 0.4.2 真删落点具体行（F-14，引自 01 §5）。
8. Android `IconButton` 与 `contentDescription` 的精确配对缺失数（7.2，需 AST）。

### A.3 跨审计勘误（本次复核纠正）

- **L-11 / Q-34**：`01-desktop-win-ui.md:233`（D-23）与 `:562`（§8.8）称 `scripts/check-core-transport.mjs`"实测不存在"。本次核实：文件存在于**仓库根** `scripts/check-core-transport.mjs`（实测 **758 行**，`wc -l`；"294" 实为 `apps/desktop-web/src/lib/core-transport.test.ts:957` 注释中的 DoD 编号 **#294**，并非行数，详见 `07-issue-register.md` 勘误 E6），被 `apps/desktop-web/src/lib/core-transport.test.ts:957-962` 执行，`core-contract.ts:250,262` 等注释路径与仓库根一致；01 按 `apps/desktop-web/scripts/` 相对路径检查导致误判。脚本未接入 `package.json`/`.github` 直接调用，仅经 `npm test` 间接执行（P3 接线建议，非缺失）。
- 提示基线称 `apps/desktop-web/src/features/`、`app.tsx`、`main.tsx` 在 9fe3a6d 不存在：本次 `git ls-files` 与磁盘复核一致（features 0 跟踪、当前磁盘不存在；仅 `win/main.tsx` 跟踪），清单内 117 条 0 残留。

### A.4 与并行报告的边界

- 桌面域内逐条 D-01…D-28 见 `01-desktop-win-ui.md`；桥域 R-01…R-24 见 `02-tauri-bridge.md`；Android A-01…A-28 见 `04-android-v2.md`；CI/gate 见 `05-ci-release-quality.md`。本报告只在跨端矩阵、三类清单、安全/一致性/a11y/债务/盲区/根因聚类中引用并综合，不重复域内修复建议。

> 报告结束。所有结论以 `9fe3a6d` 只读树与 `wxlike-audit` 只读 WIP 树为准；标注 [已修复]/[已具备] 者给出落点，[仍存在] 者给出可复核 `file:line`，[未验证] 者写明原因。

