# 全平台交付完成矩阵（2026-12-12，基线 HEAD `570f949`）

> 分支：`build/prefill-server`（worktree `…/wt/prefill`）。QA 验证代理只读整理，**不改业务代码、不提交**。
> 基线口径：**已提交 HEAD `570f949433c655221bcdceb8ab3f3b7418534ffd`**；报告时工作树存在并行代理的
> 未提交改动（约 47 改 / 1 删 / 4 未跟踪，且复跑期间仍在变动，例如 `WxMock.kt` 在 qa-run-2 运行中被删除），
> 这些**不计入基线证据**，统一留到最后一列由上层合并后回填。
> 配套文件：
> - 可复跑脚本：`scripts/qa/verify-all.sh`（用法见 `artifacts/agent-reports/qa-report.md`）
> - 服务器待批准清单：`docs/full-platform-delivery/pending-server-approval-2026-12-12.md`
> - 移动端缺口台账：`docs/mobile-native/known-gaps.md`（文末「2026-12-12 批次状态」）
> - Windows 盘点：`docs/win-real-demo-inventory.md`（§0 计数口径、§3 缺口、§7 第四轮待合并变更）

## 0. 状态口径（先读）

| 状态 | 含义 |
|---|---|
| **REAL** | 功能/交付类条目必须同时满足：① 代码已提交；② 有构建或测试证据；③ 有端到端可用证据（真机/真实服务端/用户路径）。**仅「代码写了」一律不算 REAL。** 对**验证类条目**（构建、测试、静态盘点、脚本本身），若该命令在本轮真实执行并退出码 0，可标 `REAL（验证类）`，仅表示「该验证动作通过」，不代表产品功能完成。 |
| **PARTIAL** | 有代码、部分构建/测试或 CI 产物证据，但缺端到端、缺签名/真机/服务端凭据，或当前中间态存在真实失败。 |
| **BLOCKED** | 依赖仓库外输入（域名、TLS、ICP、签名密钥、真机/设备矩阵、服务端凭据、用户逐项批准、CI scope），本仓库与本代理无法闭环；必须写清「缺什么外部输入」。 |
| **UNTOUCHED** | 该条目在基线 HEAD 无对应实现、无登记，或明确属于范围外/未启动。 |

**证据规则**：证据列只写可由仓库文件、命令输出、CI run id 或任务给定产物核实的事实；未跑过的标 unverified/BLOCKED，不写成已完成。
**「本轮并行批次结果」列**：本轮 QA 不替并行代理断言完成，统一填 `待回填`；上层合并并复跑 `verify-all.sh` 后按文末说明回填。

---

## A. Android 全量真实化（任务基线：44 页，41 页未接真实三态；`WxMock.kt` 17 个演示 val；`PagesD.kt` 自报 REAL 3 / PARTIAL 23 / DEMO 4）

