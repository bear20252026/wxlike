# 桌面桥 Rust 侧补齐说明：platform 域 / media.blob.get / app 服务器与连接

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

- 仓库：`/home/user/Doubao/chats/38455306599034882/wxlike-audit`，起始 HEAD `985d08d`
- crate：`ui/src-tauri`（lib 名 `wxlike_ui_lib`）
- 契约：`/home/user/.doubao/agent_mode/workspace/desktop-bridge-contract.md`（冻结，字段一字不差）
- 范围：**仅改 Rust 侧**（`ui/src-tauri/**`、`Cargo.toml`/`Cargo.lock`、`tests/catalog_drift.rs`）。
  `apps/desktop-web/**` 由另一并行 agent 负责，本轮未改动（工作树里的前端改动不是本任务产生的）。
- 约束：**不 commit、不 push**，改动全部留在工作树。

---

## 0. 本机验证限制（先读）

> **本机无 webkit2gtk，ui/src-tauri 未能 cargo check；以下为已做的替代验证 + 未验证风险点清单**

原因（已确认，不再重试 apt / 不删依赖、不删功能绕过）：本机 `pkg-config` 找不到
`webkit2gtk-4.1` 与 `gtk+-3.0`（二者均 `exit=1`），`archive.ubuntu.com` / `security.ubuntu.com`
连不通、apt index 未更新，`cargo check` 必然在 `gdk-sys` 的 pkg-config 处失败。这是**环境限制，
不是代码问题**。因此本轮：

- **没有**跑通 `cargo check` / `cargo test`（含 `tests/catalog_drift.rs`、`tests/lock_gate.rs`），
  也**没有伪造任何编译/测试通过**；
- 改为做三类"不需要 GTK/webkit"的替代验证：**rustfmt 语法解析**、**grep/脚本静态一致性**、
  **`cargo metadata --no-deps` / `cargo fetch` 依赖解析**（见第 4 节，附真实输出）；
- 第 5 节逐条列出**未经编译器/真机验证的具体风险点**，不含"未测试"这种含糊话。

---

## 1. 改动清单（Rust 侧）

### 新增文件（3）

| 文件 | 内容 |
|---|---|
| `ui/src-tauri/src/core_bridge/platform.inc` | platform 域 19 个 action 的路由臂 `platform_router` + 窗口/托盘/钥匙串/文件/剪贴板辅助函数（623 行） |
| `ui/src-tauri/src/core_bridge/server.inc` | app 域 4 个 action：`act_app_server_config_get/set`、`act_app_connection_status/reconnect`（122 行） |
| `ui/src-tauri/src/app_state/connection.rs` | 连接状态记账 `ConnStatus`、`AppState::conn_snapshot/record_*/disconnect_hub_for_server_switch/hub_is_alive/server_source/set_server_source/persist_server_base_url/normalize_base_url`，以及启动引导 `resolve_initial_base_url`（201 行） |

### 修改文件（14）

| 文件 | 改动 |
|---|---|
| `ui/src-tauri/src/core_bridge/dispatch.inc` | `route_for` 加 `("platform", _) => platform_router`；`media_router` 加 `media.blob.get` 臂；`info_router` 加 app 4 臂；`capabilities(core: &CoreState)` 加 `platform` 段（9 键），顶层与 platform 段 `secrets_os_backed` 同源读运行时缓存，其余插件 flag 读 `PlatformCaps`，失败时向 `notes` 追加说明 |
| `ui/src-tauri/src/core_bridge/support_state.inc` | `IMPLEMENTED_ACTIONS` 末尾登记 24 个新 action（platform 19 + media.blob.get + app 4）；新增 `PlatformCaps` 结构与 `CoreState.platform_caps: OnceLock<PlatformCaps>` 字段、`set_platform_caps`/`platform_caps` 方法；`Cancelled` 映射错误码 `CANCELLED`（`code()`/`message()` 两处 match） |
| `ui/src-tauri/src/core_bridge/types.inc` | `BridgeError` 加 `Cancelled(String)` 变体（用户在原生对话框取消） |
| `ui/src-tauri/src/core_bridge/media.inc` | 新增 `act_media_blob_get` 与 `const MEDIA_BLOB_MAX = 8MiB`，复用 `Http::download` |
| `ui/src-tauri/src/core_bridge/platform.inc` | platform 域 19 臂 + 窗口/托盘/钥匙串/文件/剪贴板辅助；**新增 `probe_platform_caps`/`probe_keyring_os_backed`/`probe_tray_icon` 启动期真实探测** |
| `ui/src-tauri/src/core_bridge.rs` | 在 `storage.inc` 后 `include!` `platform.inc`、`server.inc` |
| `ui/src-tauri/src/commands.rs` | `core_capabilities` 增加 `core: tauri::State<'_, CoreState>` 参数并传入 `capabilities(&core)`（命令面仍只有 3 个） |
| `ui/src-tauri/src/app_state/mod.rs` | 加字段 `server_source`/`conn`/`hub_alive`；`mod connection; use connection::*;`；唯一默认常量 `pub const DEFAULT_BASE_URL`；`AppState::bootstrap(data_dir)`；`new()` 初始化新字段 |
| `ui/src-tauri/src/app_state/hub.rs` | `connect_hub` 开头 `record_connect_attempt`，失败 `record_hub_disconnected`，成功 `record_hub_connected` |
| `ui/src-tauri/src/app_state/events.rs` | `notify_disconnected` 经 `app.try_state::<AppState>()` 记断流；收包泵成功收包记 `record_hub_activity` |
| `ui/src-tauri/src/lib.rs` | `run()` 的 Builder 初始化 5 个插件（notification/autostart/global-shortcut/dialog/clipboard-manager）；`.build()?` 后先 `probe_platform_caps(app.handle())` 写入 CoreState，再 `AppState::bootstrap(...)` + `app.manage(state)`；**命令注册表仍只有 3 个** |
| `ui/src-tauri/tests/catalog_drift.rs` | `bridge_source()` 加 `include_str!` 两个新 inc；`capabilities()` 调用同步为 `capabilities(&CoreState::new())` 并补 `CoreState` import |
| `ui/src-tauri/tests/shared_handlers.rs` | `capabilities()` 调用同步为 `capabilities(&CoreState::new())`（`CoreState` 已在 import 中） |
| `ui/src-tauri/tests/bridge_wallet_auth.rs` | `capabilities()` 调用同步为 `capabilities(&CoreState::new())`（`CoreState` 已在 import 中） |
| `ui/src-tauri/Cargo.toml` / `Cargo.lock` | 加 `tauri-plugin-notification 2`、`tauri-plugin-autostart 2`、`tauri-plugin-global-shortcut 2`、`tauri-plugin-dialog 2`、`tauri-plugin-clipboard-manager 2`、`keyring 3`；`tauri 2.13` 开 `tray-icon` feature；`Cargo.lock` 随 `cargo fetch` 更新 |

> 说明：`Cargo.lock` 的较大 diff 来自新依赖树（含 tauri-plugin-* 与 keyring 的传递依赖），
> 由 `cargo add` / `cargo fetch` 自动生成，未手改。

---

## 2. action 实现矩阵（契约 24 个，全部有路由臂 + 目录登记）

三态口径：**真实**＝有真实 Rust/插件实现；**降级**＝首选后端不可用时如实落到备用路径并在
`data.storage`/`supported` 等字段标明；**未实现/拒绝**＝拿不到能力时回 `NOT_IMPLEMENTED`
（或契约规定的 `unsupported`/`CANCELLED`），**绝不 catch 错误后返回 ok**。

### 2.1 platform 域（19 个，`platform.inc::platform_router`）

| action_id | 实现位置 | 真实路径 / 降级与失败语义 |
|---|---|---|
| `platform.window.minimize` | `platform_main_window` + `win.minimize()` | 真实 core API `get_webview_window("main")`（空则回退 `webview_windows()`）；无窗口/平台不支持 → `NOT_IMPLEMENTED` |
| `platform.window.toggle_maximize` | 同上 + `is_maximized/maximize/unmaximize` | 真实切换；失败 → `NOT_IMPLEMENTED` |
| `platform.window.close` | 同上 + `win.close()` | 真实；失败 → `NOT_IMPLEMENTED` |
| `platform.window.fullscreen` | 同上 + `win.set_fullscreen(enabled)` | 真实；缺 `enabled` → `VALIDATION`；失败 → `NOT_IMPLEMENTED` |
| `platform.notification.permission` | `app.notification().permission_state()` | 真实插件；**插件/平台不可用 → 契约规定回 `{"state":"unsupported"}`（ok，非错误信封）** |
| `platform.notification.request` | `app.notification().request_permission()` | 同上，不可用 → `state:"unsupported"` |
| `platform.notification.show` | `app.notification().builder().title().body().silent().show()` | 真实；缺 `title` → `VALIDATION`；插件失败 → `NOT_IMPLEMENTED` |
| `platform.autostart.get` | `app.autolaunch().is_enabled()` | 真实；插件不可用 → 契约规定回 `{"enabled":false,"supported":false}`（**不是报错**） |
| `platform.autostart.set` | `app.autolaunch().enable()/disable()` | 真实；缺 `enabled` → `VALIDATION`；失败 → `NOT_IMPLEMENTED` |
| `platform.shortcut.register` | `app.global_shortcut().on_shortcut(...)` | 真实注册；`Pressed` 时经 `emit_core(app,"platform.shortcut","platform",{"accelerator":...})` 发 `core://event`；注册失败 → `NOT_IMPLEMENTED` |
| `platform.shortcut.unregister` | `app.global_shortcut().unregister(accelerator)` | 真实；失败 → `NOT_IMPLEMENTED` |
| `platform.tray.set_badge` | `platform_tray_set_badge`（`TrayIconBuilder` + `tray.set_title`） | 真实 tray-icon；无托盘则尝试建 `wxlike-main`；Windows 运行时 `set_title` 不支持/无托盘 → `NOT_IMPLEMENTED`，不伪造计数 |
| `platform.secrets.get` | `platform_secret_get`（keyring 优先 → 文件兜底） | 真实 keyring（macOS Keychain/Windows Credential/Linux Secret Service）；后端不可用降级应用数据目录 `secrets-file.json`（`crate::write_private`，unix 0600），`data.storage` 如实报 `os_keychain`/`file`；两者都不可用 → `NOT_IMPLEMENTED` |
| `platform.secrets.set` | `platform_secret_set` | keyring 写入成功报 `storage:"os_keychain"`；失败降级文件报 `storage:"file"`；文件目录也不可用 → `NOT_IMPLEMENTED` |
| `platform.secrets.delete` | `platform_secret_delete` | keyring 删除（`NoEntry` 视为已删）+ 清文件兜底；响应严格按契约只回 `{"deleted":bool}`（**未多加 storage 字段**） |
| `platform.file.pick` | `platform_file_pick`（dialog `blocking_pick_file(s)`） | 真实原生对话框；用户取消 → **`CANCELLED`**；返回 `files:[{name,size,type,last_modified,path}]`；对话框失败 → `NOT_IMPLEMENTED` |
| `platform.file.read_chunk` | `platform_file_read_chunk`（`std::fs` + seek/read） | 真实分块，单次上限 8MiB；`offset` 越界 → `VALIDATION`；打开/定位/读取失败 → `NOT_IMPLEMENTED`；回 `{base64,eof}` |
| `platform.file.save` | `platform_file_save`（`blocking_save_file` + `std::fs::write`） | 真实保存对话框；base64 非法 → `VALIDATION`；用户取消 → `CANCELLED`；写盘失败 → `NOT_IMPLEMENTED`；回 `{path}` |
| `platform.clipboard.write` | `app.clipboard().write_text(text)` | 真实插件；失败 → `NOT_IMPLEMENTED` |

### 2.2 media 域（1 个，`media.inc::act_media_blob_get`）

