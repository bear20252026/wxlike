# wxlike 移动端（Zone B：Flutter + Rust UniFFI）

> **发布状态：不受支持（unsupported）。**
> 本目录没有受支持的 Android/iOS 生产构建，也不产出 APK/AAB/IPA 发布物。
> 机器可读状态见 `ci/jobs/policy/mobile-support.json`，完整边界见
> `docs/mobile-support.md`。下面的构建说明只用于本地复现历史问题，不能当作
> 发布证据，也不能用于关闭 `MOBILE-NATIVE-SHELLS`。

> **⚠️ 退役过渡（ADR-29 D1「−Dart」，2026-11-16）**
> 本 Flutter 壳已从 CI 与发布链退役（ci/jobs/policy/disabled-jobs.json）。
> 第三方 uniffi-bindgen-dart 0.2.0 不支持 D3 的 EventSink 回调接口，生成的
> Dart 绑定不可编译；crates/ffi/regenerate.sh 默认**不再产 Dart**（需显式
> --dart，且生成器恢复回调支持前该路径仍不可用）。**下文流程当前走不通**，
> 保留作历史参考。原生路线见 ADR-29：Kotlin/Swift 绑定（官方后端）+ 共享
> Rust 核心；完整移除排 P3。
三屏：登录 → 会话列表 → 聊天。逻辑全在 Rust，Dart 只画界面。

---

## 0. 2026-12-06 代码级骨架审计与本轮改动（权威现状，先读这里）

> **与 G12/G13 文档的关系（冲突以代码现状为准）**：`docs/full-platform-delivery/teams/G12.md`、
> `G13.md` 中 G12/G13 各 6 张卡均为 **RETIRED**（ADR-29 D1，Flutter 路线退役），
> `docs/mobile-support.md` 明确 `apps/mobile` 是**不受支持的退役参考壳**，不产出 APK/AAB/IPA，
> 也不关闭 `MOBILE-NATIVE-SHELLS`。本轮按任务要求在 **`apps/mobile/**` 写权限内**把工程做成
> "源码层面可构建的骨架 + 共享 Rust core 适配 + 登录/单聊/图片最小闭环"，**属于本地实验性代码加固，
> 不是发布证据，没有也不会伪造任何 APK/IPA**。原生壳（`apps/mobile-ios`）仍不存在。

### 0.1 本机环境判定（2026-12-06，Linux 云主机，命令真实输出）

| 工具 / 项 | 结果 | 说明 |
| --- | --- | --- |
| `flutter` | **未安装**（`command -v flutter` 无） | 无法 `flutter analyze/test/build` |
| `dart` | **未安装** | 同上 |
| `ANDROID_HOME` / `ANDROID_SDK_ROOT` | **空** | 无 Android SDK |
| `java` | OpenJDK **11.0.33** | 本工程 `build.gradle.kts` 设 `targetCompatibility=17` 且 AGP 8 需 **JDK 17**，11 不足 |
| Android NDK | **无**（无 SDK 目录） | 无法交叉编译 `.so` |
| `rustc` / `cargo` | **有**（`~/.cargo/bin`，Rust 1.100.0；非登录 shell 需 `export PATH="$HOME/.cargo/bin:$PATH"`） | 第二轮已 `cargo check -p wxlike-ffi` 与 `--tests` 通过（见 0.7） |
| Rust android targets | **无**（`rustup target list --installed` 仅 host） | 无 `aarch64-linux-android` 等，Android 交叉编译 **NOT_RUN** |
| `node` / `python3` | v22.23.4 / 3.12.11 | 仅用于 YAML/JSON/导入一致性静态校验 |

**结论：本机不具备任何 Flutter/Android/Rust 构建条件，因此本轮没有、也不可能产出构建产物；
以下"闭环"均指**代码层面接线完整**，真实编译/运行需在 0.5 的机器上进行。**

### 0.2 本轮实际跑过的自检（exit code 真实）

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| Shell 语法 | `bash -n build_android.sh tool/build-rust.sh tool/build-rust-ios.sh` | 三个均 **exit 0** |
| pubspec 解析 | `python3 -c "yaml.safe_load(open('pubspec.yaml'))"` | OK：`name=wxlike_mobile`，`sdk=^3.13.0` |
| 策略 JSON | `python3 -c "json.load(open('ci/jobs/policy/mobile-support.json'))"` | valid |
| Dart 相对导入 | 自写脚本解析 4 个改动文件的 `import` | **ALL RESOLVE**（无悬空相对导入） |
| 伪造产物排查 | `find apps/mobile -name '*.apk' -o -name '*.ipa' -o -name '*.aab'` | 空（无假二进制） |
| `flutter analyze` | — | **未跑**：无 Flutter/Dart SDK，不声称 0 error |
| `flutter test` | — | **未跑**：无 SDK；未改动任何既有测试期望 |

> 静态检查不能替代 analyzer：Dart 类型/空安全/lint 需在装了 Flutter SDK 后跑
> `flutter analyze`（目标 0 error）与 `flutter test`。

### 0.3 本轮改了 / 新增的文件（全部在 `apps/mobile/**`）

- **新增** `lib/features/chat/composer/ffi_attachment_port.dart`：图片/语音/媒体读取的
  mobile 侧真实适配层（`FfiAttachmentPort` 实现 `AttachmentPort` + `MediaViewPort`，
  `MediaCoreGateway` 接缝 + 默认 `UnavailableMediaCoreGateway`）。核心缺 FFI 时抛
  `MEDIA_CORE_NOT_EXPORTED`，**绝不伪造 `media_id`/图片字节**。
- **改** `lib/main.dart`：组合根 `ProductionRoot` 注入 `FfiAttachmentPort`，同时作为
  `attachments` 与 `mediaView` 传给产品壳（此前 `attachments` 默认 `Unavailable`，图片链路在组合根断开）。
- **改** `lib/shell/mobile_app.dart`：新增可选 `mediaView` 端口并透传到时间线页。
- **改** `lib/features/chat/timeline/timeline_page.dart`：图片消息气泡（占位 + `media_id` 短码），
  点击经 `MediaViewPort.fetchImage` 读取；成功走 `Image.memory` 渲染，失败弹明确错误态，不渲染假图。
- **改** `tool/build-rust.sh`：去掉硬编码 Windows 路径，补齐 ANDROID_HOME/NDK/cargo-ndk/rust target
  校验、ABI 映射、产物校验，支持 `ANDROID_ABIS` 与 `debug|release`。
- **改** `android/app/build.gradle.kts`：`defaultConfig.ndk.abiFilters = [arm64-v8a, x86_64]`，
  与 `build-rust.sh` 产出对齐；release 签名硬失败逻辑保持不变。
- **新增** `ios/` 工程骨架：`Podfile`、`Runner/Info.plist`（相册/相机/麦克风/位置权限 + `wxlike` 深链）、
  `Runner/AppDelegate.swift`、`Runner/Runner-Bridging-Header.h`、`Flutter/README.md`、`.gitignore`、`README.md`。
- **新增** `tool/build-rust-ios.sh`：macOS 守卫 + 真实 `cargo build --target aarch64-apple-ios(-sim)`
  与 `xcodebuild -create-xcframework` 骨架；非 macOS 直接 exit 1，不伪造产物。
- **改** `README.md`：本权威章节。

### 0.4 最小闭环实现状态（代码层面）