| ID | 条目 | 状态 | 证据（commit / file:line / run / 产物） | 阻塞原因 | 下一步 | 本轮并行批次结果（上层回填） |
|---|---|---|---|---|---|---|
| A-01 | 44 页 UI 骨架与路由覆盖 | PARTIAL | HEAD `apps/mobile-android` 共 56 个 `.kt`（`git ls-tree`）；`ui/v2/pages/PagesA–F.kt` + 22 个页面文件；任务基线 44 路由；`PagesD.kt:1501-1530` 状态表 | 仅静态源码，无 Gradle 编译（缺 wrapper/SDK，见 A-04/A-05），页面是否可编译未验证 | 提交 wrapper 后 `assembleDebug` 编译通过，再逐页核对路由数 | 待回填 |
| A-02 | 页面真实三态接入（基线 41/44 未接真实） | PARTIAL | HEAD `PagesD.kt` RouteStatus 实测 REAL=3（CHATS/CHAT/LOGIN）、PARTIAL=23、DEMO=4（`git show HEAD:…/PagesD.kt` 计数）；源码自报 REAL 仍缺编译+真机，按口径最高 PARTIAL | 多数页面 EE/CE/DE 缺、FFI 仅通用通道；无真机端到端 | 按 `docs/mobile-native/acceptance-map.md` 逐页接 CoreHandle/typed client 并留真机证据 | 待回填 |
| A-03 | 演示数据 `WxMock.kt` 清理 | UNTOUCHED（HEAD 基线） | HEAD `WxMock.kt` 顶层 `^val wx[A-Z]` 演示声明 = **17**（`git show HEAD` 实测）；工作树 qa-run-2 期间该文件被并行代理删除（未提交，`git status` 显示 `D`），不计入基线 | 基线仍有 17 个演示 val；工作树删除属未提交在途改动，不能算完成 | 合并后确认删除/替换为真实数据源，复跑 S50 计数并在矩阵回填 | 待回填（工作树显示 WxMock.kt 已被删，未提交，需上层核实） |
| A-04 | 干净 runner 可复现 `./gradlew assembleDebug` | BLOCKED | `apps/mobile-android/` 无 `gradlew`/`gradlew.bat`/`gradle-wrapper.jar`（S53 ABSENT，仅 `gradle-wrapper.properties`）；G2 | 缺可复现 Gradle wrapper；本机无 Android SDK/NDK/JDK（G1） | 提交含 jar 的 wrapper，干净 runner 跑通 assembleDebug（G2 关闭条件） | 待回填 |
| A-05 | 三 ABI `libwxlike_ffi.so` 打包进 APK | BLOCKED | `app/src/main/jniLibs/` 仅 `.gitkeep`，`*.so` 计数 0（S54）；本机无 cargo-ndk/Android target（G1） | 无 NDK 交叉编译产物；无 wrapper 打包链路 | `build-android-so.sh` 三 ABI 产出并被 gradle 打包，APK 内含 `.so` | 待回填 |
| A-06 | Android 单元/UI 测试可运行 | PARTIAL | HEAD/工作树有 `app/src/test/.../SecretsInjectionTest.kt`、`ChatsPageStateTest.kt`（S55）；但无 wrapper/SDK，**本机未编译运行**（G4） | 测试未在 Gradle 运行器执行，编译期错误未捕获 | wrapper 就绪后 `./gradlew test` 绿，并补 androidTest | 待回填 |
| A-07 | 真机/模拟器端到端验证（登录/会话/收发/后台/回调） | BLOCKED | `ci/jobs/policy/known-gaps.json` `MOBILE-DEVICE-EVIDENCE` open；G5 | 无设备矩阵、无模拟器运行记录、无真机证据 | 冻结设备矩阵，按 acceptance-map 留冷启动/收发/弱网/后台/EventSink 证据 | 待回填 |
| A-08 | release APK/AAB 签名 | BLOCKED | 无 Android keystore（`ANDROID_KEYSTORE_*` secret）；`required-checks.json:36` 仅登记 `mobile-release` environment；G6 | 缺签名密钥与 mobile-release 环境 secret | 配置 keystore secret，apksigner 校验指纹，产物入 release manifest | 待回填 |
| A-09 | 推送 FCM 接入 | UNTOUCHED | 壳侧无 `registerPushToken` 调用（G9 基线 grep）；无 `google-services.json`/FCM 依赖 | 推送未接；依赖服务端设备注册与 FCM 凭据 | Android FCM 接入 + `POST /api/devices` + 真机 6.1–6.6 证据 | 待回填 |
| A-10 | 短信登录 / 生活服务真实通道 | BLOCKED | 服务端 fail-closed 501：`server/src/identity_mount.rs:8,247-250`（`SMS_CHANNEL_NOT_CONFIGURED`）、`server/src/providers_mount.rs:68`（`PROVIDER_NOT_CONFIGURED`）；G10/G11 | 缺短信供应商与生活服务 provider 凭据（见 C-05） | 配置供应商凭据并完成真机验证码/生活服务闭环 | 待回填 |
| A-11 | EventSink / 媒体分片 / 连接生命周期真机闭环 | PARTIAL | Rust 侧 `crates/ffi/tests/event_sink.rs`、`round2_gaps.rs` 回环测试本轮通过（S11）；`media.upload.part` 路由就绪；真机回调/回读/重连未验证（G8/G14/G15） | 缺真机与服务端媒体落库/回读联调 | 真机选图→分片→落库→回读渲染；切网/弱网/后台事件证据 | 待回填 |
| A-12 | 新壳路径选路登记（G17） | UNTOUCHED | `ci/jobs/policy/paths.json` `mobile` 目标仅 `apps/mobile/**`+`crates/ffi/**`，未含 `apps/mobile-android`/`apps/mobile-ios`；本轮未改该文件 | 改动两壳走 fail-safe full tier；需 CI owner 登记并由 `test_ci.py` 覆盖 | 登记两壳到 mobile 选路标志并补测试 | 待回填 |
| A-13 | 新原生 CI job 进门禁（G16） | PARTIAL | 新 job `mobile-android`（`ci/jobs/mobile-android/job.yml:21`）/`mobile-ios`（`:26`）头注释明确非阻断、step 级 skip；`required-checks.json:21-22` 的 `android`/`ios` 是**旧 Flutter 作业 id**（`ci/jobs/mobile/job.yml:2,164`），勿混淆 | 新 job 缺 wrapper/SDK/真机/签名，不满足进门禁条件 | 满足 job 头注释条件后再改 required-checks/gate.needs 并移除 skip | 待回填 |

## B. Windows 桌面壳（基线：`docs/win-real-demo-inventory.md` 第三轮 `4c61355`+`b51af66`，A 动作 82=真实70/演示1/未实现11；B 页面 50=41/4/5；C 缺口 24）

> 说明：B 域基线证据来自第三轮盘点文档（分支 `r42/docs`）；当前 `build/prefill-server` 相对该基线有
> 18 个 win 文件 +1069/-21 的已提交差异及未提交 `app-service.ts` 改动（见 `win-real-demo-inventory.md` §7），
> 但**未在本轮重新逐行判定**，合并后须用 §0 脚本复跑计数。下列 24 行对应 §3 缺口表。