- `media.blob.get`：复用既有 v1 媒体链路（先取 `/api/v1/objects/{id}/access` 签名 URL，再下载对象；旧 `/api/media/{id}` 已删除，
  与上传共用同一 `wxlike-media` 管线；服务端旧 platform 媒体文件已随 #683 删除）。
  - 未登录：`require_session(state)?` → `UNAUTHENTICATED`；
  - `media_id` 非法（非 ASCII 字母数字或长度 >128）→ `VALIDATION`（防路径穿越）；
  - 404 时 client 层返回 `"media not found"`，折成 `VALIDATION`（媒体不存在）；
  - 按 `offset/length` 切片，单次上限 `MEDIA_BLOB_MAX = 8MiB`，`eof = end >= size`；
  - 成功回契约字段 `{media_id,mime,size,base64,eof}`；**绝不返回空 base64 冒充成功**。

### 2.3 app 域（4 个，`server.inc`）

| action_id | 实现位置 | 语义 |
|---|---|---|
| `app.server.config.get` | `act_app_server_config_get` | 回 `{base_url, default_base_url, source, configurable:true}`；`source` 来自引导/`config.set` 记账（`default`/`saved`/`env`） |
| `app.server.config.set` | `act_app_server_config_set` | 校验归一化（仅 http/https、去尾斜杠、拒空白/空主机，非法 → `VALIDATION`）→ **先持久化** kv `server.base_url`（本地库未开则短开 `messages.db`，不替换 AppState 槽位）→ `state.set_server()` 重建 Http → `disconnect_hub_for_server_switch()` 清旧 hub/抬泵代次 → `source=saved` → 发 `core://event` `app.connection` payload `{"state":"reconnecting","base_url":...}`；持久化失败则不重建内存基址（避免"内存改了但重启丢失"的假成功） |
| `app.connection.status` | `act_app_connection_status` + `conn_snapshot` | 由真实记账派生：`online` 需 client 槽有连接 **且** `hub_alive=true`；否则 `connecting`/`offline`/`unknown`；回 `{state,base_url,attempts,last_error,last_event_at_ms}`；**从没尝试过连接一律 `unknown`，绝不凭空报 online** |
| `app.connection.reconnect` | `act_app_connection_reconnect` | 先 `record_connect_attempt` + 发 `connecting` 事件，立即回 `{"state":"connecting"}`；后台线程复用 `connect_hub_best_effort`（`/endpoints` → QUIC 握手 → 收包泵），结束后按 `is_connected() && hub_is_alive()` 回发 `online`/`offline` 事件 |

### 2.4 `core_capabilities` 的 `platform` 段（`dispatch.inc::capabilities(core)`）

`capabilities()` 已改为 `capabilities(core: &CoreState)`，`commands::core_capabilities` 注入
`State<CoreState>` 传入。`platform` 段与顶层 `secrets_os_backed` **全部读 CoreState 的运行时
探测缓存**（`CoreState.platform_caps: OnceLock<PlatformCaps>`，lib.rs 启动时
`probe_platform_caps` 写入一次），不再硬编码 `true`：

```json
"platform": {
  "window_controls": true,
  "tray": <运行时探测>,
  "notifications": <运行时探测>,
  "autostart": <运行时探测>,
  "global_shortcuts": <运行时探测>,
  "secrets_os_backed": <运行时探测>,
  "file_picker": <运行时探测>,
  "clipboard": <运行时探测>,
  "screenshot": false
}
```

- `secrets_os_backed`（顶层与 `platform` 段**同源同值**）：keyring 探针 set/get/delete 成功才
  为 `true`；无 Secret Service/D-Bus 时为 `false`，`notes` 追加"当前平台无 Secret Service，
  secrets.* 落在应用数据目录文件（secrets-file.json，0600）"。
- `tray/notifications/autostart/global_shortcuts/file_picker/clipboard`：探测依据见第 3.8 节；
  探测失败为 `false`，对应 action 继续如实回 `NOT_IMPLEMENTED`/`CANCELLED`，不伪造成功。
- `window_controls` 是 tauri core API（无插件），报 `true` 表示有实现；运行时无主窗口时由
  `platform.window.*` action 回 `NOT_IMPLEMENTED`。`screenshot` 契约无对应 action，报 `false`。
- `actions` 数组仍直接引用 `IMPLEMENTED_ACTIONS` 常量（与目录同序，未手抄）。
- 单元测试直接 `CoreState::new()` 时未跑探测，缓存为全 `false` 的保守默认值；
  `catalog_drift`/`shared_handlers`/`bridge_wallet_auth` 三个测试的 `capabilities()` 调用点已同步为
  `capabilities(&CoreState::new())`（它们只校验 `actions` 数组，不依赖 platform 段）。

---

## 3. 关键实现决策

1. **命令面不变**：`lib.rs::handlers()` 的 `tauri::generate_handler!` 仍只有
   `commands::core_dispatch` / `core_subscribe` / `core_capabilities` 三个；本轮**未新增任何
   `#[tauri::command]`**（`src/commands.rs` 未改动，注册面只有这 3 个）。platform 能力全部在
   `core_dispatch` 内经 `app.notification()` 等 Rust API 直调，不新开 IPC 通道。
2. **路由只按域前缀分派**：`route_for()` 加 `("platform", _) => platform_router::<R>`，
   `app.*` 走既有 `info_router`，`media.blob.get` 走既有 `media_router`；总入口
   `dispatch_inner`/`route_for` 内不列举 action_id 字面量（满足 `catalog_drift.rs` 不变量）。
3. **服务器地址唯一收敛点**：生产代码里 `127.0.0.1:8099` 只剩
   `AppState::DEFAULT_BASE_URL` 常量定义（`app_state/mod.rs:73`）；`lib.rs` 装配处不再写死。
   启动优先级：本地 SQLite kv `server.base_url` > 环境变量 `WXLIKE_SERVER` > 该常量
   （`connection.rs::resolve_initial_base_url`）。`tests/lock_gate.rs:164` 与
   `app_state/mod.rs:308` 单测里的 `127.0.0.1:8099`/`:1` 是测试例外，不是生产默认值。
4. **连接状态只认真实尝试**：`conn` 记账 + `hub_alive: AtomicBool`；`connect_hub` 成功/失败、
   收包泵断流（`events.rs::notify_disconnected`）、收到入站信封（`recv_pump_loop`）、
   reconnect 后台线程都会更新；切服务器主动清 client/地址槽并抬 `pump_generation`，让旧收包泵
   自检代次退场，不叠双泵。
5. **钥匙串诚实降级**：keyring 优先；Linux 无 Secret Service / 凭据库锁定等 Err 时降级到
   应用数据目录 `secrets-file.json`（`crate::write_private`，unix 0600），每个 get/set 的
   `data.storage` 如实写 `os_keychain`/`file`，绝不谎报。
6. **事件统一走 `core://event`**：快捷键触发 `platform.shortcut`，config.set/reconnect 发
   `app.connection`（payload 形状与契约一致），不新开监听通道。
7. **锁定闸门**：platform 与 app 新 action **未加入 `lock_exempt`**，应用锁定时由总闸门回
   `UNAUTHENTICATED`。契约未要求这些 action 在锁屏可用，故不主动放行；若前端登录/锁屏页需要
   `app.server.config.get` / `app.connection.status`，需另行确认后再加入 `lock_exempt`。

### 3.8 capabilities 各 flag 的运行时推导依据（不硬编码）

`lib.rs` 在 `Builder::build()` 之后、`app.run()` 之前调用
`core_bridge::probe_platform_caps(app.handle())`，结果经 `CoreState::set_platform_caps` 写入
`OnceLock<PlatformCaps>`；`capabilities(core)` 只读这份缓存。**探测只做只读/自清理操作，不残留
用户数据**（钥匙串探针键 set/get/delete 后即清；托盘探针图标 build 后立即 drop）。

| flag（顶层 / platform 段） | 推导依据（真实探测） | 失败/不可用时 |
| --- | --- | --- |
| `secrets_os_backed`（顶层与 `platform.secrets_os_backed` 同源） | `keyring::Entry::new("wxlike-desktop","__capability_probe__")` → `set_password("probe")` → `get_password()` 成功 → `delete_credential()` 清理；set/get 任一失败即 false | `false`，`notes` 写明"当前平台无 Secret Service，secrets.* 落在应用数据目录文件（secrets-file.json，0600）"；`platform.secrets.*` 走文件兜底，`data.storage` 报 `file` |
| `platform.tray` | `TrayIconBuilder::with_id("wxlike-cap-probe").icon(default_window_icon).build(app)` 成功；build 后 `drop(tray)`（TrayIcon 引用计数，最后句柄 drop 时图标移除） | `false`；`platform.tray.set_badge` 等 action 继续回 `NOT_IMPLEMENTED` |
| `platform.notifications` | `app.notification().permission_state()` 返回 `Granted/Denied/Prompt`（`Unsupported` 或 Err 不算就绪） | `false`；`platform.notification.show` 回 `NOT_IMPLEMENTED` |
| `platform.autostart` | `app.autolaunch().is_enabled().is_ok()`（插件 API 可调用即就绪，与当前是否已启用无关） | `false`；`platform.autostart.set` 回 `NOT_IMPLEMENTED` |
| `platform.global_shortcuts` | `app.try_state::<tauri_plugin_global_shortcut::GlobalShortcut<R>>().is_some()`（插件 setup 成功才 manage 该状态） | `false`；`platform.shortcut.register` 回 `NOT_IMPLEMENTED` |
| `platform.file_picker` | `app.try_state::<tauri_plugin_dialog::Dialog<R>>().is_some()` | `false`；`platform.file.pick_*` 回 `NOT_IMPLEMENTED`/`CANCELLED` |
| `platform.clipboard` | `app.try_state::<tauri_plugin_clipboard_manager::Clipboard<R>>().is_some()` | `false`；`platform.clipboard.*` 回 `NOT_IMPLEMENTED` |
| `platform.window_controls` | tauri core API（无插件），表示"有实现接线"；非运行时探测 | 运行时无主窗口时 `platform.window.*` action 回 `NOT_IMPLEMENTED` |
| `platform.screenshot` | 契约无对应 action，固定 `false` | — |

说明：

- 四个插件 flag（tray/notifications/autostart/global_shortcuts）**不再硬编码 true**，反映的是
  "插件初始化/运行时是否真的成功"。插件在 `lib.rs` Builder 上 `.plugin(...)` 注册；若某插件
  setup 失败，tauri 会让 `build()` 返回 Err（整个 app 起不来）——`try_state`/功能调用探测是
  第二道运行时确认（例如 headless 环境下 clipboard 后端 `arboard::Clipboard::new()` 失败、
  托盘后端缺失、通知权限 API 报错等），探测失败只把对应 flag 置 false，不影响其它能力。
- `secrets_os_backed` 顶层与 platform 段**必须同值**（此前顶层写 `false`、platform 写 `true`
  自相矛盾，已修复为同源变量 `secrets_ok`）。
- 探测结果在进程生命周期内缓存一次（`OnceLock`）；钥匙串后端若在运行中从无到有（如用户启动
  Secret Service），需重启 app 才会重新探测——这是有意的保守缓存，避免 capabilities 抖动。

---

## 4. 已做验证（真实输出）

> 以下命令均在 `ui/src-tauri` 下、`export PATH="$HOME/.cargo/bin:$PATH"` 后执行。
> 工具版本：`rustfmt 1.11.0-stable (0ef1bc3860 2026-11-09)`、`cargo 1.100.0 (3acc79c0c 2026-11-05)`。

### 4.1 语法级：rustfmt 解析（不解析依赖，只做语法解析）

把改动过的 `.inc` 临时复制成 `.rs`，用 `rustfmt --edition 2021 --emit stdout` 验证可解析
（解析失败会在 stderr 报错并以非零退出；`--emit stdout` 只格式化输出、不改原文件）：

