# WxLike Android 原生壳（Kotlin + Compose）

原生 Android 壳消费唯一 Rust 内核 `WxlikeClient`（`crates/ffi`，UniFFI 生成绑定）；
旧的 `CoreHandle` / `CoreGateway` 第二内核与第二份 SQLite 已删除，Dart/Flutter 链路已彻底移除。

## 架构

- **唯一 FFI 入口**：`WxlikeCore` 包装生成的 `WxlikeClient`，在 `filesDir/wxlike-client/wxlike.db`
  持有唯一 SQLite；登录/会话/消息/媒体/outbox/群管理/实时事件都走它。
- **唯一业务门面**：`data/CoreRepository.kt` 不再持有网关或通用 JSON 通道。
- **实时连接**：启动时注册 `EventSink`（`subscribeEvents`），登录/恢复凭证后调用
  `startRealtime()`（protocol v3 WS：`ClientHello`+`Hello`→`Auth`→`Subscribe`→按游标
  `Resume`，断线自动退避重连）；事件经 `realtimeEvents` 暴露，并派生 `liveState`。
  周期 `liveInfo()` 是权威状态校验。
- **群管理**：`WxlikeClient.groupCreate/groupRename/groupInfo` 走真实
  `POST /api/groups`、`PUT/GET /api/groups/{id}`；`CoreRepository.createGroup/renameGroup`
  与 `GroupManagePolicy` 已按可用实现，不再返回 `NOT_IMPLEMENTED`。
- **错误模型**：`CoreFailure.from(WxlikeException)` + 服务端错误码归一；无 `CoreHandle.dispatch` 分支。

## 构建与验证

需 JDK 17、Android SDK 35/37.1、Rust Android targets、cargo-ndk。

```bash
# 生成 Kotlin/Swift 绑定（gitignored）
bash crates/ffi/regenerate.sh debug
# 先编译并放入三 ABI .so；Gradle 的 checkNativeLibs 会在 preBuild 校验，
# 缺任一 ABI 的 libwxlike_ffi.so 时直接失败并给出本命令（不再产出运行时崩溃的 APK）
bash scripts/mobile/build-android-so.sh
cd apps/mobile-android && ./gradlew --no-daemon testDebugUnitTest assembleDebug
```

CI 见 `ci/jobs/mobile-android/job.yml`（required 静态守卫 + 三 ABI `.so` + Gradle 单测 + 真 APK 内断言）。
发布仍为 **unsupported**（缺签名与真机证据，见 `docs/mobile-support.md`）。

## 历史文档

`docs/ui-v2-*.md` 与 `docs/action-id-check.md` 是 CoreHandle 时代的实现审计记录，仅作历史参考，
其中“双内核/CoreHandle 通用通道/NOT_IMPLEMENTED 降级”等描述均已被本页与当前代码取代。