| ID | 条目（§3 缺口） | 状态 | 证据（inventory §3 行 / file:line） | 阻塞原因 | 下一步 | 本轮并行批次结果（上层回填） |
|---|---|---|---|---|---|---|
| B-00 | 第三轮盘点基线（0.4.2，A82/B50/C24） | PARTIAL | `docs/win-real-demo-inventory.md:72-83`（计数与口径） | 基线在另一分支；当前分支有未合并差异，计数需复跑 | 合并后跑 §0 python 计数脚本刷新 | 待回填 |
| B-01 | 小程序安装 `mini.install` | BLOCKED | §3 行1；`miniapps.tsx:208-210,260-280`；桥 `mini.inc`；`server/src/feature_apps.rs:89` 501 | 桥无 action + 服务端 501 + 缺包体下载/sha256 分发 | 补服务端包体分发与校验、桥 action、UI 入口 | 待回填 |
| B-02 | 公众号/文章域 `official.*`/`articles` | BLOCKED | §3 行2；`articles.tsx:15-33`；`server/src/**` 无 official/publisher 路由 | 服务端整域缺失（路由+数据+凭据） | 服务端建公众号/文章域后再接 UI | 待回填 |
| B-03 | 群聊改名 `relations.group.settings.set(name)` | BLOCKED | §3 行3；`group-settings.tsx:388-413` 禁用；桥 `relations.inc:389-392` NOT_IMPLEMENTED；服务端 `groups.rs` 仅 GET | 服务端无 `PUT /api/groups/{id}` | 服务端补改名路由 + 桥 + 解除 UI 禁用 | 待回填 |
| B-04 | 群二维码 `relations.group.qr.get` | BLOCKED | §3 行4；`group-settings.tsx:588-604`；桥 `relations.inc:613-626` 仅邀请 token | 桥不返回二维码图、服务端无二维码内容 | 服务端二维码内容接口或前端基于邀请 token 生成 | 待回填 |
| B-05 | 存储位置迁移 `storage.location.set` | BLOCKED | §3 行5；`settings-real.tsx:500-501`；桥 `storage.inc:209-234` 仅只读 location | 无搬移 db/outbox/drafts 并切目录的写入 action | 补存储迁移 action 与 UI | 待回填 |
| B-06 | 音视频通话 `call.*`/`video.*` | UNTOUCHED | §3 行6；`chat.tsx:161-169`、`contacts-real.tsx:659-668` 禁用；`calls_mount.rs` 诚实 501 | 范围外/桥无；依赖 SFU/UDP（C-04）与 RTC 供应商 | 通话域立项后按 RTC 方案接入 | 待回填 |
| B-07 | 短视频/游戏/视频号 | UNTOUCHED | §3 行7；`discover/menu.tsx:39-42` 禁用 | 范围外，缺服务端与媒体平面 | 产品立项后补域 | 待回填 |
| B-08 | 表情/截图/语音输入/按住说话 | UNTOUCHED | §3 行8；`composer.tsx:257-290` 真实态 toast 暂未接入 | 范围外 | 按优先级接入 | 待回填 |
| B-09 | 附件视频/语音/断点续传/取消 | PARTIAL | §3 行9；`chat/media-api.ts:30,43-95` 仅图片/文件 512KiB 分片；`composer.tsx:176-207` | 仅最小闭环，无视频/语音、无续传/取消 UI | 补 `media.upload.cancel` 与续传 UI | 待回填 |
| B-10 | 全局快捷键注册 `platform.shortcut.register` | PARTIAL | §3 行10；桥 `platform.inc:211-228`（`lib.rs:78` init）；`settings-real.tsx:211-339` 未接 | 桥真但 service/页面未封装调用 | service 封装 + 设置页键位绑定 | 待回填 |
| B-11 | 应用内更新 `app.update.check` | BLOCKED | §3 行11；`settings-real.tsx:777-780` 禁用；桥 `storage.inc:786-799` NOT_IMPLEMENTED | 缺 `tauri-plugin-updater` 依赖与发布清单/包体 | 接入 updater + 发布源 + 签名 | 待回填 |
| B-12 | 群成员移除 `relations.group.member.remove` | PARTIAL | §3 行12；桥 `relations.inc:501-522`、service `app-service.ts:1655-1661`；win 无 UI | 桥/service 有，页面无入口 | 成员面板加移除入口与确认 | 待回填 |
| B-13 | 群可见性 `visibility` | PARTIAL | §3 行13；桥 `relations.inc:417-431` 白名单含 visibility；无控件 | 桥支持但无 UI 控件 | 群设置弹窗加 public/private 控件 | 待回填 |
| B-14 | 入站消息系统通知浮层 `NotificationLayer` | PARTIAL | §3 行14；`overlays.tsx:52-103` 真实态 `notification-empty` 空态；`platform.notification.show` 仅手动自测 | 缺「新消息→系统通知」事件管线 | 接事件流 + 系统通知权限与点击跳转 | 待回填 |
| B-15 | 收藏真实存储用量 | PARTIAL | §3 行15；`favorites-real.tsx:521-523` 静态文案 | 无 storage 容量读取 action | 补容量读取并接 UI | 待回填 |
| B-16 | 群设置外观/字体/语言/翻译/只读文件/搜索历史写 | UNTOUCHED | §3 行16；`group-settings.tsx:640-753` 全 disabled | 无桥字段/范围外 | 随偏好域立项 | 待回填 |
| B-17 | macOS 右键菜单写操作 | PARTIAL | §3 行17；`macos/context-menu.tsx:80-132` demo toast | 写操作仍走 demo，未接 core | 右键菜单接 service action | 待回填 |
| B-18 | Rail 头像接 `auth.account` | PARTIAL | §3 行18；`shell.tsx:88` 硬编码 `<Avatar name="Bear">`；未读徽标已真实（`:92`） | 头像未接账号投影 | 接 `auth.account` 头像/昵称 | 待回填 |
| B-19 | `main.tsx` 旧 `new_chat` 分支与悬空 `wx:new-chat` 广播 | PARTIAL | §3 行19；`main.tsx:122-126` vs `macos/integration.tsx:72-77,149-153`；§4#15 | 重复订阅/无监听 DOM 事件，路由受注册顺序影响 | 删除/收敛旧分支，统一 mac 菜单路由 | 待回填 |
| B-20 | `app.info` 版本口径矛盾（0.1.0 vs 0.4.2） | PARTIAL | §3 行20；桥 `storage.inc:757-772`；`ui/src-tauri/Cargo.toml:3` 仍 0.1.0；`settings-real.tsx:763` 用 `VITE_APP_VERSION` | Cargo 包版本与 tauri.conf 不同源，`app.info` 报 0.1.0 | 统一版本源并让 About 用 `app.info` | 待回填 |
| B-21 | 收藏独立写笔记服务端 400 边界 | BLOCKED | §3 行21；`favorites-api.ts:147-162`；桥 `content.inc:145-175` | 服务端缺 `source_conv/source_msg_id` 字段，独立笔记可能 400 | 服务端补字段/放宽校验并加测试 | 待回填 |
| B-22 | 联系人签名恒空 | BLOCKED | §3 行22；`contacts-real.tsx:685-696`；服务端 `PublicProfile` 仅 id/name/avatar | 服务端 profile 序列化缺签名 | 服务端补签名读写与 UI | 待回填 |
| B-23 | 发现设置弹窗本地占位项 | PARTIAL | §3 行23；`discover/settings-modal.tsx:79,82,102,109,135`（仅退出接真） | 管理存储/改位置/清空记录仍本地 state，头像/wxid 硬编码 | 接真实存储/账号 action | 待回填 |
| B-24 | 成员面板「+」旧 toast 与桥矛盾 | PARTIAL | §3 行24；`members.tsx:226` toast「桥无 member.add」 vs `dispatch.inc:289`、`group-settings.tsx:192-211` | 代码自相矛盾，入口未对齐 | 统一入口或修正 toast 与接线 | 待回填 |