```text
PARSE OK  src/core_bridge/platform.inc
PARSE OK  src/core_bridge/server.inc
PARSE OK  src/core_bridge/media.inc
PARSE OK  src/core_bridge/dispatch.inc
PARSE OK  src/core_bridge/support_state.inc
PARSE OK  src/core_bridge/types.inc
PARSE OK  src/app_state/connection.rs
PARSE OK  src/app_state/hub.rs
PARSE OK  src/app_state/events.rs
PARSE OK  tests/catalog_drift.rs
```

三个真实 crate 文件（`src/core_bridge.rs`、`src/lib.rs`、`src/app_state/mod.rs`）在**原路径**
跑 `rustfmt --edition 2021 --check`：grep `^error|failed to parse|expected|unclosed` **无输出**，
即无语法解析错误（rustfmt 退出码 1 仅表示存在格式差异，如换行/缩进，不是解析失败）。
`app_state/mod.rs` 的 `/tmp` 副本曾因 rustfmt 尝试解析 `mod auth` 兄弟文件而报
"failed to resolve mod"，那是临时目录缺文件所致，非语法错误；原地 `--check` 已确认解析通过。

### 4.2 静态一致性：契约 action ↔ 路由臂 ↔ 前缀表 ↔ 能力目录

用脚本从冻结契约表格抽取 24 个 action_id，逐一核对"在某个 `*_router` 臂中出现 + 能由
`route_for` 域前缀走到 + 已登记 `IMPLEMENTED_ACTIONS`"，结果 **PASS**（节选）：

```text
契约 action=24  臂+前缀可达+IMPLEMENTED: PASS
  app.connection.reconnect               arm=Y route=info_router      impl=Y
  app.connection.status                  arm=Y route=info_router      impl=Y
  app.server.config.get                  arm=Y route=info_router      impl=Y
  app.server.config.set                  arm=Y route=info_router      impl=Y
  media.blob.get                         arm=Y route=media_router     impl=Y
  platform.autostart.get                 arm=Y route=platform_router  impl=Y
  ...（platform 19 个全部 arm=Y route=platform_router impl=Y）
  platform.clipboard.write               arm=Y route=platform_router  impl=Y
前缀目标子路由均存在: PASS
dispatch_inner/route_for 内无 action_id 字面量: PASS
```

其余 grep 不变量：

- **命令面**：`sed -n '/tauri::generate_handler!/,/]/p' src/lib.rs` 仍只有
  `commands::core_dispatch`、`commands::core_subscribe`、`commands::core_capabilities`；
  `src/commands.rs` 仅把 `core_capabilities` 签名改为注入 `tauri::State<CoreState>`，
  **注册面无新增命令**（仍是 3 个）。
- **默认基址收敛**：`grep -rn "127.0.0.1:8099" src/` 仅
  `src/app_state/mod.rs:73: pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:8099";`。
- **新 action 出现次数**：24 个 action 每个在 `src/core_bridge/*.inc` 中恰好出现 2 次
  （一次路由臂、一次 `IMPLEMENTED_ACTIONS` 登记）。
- **catalog_drift 不变量人工对照**（测试二进制因 GTK 缺失无法运行，见 4.4）：
  - 路由臂集合 == `IMPLEMENTED_ACTIONS ∪ STUBBED_ACTIONS` 且互斥：新增 24 臂对应新增 24 条
    IMPLEMENTED，未动 `STUBBED_ACTIONS`（仍只有 `wallet.redpacket.list`）；
  - `route_for` 前缀双向可达：`platform`→`platform_router`、`app`→`info_router`、
    `media`→`media_router`，三个 router 均被前缀指向，且每个新前缀都有臂；
  - 共享处理器白名单：platform 块臂多为 `=> { ... }` 块或 `platform_*` 辅助函数（非 `act_`
    前缀），`shared_handlers_are_deliberately_registered` 扫描不到新的 `act_` 共享处理器；
    app/media 处理器均一对一；
  - `capabilities(&CoreState::new())["actions"]` 直接引用 `IMPLEMENTED_ACTIONS`，与目录同序
    （签名改为接收 `&CoreState`，三个测试调用点已同步）；
  - 前端 `core-contract.ts` 的 `ACTIONS` 由另一 agent 并行补充，静态 grep 已见 24 个新 action
    中的大部分；该测试只要求"前端声明 ⊆ Rust 目录"，本轮 Rust 目录已全覆盖，不会产生孤儿。

### 4.3 依赖能解析（不需要 GTK）

```text
$ cargo metadata --no-deps --format-version 1
packages: 1
targets: 21
workspace_root: /home/user/Doubao/chats/38455306599034882/wxlike-audit/ui/src-tauri
metadata exit=0

$ cargo fetch
fetch exit=0   # 无输出=所有依赖（含 tauri-plugin-* 2.x、keyring 3.6.3、tauri 2.13 tray-icon）已在本地 registry 且可解析/可下载
```

`cargo metadata --no-deps` 只解析清单不编译，证明 `Cargo.toml` 里新增依赖版本存在且清单合法；
`cargo fetch` 成功证明依赖树可下载（`Cargo.lock` 已更新）。这一步不触发 GTK/webkit 构建。

### 4.4 未能运行的验证（如实记录，未伪造）

- `cargo check`：本机缺 `libwebkit2gtk-4.1-dev` / `libgtk-3-dev`（`pkg-config --exists` 均
  `exit=1`），会在 `gdk-sys`/`webkit2gtk-sys` 的 pkg-config 处失败；按用户要求不再重试 apt、
  不删依赖绕过。**本轮未取得 `cargo check` 成功输出。**
- `cargo test core_bridge` / `cargo test`：同样依赖编译整个 crate（含 GTK），无法在本机运行；
  `tests/catalog_drift.rs`、`tests/lock_gate.rs` 等均未实际执行，第 4.2 节的 catalog_drift
  结论是**源码静态对照**，不是测试二进制通过。
- 真机/无头运行时行为（窗口、通知、快捷键、托盘、原生对话框、钥匙串、媒体分片、重连线程）
  未在本机执行，见第 5 节。

### 4.5 第二轮：capabilities 运行时化改造后的复跑（真实输出）

本轮只改 Rust 源码与本文档，未改 `Cargo.toml`/`Cargo.lock`（依赖解析沿用 4.3 的
`cargo metadata --no-deps` exit=0、`cargo fetch` exit=0）。

**(a) 语法解析（.inc 复制为 .rs + 真实文件原地 --check）**

```text
PARSE OK  src/core_bridge/support_state.inc
PARSE OK  src/core_bridge/dispatch.inc
PARSE OK  src/core_bridge/platform.inc
PARSE OK  src/commands.rs
PARSE OK  tests/catalog_drift.rs
（src/lib.rs、tests/shared_handlers.rs、tests/bridge_wallet_auth.rs 原地 rustfmt --check：
 grep "^error|failed to parse|expected|unclosed|Syntax" 无输出；/tmp 副本的
 "failed to resolve mod callrtc/support" 是临时目录缺兄弟 mod 文件，非语法错误）
```

**(b) 调用点签名一致性**

```text
$ grep -rn "capabilities()" src tests --include=*.rs | grep -v "fn capabilities"
# 仅剩 3 处文档注释（catalog_drift.rs:8/676、shared_handlers.rs:547），无零参代码调用
$ grep -rn "capabilities(" src tests --include=*.rs | grep -v "fn capabilities"
src/commands.rs:52:    crate::core_bridge::capabilities(&core)
tests/bridge_wallet_auth.rs:679:        capabilities(&CoreState::new()),
tests/catalog_drift.rs:679:    let advertised ... = capabilities(&CoreState::new())["actions"]
tests/shared_handlers.rs:552:    let caps = capabilities(&CoreState::new());
```

**(c) 契约 action 对账 + capabilities 运行时化静态断言**

```text
契约 action=24 臂+前缀+目录: PASS
capabilities 签名带 core: True
顶层 secrets_os_backed 读 caps: True
platform 段无硬编码 true(除 window_controls): True
probe 函数存在: True
```

**(d) 命令面仍只有 3 个**

```text
tauri::generate_handler![
    commands::core_dispatch,
    commands::core_subscribe,
    commands::core_capabilities,
]
```

---

## 5. 未验证风险点清单（具体，不含"未测试"含糊表述）

1. **tauri-plugin-* Rust API 名称/签名未经编译器验证**：notification 2.8.1、autostart 2.7.0、
   global-shortcut 2.4.1、dialog 2.9.0、clipboard-manager 2.5.0 与 keyring 3.6.3 的方法名/泛型/
   trait 导入仅对照 `~/.cargo/registry/src/index.crates.io-*/` 源码静态核对（如
   `NotificationExt::notification()`、`AutostartExt::autolaunch()`、
   `GlobalShortcutExt::on_shortcut`、`DialogExt::dialog().file()`、`ClipboardExt::clipboard()`、
   `keyring::Entry::{get_password,set_password,delete_credential}`），可能存在 trait 未导入、
   生命周期/泛型参数或 feature 门控差异，需在有 GTK 的环境 `cargo check` 确认。
2. **`tray-icon` feature 与 tauri 2.13 组合未验证**：`tauri = { version="2.13", features=["tray-icon"] }`
   下 `tauri::tray::TrayIconBuilder::with_id(...).icon(...).build(app)`、
   `app.tray_by_id(...)`、`TrayIcon::set_title(Option<String>)` 的签名与跨平台行为未经编译/运行；
   Windows 运行时 `set_title` 不支持的错误分支只做了 `map_err → NOT_IMPLEMENTED` 映射，未真机验证。
3. **keyring 3.6.3 Linux 无 Secret Service 的降级路径仅静态实现**：`get_password/set_password/
   delete_credential` 在无密钥环/凭据库锁定时返回的具体 `keyring::Error` 变体（`NoEntry` vs 其他）
   与后端选择逻辑未在无头云主机实跑；`secrets-file.json` 兜底的 0600 权限经 `crate::write_private`
   写入，但文件兜底与系统钥匙串并存时的读写一致性未做集成测试。
4. **dialog 2.9.0 blocking_* 在 mock runtime/无头环境行为未验证**：
   `blocking_pick_file/blocking_pick_files/blocking_save_file` 依赖桌面会话与事件循环；
   无桌面环境时是返回 `None`（映射 `CANCELLED`）还是 panic/阻塞，未实测；
   `FilePath::Url` 的 `url::Url::to_file_path()` 对非 `file://` URL 的回退（`unwrap_or_else(|_| u.to_string())`）
   仅静态编写。
5. **`app.manage(state)` 时序未编译/运行验证**：代码在 `.build()?` 之后、`app.run()` 之前调用
   `app.manage(state)`（Tauri 2 的 `App::manage`）；该时序与 `AppHandle::state::<AppState>()`
   可用性需 `cargo check` + 启动验证。`app.connection.reconnect` 的后台线程依赖此 state 已注册，
   否则 `app2.state::<AppState>()` 会 panic。
6. **catalog_drift / lock_gate 等测试未实际执行**：因 GTK 缺失，`tests/catalog_drift.rs`
   （路由==目录、前缀双向可达、共享处理器白名单、capabilities 同序、前端 ACTIONS 对账）与
   `tests/lock_gate.rs`（锁定态 UNAUTH、`set_server` 丢旧 bearer）均未编译运行；第 4.2 节为
   人工 + 脚本静态对照，不能替代测试通过。
7. **24 个 action 的运行时行为未做 e2e**：真实窗口控制、通知权限/弹出、自启开关、全局快捷键
   注册与 `platform.shortcut` 事件、托盘角标、文件选择/分块读取/保存、剪贴板、钥匙串读写、
   `media.blob.get` 8MiB 分片与 404→VALIDATION、`app.server.config.set` 的 kv 持久化 + Http 重建 +
   hub 代次切换、`app.connection.reconnect` 后台线程与 online/offline 事件，均未在真机或
   `tauri::test` mock runtime 下执行；mock runtime 未 init 插件时 notification/autostart 等会走
   `unsupported`/`supported:false`/错误分支，该分支也未跑测试。
