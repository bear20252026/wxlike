# WxLike 桌面端 0.4.2 变更与阻塞说明（r42/docs）

> **历史时点报告（非现行架构/计划）**：数字与结论属于当时快照；当前架构与计划以 [architecture/current-state.md](architecture/current-state.md) / [architecture/roadmap.md](architecture/roadmap.md) 为准。

> 面向主控 / 验收 / 后续合并者。本文陈述 `r42/docs`（起点 `4c61355`）的变更，已随 PR **#477** squash 合并进 main
> （squash commit `5721162ee9ac082f437ca0528868ae3e70f47ac0`，tag `v0.4.2` → `5721162`）；`legacy-ui-final`（→`7e0ec8f`）也已推送 origin。
> 本文不写"已全部完成"：未做、被阻塞、代码自相矛盾之处均在第 6、9 节如实列出。

## 1. 版本与提交概览

| 项 | 值 |
|---|---|
| 发布版本 | **0.4.2**（四源一致，见下） |
| 基线 main | `7e0ec8f`（0.4.1） |
| 集成分支 `r42/int` 起点 | `4c61355`（合并 r42/ui + r42/ci + r42/idem + r42/a1 + r42/a2 + r42/a3 + r42/a4，`7e0ec8f..4c61355` 共 25 个提交） |
| 本分支 | `r42/docs`（已随 PR #477 squash 合并进 main；本地分支由主控推送并开 PR） |
| 版本 bump 提交 | `b51af66` `chore(release): bump version to 0.4.2`（已落本地） |
| 矩阵重盘提交 | `7dc2682`（`docs/win-action-matrix.md` + `docs/win-real-demo-inventory.md`） |
| 发布说明提交 | `22287e1`（`docs/release-0.4.2.md`） |
| 合并回 main 的 squash commit | `5721162`（完整 `5721162ee9ac082f437ca0528868ae3e70f47ac0`，PR #477；tag `v0.4.2` → `5721162`） |

**版本四源（已全部改为 0.4.2，守卫 `ci/jobs/tests/test_release_version.py` 通过）**：

- `ui/src-tauri/tauri.conf.json:4`
- `ui/src-tauri/tauri.macos.conf.json:4`
- `apps/desktop-web/package.json:3`
- `apps/desktop-web/package-lock.json` 根 `version`（line 3）与 `packages[""].version`（line 9）

> 版本口径曾存在矛盾（原见第 9 节 #1）：`ui/src-tauri/Cargo.toml` 包版本曾为 `0.1.0`、`app.info` 取 `env!("CARGO_PKG_VERSION")` 故报 0.1.0，而 UI About 用 `import.meta.env.VITE_APP_VERSION` 显示 0.4.2。
> **已在本轮修复（`43acfbc`，随 PR #477 合入 main）**：`ui/src-tauri/Cargo.toml:3` 与 `ui/src-tauri/Cargo.lock` 的 `wxlike-ui` 条目均为 `0.4.2`，`app.info` 运行时上报 0.4.2；证据见第 9 节 #1。

## 2. 旧 UI 退役（r42/ui）

- **只读快照 tag**：`legacy-ui-final` → `7e0ec8f`（旧 Web UI 最后完整状态，可随时恢复）。
- **删除规模**：`git diff --name-only --diff-filter=D 7e0ec8f 4c61355 | wc -l` = **151 个文件**（本 worktree 实跑）。
- **删除清单**：`docs/legacy-ui-manifest.txt`（**117 行**，逐文件登记）。
- **删除范围**：`apps/desktop-web/src/features/**`、`apps/desktop-web/src/app.tsx`、`apps/desktop-web/src/main.tsx`；
  根 `apps/desktop-web/index.html` 移除，改为 `apps/desktop-web/public/index.html`（仅 meta refresh 到 `/win.html`，无 app 脚本）。
- **Vite 单入口**：`apps/desktop-web/vite.config.ts` 生产 build input 唯一为 `win.html`（`:118-123`）；
  dev server 把 `/` 与 `/index.html` 302 到 `/win.html`（`:67-69`）。
- **宿主守卫**：`scripts/check-tauri-host.mjs` 断言主窗口 `url = "win.html"`、`frontendDist = ../../apps/desktop-web/dist`、
  `dist/win.html` 存在，且 `dist/index.html` 只允许是 `public/` 拷来的静态跳转页（不得含旧入口痕迹）。
  `npm run check:host` 实跑 `OK: 默认桌面宿主 = 新 UI`（3 份宿主配置 × 2 份前端 meta）。