| 闭环段 | 代码状态 | 真实运行阻塞 |
| --- | --- | --- |
| **登录·账号密码** | 闭环：`ServiceAccountPort` → `WxlikeClient.login/register`（`crates/ffi`）；登录页"更多登录方式 → 账号密码登录"，`test/g12/mobile_app_test.dart` 覆盖登录→壳→退出 | 需 Flutter SDK + 可用服务端 + `libwxlike_ffi.so`（当前均缺） |
| **登录·扫码** | 代码闭环：mobile 侧真实 HTTP 适配 `HttpQrIdentityPort`（`lib/features/auth/qr_approval/qr_http_identity.dart`） | 依赖服务端 `/api/qr/*`；`tool/fake_wx_server.dart` 未实现 QR |
| **登录·手机号+验证码** | UI 与 `IdentityPort` 接口在；默认 `UnavailableIdentityPort`，不伪造验证码 | `crates/ffi` **未导出** identity 短信动作；`crates/features/identity/src/login_challenge.rs` 有完整短信挑战实现但未被 `wxlike-ffi` 导出；mobile 侧也无短信 HTTP 适配 |
| **会话列表** | 闭环：`FfiMessagingPort.conversations/watch` 走 FFI；`ConversationsController.live` 持有 `LiveInfo`；会话页 `_LiveDot` 显示 **在线/离线/未登录**（来自 Rust，非写死），离线显示缓存 banner + 错误重试 | 同上（需 FFI/服务端） |
| **单聊文本收发** | 闭环：`sendText` → FFI `send_text` + outbox 补发；时间线 watch 增量、按 msg_id 去重/seq 排序、未读定位、失败重试（`timeline_test.dart` 覆盖） | 同上 |
| **图片·发送** | UI/状态机闭环：相册/拍照/文件 → 权限 → 采集 → `AttachmentPort.upload` → `sendMedia`，permission/upload/send 三阶段失败 + 重试 + 草稿恢复（`composer_test.dart` 覆盖）；本轮已在组合根接通 `FfiAttachmentPort` | **`crates/ffi` 无 `media.upload.*` 与 `messaging.send(kind:image)`**（已核对 `crates/ffi/src/client/mod.rs`、`types.rs`）；默认网关抛 `MEDIA_CORE_NOT_EXPORTED`，输入器停在"上传失败"态。按约束未改 `crates/ffi` |
| **图片·接收渲染** | 时间线图片气泡 + 点击读取；成功路径 `Image.memory` 已写，失败显式提示 | `crates/ffi` 无 `media.blob.get`；server 有 `media_mount.rs` 挂载 `/api/media/{id}/url` 但未经 FFI 暴露 |
| **真实连接状态** | 列表页 `_LiveDot`（`LiveInfo.state`）+ 缓存/错误 banner；聊天页缓存 banner 与网络恢复；均来自 Rust `LiveInfo`/`NetworkStatus`，**不假装在线** | 需 FFI 连接 |

`tool/fake_wx_server.dart` 仅用于无真实服务端时的本地联调兜底；UI 的在线状态只认 Rust
`LiveInfo`/平台 `NetworkStatus`，fake server 不会让界面显示"已在线"。

### 0.5 在真实机器上构建（依赖与步骤；本机未执行）

**Android（需 Linux/macOS + Android SDK）**

1. Flutter SDK（Dart `^3.13.0`，对应 Flutter 3.4x）、**JDK 17**、Android SDK + NDK（版本以 `flutter.ndkVersion` 为准）。
2. `export ANDROID_HOME=$HOME/Android/Sdk`；`rustup target add aarch64-linux-android x86_64-linux-android`；`cargo install cargo-ndk`。
3. 先出 Rust `.so`：`bash apps/mobile/tool/build-rust.sh debug`（只产 `jniLibs`，不产 Dart 绑定）。
4. 旧 Flutter 壳完整脚本：`ALLOW_RETIRED=1 apps/mobile/build_android.sh --debug`
   （默认 fail-fast，因为 Dart 绑定生成器退役；`ALLOW_RETIRED=1` 仅为尝试，生成器恢复前 `flutter analyze/build` 仍会因缺 `lib/src/rust/wxlike_ffi.dart` 失败）。
5. release 还需 `apps/mobile/android/key.properties`（storeFile/storePassword/keyAlias/keyPassword），Gradle 缺签名会硬失败，不接受 debug 签名冒充 release。

**iOS（仅 macOS + Xcode + 签名；本 Linux 主机未验证）**

见 `ios/README.md`：`flutter create --platforms=ios .` 生成 `Runner.xcodeproj` → `flutter pub get`
→ `cd ios && pod install` → Xcode 配 Team → `flutter build ios`。Rust 侧 `tool/build-rust-ios.sh`
为骨架，且 `crates/ffi` 需补 `staticlib` 才能产 `.a`/XCFramework（本轮未改 `crates/ffi`）。

### 0.6 仍存在的具体代码缺口（按阻塞优先级）

1. **`crates/ffi` 媒体 FFI 缺失**：`media.upload.begin/part/complete`、`messaging.send(kind:"image")`、
   `media.blob.get`。补齐后只需把 `FfiAttachmentPort` 的默认 `MediaCoreGateway` 换成调 FFI 的实现，UI/控制器不变。
2. **`crates/ffi` identity FFI 缺失**：手机号验证码（`crates/features/identity/src/login_challenge.rs` 已实现但未导出）与扫码登录的 FFI 面；或在 mobile 侧补真实短信 HTTP 适配与服务端路由。
3. **Dart UniFFI 生成器退役（`DART-BINDGEN-RETIRED`）**：EventSink 回调生成非法 Dart，
   `lib/src/rust/wxlike_ffi.dart` 缺失，旧 Flutter 壳 `flutter analyze/build` 无法转绿；需上游修复或正式转原生壳。
4. **iOS 工程未在 macOS 落地**：`Runner.xcodeproj`/storyboard 需 `flutter create` 生成；Rust XCFramework 未接；无签名，未验证。
5. **真机证据缺失**：冷启动、推送、重连、图片端到端上传/下载均未在真机验证（`docs/mobile-support.md` 重新支持条件）。

### 0.7 第二轮（2026-12-06）：`crates/ffi` 补齐图片 + 短信 FFI，mobile 接真实网关

> 本节更新 0.4 中"短信/图片"两行与 0.6 第 1、2 条的状态。写权限本轮为
> `apps/mobile/**` + `crates/ffi/**`；未改 `crates/client`、`crates/client-core`、
> `crates/types`、`crates/cmd`、`server`、`crates/features`。**仍不产出假 APK/IPA，
> 不 commit/push，不 reset/覆盖他人改动。**

#### 0.7.1 真实自检（exit code）

| 检查 | 命令 | 结果 |
| --- | --- | --- |
| FFI host 编译 | `cargo check -p wxlike-ffi`（`PATH=$HOME/.cargo/bin:$PATH`） | **exit 0** |
| FFI 测试目标只编译 | `cargo check -p wxlike-ffi --tests`（不跑 `cargo test`） | **exit 0** |
| Dart 静态检查 | 无 `dart`/`flutter` SDK，未跑 `dart analyze`/`flutter analyze` | 仅做括号平衡、相对导入解析、Dart op↔Rust 方法名一致性脚本检查（唯一悬空导入是既有的生成绑定 `lib/src/rust/wxlike_ffi.dart`，DART-BINDGEN-RETIRED） |
| Android 交叉编译 | `tool/build-rust.sh` | **NOT_RUN**：本机无 NDK/Android target；脚本 ABI/NDK 校验未放宽，缺项即非 0 退出 |
| 假产物排查 | `find apps/mobile -name '*.apk' -o -name '*.ipa' -o -name '*.aab'` | 空 |

#### 0.7.2 `crates/ffi` 新增导出（逐方法底层来源）