8. **前后端字段联调未在本轮验证**：`apps/desktop-web` 由另一 agent 并行修改
   （`core-contract.ts`、`tauri-platform.ts`、`server-settings-page.tsx`、`connection-manager.ts`
   等），本说明只覆盖 Rust 侧；`platform.shortcut`/`app.connection` 事件 payload、
   `capabilities.platform` 段消费、`media.blob.get` 分片翻页的端到端字段对齐需联调确认。
9. **`Cargo.lock` 未做 `--locked` 干净构建校验**：`cargo fetch` 成功证明依赖可解析，但未在干净
   环境 `cargo build --locked`（且本机因 GTK 也无法 build）；锁文件与 `Cargo.toml` 的 feature
   统一（主依赖 `tauri` 2.13 `tray-icon` 与 dev-dependency `tauri` 2 `test` 的 feature 合并）
   需在有 GTK 的环境确认。
10. **capabilities 运行时探测代码（本轮新增）未经编译器/真机验证**：
    - `probe_platform_caps<R: tauri::Runtime>(&tauri::AppHandle<R>)` 中
      `app.try_state::<tauri_plugin_global_shortcut::GlobalShortcut<R>>()`、
      `tauri_plugin_dialog::Dialog<R>`、`tauri_plugin_clipboard_manager::Clipboard<R>` 的
      **泛型类型路径与 `Send + Sync + 'static` 约束**仅对照 registry 源码静态核对；若插件实际
      manage 的类型带额外泛型/别名，`try_state` 会命中 `None`（flag 保守报 false）或编译失败。
    - `probe_tray_icon` 在 `build()` 之后、`app.run()` 之前用 `TrayIconBuilder::build(app)`
      建探针图标并 `drop`：tauri 2.13 文档称 TrayIcon 引用计数、最后句柄 drop 时移除，
      但**"run 之前建托盘"在 Linux/Windows/macOS 的行为未实测**——可能在某些平台返回 Err
      （此时 tray=false，属保守正确），也可能探针图标残留到 run 后才被回收；需真机确认无残留
      图标、无 panic。
    - `app.notification().permission_state()` 在未初始化通知插件/无桌面会话时是返回 `Err` 还是
      `Unsupported` 未实测；当前 `unwrap_or(false)` 两种情况都归为 false。
    - keyring 探针 `set_password("probe")` 在无 Secret Service 时的具体失败（Err 变体/是否
      阻塞等待 D-Bus 超时）未在无头云主机实跑；若该调用在某些后端阻塞，会拖慢 `run()` 启动，
      需在真机/无头分别计时确认。
    - `CoreState.platform_caps: OnceLock<PlatformCaps>` 与 `set_platform_caps`/`platform_caps`
      的可见性（`pub(crate)`）、`commands::core_capabilities` 的 `State<CoreState>` 注入与
      `capabilities(&core)` 的 deref 强制转换、三个测试调用点（catalog_drift/shared_handlers/
      bridge_wallet_auth）的 import 与 `CoreState::new()` 构造，均未经 `cargo check`/`cargo test`
      编译；测试二进制因 GTK 缺失无法运行，签名一致性目前只靠 grep + rustfmt 解析保证。
    - 探测只在启动时写一次 `OnceLock`；运行中后端状态变化（如用户运行时启动 Secret Service、
      通知权限被系统收回）不会刷新 capabilities，需重启 app——这是有意缓存，但前端若依赖实时
      权限变化需另行轮询 `platform.notification.get_permission`。

---

## 6. 剩余缺口与后续

- **未 commit、未 push**（按要求）；改动留工作树，待有 GTK/webkit 的环境跑 `cargo check`
  与 `cargo test core_bridge` 后再提交。
- 前端 `apps/desktop-web` 不在本任务范围；Rust 侧契约字段已按冻结契约一字不差实现，前端联调
  由对应 agent 完成。
- 锁定态策略已在第三轮定稿（见第 7 节）：`app.server.config.get` / `app.connection.status` /
  `app.connection.reconnect` 锁定时 **Allow**；`app.server.config.set` 锁定时 **Deny(FORBIDDEN)**；
  其余业务 action 锁定时维持 `UNAUTHENTICATED`。
- 托盘角标在 Linux 无原生计数 API，仅用状态栏标题最佳努力（`set_title`），不保证所有面板显示；
  `screenshot` 能力如实报 `false`（契约无对应 action）。
- 若后续在有 GTK 的环境 `cargo check` 报出第 5 节所列 API 签名问题，按编译器提示修正即可，
  路由/目录/事件形状与本说明的静态结构不受影响。

---

## 7. 第三轮：锁白名单 + 密钥 AEAD 加密（本轮新增）

本轮只改 Rust 侧（`dispatch.inc`、`platform.inc`、`storage.inc`、`support_events.inc`
仅注释），未改 `apps/desktop-web`，未 commit/push。

### 7.1 锁策略三态表（`dispatch.inc::lock_policy`）

原 `lock_exempt(action_id) -> bool` 已替换为枚举：

```rust
enum LockPolicy { Allow, Deny(&'static str), Locked }
```

`dispatch_inner` 在 `core.is_locked()` 时 match：`Allow` 放行；`Deny(msg)` 回
`BridgeError::Forbidden(msg)`（**复用既有变体**，`support_state.inc` 的 `code()` 映射为
`FORBIDDEN`，不新造错误码）；`Locked` 走原 `BridgeError::Unauth` → `UNAUTHENTICATED`。

**清单 A — Allow（锁定时仍可用，基础操作）**

| action | 说明 |
|---|---|
| `security.unlock` / `security.lock` | 解锁/锁定（原豁免，语义不变） |
| `identity.session.projection` / `restore` / `logout` | 会话投影/恢复/退出（原豁免） |
| `secrets.status` | 凭据后端状态（只读，不读凭据值；原豁免） |
| `app.info` / `app.capabilities` | 应用信息/能力上报（原豁免） |
| `platform.window.minimize` / `toggle_maximize` / `close` / `fullscreen` | 窗口控制 |
| `platform.tray.set_badge` | 托盘角标 |
| `platform.notification.permission` / `request` | 通知权限查询/请求 |
| `platform.autostart.get` / `set` | 开机自启查询/设置 |
| `platform.shortcut.register` / `unregister` | 全局快捷键注册/注销 |
| `app.server.config.get` | 读取服务器配置（不含切换） |
| `app.connection.status` / `app.connection.reconnect` | 连接状态/重连 |

> 原豁免集合（`security.unlock/lock`、`identity.session.projection/restore/logout`、
> `secrets.status`、`app.info`、`app.capabilities`）语义全部保留；本轮新增 14 个 Allow。

**清单 B — DeniedExplicit（锁定时拒绝，回 `FORBIDDEN` + 逐字原因，不静默 UNAUTHENTICATED）**

| action | 锁定时 message（逐字） |
|---|---|
| `platform.notification.show` | 锁定状态下不弹通知（可能泄露消息内容），解锁后可用 |
| `platform.secrets.get` / `set` / `delete` | 锁定状态下不可读写凭据 |
| `platform.file.pick` / `read_chunk` / `save` | 锁定状态下不可访问本地文件 |
| `platform.clipboard.write` | 锁定状态下不可写剪贴板 |
| `app.server.config.set` | 锁定状态下不可切换服务器（会作废当前解锁会话） |

**清单 C — Default（其余全部维持锁定 → `UNAUTHENTICATED`）**

消息/会话、媒体上传下载、钱包/红包、联系人/关系、通话、动态/收藏/搜索、偏好、备份等业务
action 均不在 A/B 表内，锁定时由总入口回 `UNAUTHENTICATED`，仍受锁保护。

`capabilities` 的 `notes` 已加一条锁策略摘要，调用方无需读源码即可看到 A/B/C 口径。

### 7.2 密钥兜底改 AEAD 加密（`platform.inc`）

**落盘格式（明文 map 不再落盘）**

数据文件 `secrets-file.json` 只存信封：

```json
{ "v": 1, "alg": "ChaCha20Poly1305", "nonce": "<base64 12 字节>", "ct": "<base64 密文+Tag>" }
```

明文是 `{key: value}` 的 JSON map，经 ChaCha20Poly1305（AEAD，带完整性校验）加密；
AAD 固定为 `b"wxlike-desktop-secrets-v1"` 做用途绑定；**每次写入用 `rand` 生成新的 12 字节
随机 nonce**，不复用固定值。

**密钥来源分级（每步真实判断，绝不退回明文）**

1. **系统钥匙串可用**：`keyring` 读写成功 → `data.storage = "os_keychain"`（沿用既有逐操作探测）。
2. **keyring 不可用**：生成 32 字节随机主密钥，写入应用数据目录的独立文件 `secrets-file.key`
   （`crate::write_private`，Unix 0600，与数据文件分开），用它做 AEAD → `data.storage = "file"`
   （语义是"本地文件加密存储"，不是明文）。
3. **密钥文件/目录建不出来**（目录不可写等）：直接回 `NOT_IMPLEMENTED`，明确"无法安全持久化密钥"，
   **绝对不写明文**。

加密原语复用仓库已在依赖中的 `chacha20poly1305 = "0.10"`（与 `storage.inc` 备份信封同款
`ChaCha20Poly1305::new_from_slice` + `encrypt/decrypt` 用法），未新增 crate。

**旧明文迁移（就地、不残留、不覆盖用户数据）**

- 读到旧 `secrets-file.json`：若为无 `alg/nonce/ct` 信封字段的 JSON object（旧明文 map），
  先确保主密钥可用，再把明文 map 加密后**就地原子替换**为信封；迁移成功后磁盘无明文残留。
- 格式不认识（既非信封也非 object）、或 AEAD 解密校验失败（密文被篡改 / 密钥不匹配）：
  回 `NOT_IMPLEMENTED` 并说明"密文损坏或密钥不匹配"，**不**当成空 map 覆盖原文件。
- 密钥文件缺失但数据文件是密文：解密路径 `create=false`，回 `NOT_IMPLEMENTED`（不临时造密钥）。

**`data.storage` 三态与 `secrets.status`**

- `platform.secrets.get/set` 的 `storage` 如实报 `os_keychain` / `file`；无法持久化时 `NOT_IMPLEMENTED`。
- 旧 `secrets.status` action（`storage.inc::act_secrets_status`，settings_router，锁 Allow）新增
  `storage: "os_keychain"|"file"|"none"` 字段，`os_backed` 与 `os_keychain` 同源，`note` 按后端给说明；
  它只查状态、不读凭据值。
- `capabilities` 的 `secrets_os_backed` 启动探针结果**不变**：keyring 不可用即 `false`
  （`platform.secrets.*` 仍可走加密文件兜底，二者不矛盾：能力位表示"系统钥匙串"，storage 表示实际后端）。

### 7.3 第三轮静态验证（真实输出）

```text
rustfmt 解析（.inc 复制为 .rs，--emit stdout）：
  PARSE OK  src/core_bridge/dispatch.inc
  PARSE OK  src/core_bridge/platform.inc
  PARSE OK  src/core_bridge/storage.inc
  PARSE OK  src/core_bridge/support_events.inc
generate_handler! 命令数：3（core_dispatch / core_subscribe / core_capabilities，无新增命令、无 raw IPC）
cargo metadata --no-deps：exit=0
契约 24 action 臂+前缀+IMPLEMENTED 对账：PASS
锁策略：Allow 22（原 8 + 新增 14）、Deny 9 个 action（5 组）全部有路由臂；
        5 条 Deny 文案逐字命中；dispatch_inner 含 Allow/Deny/Locked 三分支；无 lock_exempt 残留。
```

cursor 审计（第 1 项）结论：`emit_core` 信封已带 `cursor{stream_id,cursor}`；`subscribe` 已支持
EventCursor 解析、补发、`gap/reason/refetch` 与回执 cursor；`commands::core_subscribe` 原样透传
`Option<Value>`；全仓 `core://event` 发射仅 `emit_core`（新事件）与 `subscribe` 补发重放（已登记信封）。
**无代码缺口**，仅在 `support_events.inc::emit_core` 补了审计注释，未改既有语义。