- **前端测试**：476 → 219（据 r42/ui 集成报告；删除的都是旧 UI 测试，`src/win/**` 未删。本 worktree 按要求**未跑 vitest 全量**）。

**恢复命令（只读 tag，恢复到工作区后需自行决定是否提交）**：

```bash
# 恢复单个被删文件（以旧 UI 最后快照为准）
git checkout legacy-ui-final -- apps/desktop-web/src/features/<path>

# 列出旧 UI 残留树，再按需批量恢复
git ls-tree -r --name-only legacy-ui-final apps/desktop-web/src/features

# 恢复旧入口三件套（示例；注意根 index.html 在新结构里已由 public/index.html 承担跳转）
git checkout legacy-ui-final -- apps/desktop-web/src/app.tsx apps/desktop-web/src/main.tsx
```

> `legacy-ui-final` tag 指向 `7e0ec8f`，早于 `docs/legacy-ui-manifest.txt` 的新增；清单文件请在 `4c61355`/`r42/docs` 上查看，
> 被删源码文件则从 tag 恢复。

## 3. 功能补全清单（按域；以当前工作树代码为准）

> 标记：**【已接真】** = 前端调用 + 桥注册 + （涉及服务端时）服务端路由齐备；**【仍缺】** 后注明缺哪一层。
> 每条证据的完整 file:line 见 `docs/win-action-matrix.md` §一/§二 与 `docs/win-real-demo-inventory.md` §1/§2/§3。

### 3.1 聊天

- **【已接真】** 会话过滤：真实在 `messaging.conversations.list` 的 `filter` 参数（`shell/conversation-list.tsx:47-93,55`），`conversation.setFilter` 仅本地门面（`app-service.ts:773-777`）。
- **【已接真】** 草稿清除 `messaging.draft.clear`（发送成功后 `composer.tsx:160`；桥 `messaging.inc:337-345`）。
- **【已接真】** 消息转发 `messaging.forward`（`messages.tsx:379-388,531-577` + `chat/forward-picker.tsx:59-72`；桥 `messaging.inc:114-163`）。
- **【已接真】** LOCAL_QUEUED 重发 `messaging.retry`（`messages.tsx:362-376`，按钮 `:494-505`）；FAILED 重试复用幂等键。
- **【已接真】** 群设置内：入群审批/全员禁言、群公告读/写、我的群备注、添加成员、打开即 `settings.get` 回填（`group-settings.tsx:88-211,470-570`；桥 `relations.inc:395-590,631-680`）。
- **【仍缺】** 语音/视频通话：缺 `call.*` 桥域 + 服务端媒体平面/凭据（`chat.tsx:161-169`、`contacts-real.tsx:659-668` 禁用；`server/src/calls_mount.rs` 诚实 501）。
- **【仍缺】** 表情/截图/语音输入/按住说话：本轮范围外，真实态 toast"暂未接入"（`composer.tsx:257-290`）。
- **【仍缺】** 附件视频/语音、分片断点续传与取消：仅图片/文件 512KiB 分片（`media-api.ts:30,43-95`）。
- **【仍缺】** 群改名：**服务端无 `PUT /api/groups/{id}` 路由**，桥 `relations.inc:389-392` 显式 NOT_IMPLEMENTED，UI 禁用（`group-settings.tsx:388-413`）。**缺层：服务端群改名路由。**
- **【仍缺】** 群二维码：桥 `relations.inc:613-626` NOT_IMPLEMENTED，服务端仅有邀请 token、不返回二维码图片（`group-settings.tsx:588-604`）。**缺层：服务端二维码内容接口（或前端基于邀请 token 生成）。**
- **【仍缺】** 群成员移除：桥 `relations.group.member.remove`（`relations.inc:501-522`）与 service（`app-service.ts:1655-1661`）已就绪，但 **win 页面无入口**。**缺层：成员行移除 UI。**
- **【仍缺】** 群可见性 `visibility`：桥支持（`relations.inc:417-431`）但群设置弹窗无控件。**缺层：页面控件。**
- **【仍缺】** 群设置外观/字体/语言/翻译/只读文件/搜索历史写控件：无桥字段，全部禁用（`group-settings.tsx:640-753`）。
- **【仍缺】** macOS 原生右键菜单写操作在 demo 消息上仍 toast（`macos/context-menu.tsx:80-132`）；`main.tsx:122-126` 旧 `new_chat` 分支仍广播无监听的 `wx:new-chat`（见第 9 节 #4）。