| FFI 方法（Rust） | 底层来源 | 状态 |
| --- | --- | --- |
| `media_upload_begin` | 真接已有执行器动作 `media.upload.start`（`crates/client/src/execute/handlers.rs`，`POST /api/v1/uploads`） | **真接**；返回真实 `upload_id` + 原始回包 |
| `media_upload_part` | **第三轮已真接**：`Http::upload_chunk`（`crates/client/src/lib.rs`，`PUT /api/v1/uploads/{id}/chunks?offset=N` + 可选 `x-chunk-sha256` 头 + 原始字节 body）。服务端分片入口 `/chunks` **已存在**（`crates/features/media/src/http.rs::upload_chunk`，offset 顺序写入、重复 offset 摘要一致时幂等重放） | **真接（offset 语义，非 part_no/total）**；404/409/413/400 经 `classify` 明确上抛，不返回假回执。详见 0.8 |
| `media_upload_complete` | 真接 `media.upload.complete`（`POST /api/v1/uploads/{id}/complete`） | **真接**；`media_id` 缺失时返回空串，Dart 拒绝发送 |
| `send_image` | **第三轮改为并入文本同一条 outbox 持久化队列**：`enqueue_with_id(kind="image",{conv,text,media_id,idempotency_key})`，`try_send` 的 image 分支用 `Http::post_idempotent` 发 `kind:"image"`+`media_id`；outbox `task_id` 即线上幂等键，重试复用。成功 `mark_sent`、可重试网络错 `record_failure` 指数退避、4xx 永久错 `mark_failed`，重启后 pump/`due` 恢复补发 | **代码真接 + 持久化补发/终态**；服务端图片 ingress 未就绪时运行时如实 4xx 进入失败/终态（见 0.7.4-1、0.8） |
| `media_blob_get` | 真接 `Http::download(media_id, thumb)`（`GET /api/media/{id}[?thumb=1]`） | **真接**；返回 `Vec<u8>` + MIME（旧平台媒体挂载路由；v1 签名短链 `media.object.access` 为另一条路径） |
| `identity_login_challenge` | 复用 `Http::expect_json` 发真实 POST 到暂定 `/api/v1/identity/login/challenge`，body 按契约 `challenge`（phone/purpose/default_cc/device_id） | **代码真接**；服务端路由由另一代理挂载，路径/信封/回包字段待对齐（见 0.7.4） |
| `identity_login_verify` | 真实 POST `/api/v1/identity/login/verify`（challenge_id + 6 位 code + 可选 consents）；成功按 `$defs.grant` 取 `access_token` 并由 Rust 写本地凭据（同 `login()` 口径） | **代码真接**；成功但缺 `access_token` 明确报错，不伪造登录态 |
| `identity_login_resend` | 真实 POST 暂定 `/api/v1/identity/login/resend`；契约 `identity-v1` **无 resend 命令**，按"同 purpose 重新 challenge + 带原 challenge_id 关联"实现 | **代码真接（路径/语义待服务端确认）** |

新增记录类型（`crates/ffi/src/types.rs`，均 `#[derive(uniffi::Record)]`）：
`FfiMediaUploadSession`、`FfiUploadPartAck`、`FfiMediaUploadResult`、`FfiMediaBlob`、`FfiSmsChallenge`；
`error.rs` 新增 `WxlikeError::NotImplemented`（`not_implemented()` 构造器，`retryable()=false`）；
`lib.rs` 导出上述类型。

#### 0.7.3 `apps/mobile` 接线

- `lib/src/service.dart`：`WxlikeService` 抽象 + `FfiWxlikeService` + worker `_dispatch` 新增 8 个 op；
  导出 5 个新记录与 `WxlikeErrorExceptionNotImplemented`；`describeError` 增加"该能力尚未接通"分支。
- `lib/features/chat/composer/ffi_attachment_port.dart`：新增 **`FfiMediaCoreGateway`** 并把
  `FfiAttachmentPort` 默认网关从 `UnavailableMediaCoreGateway` 换成它（仍可注入测试网关）。
  - `upload`（第三轮）：`mediaUploadBegin` → 按 `session.partSize` 顺序分片调
    `mediaUploadPart`（真实 `/chunks?offset=`）→ `mediaUploadComplete`，取 `media_id`
    （服务端 `object_id`）返回 `UploadedMedia`；`CapturedMedia` 新增可选 `data`(Uint8List?)
    与 `sha256`(String?) 字节/摘要载荷。当前平台通道不回传字节，运行期在本地校验阶段抛
    `MEDIA_BYTES_UNAVAILABLE` / `MEDIA_DIGEST_UNAVAILABLE`（可重试，**不伪造 media_id**）；
  - `sendMedia` → `sendImage`（第三轮起走 outbox 持久化队列，返回 `SendOutcome.state`）；
    `fetchImage` → `mediaBlobGet` 并映射为本地 `MediaBlob`；
  - 语音发送/播放本轮无 FFI，继续抛 `VOICE_MEDIA_NOT_EXPORTED`。
- 新增 `lib/features/auth/ffi_identity_port.dart`：`FfiIdentityPort implements IdentityPort`，
  短信 `requestSmsCode/resendSmsCode/verifySmsCode` 接新 FFI（E.164 拼号、consents 序列化、
  挑战→`PhoneChallenge` 映射）；协议文档/挑战恢复/扫码授权委托给 fallback（生产为 `HttpQrIdentityPort`）。
- `lib/main.dart`：组合根 `_identity = FfiIdentityPort(_switching, fallback: buildQrIdentityPort(...))`；
  `_SwitchingService` 转发 8 个新方法；`_attachments` 自动使用新默认网关。
- `test/screens_test.dart`：`StubService` 补 8 个接口桩（**未改任何断言**）。

#### 0.7.4 仍需服务端 / 其他 crate 补的具体东西

1. **图片消息 ingress（服务端 G03/CHAT）**：`POST /api/conv/{conv}/send` 的 `SendBody`
   需接受 `kind:"image"` + `media_id`（及可选 caption），并走 `MsgBody::Bytes` 入 hub；
   当前 `server/src/history/handlers.rs::send_message` 强制非空 text 且只建文本 Envelope，
   所以 `send_image` 运行时会被 422 拒绝。
2. ~~**分片上传通道（`crates/client`）**~~ **第三轮已闭环（代码层）**：`crates/client` 新增
   `Http::upload_chunk`，ffi `media_upload_part` 已真接服务端真实端点
   `PUT /api/v1/uploads/{id}/chunks?offset=N`（**服务端用 offset，不是 `/parts` 的 part_no**）。
   遗留：`crates/cmd` catalog 仍无 `media.upload.part` 动作（本轮 `crates/cmd` 只读），故 ffi
   直接调 `Http` 而非 `Executor::run`；CLI/桌面 parity 需后续在 `crates/cmd` 注册该 action。