## C. 服务端 / 基础设施（全部 BLOCKED：需用户逐项批准 + 外部输入；操作清单见 `pending-server-approval-2026-12-12.md`）

> 本代理**未连接** `175.178.227.196` 的 8099/9443，也未 ssh/curl/探测；以下为仓库可核实的现状锚点与待批准项。

| ID | 条目 | 状态 | 证据（仓库锚点） | 阻塞原因 / 缺的外部输入 | 下一步 | 本轮并行批次结果（上层回填） |
|---|---|---|---|---|---|---|
| C-01 | adminx 运营后台启动 | BLOCKED | compose `adminx` 服务 `docker-compose.yml:61-105`（:8090，healthcheck `/health`）；`docs/adminx.md`；生产模板 `deploy/production/wxlike-admin.env.example`（令牌/digest/TOTP） | 需用户批准主机启动；缺镜像 digest、读面令牌、Admin audience 会话令牌、TOTP master key、暴露策略 | 按批准清单 C-01 经 `deploy/production/up.sh` 启动并验证只读边界 | 待回填 |
| C-02 | SeaweedFS/S3 对象存储启动 | BLOCKED | compose `s3` `docker-compose.yml:129-143`（`chrislusf/seaweedfs:3.80`，9000/9333，卷 s3-data） | 需批准；缺 S3 凭据/桶/endpoint、生产 digest、备份与存量迁移决策 | 批准清单 C-02，专用桶冒烟 + 媒体回读 | 待回填 |
| C-03 | 设置 `WXLIKE_WEB_DIR` 修复 `/app` 404 | BLOCKED | `server/src/web_static.rs:28`（ENV_WEB_DIR）；`server/src/lib.rs:53`；`docs/task-assignment.md:278`（未配置 404 不 panic） | 需批准主机变更；缺 `apps/desktop-web/dist` 产物、主机只读目录与发布方式 | 批准清单 C-03，发布 dist 并设 env 重启 | 待回填 |
| C-04 | 通话 UDP 40000-40010 映射/放行 | BLOCKED | `deploy/README.md:73-75`（8099 TCP / 9443 UDP QUIC / 40000+ UDP SFU）；`deploy/production/wxlike.env.example:43-44` | 需批准云安全组+防火墙；缺真实公网地址、准确 SFU 端口段、限速策略与测试客户端 | 批准清单 C-04，最小放行并做通话媒体验证 | 待回填 |
| C-05 | 短信供应商配置（消除 501） | BLOCKED | `server/src/identity_mount.rs:8,247-250,298-320`（fail-closed 501） | 需批准；缺供应商账号/AccessKey/签名模板/计费限流/测试手机号 | 批准清单 C-05，真机验证码闭环（G10） | 待回填 |
| C-06 | 域名 / TLS / Caddy / Nginx / Cloudflare | BLOCKED | 仓库无 caddy/nginx/cloudflare 配置（只读 grep 无命中）；`deploy/README.md:67-69` 建议反代 TLS | 需批准；缺域名所有权、DNS、证书签发、反代选型、备案状态 | 批准清单 C-06，HTTPS + WS/UDP 分别验证 | 待回填 |
| C-07 | ICP 备案（广州 80/443） | BLOCKED | 任务背景：广州主机 80/443 涉及 ICP；仓库无备案材料 | 合规外部流程，需主体资质/域名/实例/负责人核验，周期长 | 批准清单 C-07，备案通过前不开放国内 80/443 Web | 待回填 |
| C-08 | SSH 密码轮换与密钥化 | BLOCKED | 任务背景：SSH 密码曾泄露（具体密码不在文档记录）；`docs/ops/pg-cutover-runbook.md` 提及 ssh 操作 | 需批准主机变更；缺云控制台救援、运维公钥清单、来源 IP、带外通道 | 批准清单 C-08，先验密钥登录再禁密码 | 待回填 |
| C-09 | 主机临时脚本盘点与清理 | BLOCKED | 仓库无法看到主机文件系统；任务背景要求清理临时脚本 | 需批准主机访问；缺脚本归属确认与备份位置 | 批准清单 C-09，先只读盘点、备份后逐项删除 | 待回填 |
| C-10 | Trivy workflow scope / 扫描门禁补齐 | BLOCKED | `.github/workflows/ci.yml:663-672`（trivy-action，`exit-code:'0'`）；`ci/jobs/server/summarize_image_scan.py --fail-on none`；`known-gaps.json` `OPS-IMAGE-SCAN-GATE`；`security.yml:12-13` 仅 `contents: read` | 需仓库 owner 批准 CI scope；缺 `security-events: write` 等权限决策与基线处置；本代理不改 gate | 批准清单 C-10，先读基线报告再决定是否开 fail | 待回填 |
| C-11 | OSV 9 条 unmaintained 处置策略 | BLOCKED | `security/advisory-policy/advisories.json:155-259` 共 9 条 RUSTSEC unmaintained（2026-11-05 人工核实 low）；`docs/security/findings-13.md` | 需安全负责人书面决策（接受/升级/替换/移除） | 批准清单 C-11，逐条定 owner/日期/策略并复跑 deny/audit | 待回填 |
| C-12 | 生产部署与上线端到端可用 | BLOCKED | 依赖 C-01～C-11 全部闭环；`deploy/production/README.md` 上线前检查清单（digest 镜像、0600 env、备份演练、回滚镜像） | 无域名/TLS/ICP/签名/凭据/批准，当前不具备上线条件 | 逐项批准并留证后，按 `deploy/runbooks/release.md` 发布 | 待回填 |