### 3.2 通讯录

- **【已接真】** 星标写 `relations.star.set`（`contacts-real.tsx:228-239,581-592`）、联系人资料 `relations.profile`（`:476-487`）、备注 `relations.note.set`（`:600-616,776-809`）、共同群 `relations.common_groups`（`:489-500,724-757`）。
- **【仍缺】** 自己账号资料编辑：`relations.profile/note.set` 是**联系人**资料，不是当前登录账号资料；`settings-real.tsx:596` 禁用理由表述混淆（见第 9 节 #3）。**缺层：自己账号资料域。**
- **【仍缺】** 联系人签名：服务端 `PublicProfile` 仅返回 user_id/name/avatar，`signature` 恒空，UI 显示"未设置签名"（`contacts-real.tsx:685-696`）。**缺层：服务端 profile 字段。**
- **【仍缺】** 通讯录管理/群聊/内容号快捷入口：toast 未实现（`contacts-real.tsx:277-335`）；音视频通话禁用。

### 3.3 收藏

- **【已接真】** 收藏详情 `favorite.one`（`favorites-api.ts:109-114`）、改标签 `favorite.update`（`:120-128`，详情弹窗 `favorites-real.tsx:176-359`）。
- **【仍缺】** 收藏正文不可改：`favorite.update` 仅接受 `snapshot_label/sort_order`（桥 `content.inc:177-187`）。
- **【仍缺】** 独立写笔记 `favorite.add` 缺 `source_conv/source_msg_id` 时服务端可能 400（既有问题，本轮未改，`favorites-api.ts:147-162`）。
- **【仍缺】** 真实存储用量：仅静态文案（`favorites-real.tsx:521-523`）。

### 3.4 朋友圈

- **【已接真】** 图片动态：`media.upload` 三步上传 + `moment.publish`（`moments-api.ts:195-239,168-175`）；cursor 分页（`:144-161`）；应用内通知中心 `notification.list/read`（`:273-302`，UI `moments-notifications.tsx:48-210`）。
- **【说明】** 应用内通知中心与 `overlays.tsx` 的入站新消息系统通知浮层是两个表面；后者仍为空态（见 3.7）。

### 3.5 发现

- **【已接真】** 全局搜索 `search.query`（`discover/search-api.ts:37-67` + `search-panel.tsx:18-208`，防抖 + 竞态守卫）。
- **【已接真】** 发现设置弹窗退出登录（`discover/settings-modal.tsx:23-34,84-90`）。
- **【仍缺】** 发现设置弹窗的"管理存储/更改存储位置/清空全部聊天记录"仍为本地占位（`:102,:109,:135`）；头像/wxid 硬编码 `Bear`/`wxid_...`（`:79,:82`）。
- **【仍缺】** 短视频/游戏（channels/games）入口禁用（`menu.tsx:39-42`）。**缺层：视频号/小游戏服务端与媒体平面。**

### 3.6 小程序

- **【已接真】** 卸载 `mini.uninstall`（`miniapps.tsx:167-184,239-258`；`discover-api.ts:78-85`；桥 `dispatch.inc:495`）。
- **【仍缺】** 安装 `mini.install` **如实未实现**：桥无该 action、服务端 `POST /api/mini-installs` 经 `feature_apps.rs:89` 挂载但走通用 POST 501（`calls_mount.rs:54`）。**缺层：包体二进制下载 + sha256 校验分发层**（JSON 流式核心不覆盖二进制）；安装按钮禁用（`miniapps.tsx:208-210,260-280`）。

### 3.7 群 / 平台与设置

