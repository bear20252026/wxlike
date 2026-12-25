# iOS 原生壳：未完成真机构建 / 签名的诚实清单

当前状态：源码 + XcodeGen 脚手架存在，**从未在 macOS/Xcode 上编译/签名/出 IPA**；
发布不受支持（见 `docs/mobile-support.md`）。已完成单核收敛：

- [x] 只打开唯一 `WxlikeClient`（`Application Support/wxlike-client/wxlike.db`）；
      `CoreGateway`/`ActionCatalog`/`CoreModels` 旧帧模型与 `wxlike-core/client.db`+`secrets.tsv` 已删除。
- [x] 实时：`subscribeEvents` 注册 `EventSink`，登录后 `startRealtime()`（protocol v3 WS，
      断线自动重连），`ConnectionStore` 消费 `realtime.connected/message/disconnected/reconnecting/rejected`。
- [x] 群管理：`groupCreate(name:memberIds:idempotencyKey:)`、`groupRename`、`groupInfo` 走真实 HTTP 路由。
- [ ] macOS 上 `xcodebuild` 真实编译、XCFramework 生成、Apple 签名/IPA 出包（B3 阻塞）。
- [ ] 真机冷启动/推送/重连/升级证据与 TCC 设备 runner（`MOBILE-DEVICE-EVIDENCE`）。