## D. 移动端 G1–G18（详见 `docs/mobile-native/known-gaps.md` 文末 2026-12-12 批次表）

| ID | 条目 | 状态 | 证据（本轮可核实） | 阻塞原因 / 缺的外部输入 | 下一步 | 本轮并行批次结果（上层回填） |
|---|---|---|---|---|---|---|
| G1 | 本机无 Android SDK/NDK/JDK，未交叉编译 `.so`/APK | BLOCKED | S54 jniLibs 0 `.so`；`build-android-so.sh --preflight` 口径；CI run 48955763519 为 CI 侧 debug 产物 | 本机工具链缺失；CI 产物不等于本机可复现 | 装 JDK17+SDK35+NDK+cargo-ndk 后三 ABI 产出 | 待回填 |
| G2 | Android 壳缺 Gradle wrapper | UNTOUCHED | S53 四个 wrapper 文件 ABSENT（仅 properties） | 无 `gradlew`/jar，干净检出不能 assembleDebug | 提交 wrapper 并在干净 runner 验证 | 待回填 |
| G3 | 无 macOS/Xcode，iOS 不能构建 | BLOCKED | S56 xcodeproj/Package.swift/xcframework 均 0；本机 Linux | 需 macOS runner + Xcode | macOS 上 build-rust + make-xcframework + xcodebuild | 待回填 |
| G4 | 两壳单元/UI 测试 | PARTIAL | Android `src/test` 2 个 `.kt`（S55）；iOS `*Tests*.swift`=0；未编译运行 | 无 wrapper/SDK，测试未执行 | Gradle/XCTest 接入并在 runner 绿 | 待回填 |
| G5 | 未真机/模拟器验证 | BLOCKED | `MOBILE-DEVICE-EVIDENCE` open | 无设备矩阵/模拟器/真机证据 | 冻结设备矩阵并留 acceptance-map 证据 | 待回填 |
| G6 | 未签名 release APK/AAB/IPA | BLOCKED | 无 keystore/证书；`required-checks.json:36-37` environment 已登记但 secret 缺 | 签名密钥与 mobile-release 环境 | 配 secret、apksigner/codesign 校验、入 manifest | 待回填 |
| G7 | 无 release 产物（仅 CI debug APK） | PARTIAL | run 48955763519 debug APK 35,300,384B，SHA256 前缀 `c96f82e9347e63194f5a`（主项目目录只读核对）；release 产物无 | debug 签名、非 release、未证明对应 HEAD | release 构建+签名+manifest | 待回填 |
| G8 | EventSink 回调真机验证 | PARTIAL | Rust `event_sink.rs` 回环测试本轮通过（S11）；壳回调代码静态存在 | 真机线程/扇出/销毁/背压未验证 | 真机事件帧与 poll 一致性、无泄漏崩溃 | 待回填 |
| G9 | 推送未接入 | UNTOUCHED | 壳侧无 `registerPushToken` 调用；无 FCM/APNs | 推送通道与设备注册未做 | FCM/APNs + `/api/devices` + 真机证据 | 待回填 |
| G10 | 短信登录服务端 501 | BLOCKED | `identity_mount.rs:8,247-250`；壳诚实展示 | 缺短信供应商（C-05） | 配凭据后真机验证码闭环 | 待回填 |
| G11 | 生活服务 provider 501 | BLOCKED | `providers_mount.rs:68` | 缺 provider 凭据（C-05 同类） | 配 provider 并联调 | 待回填 |
| G12 | CoreHandle/WxlikeClient 双栈未收敛 | PARTIAL | FFI `set_token/outbox_*/open_with_secrets` 导出；S21/S22 静态校验通过；壳仍走 WxlikeClient | 壳侧切换或 ADR-30 正式接受双栈未决策 | 壳切 CoreHandle 并真机验证，或 ADR 记录双栈 | 待回填 |
| G13 | OS Keystore/Keychain 未实现 | PARTIAL | `open_with_secrets` 注入缝在；`SECRETS-OS-BACKED` open；壳未调 `openWithSecrets` | Android Keystore/iOS Keychain 壳侧后端与重启解密验证缺 | 实现 OS 后端 + 测试证明落 OS 存储 | 待回填 |
| G14 | 媒体分片真机全链路 | PARTIAL | `media.upload.part` 路由 + `round2_gaps.rs` 回环通过；壳已调 `mediaUploadPart` | 真机上传→落库→回读→渲染未验证 | 真机全链路证据 | 待回填 |
| G15 | 连接生命周期/自动重连真机 | BLOCKED | 静态 `ConnectionStore.swift`/`OutboxPanel.kt`；无真机 | 切网/弱网/后台自动补发未证实 | 真机网络切换与 outbox 补发证据 | 待回填 |
| G16 | 新 CI job 非必过（skip 非 success） | PARTIAL | 新 job `mobile-android`/`mobile-ios` 非阻断（job.yml 头注释）；`required-checks.json:21-22` 为旧 flutter `android/ios` id | 新 job 进门禁条件未满足 | 满足条件后改 required-checks/gate 并移除 skip | 待回填 |
| G17 | 路径选路未登记新壳目录 | UNTOUCHED | `paths.json` mobile 目标不含 `apps/mobile-android`/`apps/mobile-ios`；本轮未改 | fail-safe full tier；需 CI 登记+测试 | 登记并由 `test_ci.py` 覆盖 | 待回填 |
| G18 | 旧支持文档与新壳源码时间差 | UNTOUCHED | `docs/mobile-support.md` 被 `test_mobile_support.py` 钉死；`known-gaps.json` `MOBILE-NATIVE-SHELLS` 文案滞后（仍写 apps/mobile-ios 不存在） | 按约束本轮不改文档/测试 | 壳满足重新支持条件后统一更新 | 待回填 |