- **【已接真】** 存储状态 `storage.status` + 只读位置（`settings-real.tsx:427-453`）；**清缓存 `storage.cache.clear` 本轮真删 `<data_dir>/cache/`**（`storage.inc:235-258`，UI `:454-466`）——旧实现恒返回 0 是**假实现**，本轮点名修复。
- **【已接真】** 开机自启 `platform.autostart.get/set`（`settings-real.tsx:510-560`；桥 `platform.inc:174-208`，真插件 `tauri-plugin-autostart`，`lib.rs:74-77` init）。
- **【已接真】** 通知自测 `platform.notification.show`（`settings-real.tsx:630-650`；桥 `platform.inc:151-169`，`capabilities/default.json:9` 授权 `notification:default`）。
- **【已接真】** `app.info`（`storage.inc:755-760`，版本取 `CARGO_PKG_VERSION`；`43acfbc` 后包版本为 0.4.2，见第 9 节 #1）；服务器配置 get/set；退出登录两个入口（设置→账号 `:571-610`、发现弹窗）。
- **【仍缺】** 应用内更新 `app.update.check`：桥恒 NOT_IMPLEMENTED（`storage.inc:786-799`），UI 禁用（`:777-780`）。**缺层：`tauri-plugin-updater` 依赖 + 服务端发布清单/包体。**
- **【仍缺】** 存储位置迁移：仅有只读 `storage.location`（`storage.inc:209-234`），无写入/搬移 action，"更改存储位置"禁用（`settings-real.tsx:500-501`）。**缺层：搬移 db/outbox/drafts 并切换数据目录的写入 action。**
- **【仍缺】** 全局快捷键：桥 `platform.shortcut.register` 已真（`platform.inc:211-228`）但 WinBridgeApi 未封装、win 页面零调用（`settings-real.tsx:211-339` 仅偏好持久化）。**缺层：service 封装 + 页面注册入口。**
- **【仍缺】** 入站新消息系统通知浮层：`NotificationLayer` 真实态仍为空态（`overlays.tsx:52-103`）；`platform.notification.show` 通道已用于手动自测，但缺"新消息→系统通知"事件管线。
- **【仍缺】** 编辑自己账号资料（见 3.2）。

### 3.8 公众号 / 文章

- **【本轮无真实化】** `official.*` 在 `support_state.inc:1065-1077` 为阻塞项、`dispatch.inc:387` 注明服务端未对齐；`server/src/**` grep **无任何 official/publisher/articles 路由**。
- `articles.tsx:15-33` 维持明确未实现空态（头部加号禁用 `:24`）。**真阻塞在服务端：缺公众号/文章域路由 + 数据 + 凭据。**

## 4. 消息幂等（r42/idem）

- **服务端去重维度**：`(user_id, conv_id, idempotency_key)`。`server/src/history/model.rs:156-166`（`idempotent_msg_id` = SHA256(key,user,conv)[:16]）；`server/src/history/handlers.rs:257-276`：同键同参重放返回同一 `msg_id`、不重复扇出；**同键异参返回 409**。
- **客户端补透传**：改动前桌面 messaging 走 QUIC，key 只在本地 `send_dedupe.json` 缓存、未传服务端；本轮把 **text/image 带 key 走 HTTP body**（`ui/src-tauri/src/core_bridge/messaging.inc:700-722,731-773`，text `:747-755`、image `:758-772`）；file/voice/sticker 与无 key 仍走 QUIC。
- **客户端本地三层**：Rust 进程内 `SendDedupeCache`（`messaging.inc:634-664`）+ 落盘 `send_dedupe.json` + 前端确定性键与失败重试复用。
- **剩余风险（不得夸大，详见 `docs/desktop-messaging-idempotency.md`）**：
  1. 跨设备 key 不同，不共享去重；
  2. 超 TTL（10 分钟）/ CAP（1024）后缓存失效；
  3. file/voice/sticker 与无 key 分支仍走 QUIC，未带服务端 key；
  4. HTTP 失败回退 QUIC 存在窄窗口；
  5. 同键异参由服务端 409，需前端正确处理冲突。
- 集成报告：服务端 23 passed、ui lib 32 passed（本 worktree 未跑 cargo，以集成分支报告为准）。

## 5. CI 门禁现状（r42/ci）

- **PR 现在跑什么**：`ci/jobs/build/select_targets.py` 把 `pull_request` 改为 `tier=full` / `full_tier=true` / `platforms=[ubuntu-latest, windows-latest]`（`:27,:42-43,:54`），**不修改任何 workflow 文件**（本机 token 无 workflow scope）。
- **代价**：PR 会跑接近全量（含 performance/pg/coverage/native/wasm 等）；`desktop-package` 是静态三腿、含 `macos-aarch64`，可能被系统取消导致 gate 变红（需人工甄别是否为 runner 取消而非代码失败）。
- **push 仍为 quick**：`push` 事件保持快速档，未改触发。
- **push:main 仍被阻塞**：本机 token 无 `workflow` scope，无法改 `.github/workflows/**`，故 `push: main` 触发尚未落地。
- **两个补丁路径（待 scope 到位后应用）**：
  - `docs/patches/ci-push-main-trigger.patch`：补 `push: main` 触发；
  - `docs/patches/ci-pr-tier-proper.patch`：精细 PR tier（PR 只跑 linux+windows 打包、不跑 macos）的正规方案。