### 7.4 本轮新增未验证风险（具体）

1. **AEAD 加解密/迁移代码未经编译器与真机验证**：`chacha20poly1305 0.10` 的用法对照
   `storage.inc` 既有模式静态编写，但 `secrets_encrypt_map/decrypt_map` 的类型、AAD、base64、
   `rand` 调用未跑 `cargo check`；旧明文文件的就地迁移未在真实旧文件上执行。
2. **密钥文件权限**：`write_private` 仅在 Unix 置 0600；Windows 靠用户目录 ACL，未验证。
3. **密钥丢失/损坏不可恢复**：`secrets-file.key` 丢失或与密文不匹配时，`secrets.file` 解密回
   `NOT_IMPLEMENTED` 且不覆盖原文件，旧凭据无法解密（设计如此，需前端提示用户重新录入）。
4. **`secrets.status` 的 `file` 为乐观报告**：数据目录可解析即报 `file`，主密钥在首次 `set`
   时才生成；若目录只读，`set` 会在写密钥文件时 `NOT_IMPLEMENTED`，status 不会提前报错。
5. **锁 Deny 的前端联调未做**：`FORBIDDEN` 错误码经 `support_state.inc::code()` 静态确认，
   但前端对锁定态 FORBIDDEN 的文案/引导展示未联调；`app.connection.reconnect` 等 Allow action
   在锁定态的实际可用性未真机验证。
6. **cursor 补发逻辑本轮未改也未跑测试**：因 GTK 缺失 `cargo test` 无法运行，审计为源码静态结论。

---

## 8. 复现本轮替代验证的命令

```bash
cd /home/user/Doubao/chats/38455306599034882/wxlike-audit/ui/src-tauri
export PATH="$HOME/.cargo/bin:$PATH"

# 1) 语法解析（.inc 复制为 .rs；PARSE OK = 能解析）
mkdir -p /tmp/wxlike-fmt && for f in src/core_bridge/platform.inc src/core_bridge/server.inc \
  src/core_bridge/media.inc src/core_bridge/dispatch.inc src/core_bridge/support_state.inc \
  src/core_bridge/types.inc src/app_state/connection.rs src/app_state/hub.rs \
  src/app_state/events.rs tests/catalog_drift.rs; do
  cp "$f" "/tmp/wxlike-fmt/$(echo $f | tr '/' '_').rs"
  rustfmt --edition 2021 --emit stdout "/tmp/wxlike-fmt/$(echo $f | tr '/' '_').rs" >/dev/null \
    && echo "PARSE OK  $f" || echo "PARSE FAIL $f"
done

# 2) 依赖解析（不需要 GTK）
cargo metadata --no-deps --format-version 1
cargo fetch

# 3) 命令面 / 默认基址收敛
sed -n '/tauri::generate_handler!/,/]/p' src/lib.rs
grep -rn "127.0.0.1:8099" src/

# 4) 环境限制证据（exit=1 = 缺 pkg-config 包）
pkg-config --exists webkit2gtk-4.1; echo $?
pkg-config --exists gtk+-3.0; echo $?
```

---

## 9. 第四轮：cursor 跨重启持久化 + 密钥存储边界 + 插件 API 核对（本轮新增）

> **本机无 webkit2gtk（apt 源连不通、缺 `libwebkit2gtk-4.1-dev`/`libgtk-3-dev`），
> `ui/src-tauri` 未能 `cargo check`/`cargo test`；以下为已做的替代验证（rustfmt 解析 +
> 静态对账 + `cargo metadata`）与未验证风险点清单。静态检查不冒充编译通过。**
> 本轮只改 `ui/src-tauri/**` 与本文档；不 commit、不 push；未动 `apps/desktop-web`。

### 9.1 cursor 跨重启持久化（第 1 项）

**复用 `LocalStore`（`store.rs` 的 `messages.db`，同一条连接 + 内部 Mutex），不另起连接。**
新增两张表，DDL 写在 `LocalStore::open()` 的 `execute_batch` 里，`CREATE TABLE IF NOT EXISTS`
对老库**首次打开自动建表**，无需手动迁移、不升 `PRAGMA user_version`（`LOCAL_SCHEMA_VERSION` 仍为 1，
新表与既有 `local_messages/secret_ttls/core_kv` 并列）：

```sql
CREATE TABLE IF NOT EXISTS core_event_journal (
    scope         TEXT NOT NULL,          -- 当前服务器基址（归一化）；换服务器隔离
    stream_id     TEXT NOT NULL,          -- 固定 "core"（EVENT_STREAM_ID）
    seq           INTEGER NOT NULL,
    event_id      TEXT NOT NULL DEFAULT '',
    envelope      TEXT NOT NULL,           -- 当初 emit 的完整信封 JSON（原样重放，不重建）
    created_at_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (scope, stream_id, seq)
);
CREATE INDEX IF NOT EXISTS idx_core_event_journal_time
    ON core_event_journal(scope, stream_id, created_at_ms);
CREATE TABLE IF NOT EXISTS core_cursor_watermark (
    scope         TEXT NOT NULL,
    stream_id     TEXT NOT NULL,
    epoch         TEXT NOT NULL DEFAULT '',
    seq           INTEGER NOT NULL DEFAULT 0,   -- 最新水位；清理事件行时绝不动此表
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (scope, stream_id)
);
```

**保留策略（常量写死在 `support_persist.inc`，启动/首次开库执行一次）：**

- `CORE_JOURNAL_KEEP_EVENTS = 2000`（每 scope/stream 最多保留 2000 条，超出按 seq 删最旧）。
  理由：事件是 UI 投影增量，内存环形日志只留 512 条（`JOURNAL_CAP`）；持久层为跨重启补发留
  更多余量，2000 条 × 约 1KB ≈ 2MB/服务器，足以覆盖重启/刷新漏事件又不让 messages.db 膨胀。
- `CORE_JOURNAL_MAX_AGE_MS = 7 * 24 * 3600 * 1000`（最多保留 7 天，超期按 `created_at_ms` 删）。
  理由：事件流只服务"断线/重启后补最近增量"，超过 7 天的增量早已被消息/会话分页覆盖。
- 清理在 `after_local_open_maintenance`（`ensure_local` 首次 `local_open` 成功后）执行；
  **只删 `core_event_journal` 行，不删 `core_cursor_watermark`**，最新水位保留，重启游标不回退。

**写入时机与并发（`emit_core` → `persist_event_async`）：**

- `emit_core` 同步登记内存 journal、`app.emit` 派发后，调用 `persist_event_async`
  **spawn 后台线程**落盘，不阻塞事件派发。
- 写线程只持有 `Arc<Mutex<Option<LocalStore>>>`；实际写由 `LocalStore` 内部 Mutex 串行。
- 事件行 `INSERT OR IGNORE`（异步重试/重复 seq 幂等）；水位用 `INSERT ... ON CONFLICT DO UPDATE
  SET seq = MAX(...)` 单调 upsert，并发乱序完成也不会让水位回退。
- 写失败 `core.record_persist_failure()`（`persist_health=false` + `persist_failures` 计数），
  不静默丢；订阅回执在持久层不可用/损坏时回 `persisted:false` + `journal_lost`。
- **回执 `persisted` 最终口径**（`subscribe_reply`）：`persisted = replay.persisted && core.persist_available()`。
  即既要本次确实从 SQLite 补发（`replay.persisted`），也要持久化写入当前健康；最近一次异步落盘失败会把
  `persist_health` 置 false，此后即便读到旧行也不在回执里乐观报 true（写失败必须在回执体现为 `persisted=false`），
  下一次成功 `core_event_append` 经 `record_persist_ok` 复位。

**重启补发（`subscribe` 跨 epoch → `persisted_resume`）决策表：**

| 情况 | 回执 gap/reason | persisted | 行为 |
|---|---|---|---|
| 本地库打不开 / 水位或事件查询报错（损坏） | `journal_lost` | false | 不假装续上，前端重拉投影 |
| 持久层健康但该 scope 无水位（换服务器清过/首次升级） | `stream_reset` | false | 无跨重启历史，前端重拉 |
| 游标 seq > 持久水位 | `cursor_ahead` | false | 状态不可信，重拉 |
| 游标早于现存最旧事件（被条数/时间清理） | `retention_expired` | true（读到了保留尾部） | 仍补发保留窗口内 `seq>cursor` 的事件 |
| 正常 | 无 gap | true | 从 SQLite 取原始信封逐条 `app.emit` |

**`AppState` 未接线 vs 真实库槽为空（避免把测试环境误报成持久层损坏）：**

- `app.state::<AppState>()` 取不到（仅 `tauri::test::mock_app()` 的单测 `boot()` 只 `manage(CoreState)`，
  持久化子系统未接线）→ 沿用第三轮诚实口径回 `stream_reset`（内存 journal 随进程消失），
  既有的 `tests/core_events_resume.rs::a_cursor_from_a_previous_boot_reports_a_gap_instead_of_lying`
  （mock 双进程、无 DB）仍断言 `reason=="stream_reset"`，不被本轮改成 `journal_lost`。
- 真实应用在 `lib.rs` 始终 `manage(AppState)`；若 `AppState` 存在但 `local_arc()` 槽为 `None`
  （未开库 / 开库失败）→ 才是契约意义上的"持久层缺失"，回 `journal_lost`，绝不假装续上。

- 补发的是**当初落盘的信封 JSON**（`serde_json::from_str` 后原样 `app.emit("core://event", …)`），
  不重新生成 `event_id`/`cursor`；同进程内补发仍走 `resume_at`（内存 journal + 去重），语义不变。
- 回执字段不变（`subscribed/stream_id/cursor/head/replayed/replayed_from/replayed_to/gap/reason/refetch`），
  **新增可选 `persisted: boolean`**（最终值 = `replay.persisted && persist_available()`：重启真补发且写入健康为 true；
  同进程内存补发/冷订阅/最近落盘失败为 false）。
- 重启后回执 `head`/`cursor` 以持久水位为准（`Replay.head`），而非新进程内存的 0。

**seq 单调：** 进程内 `event_seq` 重启后从 1 重新数，会与旧事件行主键 `(scope,stream,seq)` 冲突，
导致新事件被 `INSERT OR IGNORE` 丢弃。`after_local_open_maintenance` 开库后用
`core_watermark_max_seq()` 取全 scope 最高水位，`core.advance_event_seq_to(max)`（`fetch_max(max+1)`）
把计数器抬到持久水位之上。

**清理边界（scope = 归一化服务器基址）：**

- `app.server.config.set`（`server.inc`）：切换前记 `old_base`，`set_server` 后
  `clear_persisted_scope(old_base)` 与 `clear_persisted_scope(new_base)` 都清，杜绝跨服务器事件流混用；
  清理发生在 reconnecting 事件落盘之前。
- 退出登录 / 换号：`sign_out_confirmed`（`identity.session.logout` 与 `identity.qr_login.switch_account`
  共用）调 `clear_all_persisted_scopes` 清全部 scope。
- `security.lock` **不清**（锁不是会话边界，锁内事件流仍要可续）。

**生效时机限制（如实说明）：** `LocalStore` 在登录/restore 的 `ensure_local` 才打开
（`AppState::bootstrap` 只用只读短连接读 `server.base_url`），故事件持久化在登录后生效；
登录前事件仅存内存，进程重启如实回 `stream_reset`/`journal_lost`。

### 9.2 密钥存储边界加固（第 4 项）

- **目录分离 + 权限隔离：** 密文仍在数据目录 `<app_config_dir>/secrets-file.json`（`write_private` 0600）；
  主密钥移到独立子目录 `<app_config_dir>/keys/secrets-file.key`，`keys/` 目录在 unix 下
  `create_dir_all` 后 `set_permissions(0o700)`，密钥文件 `write_private` 0600。同根不同目录 + 权限隔离。