3. **选图字节回传（mobile 平台通道）**：`CapturedMedia` 目前只有 `ref`(content:///路径) 与
   `bytes`(int 大小)，`MethodChannelPlatform.pickPhoto` 需回传 `Uint8List`（或 Rust 侧按
   content:// 读取），否则分片上传无字节可发。
4. **identity 服务端路由（G02，另一代理在挂）**：需确认并对齐
   `challenge/verify/resend` 的**真实 REST 路径**、是否用 `{ok,data,error}` 信封、
   challenge 回包字段（`challenge_id/masked_phone/expires_at_ms/resend_after_ms/attempts_left`）、
   verify 成功 grant 字段（契约 `$defs.grant`：`sid/access_token/refresh_token/expires_at/audience`）；
   **契约无 `identity.login.resend`**，需决定复用 challenge 还是新增命令；
   协议文档 `identity.consent_documents` 也无对应命令/路由，短信登录的"同意协议"前置仍被阻塞。
5. **Dart 绑定生成器退役（DART-BINDGEN-RETIRED）**：新增的 `#[uniffi::export]` 方法不会生成到
   `lib/src/rust/wxlike_ffi.dart`（该文件当前缺失），故 `flutter analyze/test/build` 仍无法转绿；
   需上游修复 uniffi-bindgen-dart 或正式转 Kotlin/Swift 原生壳。本轮 Dart 接线为源码级一致，未在 SDK 下编译。
6. ~~**图片 outbox 持久化补发**~~ **第三轮已闭环（代码层）**：`send_image` 并入文本同一条
   `outbox` 表/状态机（`kind="image"`，持久化 `media_id/conv/idempotency_key`），`try_send`
   按 kind 分支发送；成功 `mark_sent`、可重试错指数退避、4xx 永久错 `mark_failed`，重启后
   pump/`due` 恢复，重试复用同一 `task_id`（= 线上幂等键）。

---

### 0.8 第三轮收口（2026-12-06）：分片真接 + 图片 outbox 补发

> 本轮写权限：`apps/mobile/**`、`crates/ffi/**`、`crates/client/**`（仅新增方法/动作，
> 不改既有 handler 语义；未动 `crates/client-core`/`crates/types`/`crates/cmd`/`server`）。
> 未 reset、未覆盖他人改动、未 commit/push。

#### 0.8.1 环境判定（本机 vm，真实结果）

| 项 | 结果 |
| --- | --- |
| `cargo` / `rustc` | **有**，1.100.0（`$HOME/.cargo/bin`） |
| Rust android targets | **无**（`rustup target list --installed \| grep android` 为空，仅 host）→ Android 交叉编译 `NOT_RUN` |
| `flutter` / `dart` | **无**（`which` 为空）→ `flutter analyze/test/build`、`dart analyze` 均**未跑** |
| `ANDROID_HOME` / SDK | **空**，无 Android SDK 目录 |
| NDK | **无** |
| `java` | 11.0.33（AGP 8 需 JDK 17，即便装了 SDK 也会被拦） |

结论：**不产出假 APK/IPA/AAB**；Rust 仅做 host `cargo check`，Dart 仅做括号/导入/方法名
一致性静态检查（见 0.8.4）。`tool/build-rust.sh` 的 ANDROID_HOME/NDK/cargo-ndk/target 校验
未放宽，缺项时 exit 非 0 并打印缺项。

#### 0.8.2 分片上传真实链路（服务端现状：`/chunks` 已存在，无需另挂路由）

服务端 `crates/features/media/src/http.rs` + `uploads.rs`（已由 `server/src/media_mount.rs`
merge 进 `/api/v1`，Bearer 走 PlatformSessions）的权威形状：

1. `POST /api/v1/uploads` body `{purpose,name,size,mime,digest?}` → 201 `UploadSession`
   （`upload_id`、`chunk_size`、`offset`、`object_id`…）。注意 `Purpose` 枚举**无 `image`**，
   聊天图片用途是 `attachment`（`category_for` 再按 `image/*` MIME 分类）；ffi
   `media_upload_begin` 新增 `normalize_media_purpose`，把 `chat-image/image/photo` 归一到
   `attachment`，未知值原样交给服务端 400。
2. `PUT /api/v1/uploads/{id}/chunks?offset={u64}`：原始字节 body，可选
   `x-chunk-sha256` 头；必须顺序到达（offset 不符 → 409），`1<=len<=chunk_size`，
   重复 offset 且摘要一致为幂等重放；返回 `UploadProgress{upload_id,offset,declared_size,complete}`。
3. `POST /api/v1/uploads/{id}/complete` body `{digest?}` → `CompletedUpload{object_id,file_id,
   size,digest,mime,newly_stored}`；**`object_id` 即内容寻址 sha256，也就是后续发图片用的 `media_id`**。

客户端/FFI 改动：

- `crates/client/src/lib.rs` **新增** `Http::upload_chunk(upload_id, offset, bytes, chunk_sha256)`
  （`PUT .../chunks?offset=`、`application/octet-stream`、可选 `x-chunk-sha256`，路径字符集校验，
  非 2xx 走 `status_error` 带服务端文案）。未改任何既有方法。
- `crates/ffi/src/client/mod.rs`：`media_upload_part` 从 `NOT_IMPLEMENTED` 改为真调
  `Http::upload_chunk`；签名由 `(part_index,content_type)` 改为 **`(offset,bytes,digest)`**
  （服务端是 offset 语义，分片 MIME 固定 octet-stream）；`FfiUploadPartAck` 字段改为
  `{upload_id,offset,declared_size,complete,raw_json}`。`media_upload_begin` 额外读服务端
  `chunk_size`（兼容旧 `part_size`）。
- 404（会话缺失/过期）、409（offset 错位/字节冲突）、413（超片）、400（摘要不符）经
  `classify` 上抛为明确错误，Dart 网关进入失败态并可重试，**不返回假回执**。
- 遗留：`crates/cmd` catalog 无 `media.upload.part`（本轮只读 `crates/cmd`），`Executor::run`
  会因 UnknownCommand 拒绝，故 ffi 直接调 `Http`（Bearer 由 `prepare` 统一带上，服务端鉴权）；
  CLI/桌面 parity 需后续在 `crates/cmd` 注册该 action。

#### 0.8.3 图片消息并入文本同一条 outbox（同库表/同状态机）

- `send_image`（`crates/ffi/src/client/mod.rs`）改为：`Policy::authorize("msg.send")` →
  `send_lock` → `outbox.enqueue_with_id(idempotency_key, conv, "image", {conv,text,media_id,
  idempotency_key}, now)`（**调用方幂等键即 outbox `task_id`**，入队持久化 kind/media_id/conv/key）
  → 构造 `OutboxTask` → `send_now`。
- `try_send`（`crates/ffi/src/client/internal.rs`）新增 `task.kind=="image"` 分支：校验
  `media_id` 非空（缺失→永久失败），用 `Http::post_idempotent("/api/conv/{conv}/send",
  {text,kind:"image",media_id,idempotency_key:task.task_id}, task.task_id)` 发送；
  成功取 `msg_id`，失败按 `classify(&err).retryable()` 分 `SendFailure::retryable/permanent`。
- 状态机/终态规则（复用 `crates/core/src/outbox.rs`，未改）：
  - 成功 → `mark_sent` + `cache.put_sent`（`message_of` 第三轮起把 `media_id` 写进本地占位行，
    时间线可渲染图片气泡）；
  - 可重试网络错 → `record_failure` 指数退避（`MAX_ATTEMPTS` 用尽自动落 `failed`），pump 线程
    仅在 `online` 时补发，**重启后** outbox sqlite 恢复 pending 行由 `due`/pump 继续；
  - 永久错（4xx 权限/格式，`classify` 判 non-retryable）→ `mark_failed` 终态，不无限重试；
  - UI 经 `outbox_status`（pending/failed/entries）与 `live_info` 待发计数、以及 `send_image`
    同步返回的 `SendOutcome.state`（Sent/Pending/Failed）感知真实状态。
- 重试期间 `task_id`（= 线上 `Idempotency-Key`）始终复用同一个，服务端去重，不会产生第二条。

#### 0.8.4 自检真实结果

| 命令 | 结果 |
| --- | --- |
| `cargo check -p wxlike-client` | **exit 0**（仅既有 workspace `x25519-dalek` unused 警告，与本轮无关） |
| `cargo check -p wxlike-ffi` | **exit 0** |
| `cargo check -p wxlike-ffi --tests` | **exit 0**（仅编译，未跑 `cargo test`） |
| Dart 静态检查（无 SDK） | 5 个改动 Dart 文件去字符串/注释后 `(){}[]` 全平衡；`mediaUploadPart` 声明/转发/调用均为 4 参，方法名一致；**未跑 `dart analyze`/`flutter analyze`**（无 SDK，且生成绑定 `lib/rust/wxlike_ffi.dart` 缺失） |

未跑全仓 `--all-targets`、未跑 `cargo test`、未产出任何 APK/IPA/AAB。

#### 0.8.5 仍剩的具体缺口

1. **服务端图片消息 ingress（G03/CHAT，另一代理）**：`POST /api/conv/{conv}/send` 的 `SendBody`
   仍只收 `text/idempotency_key/quote_of`，图片 `kind:"image"+media_id` 会被 422 拒绝；
   outbox 会把它归类为 4xx 永久失败落 `failed`（明确失败态，非假成功）。需服务端接受图片 body。
2. **mobile 选图字节 + 摘要回传（平台通道）**：`CapturedMedia` 第三轮新增可选 `data`(Uint8List?)
   与 `sha256`(String?)，但 `method_channel_platform.dart` 当前只回传大小整数 `bytes`，故运行期
   `FfiMediaCoreGateway.upload` 抛 `MEDIA_BYTES_UNAVAILABLE`/`MEDIA_DIGEST_UNAVAILABLE`；需原生
   通道回传字节（或 Rust 侧按 content:// 读取）与整文件 sha256（或 mobile 引入 `crypto` 包）。
3. **`crates/cmd` catalog 注册 `media.upload.part`**：当前 ffi 直连 `Http`；CLI/桌面 parity 需补
   catalog action + handler（`crates/cmd` 本轮只读）。
4. **Dart 绑定生成器退役（DART-BINDGEN-RETIRED）**：新增/改签名的 `#[uniffi::export]` 不会生成到
   `lib/src/rust/wxlike_ffi.dart`（文件缺失），`flutter analyze/test/build` 仍无法转绿；本轮 Dart
   为源码级一致 + 静态检查，未在 SDK 下编译。
5. **identity 短信路由/consent（G02，另一代理）**：`challenge/verify/resend` 真实路径、信封、
   回包字段与 `identity.consent_documents` 同意前置仍待服务端对齐（见 0.7.4-4）。
6. **Android/iOS 真机构建**：缺 Android SDK/NDK/JDK17 与 Rust android target、无 macOS/Xcode，
   交叉编译与 iOS 工程均 `NOT_RUN`；`tool/build-rust.sh`/`build_android.sh`/`build-rust-ios.sh`
   保持诚实 fail-fast，未放宽校验。

### 0.9 第四轮（2026-12-06）：选图字节过通道 + cmd 分片 catalog + 绑定生成脚本/契约

#### 0.9.1 选图字节 + 摘要真过通道（不伪造字节）

- 新增 `lib/platform/media_byte_loader.dart`：`PlatformMediaByteLoader` 优先级——
  ① `CapturedMedia.data/sha256` 已由通道回传；② `ref` 为本地文件（拍照绝对路径/`file://`）→
  `File.readAsBytes()` + `crypto` 算整文件 SHA-256（`pubspec.yaml` 新增 `crypto: ^3.0.6`）；
  ③ `content://` → 原生 `media.readBytes`；都拿不到抛 `G12Failure`
  （`MEDIA_BYTES_CHANNEL_UNWIRED`/`MEDIA_BYTES_UNAVAILABLE`/`MEDIA_DIGEST_UNAVAILABLE`），
  **不返回空字节、不编造摘要**。
- `method_channel_platform.dart` 新增 `readMediaBytes`（base64 解码 + 摘要非空校验）；
  `platform_ports.dart` 新增 `LoadedMediaBytes`/`MediaByteLoader` 与 `CapturedMedia.copyWith`
  （**未改 `PlatformPort` 抽象**，测试 `FakePlatform` 不受影响）。
- Android `MainActivity.kt` 新增 `media.readBytes`：`contentResolver.openInputStream`/`File`
  读字节、`MessageDigest("SHA-256")`、`Base64.NO_WRAP` 回 `{data_b64,sha256,mime_type,size}`，
  失败走 `result.error`。**Kotlin 本机未编译（无 Android SDK/NDK），需真机构建验证。**
- `FfiMediaCoreGateway.upload` 改为注入 loader：真实字节 → `mediaUploadBegin`（purpose 归一
  `attachment`）→ 按 `session.partSize`（缺省 8 MiB）切片逐片 `mediaUploadPart`（以 `ack.offset`
  推进；同 offset 瞬时失败 ≤3 次指数退避，400/401/403/404/409/413 与 `Invalid/NotImplemented`
  终态即抛）→ `mediaUploadComplete` 取**非空** `mediaId` → `sendImage` 入 outbox。
  `main.dart` 组合根注入 `PlatformMediaByteLoader(platform: _platform)`。
- 失败显示：loader/网关异常经 `FfiAttachmentPort` 统一转 `G12Failure`，输入器进入失败态并保留
  重试；不产生假 media_id。跨次上传的 upload_id+offset 持久化续传仍未做（见 0.9.5）。

#### 0.9.2 `crates/cmd` 补 `media.upload.part`（catalog 真实现，非目录占位）

- `crates/cmd/src/catalog/media.rs` 新增 `MEDIA_UPLOAD_PART`（参数 `upload_id`/`offset`/
  `sha256?`/`data_base64?`/`file?`；`Capability::Write`、`ScopeClass::Media`、
  `Confirmation::None`、`Idempotency::None`）；`catalog/mod.rs` 注册进 CATALOG（50→51），
  并同步两处快照测试的计数与精确 id 顺序（`media.upload.start` 后插入 `media.upload.part`）。
- **真实执行链与权限边界**：`crates/cmd` 是纯目录/策略 crate（Cargo 依赖不含 `wxlike-client`，
  且 `wxlike-client` 反向依赖 `wxlike-cmd`），**无法在 cmd 内调 `Http::upload_chunk`**。
  执行 handler 需在本轮只读的 `crates/client/src/execute/handlers.rs` 新增
  `("media.upload.part", handler)`：解码 `data_base64` 或读 `file` 原始字节 →
  `Http::upload_chunk(upload_id, offset, &bytes, sha256)`，错误按 401/403/404/409/413 分类；
  CLI 字节源在 `crates/cli/src/run.rs` 补 stdin/`--file`/base64 入参。ffi 第三轮已有可运行的
  真实调用路径证明 `Http::upload_chunk` 可用。桌面 `ui/src-tauri` 的 `IMPLEMENTED_ACTIONS`
  **已含**该 id（无需补字面量），但其 `media.inc::act_media_upload_part` 当前是本地内存缓冲
  stub（`core.uploads` HashMap），未调服务端 `/chunks`。

#### 0.9.3 绑定生成脚本 + 契约文档（不伪造生成物）

- 新增 `tool/gen-bindings.sh`（`bash -n` 通过、可执行）：预检 `cargo`（缺失打印 rustup 安装指引
  并 `exit 2`）、bin 源码/`dart` feature/版本钉 `uniffi-bindgen-dart 0.2.0`（`exit 3`）、
  构建 host cdylib（可用 `FFI_CDYLIB` 覆盖）、真跑
  `cargo run -p wxlike-ffi --features bindgen,dart --bin uniffi-bindgen-dart -- generate <cdylib> --out-dir lib/src/rust`
  （cargo run 失败 `exit 4`）、校验输出目录确有 `.dart`（`exit 5`）。
- `.gitignore` 追加 `/lib/src/rust/`（生成物 gitignored，禁止手改/提交）。
- 新增 `docs/ffi-binding-contract.md`：`WxlikeClient` 全方法 Dart 签名、记录/枚举/异常映射、
  图片与短信两条链路、服务端/其他 crate 对齐缺口，作为将来生成或手写 shim 的唯一来源。
- **EventSink 约束**：`CoreHandle::EventSink`（callback interface）在 `uniffi-bindgen-dart 0.2.0`
  的支持以生成器实际输出为准；mobile 主路径不依赖它，连接/队列/会话用 `liveInfo`/`outboxStatus`/
  `conversations`/`history` 轮询。

#### 0.9.4 自检真实 exit code（vm linux；无 Flutter/Dart/Android SDK）

| 检查 | 结果 |
| --- | --- |
| `cargo check -p wxlike-ffi` | **exit 0** |
| `cargo check -p wxlike-ffi --tests` | **exit 0**（只编译，未跑 `cargo test`） |
| `cargo check -p wxlike-cmd` | **exit 0** |
| `cargo check -p wxlike-cmd --tests` | **exit 0**（catalog 快照测试仅编译） |
| `bash -n tool/gen-bindings.sh` | **exit 0** |
| Dart 静态一致性（括号平衡 / 调用参数个数 / 符号交叉核对，python 脚本） | **PASS，exit 0**；**非 `flutter analyze`**（本机无 dart/flutter SDK） |
| Kotlin 括号平衡 / 关键方法存在 | OK；**未编译**（无 Android SDK/NDK，`NOT_RUN`） |

#### 0.9.5 仍剩的具体缺口

1. `crates/client/src/execute/handlers.rs` 的 `media.upload.part` handler 元组与
   `crates/cli/src/run.rs` 字节源（写权限外，见 0.9.2）；桌面 `media.inc` 本地 stub 未接 `/chunks`。
2. 服务端图片消息 ingress（0.8.5-1）、短信路由/consent 前置（0.8.5-5）。
3. 跨次上传续传：upload_id+offset 持久化恢复（服务端支持 `GET /api/v1/uploads/{id}` 查 offset；
   ffi 尚未导出 `media_upload_status`）。
4. `content://` 原生字节通道与 iOS 对应实现需真机/真机构建验证；`flutter analyze/build` 仍需
   Flutter SDK，本轮不声称通过，也未产出假 APK/IPA。

### 0.10 第五轮（2026-12-06）：`media.upload.part` 执行链补齐 + 跨次续传

本轮写权限扩大到 `crates/client/src/execute/**`、`crates/cli/src/run.rs`、`crates/ffi/**`，
把第四轮点出的两段写权限外缺口补齐，并新增 ffi 上传状态查询与 Dart 续传状态机。
**不 reset / 不覆盖 / 不 commit/push。**

#### 0.10.1 client handler 真实现（`crates/client/src/execute/handlers.rs`）

新增 `("media.upload.part", …)` 元组（与 `media.upload.start/complete` 同一分派范式，
经 `Executor::run` 的 policy 授权后执行）：

- 参数：`upload_id`（必填，`path_segment` 限 `[A-Za-z0-9_-]`、≤128）、`offset`（必填整数，
  **字节偏移而非 part_no**）、可选 `sha256`。
- 字节来源二选一：`data_base64`（handler 内联标准 base64 解码，client crate 无 base64 依赖、
  本轮不改其 Cargo.toml）或 `file`（`std::fs::read`）。
- 本地错误码（`contract::classify` 已同步映射）：
  - 两者都缺或解码后为空 → **400 `MEDIA_PART_PAYLOAD_REQUIRED`**（invalid）；
  - base64 非法 → **400 `MEDIA_PART_PAYLOAD_INVALID`**（invalid，带解码原因）；
  - `file` 不存在 → **400 `MEDIA_PART_FILE_NOT_FOUND`**（not_found）；其余读盘错误
    `MEDIA_PART_FILE_READ_FAILED` 上抛。
- 成功调 `Http::upload_chunk(upload_id, offset, bytes, sha256)`（第三轮已在
  `crates/client/src/lib.rs` 加好：`PUT /api/v1/uploads/{id}/chunks?offset=N` + 可选
  `x-chunk-sha256` 头 + 原始字节 body）。服务端非 2xx 经 `status_error` 保留 `(状态码)` 后缀，
  401/403/404/409/413 由既有 classify 分别可辨上抛；成功**原样投影**服务端
  `{upload_id,offset,declared_size,complete,...}`，不自造字段。

#### 0.10.2 CLI 字节源（`crates/cli/src/run.rs`，只加 media.upload.part 预处理）

`args.rs` 只读，未新增字面 `--file` flag，统一走既有 `--param k=v` 惯例：

- `--param file=<path>`：真实路径原样保留，由 handler 读盘；文件不存在 →
  `MEDIA_PART_FILE_NOT_FOUND` → CLI 退出码 4。
- `--param file=-`，或未给 `file`/`data_base64` 且 stdin 是管道：读 stdin 原始字节，
  内联 base64 编码成 `data_base64` 交 handler（`prepare_media_part` + `base64_encode`）。
- `--param data_base64=<b64>`：原样透传，handler 解码。
- TTY 且无任何来源时**不阻塞读 stdin**，打印指引并以用法错误退出码 2。
- `offset` 必填整数、`sha256` 可选；成功走通用 `emit_result` 原样打印服务端 offset/complete；
  失败按 `exit_code_for`：invalid→2、unauthorized/forbidden→3、not_found→4、
  timeout/unavailable→6、其余→5。Invoke 与 legacy `run --cmd` 两条路径都接了预处理。

#### 0.10.3 ffi 状态查询 + 跨次续传状态机

- Rust：`crates/ffi` 新增 `media_upload_status(upload_id)`（真调
  `GET /api/v1/uploads/{id}`，`self.http().expect_json`），返回新记录
  `FfiMediaUploadStatus{uploadId,offset,declaredSize,chunkSize,status,complete,objectId,rawJson}`
  （`complete` 由 `status=="completed"` 或 `object_id` 非空判定，不伪造进度）；
  `types.rs`/`lib.rs` 导出同步。
- Dart：`WxlikeService` 抽象、worker `_dispatch`、`FfiWxlikeService`、`_SwitchingService`、
  测试 `StubService` 五处同步 `mediaUploadStatus`。
- 网关 `FfiMediaCoreGateway.upload` 开始前先查状态（显式 `resumeUploadId` 优先，否则用进程内
  `idempotencyKey→uploadId` 索引）：
  1. `complete && objectId 非空` → 直接返回该 `mediaId`，**不再分片/complete**，清索引；
  2. `!complete && offset>0` 且 `offset≤本地长度` → 复用同一 `uploadId`，从 `offset` 续传，
     `chunkSize` 取服务端值（0 兜底 8 MiB），跳过 begin；
  3. `404`/`NotImplemented`/`offset=0`/offset 越界 → 回退全新 `mediaUploadBegin` 真实重传；
  4. 网络/401/403/5xx → **直接上抛**，不静默重开新会话（避免重复上传与掩盖鉴权/网络故障）。
  分片循环仍以 `ack.offset` 推进、同 offset 瞬时失败 ≤3 次退避、4xx 终态立即抛出；
  complete 成功后清进程内索引，中途失败保留映射供同进程重试。`FfiAttachmentPort.upload`
  新增可选 `resumeUploadId` 并透传。
- **剩余缺口（诚实）**：应用重启/跨进程后的 `upload_id+offset` 持久化仍未做（ffi 无 KV 导出，
  需输入器落盘或新增 ffi 持久化导出）；本轮只保证**同进程内**按幂等键续传，不伪造跨重启进度。

#### 0.10.4 自检真实 exit code（vm linux；串行，未跑 `cargo test`/`--all-targets`）

| 检查 | 结果 |
| --- | --- |
| `cargo check -p wxlike-client` | **exit 0** |
| `cargo check -p wxlike-cli` | **exit 0**（本轮新增的 unused_assignments 警告已消除；仅剩与本轮无关的 workspace `x25519-dalek` 清单提示） |
| `cargo check -p wxlike-ffi` | **exit 0** |
| `cargo check -p wxlike-cmd` | **exit 0** |
| `cargo check -p wxlike-ffi --tests` | **exit 0**（只编译，未跑测试） |
| `bash -n apps/mobile/tool/gen-bindings.sh` | **exit 0** |
| Dart 静态一致性（4 个改动文件括号平衡 + 新方法五处同步 + Rust/handler/CLI 符号交叉核对，python） | **PASS，exit 0**；**非 `flutter analyze`**（本机无 dart/flutter SDK） |

#### 0.10.5 仍剩的具体缺口

1. 桌面 `ui/src-tauri` 的 `media.inc::act_media_upload_part` 仍是本地内存缓冲 stub，未调服务端
   `/chunks`（`IMPLEMENTED_ACTIONS` 已含该 id，**无需补字面量**；桌面接线属写权限外）。
2. 跨重启 upload_id 持久化续传（见 0.10.3 末）。
3. 服务端图片消息 ingress、短信路由/consent 前置（0.8.5）。
4. `content://` 原生字节通道与 iOS 对应实现需真机/真机构建验证；`flutter analyze/build` 仍需
   Flutter SDK，本轮不声称通过，也未产出假 APK/IPA。

### 0.11 第六轮（2026-12-07）：手机扫码登录发起端（PKCE）+ 移动字节通道补全

> 写权限仅限 `apps/mobile/**`、`crates/ffi/**`；`crates/cli`、`crates/client` 由另一代理并行处理，本轮未碰。

#### 0.11.1 QR 发起端真实调用链（契约 `docs/plan/identity.md` §7）

`crates/ffi` 新增 7 个真发 HTTP 的导出（`crates/ffi/src/client/mod.rs`，记录类型在 `types.rs`，
`lib.rs` 已导出）：`qr_login_create`（`POST /api/qr/login`）、`qr_login_bind`
（`POST /api/qr/login/{id}/bind`）、`qr_login_scan`（`POST /api/qr/login/scan`）、
`qr_login_approve`/`qr_login_reject`（`.../approve|reject`）、`qr_login_poll`
（`GET /api/qr/login/{id}?verifier=`）、`qr_login_exchange`（`POST .../exchange`）。
所有方法失败经 `classify` 上抛，不返回假票/假 token。

Dart 新增 `lib/features/auth/qr_login/qr_login_page.dart`（独立目录，**未改动**既有
`lib/features/auth/qr_approval/` 批准端 secret 流），状态机：

1. 进页面自动 `create`（device_id 用 `SecretStore` 持久化的稳定 `d-<32hex>`，platform 取
   `Platform.isAndroid/iOS`）；本地 `Random.secure()` 生成 43 字符 PKCE verifier（base64Url 去填充）；
2. `bind` 提交建票一次性 `secret` + 本地 PKCE verifier + 设备（第七轮起 `secret` 必填并真发，见 0.12）；
3. 展示 `qr_id`/`secret` 可复制文本（**无 QR 图像依赖，不伪造可扫二维码图**），按
   `pollIntervalMs`（钳制 1–10s）递归 `Timer` 轮询，`dispose` 即停；
4. `pending/scanned` 继续；`approved` 自动 `exchange`；成功后 Rust 走与短信 verify 同一条
   token 存储（`set_token`/`set_my_id`/`cache.set_meta("token"/"refresh_token")`/`set_online`），
   回调 `onSignedIn` 进会话；
5. 终态与失败：`rejected`/`expired`/`consumed` 给"重新生成"；连续 5 次网络错误停下给"继续轮询"
   （网络错误指数退避 base×2^n、上限 30s）；`QR_RATE_LIMITED`(429)、`QR_NOT_FOUND`(404)、
   `QR_EXPIRED`(410)、`QR_ALREADY_CONSUMED`(409)、`QR_VERIFIER_INVALID`(401)、
   `QR_DEVICE_CONFLICT`(409) 各有明确 UI；**exchange 失败停在失败态，不回退假登录**。

接线五处：`lib/src/service.dart`（抽象 + worker `_dispatch` + `FfiWxlikeService._call`）、
`lib/main.dart`（`_SwitchingService`）、`test/screens_test.dart`（`StubService`）；
入口 `WxlikeMobileApp.qrLoginService` → `LoginPage.qrInitiator`（"扫码登录"按钮，为空则不渲染）。

**第六轮记录的服务端偏差（第七轮已由契约总表修正，见 0.12）**：当时观察到 bind/approve/reject
被强制 Bearer；第七轮契约方落地「QR 登录路由鉴权总表」后，`bind` 改为公开但必须带一次性
`secret`+`verifier`，`approve`/`reject` 仍必须 Bearer。ffi 只真发 HTTP 并如实分类，不自行假设鉴权。

#### 0.11.2 移动字节通道补全（Android + iOS）

- Android `MainActivity.kt` `media.readBytes` 新增稳定错误码：`MEDIA_BYTES_PERMISSION_DENIED`
  （SecurityException）、`MEDIA_BYTES_URI_INVALID`（文件不存在/URI 失效/空流）、
  `MEDIA_BYTES_TOO_LARGE`（100 MiB 上限，先查 `OpenableColumns.SIZE`/`file.length`，未知大小流式限读）、
  `MEDIA_BYTES_EMPTY`、`MEDIA_BYTES_READ_FAILED`；任何异常都走 `result.error`，不 success 半截字节。
- iOS 新增 `ios/Runner/MediaBytesChannel.swift`（`wxlike/platform` 通道，`media.readBytes`：
  安全域 URL 访问 → `Data` → CryptoKit SHA-256 → base64，回 `{data_b64,sha256,mime_type,size}`，
  错误码与 Android 完全一致），并在 `AppDelegate.swift` 注册。**NOT_BUILT**：Linux 云主机无 Xcode，
  未编译、不产 IPA，需 macOS 真机验证；PHPicker/UIDocumentPicker 不需相册用途描述，Info.plist 未改。
- Dart `method_channel_platform.dart` 补错误码分类（权限 forbidden、URI/超限/解码/尺寸 invalidArgument、
  读取失败 unavailable/retryable），base64 解码失败抛 `MEDIA_BYTES_DECODE_FAILED`、size 不符抛
  `MEDIA_BYTES_SIZE_MISMATCH`；`media_byte_loader.dart` 收窄 catch：文件存在但读取失败报
  `MEDIA_BYTES_READ_FAILED`、摘要算不出报 `MEDIA_DIGEST_UNAVAILABLE`。
  **`MEDIA_BYTES_UNAVAILABLE` 现仅用于通道不支持/传输异常、字节为空、摘要算不出三类**，不再吞掉具体码。

#### 0.11.3 自检真实 exit code（vm linux；串行，未跑 `cargo test`/`--all-targets`）

| 检查 | 结果 |
| --- | --- |
| `cargo check -p wxlike-ffi` | **exit 0**（仅既存 `x25519-dalek` workspace 未用警告） |
| `cargo check -p wxlike-ffi --tests` | **exit 0**（只编译，未跑测试） |
| `bash -n tool/gen-bindings.sh` | **exit 0** |
| Dart 静态一致性（字符串/注释感知括号平衡；QR 七方法在抽象/worker/Ffi/`_SwitchingService`/`StubService` 五处一致；Kotlin/Swift 线协议字段+错误码核对，python） | **PASS**；**非 `flutter analyze`**（本机无 dart/flutter SDK） |
| Kotlin / Swift 编译 | **未编译**（无 Android SDK / Xcode），仅括号与线协议字段静态核对 |

#### 0.11.4 仍剩的具体缺口

1. QR 发起端二维码图像渲染（需引入 `qr_flutter` 并 `pub get`/真机验证）；当前为可复制凭据文本，不伪造可扫图。
2. ~~服务端 bind/approve/reject 强制 Bearer 与 §7.7"公开"文字的偏差~~ **第七轮已由鉴权总表裁定**：bind 公开+secret、approve/reject 必须 Bearer（见 0.12）；运行期若与总表不符，ffi 原样上抛不绕过。
3. iOS `media.readBytes` 与 Android 新错误码需真机/真机构建验证；`flutter analyze/build` 仍需 Flutter SDK。
4. 跨重启 upload_id 持久化、桌面 `media.inc` stub、服务端图片 ingress/短信供应商（见 0.10.5）。

### 0.12 第七轮（2026-12-07）：QR 登录鉴权总表对齐（bind 带 secret + 未登录不能 approve）

> 写权限仍限 `apps/mobile/**`、`crates/ffi/**`；未碰 `crates/cli`、`crates/client`、`crates/cmd`、`server/**`、仓库根 `docs/`（`apps/mobile/docs/` 可写）。

#### 0.12.1 改动清单

- **ffi `qr_login_bind` 加 `secret` 入参并真发**：签名 `qr_login_bind(qrId, secret, verifier, deviceId, platform, label)`；`secret` 空串在 Rust 侧直接 `WxlikeError::invalid("QR_SECRET_REQUIRED ...")`，不发请求；请求体写入 `"secret"`。回包解析 `bound`/`already_bound`，`FfiQrDecision` 新增 `bool alreadyBound`（`types.rs`；approve/reject 构造恒 `false`）。
- **Dart 五处签名同步加 secret**：`lib/src/service.dart`（抽象 + worker `_dispatch` + `FfiWxlikeService._call`）、`lib/main.dart`（`_SwitchingService` 转发）、`test/screens_test.dart`（`StubService`）；`qr_login_page.dart` `_start()` 把 `ticket.secret` 传入 bind。
- **缺 secret 本地拦截**：调用 bind 前判 `ticket.secret.trim().isEmpty`，为空直接停在 fatal 态显示 `QR_SECRET_REQUIRED`，**不发必然 401 的请求**（Rust 侧另有一道兜底校验）。
- **`already_bound:true` 幂等**：bind 成功后无论 `already_bound` 真假都进入 waiting 轮询，不报错；同 secret+verifier 重复绑定由服务端幂等返回。
- **新增错误态**：`QR_SECRET_INVALID`(401，secret 不匹配→重新生成)、`QR_BIND_CONFLICT`(409，异 verifier→重新生成、不自动重试同 verifier)、本地 `QR_SECRET_REQUIRED` 均加入 `_qrCodeOf` 与 `_handleStartError` 明确文案。
- **未登录发起端不放 approve/reject 按钮**：复核 `QrLoginPage` 按钮仅「重新生成二维码 / 取消并返回 / 返回短信登录」，无 approve/reject 动作；等待态新增说明——批准/拒绝由另一台**已登录手机**完成（必须 Bearer，未带/无效 401 `UNAUTHORIZED`，`scanned_by` 不符 403 `FORBIDDEN`）。`qrLoginApprove`/`qrLoginReject` 的 ffi/service 方法保留给已登录批准端，发起端页面不调用。

#### 0.12.2 bind 的 secret 传递路径

`POST /api/qr/login` 建票 → Rust 解析 `FfiQrTicket.secret` → uniffi 生成 Dart `ticket.secret` →
`QrLoginPage._start()` 局部 `secret`（空则本地 `QR_SECRET_REQUIRED` 拦截）→
`qrLoginBind(qrId, secret, verifier, deviceId, platform, label)` →
service 抽象 / worker isolate `_dispatch` / `FfiWxlikeService._call` →
Rust `qr_login_bind` 写入 JSON body `{"secret": ..., "verifier": ..., ...}` 真发。

#### 0.12.3 鉴权总表（对齐 `docs/plan/identity.md` §7，代码与本表一致）

| 路由 | 鉴权 | 能力凭据 |
| --- | --- | --- |
| `POST /api/qr/login` | 公开 | 无（共享库限流），回 `qr_id`+一次性 `secret` |
| `POST /api/qr/login/{id}/bind`（含短路径 `/api/qr/login/bind`） | 公开 | 一次性 `secret` + PKCE `verifier` |
| `POST /api/qr/login/scan` | 公开 | 一次性 `secret`（pending→scanned） |
| `POST /api/qr/login/{id}/approve` | **必须 Bearer** | 会话 + `scanned_by` 匹配 |
| `POST /api/qr/login/{id}/reject` | **必须 Bearer** | 同上 |
| `GET /api/qr/login/{id}?verifier=` | 公开 | PKCE `verifier` |
| `POST /api/qr/login/{id}/refresh` | 公开 | PKCE `verifier` |
| `POST /api/qr/login/{id}/exchange` | 公开 | PKCE `verifier` |

bind 成功 `200 {bound:true, already_bound:bool}`；错误码 400 `BAD_INPUT`、401 `QR_SECRET_INVALID`、
401 `QR_VERIFIER_INVALID`、404 `QR_NOT_FOUND`、409 `QR_ALREADY_CONSUMED`、409 `QR_BIND_CONFLICT`、
410 `QR_EXPIRED`、500 `INTERNAL`。

#### 0.12.4 自检真实 exit code（vm linux；串行，未跑 `cargo test`/`--all-targets`，未 kill 他人 cargo）

| 检查 | 结果 |
| --- | --- |
| `cargo check -p wxlike-ffi` | **exit 0**（仅既存 `x25519-dalek` workspace 未用警告；曾等待他人 build 锁后串行完成） |
| `cargo check -p wxlike-ffi --tests` | **exit 0**（只编译，未跑测试） |
| Dart 静态一致性（字符串/注释感知括号平衡；7 处 `qrLoginBind` 均 6 参；secret 传递、`alreadyBound` 分支、新错误码、发起端无 approve/reject 调用） | **PASS**；**非 `flutter analyze`**（本机无 dart/flutter SDK） |

#### 0.12.5 仍剩 / 如实说明

1. **scan 鉴权口径歧义**：本轮以冻结总表为准——`scan` 为**公开凭一次性 `secret`**（总表第 359 行）；
   任务口述"scan 需 Bearer"与总表不一致，按"逐条核文档总表"执行。若运行期服务端 scan 实际要求 Bearer，
   ffi 经 `classify` 如实上抛 401，不绕过、不伪造。
2. QR 二维码图像渲染（需 `qr_flutter`+`pub get`，当前为可复制 secret 文本，不伪造可扫图）；iOS/Android 新通道与错误码需真机验证；`flutter analyze/build` 仍需 Flutter SDK。
3. 跨重启 upload_id 持久化、桌面 `media.inc` stub、服务端图片 ingress/短信供应商（见 0.11.4）。

---

## 出 APK（历史流程，当前默认 fail-fast）

> **2026-12-06 起以第 0 节为准。** `build_android.sh` 在 Dart 绑定生成器退役后默认
> 直接 fail-fast（需 `ALLOW_RETIRED=1` 才继续），且即便继续，生成的 Dart 绑定当前也不可编译。
> 下面的命令与"约 21 MB"等描述是退役前的历史记录，**不代表当前可产出 APK**。

```sh
apps/mobile/build_android.sh            # 历史：release，arm64，约 21 MB（当前默认 fail-fast）
apps/mobile/build_android.sh --debug    # 历史：debug，含 x86_64（模拟器）
```

**新检出必须先跑这个。** 仓库里不提交两样生成物（和 `packages/wasm-client` 同口径）：

| 不提交的东西 | 为什么 | 谁生成 |
|---|---|---|
| `lib/src/rust/wxlike_ffi.dart` | UniFFI 从编译产物里读接口形状，几百 KB 生成代码 | `crates/ffi/regenerate.sh` |
| `android/app/src/main/jniLibs/*/libwxlike_ffi.so` | 交叉编译产物，release 5.8 MB / debug 56 MB | `cargo ndk` |

所以直接 `flutter build apk` 会在 `lib/src/service.dart:17` 的
`import 'rust/wxlike_ffi.dart';` 处失败——不是工程坏了，是**顺序**：
先有 `.so` 才有绑定，先有绑定 Dart 才能编译。脚本按这个顺序串好了。

> `android/gradlew` 与 `gradle-wrapper.jar` 也**不需要**提交：
> Flutter 在构建前会自己注入（`injectGradleWrapperIfNeeded`）。实测删掉后
> `flutter build apk` 仍然成功，并且把它们重新生成出来。

## 目录

```
lib/main.dart                              组合根：打开 FFI 客户端、注入各端口、决定进登录还是产品壳
lib/shell/                                G12 产品壳：路由/主题/会话列表/聊天/登录/账号（WxlikeMobileApp）
lib/features/auth/                        登录：账号密码(FFI)、扫码(HTTP 适配)、手机验证码(未接线)
lib/features/chat/timeline/               会话列表 + 单聊时间线（文本/图片气泡/未读/补发）
lib/features/chat/composer/               输入器：文本/图片/语音/红包；ffi_attachment_port.dart 媒体适配层
lib/platform/                             真实平台通道封装（MethodChannel：相册/相机/麦克风/网络/密钥/深链）
lib/screens/                              旧三屏壳（WXLIKE_LEGACY_APP=true 时的 A/B 过渡）
lib/src/service.dart                      界面能问的全部问题（唯一与 UniFFI 绑定层打交道的文件）
lib/src/rust/                             UniFFI 生成的 Dart 绑定（不进 git；当前生成器退役，缺失）
android/app/src/main/jniLibs/<abi>/libwxlike_ffi.so   平台产物，不进 git
ios/                                      iOS 骨架（Podfile/Info.plist/AppDelegate；未在 macOS 验证）
build_android.sh                           历史一条命令：绑定 → .so → APK（当前默认 fail-fast）
tool/build-rust.sh                         只出 Android .so（真实交叉编译校验）
tool/build-rust-ios.sh                     iOS XCFramework 骨架（仅 macOS，未验证）
tool/fake_wx_server.dart                  无真实服务端时的本地兜底 fake server（不代表在线状态）
```

## 改完 Rust 之后

```sh
# 仓库根：一条命令重做绑定 + .so + APK
apps/mobile/build_android.sh --debug

# 只想跑在已连的设备上（不打包）
bash crates/ffi/regenerate.sh && bash apps/mobile/tool/build-rust.sh
cd apps/mobile && flutter run
```

`lib/src/rust/wxlike_ffi.dart` 是生成物，分析器已经把它排除
（`analysis_options.yaml`），所以它不符合本仓库的 lint 风格是正常的。

## 为什么绑定是 Dart 而不是 Kotlin

ADR-11 定的是 UniFFI，但 Mozilla 的官方后端只有 Kotlin / Swift / Python / Ruby。
本项目用 `uniffi-bindgen-dart`（MIT，依赖 `uniffi_bindgen 0.32.2`）从同一份
UniFFI 元数据出 Dart 绑定，只在生成期使用（`cargo build -p wxlike-ffi` 默认不带
`dart` feature）。Kotlin 那一路照样生成，作为 B1 卡面要求的能力证明，见
`crates/ffi/generated/`（不提交）。登记见 `THIRD-PARTY-NOTICES.md`。

## 验收

跑什么、怎么算过、哪些必须上真机：见仓库根 `docs/mobile-acceptance.md`。