- **权威说明**：`docs/ci-triggers.md`。

### 5.1 门禁第一轮抓到的三个真问题（PR #477，run `48473668748`）

第一轮 PR gate（run `48473668748`）红了 3 项，均在合并前修复，**未改测试断言**：

1. **`audit`（quality metrics）**：`app_state/messaging.rs` 410→473 行、超 +55 容差。修复提交 `48d958e`：把 HTTP 发送体拆到 `messaging_http.rs`，控制单文件体量。
2. **`clippy`**：`send_quote_of.rs` 中 `map_or(false, ..)` 写法触发 lint。修复提交 `63e12df`：改为 `is_some_and(..)`。
3. **`desktop`（E2E 真 bug）**：`idempotent_resend_of_send_produces_exactly_one_message` 抓到同一 `msg_id` 出现双行（写入侧判重缺失）。修复提交 `b7733a8`：写入侧按 `(conv_id, msg_id)` 判重并补 `next_seq()` 序号；**未改该 E2E 测试断言**，由实现修复使断言通过。

修复后 PR gate run `48528526275` **一次全绿**：30 success / 0 failed（`android`、`flutter`、`ios` 按设计 skipped）；`desktop-package` 三腿 `linux` / `windows` / `macos-aarch64` 全部 success，并安装了 0.4.2 产物。合并后 main full gate run `48533244623` 在回填时仍在跑（结果以该 run 为准，本文不预设其结论）。

### 5.2 打包产物与工具链事实（回填时复核，仅记录、不下结论）

- **macOS `.app.tar.gz` 实际是 ZIP 容器**：`.github/workflows/macos-installer.yml:224-227` 用 `ditto -c -k --sequesterRsrc --keepParent "$APP" "$APP_TGZ"` 打包，`-k` 产出的是 ZIP 容器却沿用 `.app.tar.gz` 后缀；回填核对 `unzip -l` 可正常列出内容、SHA256 与 CI 产物一致，并非损坏。0.4.1 同名产物同样如此。本轮未改 CI，仅记录该容器格式与后缀命名的差异。
- **installer 作业未钉 rustc 版本**：`.github/workflows/macos-installer.yml:43-46` 的 Setup Rust 使用 `dtolnay/rust-toolchain@39008827e6b4319a349e9a42dfc90579dd25f1ca`（action 本身按 commit SHA 钉版），但未传 `toolchain` 输入、默认走 `stable`；该作业日志 `rustc --version` 为 stable `1.100.1`。主 CI `.github/workflows/ci.yml:15` 全局设置 `RUSTUP_TOOLCHAIN: 1.97.1` 并在各作业安装该版本；installer workflow 未钉工具链版本这一事实仅作记录。

## 6. 外部阻塞（非本分支代码可独立解决）

1. **Apple 证书 / 公证**：macOS 签名证书与 notarization 凭据缺失，无法产出可分发的签名 .app。
2. **Windows 代码签名证书**：缺 EV/OV 代码签名证书，Windows 安装包会有 SmartScreen 警告。
3. **Windows 运行环境**：缺稳定的 Windows 真机/CI runner 做安装、运行与 UI 验证（当前主要在 Linux 构建 + 静态核对）。
4. **macOS TCC 权限**：摄像头/麦克风/通知/辅助功能等需在真机授权与验证，CI 难以覆盖。
5. **gh `workflow` scope**：本机 token 无 workflow scope，无法修改 `.github/workflows/**`（push:main 触发、精细 PR tier 均被卡）。
6. **服务端 official/publisher 缺失**：公众号/文章整域无路由、无数据模型、无凭据（见 3.8）。
7. **`mini.install` 缺包体分发**：无小程序包体二进制下载与 sha256 校验层（见 3.6）。

**其他服务端/依赖缺口**：群改名 `PUT /api/groups/{id}`、群二维码内容接口、`app.update.check` 的 updater 依赖与发布清单、存储位置迁移写入 action、入站消息系统通知管线。