## E. 构建 / QA / 交付（每项完成需代码提交 + 构建或测试证据）

| ID | 条目 | 状态 | 证据（本轮真实命令 / run / 产物） | 阻塞原因 | 下一步 | 本轮并行批次结果（上层回填） |
|---|---|---|---|---|---|---|
| E-01 | 分支提交基线与工作树快照 | PARTIAL | HEAD `570f949`（S00/S01）；报告时工作树 53 项改动（47M/1D/4??，含并行代理在途修改）；QA 未做任何 git 写操作 | 并行改动未提交，提交由上层统一做 | 上层合并并行批次后统一提交并复跑 | 待回填 |
| E-02 | Rust FFI 构建 | REAL（验证类） | `cargo build -p wxlike-ffi` rc=0（qa-run-2 S10，日志 `S10.log`） | 仅本机构建通过，非 release/三 ABI | 合并后复跑确认 | 待回填 |
| E-03 | Rust FFI 测试 | REAL（验证类） | `cargo test -p wxlike-ffi` rc=0（S11）：lib 21 + client 16 + core_handle 7 + event_sink 5 + round2_gaps 7 = **56 passed / 0 failed** | 仅 `wxlike-ffi` crate；非全 workspace | 合并后复跑 | 待回填 |
| E-04 | 移动端绑定静态校验 | REAL（验证类） | S20 `--self-test` rc=0（7 断言）；S21 `--check-exports` rc=0（24 导出，kotlin=1/swift=1）；S22 `--skip-build` rc=0（80 壳文件/527 action/61 类型/115 方法） | 生成绑定为 gitignored 本地产物，干净检出需先 `regenerate.sh`；静态校验不替代编译 | 干净环境先 regenerate 再跑 | 待回填 |
| E-05 | desktop-web 类型检查 | BLOCKED（当前失败） | qa-run-2 S30 `tsc --noEmit` rc=2，4 个错误：`group-settings.tsx:82` visibilityError 未用、`:166` onToggleVisibility 未用、`members.tsx:236` d.members 可能 undefined、`app-service.ts:490` AuthActions 缺 `register` | 复跑期间并行代理正在改这些文件（中间态）；QA 不修业务代码 | 并行批次落定后复跑 S30 至 rc=0 | 待回填 |
| E-06 | desktop-web 单元测试 | BLOCKED（当前被 kill） | qa-run-2 S31 `npm run test` rc=137（vitest worker 超时后 Killed，无最终 Test Files 汇总；部分套件已 ✓） | 运行中资源/worker 挂起或 OOM；需在稳定树复跑 | 合并后单独复跑 `npm run test --prefix apps/desktop-web` | 待回填 |
| E-07 | desktop-web lint | REAL（验证类） | `npm run lint --prefix apps/desktop-web`（eslint `--max-warnings 0`）rc=0（S32） | 仅 lint，不覆盖类型/测试 | 合并后复跑 | 待回填 |
| E-08 | CI 作业测试（ci/jobs/tests） | REAL（验证类） | qa-run-2 S40：pytest 缺失，回退 `python3 -m unittest discover -s ci/jobs/tests`，**218 tests OK / skipped=2**（rc=0，日志 S40.log）；首次未带 cargo PATH 时曾有 1 个环境性失败（dep guard 找不到 cargo），脚本已导出 PATH 后通过 | 本机无 pytest；CI 以 pytest 为准时需在装 pytest 环境复跑 | 装 pytest 后跑 `python3 -m pytest ci/jobs/tests -q` | 待回填 |
| E-09 | Android/iOS 静态盘点脚本 | REAL（验证类） | S50–S56 全部 rc=0：WxMock 计数、wx 引用、PagesD 状态、wrapper、jniLibs、src/test、iOS 工程盘点；脚本 `scripts/qa/verify-all.sh` 可重复执行 | 脚本本身未提交（上层统一提交）；测量值随工作树变动 | 上层提交脚本并在合并后复跑 | 待回填 |
| E-10 | 完成矩阵 + 服务器批准清单 + 文档追加 | PARTIAL | 本文件、`pending-server-approval-2026-12-12.md`、`known-gaps.md` 附录、`win-real-demo-inventory.md` §7、`artifacts/agent-reports/qa-report.md` 均已落盘 | 未提交；需上层评审与统一提交 | 上层 review 后提交 | 待回填 |
| E-11 | 最近 Android debug APK 出包证据 | PARTIAL | CI run `48955763519`；`deliverable-0.5.2-real-contacts/android/app-debug.apk` 35,300,384 bytes，SHA256 前缀 `c96f82e9347e63194f5a`（主项目目录只读核对，worktree 内未检出）；debug 签名、0.5.2 | debug 签名、非 release、未证明对应 HEAD `570f949`、无真机证据 | 对应提交的 release/签名构建 + 真机证据 | 待回填 |
| E-12 | 生产部署与上线 | BLOCKED | 依赖 C-01～C-12；`deploy/production/README.md` 上线检查清单未满足 | 无域名/TLS/ICP/签名/凭据/逐项批准 | 全部 C 项批准并留证后按 release runbook 发布 | 待回填 |
| E-13 | 一条命令可复跑并产出可粘贴结论 | REAL（验证类） | `bash scripts/qa/verify-all.sh` 串起 S00–S56；qa-run-2 退出码 1 来自 E-05/E-06 真实 FAIL（非脚本错误），汇总含每项 PASS/FAIL/SKIP、原始命令与日志路径；失败不吞输出 | 脚本未提交；FAIL 项需业务侧修复后复跑 | 上层合并后复跑至无 FAIL（SKIP/测量缺口不计失败） | 待回填 |
| E-WIN-RAIL | Windows 0.6.0 内部安装包（Rail 修复同源 CSS）CI 构建/下载/校验 | **REAL（内部未签名包）** | run `48966846381` success（job `build-windows-x64` 5m0s，2026-12-12T11:14Z）；artifact `wxlike-windows-0.6.0-7d03948`（id 16613961122）；3 个安装包下载至 `/home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-windows/`，本地 SHA256 与 CI `SHA256SUMS.txt` 一致（en-US.msi `ba1e6c8f…`、zh-CN.msi `0e9328f6…`、setup.exe `dfcd4b6f…`），根 `SHA256SUMS` 校验通过；README 已写；详见 `rail-release-2026-12-12.md` §2；vitest 证据见 §4（installer workflow 不跑 vitest、该 commit 无 ci.yml；本机顺序 threads 诊断覆盖全部 34 文件/330 用例：321 passed/9 failed——notification-pipeline 7、settings 1、macos/context-menu 1，另 wasm-core 本地 wxlike-core 收集错误；Rail 用例 rail-compact 7/7、rail 3/3、swipe-rail 2/2、macos/integration 9/9 全过；非 CI 结果，不得记为 CI 通过） | 未代码签名（内部包，非公开分发）；未在干净 Windows 真机安装/启动验证；installer workflow 不跑 vitest，无 CI 运行时测试证据 | 内部 Windows 测试机安装+Rail 冒烟留证；公开分发需代码签名证书；CI vitest 在测试 workflow 复跑 | 本轮已填（7d03948 / run 48966846381） |
| E-MAC-RAIL | macOS universal 内部包（Rail 修复）CI 构建/下载/校验 | **REAL（内部 ad-hoc 包 0.6.0）** | 重建 run `48969655649` success（job `build-macos-universal` 约 5m54s，headSha `44fb971`，2026-12-12T11:44Z）；artifact `wxlike-macos-0.6.0-44fb971`（id 16614858522，50,593,924 B）；dmg `1878841330e7dffa142d385f0f3357da1906c79e680b7cfb28f9c77cbe32a0b2`（17,830,836 B）、app.tar.gz `7886da9d96be9f85e1f809fb8df7e36fc4ebc37630823998bc3370103b8043bd`（16,231,349 B）经 CI `SHA256SUMS` 与根 `SHA256SUMS`（13 项常规文件）`sha256sum -c` 全 OK；`Info.plist` 的 `CFBundleShortVersionString`/`CFBundleVersion` 均为 0.6.0；`LIPO.txt` 实测 x86_64+arm64；`SIGNING.txt` 实测 `Signature=adhoc`/`TeamIdentifier=not set`（未公证）；下载至 `/home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-macos/`，README 已写（含 `xattr -dr com.apple.quarantine` 首次放行）；旧 run `48966850786` 的 0.5.1 误标包已重命名 `DEPRECATED-wxlike-macos-0.5.1-mislabeled-7d03948/` 并加标注，不进根清单；详见 `rail-release-2026-12-12.md` §3；vitest 证据见 §4（CI 未跑 vitest；顺序 threads 诊断覆盖 34 文件/330 用例：321 passed/9 failed——notification-pipeline 7、settings 1、context-menu 1，wasm-core 本地收集错误；Rail 用例全过；非 CI 结果） | ①ad-hoc 未公证（内部预期，非公开分发）；②未在真实 Mac 安装/启动/Rail 冒烟；③installer workflow 不跑 vitest，无 CI 运行时测试证据（本机全量结果见发布记录 §4，且本机默认 forks 池当前握手超时、threads 池诊断复跑） | 内部 Mac 安装+Gatekeeper 放行+Rail 冒烟留证；公开分发需 Developer ID 签名+公证；CI vitest 在测试 workflow 复跑 | 本轮已填（44fb971 / run 48969655649） |