- **Windows ACL（`#[cfg(target_os = "windows")]`）：** 新建密钥后 `apply_windows_key_acl` 执行
  `icacls <key> /inheritance:r /grant:r "<USERNAME>:F"` 去掉继承并只授予当前用户完全控制；
  失败经 `core.record_secrets_acl(SecretsAclStatus{ok:false,error})` 记账，`capabilities` notes
  追加"ACL 收紧失败，不得假设已生效"，**不假装 ACL 生效**。
- **缺失 / 损坏严格区分，绝不覆盖：**
  - 密文存在但密钥文件缺失 → `NOT_IMPLEMENTED`「密钥文件缺失，已有密文无法解密；不会覆盖或重置」；
  - 密钥存在但 AEAD 校验失败 → `NOT_IMPLEMENTED`「密文损坏或密钥不匹配；不会覆盖或重置（AEAD 校验失败）」；
  - 两种情况都不删文件、不当空 map、不重新生成密钥覆盖用户数据。
- **`data.storage` / `secrets.status` 四态（运行时真实结果，不乐观）：**
  `os_keychain | file | unknown | none`。`secrets_backend_status` 顺序：
  1. keyring 启动探测成功 → `os_keychain`；
  2. 本进程已成功读写文件后端（`CoreState.secrets_runtime` 记账）→ `file`；
  3. 尚未成功读写但数据目录可解析 → `unknown`（密钥文件可能还没生成，不能提前报 file）；
  4. 数据目录都不可解析 → `none`。
  `platform.secrets.get` 无值且无成功历史时 `storage` 取上述状态（unknown）；`set`/`delete`
  成功后才 `record_secrets_backend(file)`；keyring 成功记 `os_keychain`。`secrets.status` 同步该口径并加 unknown 说明。
- **`data.storage` 动作名映射（重要，避免臆造未登记 action）：** 冻结 action 目录
  （`apps/desktop-web/src/shell/core-contract.ts`）里**没有**字面量 `data.storage` action；前端数据存储状态走
  `storage.status`（`ACTIONS.storageStatus`，`StorageStatus` 类型）。因此契约第四轮的"`data.storage` 同口径"
  落地为：`act_storage_status`（`storage.inc`）在原有 `cache_bytes/message_bytes/media_bytes` 之外新增
  **`storage` 字段**，值直接取自 `secrets_backend_status(app, core)`，与 `secrets.status.storage` 同源同序
  （`os_keychain/file/unknown/none`）。未新增 `data.storage` 路由臂（否则会触发 `catalog_drift` 路由==目录对账，
  且前端无调用方）。若后续契约确需独立 `data.storage` action，需同时改 `support_state.inc` 目录、`dispatch.inc`
  路由与前端 `core-contract.ts`（本轮按约束不动 `apps/desktop-web`）。
- **无明文落盘：** 仍为 ChaCha20Poly1305 AEAD（`{v:1,alg,nonce,ct}`），每次写入新随机 nonce；
  第三轮的旧明文 JSON 就地加密迁移保留（读出明文 → 生成/复用主密钥 → 加密原子写回，失败不覆盖原文件）。

### 9.3 插件 API 核对（第 5 项，对照 `~/.cargo/registry/src/...` 真实源码）

| 风险点 | registry 源码依据（文件:行） | 改成什么 | 是否仍无法编译验证 |
|---|---|---|---|
| `try_state` 泛型与插件状态类型 | global-shortcut `GlobalShortcut<R>` 结构 `tauri-plugin-global-shortcut-2.4.1/src/lib.rs:104`，插件 setup 内 `app.manage(GlobalShortcut{..})` `:507`，扩展 trait 用 `self.state::<GlobalShortcut<R>>()` `:309-312`；dialog `Dialog<R>` `tauri-plugin-dialog-2.9.0/src/desktop.rs:27`、init 返回 `Dialog(app.clone())` `:20-22`；clipboard `Clipboard<R>` `tauri-plugin-clipboard-manager-2.5.0/src/desktop.rs:22`、`write_text` `:47` | 探测统一用 `app.try_state::<GlobalShortcut<R>>()` / `Dialog<R>` / `Clipboard<R>`；三者均 `Send + Sync + 'static`，无额外 trait 约束。 | 是（缺 webkit2gtk，未 rustc 类型检查） |
| tray 初始化时机（run 前 build 不合法/不可靠） | `TrayIconBuilder::build` `tauri-2.13.0/src/tray/mod.rs:466` → `build_inner`→`icon.register` `:456`；`TrayIcon` 引用计数、最后句柄 drop 移除 `:472-474` | 删除 `lib.rs` 中 `.build()?` 后、`app.run()` 前的探测块；改为首次 `core_capabilities` 懒探测 `ensure_platform_caps`（此时插件 setup 已完成、事件循环在跑）。`probe_tray_icon` 经 `app.run_on_main_thread` 派主线程 `build`+`drop`，`recv_timeout(2s)` 超时按 false。 | 是（未在有托盘桌面环境实跑） |
| keyring 探测阻塞 D-Bus | `keyring::Entry::set_password` `keyring-3.6.3/src/lib.rs:402`（无 Secret Service 时可能阻塞 D-Bus 握手） | `spawn_keyring_probe` 后台线程探测，完成后 `set_secrets_os_backed` 回填，不阻塞 capabilities；`probe_keyring_os_backed` 先 `keyring_dbus_precheck`（linux：有 `DBUS_SESSION_BUS_ADDRESS` 或 `/run/dbus/system_bus_socket` 才继续，否则立即 false）。 | 是（无 D-Bus/Secret Service 运行时） |
| 插件 setup 时机导致 try_state 误报 false | 同上：global-shortcut/dialog/clipboard 状态在各自 `.setup()` 钩子才 `manage`（`lib.rs:507`、`desktop.rs:20`、clipboard setup） | 懒探测在首次 `core_capabilities`（webview 已加载、setup 完成）执行，`try_state` 命中即插件初始化成功；未命中报 false 且对应 action 继续 NOT_IMPLEMENTED。 | 是 |
| cfg 守卫与 Cargo features | `tauri = { version="2.13", features=["tray-icon"] }`（`Cargo.toml:13`）；`Cargo.lock` 锁定 tauri 2.13.0 + notification 2.8.1 / autostart 2.7.0 / global-shortcut 2.4.1 / dialog 2.9.0 / clipboard 2.5.0 | Windows ACL 用 `#[cfg(target_os="windows")]`；linux D-Bus 预检 `#[cfg(target_os="linux")]`、其它平台 `true`；tray feature 已开。`tauri-plugin-autostart::init(MacosLauncher::LaunchAgent, Some(vec![..]))`（`autostart-2.7.0/src/lib.rs:281`）的 `MacosLauncher` 为跨平台枚举，无需 cfg。 | 是（Windows 分支本机不编译） |
| notification 权限探测 API | `NotificationExt::notification` `tauri-plugin-notification-2.8.1/src/lib.rs:279-300`；`permission_state` `src/desktop.rs:205` | `app.notification().permission_state()`，仅 `Granted/Denied/Prompt` 算就绪，`Err`/`Unsupported` 报 false。 | 是 |

### 9.4 第四轮静态验证（真实输出，2026-12-05）

**语法级（.inc 复制为 .rs 后 `rustfmt --edition 2021 --emit stdout`，解析失败会报错）：**

```
OK  dispatch.rs  platform.rs  server.rs  storage.rs  support_events.rs
OK  support_persist.rs  support_session.rs  support_state.rs  support_subscribe.rs
OK  src/store.rs  src/commands.rs  src/lib.rs  tests/catalog_drift.rs
```

**依赖能解析（不需要 GTK）：**

```
cargo metadata --no-deps --format-version 1   → exit=0
```

**命令面（仍只有 3 个 Tauri 命令，无 raw IPC）：**

```
tauri::generate_handler![
    commands::core_dispatch,
    commands::core_subscribe,
    commands::core_capabilities,
]
注册命令计数 = 3
grep invoke_handler|tauri::ipc|eval( 于 src/core_bridge、src/commands.rs → none
```

**契约 action 对账（行级解析 `support_state.inc` 数组 + `dispatch.inc` 路由臂）：**

```
IMPLEMENTED_ACTIONS = 140；STUBBED_ACTIONS = 1（wallet.redpacket.list，单行声明）
IMPLEMENTED ∩ STUBBED = 空
140 项全部有路由：精确臂 / `|` 分组臂（如 platform.secrets.get|set|delete）/
  platform.window.* 等前缀臂；STUBBED 的 wallet.redpacket.list 亦有臂（dispatch.inc:278）
dispatch 臂不在 IMPL∪STUBBED：无（wallet.redpacket.list 属 STUBBED）
新增符号 persisted/journal_lost/retention_expired/core_event_journal/
core_cursor_watermark/ensure_platform_caps/spawn_keyring_probe/
apply_windows_key_acl/clear_all_persisted_scopes/clear_persisted_scope/
after_local_open_maintenance/SecretsBackend::Unknown/storage.status.storage → 全部 OK
```

**收尾复跑（2026-12-05 第四轮最后一次编辑后）：**

```
10 个 .inc 复制到 /tmp/fmt4/*.rs 后 rustfmt --edition 2021 --emit stdout：parse fail=0
cargo metadata --no-deps --format-version 1：exit=0
generate_handler 恰好 core_dispatch/core_subscribe/core_capabilities = 3
src/core_bridge 与 src/commands.rs 无 tauri::ipc / .eval( / invoke_handler 裸 IPC
store.rs 新增 params! 长行已 rustfmt 格式化（仅格式，无逻辑改动）
```

> 注：`rustfmt --check src/lib.rs` 会顺带检查到既有 `src/app_state/auth.rs` 末尾一个空行的格式差异
> （第三轮遗留、非本轮文件）；本轮自检口径是"`.inc`/`.rs` 能被 rustfmt 解析"，不是全仓 `--check` 零 diff。

**环境限制证据：** `pkg-config --exists webkit2gtk-4.1` → exit=1（缺包，`cargo check` 必败于 gdk-sys/pkg-config，非代码问题）。

### 9.5 本轮仍未编译/运行验证的风险点（具体，不含"未测试"含糊表述）

1. 缺 webkit2gtk-4.1/gtk+-3.0，`cargo check`/`cargo test` 无法运行；下列仅经 rustfmt 解析与静态 grep，**未经 rustc 类型检查**：
   - `tauri-plugin-*` 2.x 的 Rust API 名称/签名（`try_state` 泛型、`AppHandle::run_on_main_thread`、
     `TrayIconBuilder::build`、`NotificationExt::notification`、`tauri_plugin_autostart::ManagerExt::autolaunch`
     （`platform.inc` 顶部 `use ...ManagerExt as AutostartExt`，调用 `app.autolaunch()`））虽对照 registry 源码，仍可能有 trait/生命周期细节编译错误。
   - `tauri::plugin::PermissionState` 路径与 `tauri::Emitter`/`Manager` 导入在 include! 拼装下的可见性未编译确认。
2. tray 探针在 Linux 主线程 `build`+`drop` 的运行时行为、`recv_timeout(2s)` 是否足够，未在有托盘的桌面环境验证；超时按 false 处理可能在慢机器上误报 tray=false。
3. keyring 后台线程 + D-Bus 预检在真实无 Secret Service 的 Linux 上的耗时/行为未验证；预检是启发式
   （`/run/dbus/system_bus_socket` 存在不代表会话总线/Secret Service 可用），后台线程仍可能长时间阻塞（detached，不卡启动）。
4. Windows `icacls` 分支仅 `#[cfg(target_os="windows")]`，本机 Linux 不编译；命令参数、`USERNAME` 取值、
   中文用户名/空格路径的引号处理未在 Windows 实跑；ACL 失败记账路径未实跑。
5. SQLite 新表 DDL、rusqlite 0.41 的 `params!`/`ON CONFLICT ... MAX()`/同表子查询 DELETE 语法未编译运行；
   老库 `CREATE TABLE IF NOT EXISTS` 自动建表与 `user_version` 不升级的行为未实跑。