## 7. 文档重盘计数（以当前工作树代码重统，非抄旧数）

统计命令与口径见 `docs/win-real-demo-inventory.md` §0（按表格状态单元格正则计数，可复跑）。

| 表 | 0.4.1（真/演/未） | 0.4.2（真/演/未） | 新增行 | 修掉 | 回退/点名 | 仍未实现 |
|---|---|---|---|---|---|---|
| `win-action-matrix.md` §一 A 动作 | 74（53/1/20） | **82（70/1/11）** | +8 | 12 | 1（群改名） | 11 |
| `win-action-matrix.md` §二 B 页面 | 50（39/5/6） | **50（41/4/5）** | 0 | 2 | 0 | 5 |
| `win-real-demo-inventory.md` §1 域总表 | 16 | 16 | 0 | 逐行刷新 | — | — |
| `win-real-demo-inventory.md` §2 写操作 | 29 | **41** | +12 | 新增转发/草稿/过滤/星标/备注/改标签/卸载/通知已读/清缓存/自启/通知自测/群设置写 | 群改名行改判 | — |
| `win-real-demo-inventory.md` §3 缺口 | 31 | **24** | — | 移出 18 项已修 | 新增 6 项缺口/矛盾 | 24 |

- 每条"真实"在矩阵/清单中带 `文件:行`；每条"未实现"注明缺哪一层（桥/服务端/依赖/凭据/页面入口）。
- 本轮点名的**假实现**：`storage.cache.clear` 旧标"已实现"但恒返回 0，本轮真删 `cache/`。
- 本轮**回退**的旧误判：群改名旧标"真实"，核实服务端无路由后改判 NOT_IMPLEMENTED。

## 8. 本 worktree 验收实跑（2026-12-10，`r42/docs`）

| 命令 | 结果 |
|---|---|
| `PATH=/home/user/.cargo/bin:$PATH python3 -m unittest discover -s ci/jobs/tests` | **Ran 218 tests OK（skipped=2）**，含 `test_release_version.py` 四源一致性与 `.github` 无 `0.3.0` 断言 |
| `node ../../scripts/gen-lock-policy-ts.mjs`（`apps/desktop-web`） | exit 0（生成 `src/generated/lock-policy.ts`，已 gitignore） |
| `WX_WIN_BUILD=1 npx tsc --noEmit` | exit 0 |
| `npm run build` | exit 0（仅 chunk >500kB、动态 import 警告） |
| `npm run check:host` | `OK: 默认桌面宿主 = 新 UI`（dist/win.html 就位，3×2 配置核对） |
| `npx eslint .` | **0 errors，4 warnings**（均为既有 react-hooks/exhaustive-deps 警告） |

- **按任务要求未跑** `vitest` 全量、**未跑 cargo**（机器上另有集成验证在跑，全机只允许一个 cargo）。
- `npm run build` 产生的 `dist/` 与生成的 `lock-policy.ts` 均被 gitignore，未进入提交；所有改动只留在本 worktree。
- 该文档-only 验证会话的提交当时仅落在本地（后续由主控推送并经 PR #477 合并）。

**合并前最终集成验证（PR #477 主控侧，回填时汇总；与上面文档-only worktree 会话互补）**：

- 整 crate `cargo test`：22 个测试域 **151 passed / 0 failed / 1 ignored**；`cargo test --lib` 47 passed。
- 服务端：`mailbox_mirror` 14 passed、`send_quote_of` 9 passed。
- 前端 vitest：26 个文件 / 264 用例通过；`tsc` / `build` / `check:host` / `eslint`（0 error）全绿。
- CI Python：218 OK（skipped=2）；quality-gate 通过。

## 9. 矛盾点复核与遗留（含本轮已解决项，如实列出）