---

## 回填说明（上层合并并行批次后执行）

1. **只回填最后一列「本轮并行批次结果」**：由合并方在并行改动落定、`bash scripts/qa/verify-all.sh`
   复跑通过后，逐行填写「已合并 commit / 复跑 run 或日志 / 新状态」；**不要直接改写本基线列**，
   以保留 2026-12-12 HEAD `570f949` 的历史快照。
2. **状态升级纪律**：任何条目从 PARTIAL/BLOCKED/UNTOUCHED 升为 REAL，必须补齐「代码提交 + 构建/测试证据 +
   端到端可用证据」三类；仅代码提交或仅脚本 PASS 不得把功能行升 REAL。
3. **C 域回填**：服务器操作必须在用户**逐项批准**（见 `pending-server-approval-2026-12-12.md`）并由获授权运维
   执行后，把脱敏执行证据（健康检查、证书指纹、镜像 digest、回滚点）填入 C 域对应行；未批准前保持 BLOCKED。
4. **复跑口径**：在仓库根执行 `bash scripts/qa/verify-all.sh`（可用 `QA_LOG_DIR=<dir>` 持久化日志）；
   脚本退出码 0 表示无 FAIL（SKIP 与静态测量缺口不计失败），退出码 1 表示存在真实失败，需看对应 `S*.log`。
5. **工作树中间态提示**：本轮 qa-run-2 运行期间并行代理仍在改 `apps/mobile-android/**`、
   `apps/desktop-web/**`、`crates/**`（如 `WxMock.kt` 被删、`app-service.ts` register 在途），
   因此 S30/S31 与 S50–S52 的数值是**时点快照**；合并后必须以稳定树复跑结果为准。