6. 跨重启补发端到端（emit→异步落盘→进程重启→`core_subscribe` 原信封重放、`persisted` 字段、
   `journal_lost`/`retention_expired`/`cursor_ahead` 分支）未跑集成测试（`cargo test` 同样被 GTK 阻塞）。
7. `event_seq` 开库 `fetch_max` 抬升与异步落盘乱序完成的并发交互仅静态推理，未压测；极端并发下水位 MAX 与 seq 计数的一致性未运行验证。
8. 首次 `core_capabilities` 在 async 命令线程同步等待 tray 主线程回执（最多 2s）的线程模型未在真实 Tauri 运行时验证；若主线程被占用可能拖慢首次能力回执。

### 9.6 复跑本轮替代验证

```bash
cd /home/user/Doubao/chats/38455306599034882/wxlike-audit/ui/src-tauri
export PATH="$HOME/.cargo/bin:$PATH"

# 1) 语法解析（.inc 复制为 .rs；无输出错误即能解析）
mkdir -p /tmp/fmt4 && for f in support_state support_events support_subscribe support_persist \
  support_session platform storage dispatch server; do
  cp "src/core_bridge/$f.inc" "/tmp/fmt4/$f.rs"
  rustfmt --edition 2021 --emit stdout "/tmp/fmt4/$f.rs" >/dev/null && echo "OK $f"
done
for f in src/store.rs src/commands.rs src/lib.rs tests/catalog_drift.rs; do
  rustfmt --edition 2021 --emit stdout "$f" >/dev/null && echo "OK $f"
done

# 2) 依赖解析（不需要 GTK）
cargo metadata --no-deps --format-version 1 >/dev/null; echo "metadata exit=$?"

# 3) 命令面（必须恰好 3 个）
sed -n '/tauri::generate_handler!/,/]/p' src/lib.rs
sed -n '/generate_handler!\[/,/\]/p' src/lib.rs | grep -oE 'commands::[a-z_]+' | sort -u | wc -l

# 4) 环境限制（exit=1 = 缺 webkit2gtk，cargo check 必败，非代码问题）
pkg-config --exists webkit2gtk-4.1; echo $?
```

## 10. 第六轮：锁策略编译期 codegen + watermark.clear 账号级 scope（本轮新增）

> 冻结契约见 `/home/user/.doubao/agent_mode/workspace/desktop-bridge-contract.md`「## 五、第六轮冻结契约」。
> 本轮只写 `ui/src-tauri/**` 与 `scripts/check-lock-policy.mjs`；`apps/desktop-web/**` 与 `.gitignore`
> 由并行前端子代理负责，本轮零写入。未 commit / 未 push，HEAD 仍为 `985d08d`。

### 10.1 锁策略改编译期强制（Rust 侧 codegen）

唯一事实源仍是仓库级 `contracts/lock-policy.json`（`version:1`、`allow` 23、`deny` 9、`deny_prefixes` 2；
reason 为中文原句，前后端不得改写）。第六轮把第五轮的"编译期 include_str! + 运行时 OnceLock 解析 +
解析失败 fail-closed"整体替换为**构建期 codegen**，形状错误在 `cargo check`/`cargo build` 阶段直接挂。

- **`ui/src-tauri/build.rs`**（`main()` 末尾调 `generate_lock_policy()`）：
  - 用 `CARGO_MANIFEST_DIR` 拼 `../../contracts/lock-policy.json` 绝对路径读取，`serde_json` 解析；
  - 生成前校验，任一不合法即 `panic!`（错误信息带 JSON 绝对路径与具体原因）：顶层必须是对象、
    `version` 必须是数字且 `== 1`、`allow` 为非空字符串数组且无重复、`deny`/`deny_prefixes` 为对象数组且
    `action`/`prefix`+`reason` 均为非空字符串且各自无重复、`allow ∩ deny` 必须为空；未知顶层字段仅
    `cargo:warning=` 告警不阻断；
  - 合法时写 `$OUT_DIR/lock_policy_generated.rs`，**只含四个 `pub const`**：
    `LOCK_POLICY_VERSION: u32`、`LOCK_ALLOW: &[&str]`、`LOCK_DENY: &[(&str,&str)]`、
    `LOCK_DENY_PREFIXES: &[(&str,&str)]`（字符串经 `{:?}` 转义，中文原样保留）；
  - 打印 `println!("cargo:rerun-if-changed=<JSON 绝对路径>")` 与 build.rs 自身路径，改 JSON 即触发重编；
  - `Cargo.toml` 的 `[build-dependencies]` 独立新增 `serde_json = "1"`（build script 单独编译，
    不与 `[dependencies]` 混用）。
- **`ui/src-tauri/src/core_bridge/dispatch.inc`**：
  - 删除 `include_str!(...lock-policy.json)`、`LockPolicyFile/LockDenyEntry/LockPrefixEntry`、
    `LockPolicyTable`、`OnceLock<LockPolicyTable>`、`lock_policy_table()`、`lock_policy_load_error()`
    与"解析失败全 Locked"运行时兜底；
  - 改为私有模块内嵌生成物再 `use`：
    ```rust
    mod lock_policy_generated {
        include!(concat!(env!("OUT_DIR"), "/lock_policy_generated.rs"));
    }
    use lock_policy_generated::{LOCK_ALLOW, LOCK_DENY, LOCK_DENY_PREFIXES, LOCK_POLICY_VERSION};
    ```
  - `LockPolicy::{Allow, Deny(&'static str), Locked}` 三态与判定顺序（**allow → deny → deny_prefixes → Locked**）
    完全不变，reason 直接取生成常量；`lock_policy()` 函数体不再出现任何 action 字面量；
  - `capabilities()` 的锁策略 note 改为上报 codegen 版本 `v{LOCK_POLICY_VERSION}`，并删除运行时
    parse_error 暴露块。无 `#[allow]`、无运行时 panic 兜底。
- **`scripts/check-lock-policy.mjs`** 升级为"codegen 已生效"的额外守卫（不再是唯一防线）：
  - JSON 自洽 + **冻结条数 23/9/2**；
  - Rust 硬校验：`dispatch.inc` 无运行时解析残留（`include_str!`/`serde_json::from_str`/`OnceLock`/
    `LockPolicyTable`/`lock_policy_table`/`parse_error`/`LOCK_POLICY_JSON`/`LockPolicyFile`）、
    确实 `include!` 生成物并 `use` 三常量、`lock_policy()` 函数体只查生成常量且无 action 字面量；
    `build.rs` 含四常量/`rerun-if-changed`/`panic!`/`CARGO_MANIFEST_DIR`/`OUT_DIR`；`Cargo.toml`
    `[build-dependencies]` 含 `serde_json`；全 `ui/src-tauri/src` 不得硬编码 deny 中文 reason；
  - 前端 codegen（`scripts/gen-lock-policy-ts.mjs` + `apps/desktop-web/src/generated/lock-policy.ts`）
    归并行前端轮：默认只 WARN（保证本脚本 `exit 0`），`--strict-frontend` 才硬校验 shell 引用 generated、
    无硬编码 action 字面量、并以 `gen-lock-policy-ts.mjs --check` 比对 TS 生成物与 JSON 一致。

### 10.2 `app.connection.watermark.clear` 账号级 scope

**scope key 编码（冻结）**：`server_base_url + "\n" + account_user_id`；账号未知（未登录/投影缺失/空串）
时账号段固定为 `"-"`。"账号列"定义为 `substr(scope, instr(scope, char(10)) + 1)`（首个换行之后的全部字符），
**禁止 `LIKE '%...'` 匹配账号**（会误中服务器 URL 子串）。

- **`ui/src-tauri/src/store.rs`**：
  - `core_scope_clear(scope) -> (watermarks, events)` **保留**（单键精确删）；
  - 新增 `core_account_scopes_clear(account) -> (watermarks, events, scopes)`：按账号列删该账号在所有
    服务器上的 scope；先对水位表 ∪ 事件表 `UNION` 统计 distinct scope 数，再先删事件表后删水位表；
  - `core_all_scopes_clear() -> (watermarks, events, scopes)`：先统计 distinct scope（水位 ∪ 事件），
    再全删，返回真实 scope 数；
  - 新增 `core_legacy_scope_cleanup() -> (watermarks, events)`：删 `instr(scope, char(10)) = 0` 的第五轮
    旧行（只有服务器基址、无换行+账号段），幂等；旧行无法归属账号，清掉等价一次性 `stream_reset`，
    不许假装续上。
- **`support_persist.inc`**：
  - 新增纯函数 `persist_scope_key(server_base, Option<&str>) -> String`（未知账号归一 `"-"`）；
    `persist_scope(app)` 改为从 `AppState.http_base()` + `CoreState.account_user_id()` 同源拼 key；
  - 事件落盘 `persist_event_async`、重启补发 `persisted_resume`（入参 scope 由 `support_subscribe.inc`
    以 `persist_scope(app)` 传入）、开库保留清理 `after_local_open_maintenance`、换服务器
    `clear_persisted_scope`、水位清理 `clear_watermarks_for_request` 全部使用"当前 server + 当前账号"key；
  - `after_local_open_maintenance` 开库时先调 `core_legacy_scope_cleanup()` 并在删除条数 >0 时
    `eprintln!` 记录（一次性 stream_reset），再抬 event_seq、做当前 scope 保留清理；
  - 原 `clear_all_persisted_scopes(app)` 改为 `clear_account_persisted_scopes(app, account: Option<&str>)`：
    账号已知走 `core_account_scopes_clear`，账号未知退化 `core_all_scopes_clear`。
- **`support_state.inc`**：新增 `pub(crate) fn account_user_id(&self) -> Option<String>` 只读访问器
  （读 account JSON 的 `user_id`，空串归一 `None`），供持久层与清理端同源取账号。
- **`server.inc` `act_app_server_config_set`**：在 `state.set_server(...)` **之前**捕获 `old_account`；
  `set_server` 后清 `(old_server, account)` 与 `(new_server, account)` 两个精确 key
  （`persist_scope_key` + `clear_persisted_scope`），再发 reconnecting 事件。
- **`support_session.inc` `sign_out_confirmed`**：在 `core.clear_account()` **之前**捕获
  `account_user_id`（clear_account 会清空内存投影，之后只能退化全清）；改调
  `clear_account_persisted_scopes(app, account_user_id.as_deref())`。`security.lock` 仍不清（锁不是会话边界）。
- **回执形状冻结**：
  `{ cleared: true, scope: "current"|"all", server: string|null, account: string|null, watermarks: number, events: number, scopes: number }`
  - `current`：server=当前基址、account=当前账号（未知 `null`）、只清 server+account 精确一个 key、`scopes=1`；
  - `all`：server/account 均 `null`、`scopes`=实际清掉的 distinct scope 数；
  - 持久层未打开 / 写失败仍回 `NOT_IMPLEMENTED`（明确中文原因），**绝不回 `cleared:false`**；
  - 仍只走 `core_dispatch`，不新增 raw IPC / Tauri 命令（命令面仍恰好 3 个）。

### 10.3 本轮自检（真实输出，2026-12-06，VM 7.9Gi 无 swap）

- `cargo check --manifest-path ui/src-tauri/Cargo.toml --all-targets`：**exit 0、0 error**
  （第六轮首次 r6 `Finished dev profile in 2m 47s`；恢复 JSON 后最终复跑 `2m 35s`；仅剩既有 warning）。
- **编译期强制负向验证（亲验）**：备份 `contracts/lock-policy.json` 后仅把 `version` 由 1 改 2
  （`diff` 确认只动第 2 行），`cargo check` **exit 101**，build script 失败：
  `锁策略 JSON version 必须为 1（/home/user/Doubao/chats/38455306599034882/wxlike-audit/ui/src-tauri/../../contracts/lock-policy.json），实际 2`，
  日志含 `cargo:rerun-if-changed=.../contracts/lock-policy.json`；用备份恢复后 `diff` 逐字节一致、
  `version=1`，复跑 `cargo check` exit 0。