1. **版本口径（已解决，本轮 `43acfbc`，随 PR #477 合入 main）**：曾记录 `ui/src-tauri/Cargo.toml:3` 仍 `0.1.0`、`app.info`（`storage.inc:755-760`）取 `env!("CARGO_PKG_VERSION")` 报 0.1.0，与 UI About 的 0.4.2（`settings-real.tsx:762`）不同源。本轮 `43acfbc`（`fix(bridge): wxlike-ui 包版本 0.1.0→0.4.2，同步 ui 独立 Cargo.lock`）已修复，main@`5721162` 复核证据：
   - `ui/src-tauri/Cargo.toml:3` = `0.4.2`；`ui/src-tauri/Cargo.lock:9120-9121` 的 `wxlike-ui` 条目同步为 `0.4.2`。注意根 `Cargo.lock` 不含 `wxlike-ui`（根 workspace `exclude = ["ui"]`），权威锁是 `ui/src-tauri/Cargo.lock`。
   - `app.info` 仍取 `env!("CARGO_PKG_VERSION")`，因此运行时上报 `0.4.2`；单测 `app_info_payload_uses_real_package_version_and_platform`（`ui/src-tauri/src/core_bridge/tests.inc:1010`）断言 `info["version"] == env!("CARGO_PKG_VERSION")` 通过。
   - macOS 0.4.2 二进制 `strings` 中 `0.1.0` 出现次数为 0（主控侧核对）。
   - 历史价值：此处曾被当作"本轮未改的矛盾"记录，后由 `43acfbc` 真正修掉，保留条目以追溯"先记为矛盾、后修复"的过程。
2. **成员面板"+"按钮自相矛盾（已解决，`f2905a5`，随 PR #477 合入 main）**：曾记录 `chat/members.tsx:226` 仍 toast"桥无 member.add"，但桥 `dispatch.inc:289` 与群设置弹窗 `group-settings.tsx:192-211` 已支持加人，同文件 `members.tsx:109-110` 注释也过期。`f2905a5`（`fix(desktop-web): 成员面板“+”接真 relations.group.member.add，去掉假 toast`）已修复：真实态 `RealMembersPanel`（`members.tsx:136` 起）经 `relations.group.members` 拉取列表，"+"按钮（`members.tsx:268-280`）展开内联输入，确认后调用 `groupMemberAdd`（`members.tsx:187`），成功提示并刷新列表、失败原样展示桥/服务端错误；旧"桥无 member.add"假 toast 与过期注释均已移除（`members.tsx:109-113` 注释现为准确口径）。演示态 `DemoMembersPanel` 的"添加成员（演示态）"toast（`members.tsx:47`）属于 demo 基线，不是真实态矛盾。
3. **"编辑资料"理由混淆**：`settings-real.tsx:596` 禁用理由称 `relations.profile/note.set` 未暴露，但它们已接联系人域（`app-service.ts:1190,1204`）；真正缺的是"自己账号资料"编辑。
4. **旧 mac 菜单残留**：`main.tsx:122-126` 旧 `new_chat` 仍 `go("/chats")` 并广播无监听的 `wx:new-chat`，与 `macos/integration.tsx:72-77,149-153` 跳 `/contacts` 并存（旧文档 §4#15 已记，仍在）。
5. **发现设置弹窗半成品**：退出已真，但管理存储/改位置/清空记录仍本地占位，头像/wxid 硬编码（`discover/settings-modal.tsx:79,82,102,109,135`）。
6. **收藏独立笔记可能 400**：`favorite.add` 缺 `source_conv/source_msg_id` 时服务端 400（既有问题，本轮未改）。
7. **桥真但无 UI**：`visibility`（`relations.inc:417-431`）、`group.member.remove`（`relations.inc:501-522`）、`platform.shortcut.register`（`platform.inc:211-228`）均有桥/service，但 win 页面无控件/封装（`groupMemberRemove` 仅在 `app-service.ts:1655` 定义、无页面调用）。注意：加人 `member.add` 已在第 2 条由 `f2905a5` 接真，本条的 `member.remove` 仍无成员行移除入口。
8. **注释里的旧版本号**：`scripts/win-sign.ps1:26` 帮助注释示例文件名含 `0.4.1`，非版本源，按"只改版本源"保留未改。

---

> 合并后待办：第 1 节占位 SHA 已随 PR #477 合并回填（见上）；剩余仅在有 workflow scope 后应用 `docs/patches/` 两个补丁。
> 第 6 节外部证书/运行环境与服务端 official/群改名/二维码/更新源、第 9 节 #3–#8（编辑资料理由混淆、旧 mac 菜单残留、发现弹窗占位、收藏笔记 400 风险、桥真无 UI、签名脚本示例版本号）等仍为已知遗留，不在本次回填范围；第 9 节 #1 版本口径与 #2 成员面板加人已分别由 `43acfbc`、`f2905a5` 解决。
