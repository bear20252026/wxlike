# WxLike iOS 原生壳（SwiftUI）

原生 iOS 壳消费唯一 Rust 内核 `WxlikeClient`（`crates/ffi`，UniFFI 生成 Swift 绑定 +
静态库/XCFramework）。旧的 `CoreHandle` 第二内核（`CoreGateway`、`ActionCatalog`、
`CoreActionRequest`、`CoreEvent` 帧模型）和 `Application Support/wxlike-core` 第二份
SQLite + `secrets.tsv` 均已删除；启动时若发现旧目录会清理。

## 架构

- `Core/WxlikeClientGateway.swift`：actor 包装生成的 `WxlikeClient`；所有同步阻塞调用
  经 `runBlocking` 派发到 detached task，避免阻塞 MainActor。
- `App.swift`：只创建 `WxlikeClientGateway.open(baseURL:dbPath:)`，数据库路径唯一：
  `Application Support/wxlike-client/wxlike.db`。
- `Features/Connection/ConnectionStore.swift`：注册 `EventSink`（`subscribeEvents`），
  登录后 `startRealtime()`（protocol v3 WS：`ClientHello`+`Hello`→`Auth`→`Subscribe`→
  `Resume`）；事件 hop 回 `@MainActor` 更新状态，`liveInfo()` 5 秒周期校验。
- `Core/CoreModels.swift`：仅保留 `CoreFailure`（映射 `WxlikeError` 与服务端稳定码）。
- 群管理：`groupCreate/groupRename/groupInfo` 已由 `WxlikeClient` 导出并接入网关。

## 验证

```bash
crates/ffi/regenerate.sh debug                  # 需 bindgen + 本机可用的 Swift 绑定生成
node scripts/mobile/verify-bindings.mjs --skip-build
python3 apps/mobile-ios/scripts/verify_actions.py
python3 apps/mobile-ios/scripts/verify_swift_static.py
```

本环境无 macOS/Xcode：上述静态检查可跑，**不能替代真实 `xcodebuild`/签名/IPA**。
CI 见 `ci/jobs/mobile-ios/job.yml`（非阻塞）。发布仍为 **unsupported**（见 `docs/mobile-support.md`
与 `apps/mobile-ios/NOT_BUILT.md`）。