- `node scripts/check-lock-policy.mjs`：**exit 0**，打印 `allow=23 deny=9 deny_prefixes=2` 与
  `Rust codegen：build.rs 编译期生成 + dispatch.inc include! 生成物（无运行时解析残留）`。
- 串行测试（`-j 1`，避免并行 rust-lld 单进程 ~4.1GB 叠加 thrash；不跑 `-j 2` 以上全量链接）：见 10.4。
- **环境修复（VM 轮次间疑似重建）**：`/home/user` 与 `~/.cargo` 保留，但 `/usr` 系统开发包与 `/tmp`
  被重置（第五轮装的 `libgtk-3-dev`/`libwebkit2gtk-4.1-dev`/`libsoup-3.0-dev`/`libayatana-appindicator3-dev`
  消失，仅剩运行时 `libgtk-3-0`、`librsvg2-dev`、`libssl-dev`）。`cargo check` 不链接故始终 exit 0，
  但 `cargo test --lib` 链接报 `rust-lld: unable to find library -lgdk-3 / -lwebkit2gtk-4.1 / -lgtk-3 /
  -latk-1.0 / -lsoup-3.0 / -ljavascriptcoregtk-4.1`。按既定授权执行
  `sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libsoup-3.0-dev`
  （apt 源被重置回 archive.ubuntu.com，先备份 `/etc/apt/sources.list` 为 `/etc/apt/sources.list.bak-r6`，
  再切回 `http://mirrors.aliyun.com/ubuntu` 的 jammy main/restricted/universe/multiverse + updates/backports/security，
  `apt-get update` 约 4s 完成；装后 `pkg-config --exists` 对 gtk+-3.0、webkit2gtk-4.1、libsoup-3.0、
  ayatana-appindicator3-0.1、librsvg-2.0 均 OK，`libgdk-3.so`/`libwebkit2gtk-4.1.so`/`libsoup-3.0.so` 就位）。
  openssl 走 vendored 源码，无需额外系统 libssl。
- 未 commit/push；未改 `apps/desktop-web/**`（前端 codegen 由并行子代理落地，脚本默认 WARN）。

### 10.4 串行定向测试结果（2026-12-06，TEST_R6_EXIT=0）

VM 7.9Gi 无 swap，沿用第五轮 `-j 1` 串行（不并行链接，避免 rust-lld 单进程约 4.1GB 叠加 thrash）：

```bash
cargo test --manifest-path ui/src-tauri/Cargo.toml \
  --test catalog_drift --test lock_gate --test core_bridge_e2e --lib \
  -j 1 -- --test-threads=2
```

- lib 单测 **13 passed / 0 failed**；
- `tests/catalog_drift.rs` **8 passed**（含能力目录↔路由对账、IMPLEMENTED parity、共享处理器白名单；
  新 `dispatch.inc` 的 codegen `include!` 文本被源码解析器正常接受）；
- `tests/core_bridge_e2e.rs` **3 passed**（full_chain_login_send_receive_restart、
  capabilities_and_unimplemented_are_honest、qr_login_flow_against_real_server；账号级 scope key 改造后
  登录/收发/重启补发链路仍绿）；
- `tests/lock_gate.rs` **2 passed**（lock_gate_blocks_sensitive_actions_until_unlocked 验证 codegen 生成的
  `LOCK_ALLOW/LOCK_DENY/LOCK_DENY_PREFIXES` 运行时判定正确；server_switch_drops_the_old_bearer）。

合计 **26 passed / 0 failed / 0 ignored**。其余 15 个集成测试目标已由 `cargo check --all-targets`
（exit 0）完成类型检查，本轮未逐一执行（VM 内存/链接时间限制）；未改任何测试期望值、未跳过测试。

## 11. 第七轮 A：匿名水位迁移 + watermark.clear account scope + 锁策略校验共享（本轮新增）

冻结契约：`/home/user/.doubao/agent_mode/workspace/desktop-bridge-contract.md` 末尾「## 六、第七轮（A 收口三项）」。
本轮只做 A 段（Rust 侧 + 校验脚本），未写 `apps/desktop-web/**`（并行前端子代理在改），未 commit/push。

### 11.1 A1 登录后迁移匿名水位（`server\n-` → `server\n<account>`）

- **`store.rs` 新增 `core_migrate_anonymous_scope(server, account) -> (moved_events, moved_watermarks)`**：
  - key 编码复用 `core_bridge::persist_scope_key`（把该函数改为 `pub(crate)` 供 store 调用），
    旧 scope = `persist_scope_key(server, None)`（即 `server\n-`），新 scope = `persist_scope_key(server, Some(account))`，
    **不在 store 里另造 `server + "\n" + account` 编码**。
  - 一个事务内完成：
    1. journal：`INSERT OR IGNORE INTO core_event_journal (scope, stream_id, seq, event_id, envelope, created_at_ms)
       SELECT ?new, stream_id, seq, event_id, envelope, created_at_ms FROM core_event_journal WHERE scope = ?old`，
       同一 `(stream_id, seq)` 新 scope 已有行时**以新行为准、不覆盖、不重排**；随后 `DELETE` 旧 scope 全部 journal 行。
    2. watermark：逐 `(stream_id)` 读旧行，新 scope 无行则整体插入；旧 `seq > 新 seq` 才 `UPDATE`
       （epoch 跟随 seq 更大的旧侧，单调抬升）；`old_seq <= new_seq`（含相等）以新行为准、不回退；最后删旧 scope 水位行。
  - 返回值为从旧 scope 删除的 journal 行数 / 水位行数；幂等：旧 scope 清空后重复调用移动 0 行、不报错；
    journal 行数守恒（主键冲突被 `INSERT OR IGNORE` 丢弃是契约允许的"以新行为准"）。
- **触发点 `support_session.inc::open_session`**：在本地库 `local_open` 成功之后、
  `core.account` 投影写入与 `session.state authenticated` 事件 emit（前端据此发起 `core_subscribe`/重启补发）之前，
  调用新增编排 `migrate_anonymous_scope_after_login(state, core, &user_id)`。登录/注册/restore 三条路径都经 `open_session`，故全覆盖。
- **失败语义**：本地库槽为空 → `eprintln!` 跳过（不是错误回执）；迁移 `Err` → `eprintln!` 并 `core.record_persist_failure()`，
  **不阻断登录**（编排函数不返回 `Result`，调用点不 `?`）。迁移发生在 `core_subscribe` 的 `persisted_resume` 之前，
  避免一次性 `stream_reset`。`after_local_open_maintenance` 的旧版无账号 scope 清理（`instr(scope,char(10))=0`）
  与本迁移不冲突：匿名 scope 含换行（`server\n-`），不会被旧数据清理误删。

### 11.2 A2 `app.connection.watermark.clear` 增加 `account` scope

- scope 扩为三值：`"current" | "all" | "account"`（`server.inc::act_app_connection_watermark_clear` 校验，非法 → VALIDATION）。
  - `current`：当前 server × 当前账号精确一个 key，`scopes=1`，回执 `server=当前基址、account=当前账号（未知 null）`（第六轮不变）。
  - `all`：跨账号全清，`server=null、account=null`，`scopes=真实 distinct scope 数`（第六轮不变）。
  - `account`（新增）：目标账号取 `params.account`（trim 后非空），缺省回退 `core.account_user_id()`；
    账号仍未知 → `BridgeError::Validation`。调 `store.core_account_scopes_clear(account)`（账号列
    `substr(scope, instr(scope, char(10)) + 1) = ?1`，**严禁 LIKE**）清该账号在**所有 server** 上的 scope；
    回执冻结为 `{cleared:true, scope:"account", server:null, account:<id>, watermarks, events, scopes}`，
    `scopes` 为真实 distinct 数。
- `support_persist.inc::clear_watermarks_for_request` 增加 `"account"` 臂（`core_account_scopes_clear`），
  `"current"` 改为显式臂、其余值回 VALIDATION；持久层不可用/写失败仍 `BridgeError::NotImpl`，绝不回 `cleared:false`。
- 前端登出/换号（`sessionBoundary("logout"|"account-switch")`）用切换前账号 id 发 `{scope:"account", account:<旧账号>}`，
  属并行前端子代理；Rust 侧已对齐回执字段。

### 11.3 A3 锁策略校验收敛到一份（共享 `scripts/lock-policy/validate.mjs`）

- **`ui/src-tauri/build.rs` 重写 `generate_lock_policy()`**：
  1. 先 `Command::new("node").arg(<repo>/scripts/lock-policy/validate.mjs).arg(<json>)`；
     进程启动失败（node 不存在）→ `panic!` 明确"构建需要 Node（前端构建本来就依赖）"；
     退出非 0 → `panic!` 并把校验器 **stderr 原文 + stdout** 带进 panic 信息（编译失败）。
  2. 校验通过后才用 `serde_json` 机械解析（`string_array`/`pair_array` 仅反序列化）并 codegen 四个 `pub const`
     （`LOCK_POLICY_VERSION/LOCK_ALLOW/LOCK_DENY/LOCK_DENY_PREFIXES`，形状与第六轮完全一致）。
  3. `println!("cargo:rerun-if-changed=...")` 覆盖 JSON、`validate.mjs`、`build.rs` 自身。
  4. **删除** build.rs 内原有的 version/重复/交集/空串/前缀等全部语义判定与 `KNOWN_TOP` 告警块（唯一规则表在 validate.mjs）。
- **`scripts/gen-lock-policy-ts.mjs` 收敛**：`import { loadAndValidate } from "./lock-policy/validate.mjs"`，
  删除自带的形状/重复/交集校验段，校验失败直接 exit 1；生成的 TS 常量形状不变。
- **`scripts/check-lock-policy.mjs` 更新**：
  - 语义校验改为调用共享 `loadAndValidate`（脚本自身不再维护一套正则/交集/覆盖规则），仅保留冻结条数 23/9/2；
  - 新增硬断言：build.rs 确实 `Command::new("node")` 调共享校验器、非 0 即 panic、含 node 缺失文案、
    `rerun-if-changed` 覆盖 validate.mjs，且 build.rs 不含旧第二份规则标记（`parse_string_array/allow_set/交集/重复条目/...`）；
  - 新增硬断言：gen 脚本 import `loadAndValidate` 且不含旧第二份规则标记；
  - 保留 dispatch.inc `include!` 生成物/无运行时残留/`lock_policy()` 无字面量、Cargo build-deps、全 Rust 源码不硬编码 deny 文案；
  - 前端 shell 断言仍归 `--strict-frontend`（默认 WARN，避免误伤并行 WIP）；`--strict-frontend` 本轮 exit 0。

### 11.4 自检真实结果（2026-12-06）

- `cargo check --all-targets --manifest-path ui/src-tauri/Cargo.toml`：**exit 0、0 error**
  （恢复 JSON 后 `Finished dev profile ... in 2m39s`，仅既有 warning）。
- A3 负向验证：临时把 `contracts/lock-policy.json` 的 `version` 改为 2 → `cargo check` **exit 101**，
  `build.rs:61` panic「锁策略共享校验失败…」并原样带出校验器 stderr「- version 必须为 1，实际 2」；
  用 `/tmp/lock-policy-r7.bak` 恢复后 `diff` 逐字节一致、version=1，复跑 check exit 0。
- `node scripts/check-lock-policy.mjs`：**exit 0**；`node scripts/check-lock-policy.mjs --strict-frontend`：**exit 0**；
  `node scripts/gen-lock-policy-ts.mjs`：exit 0（allow=23/deny=9/prefixes=2）。
- 本轮按"只作自检 + VM 内存小、不跑并行 cargo test"未重跑 `cargo test`；第六轮串行 26 passed/0 failed 为最近一次测试基线，
  本轮新增/改动的运行时路径（A1 迁移 SQL、A2 account 臂）由 `cargo check --all-targets` 完成类型检查，
  运行时行为尚待下一轮串行 `cargo test -j 1` 与补专属单测覆盖（见汇报缺口）。


