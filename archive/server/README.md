# archive/server —— 已归档的 server 纯 501 占位挂载

> 归档时间：2026-12-20（issue #671 Phase 0 架构地基）。
> 状态：**冷备**。这两个文件已从 `server/src` 的模块声明、`stack` 装配与
> `FeatureApps` 路由合并中移除，**不再被 server 编译/挂载**。

## 归档内容

- `calls_mount.rs`：G09 通话/设备/录制/直播动作面的纯 501 桩
  （`/api/calls*`、`/api/devices/select`、`/api/recordings/*`、`/api/live/*/watch`）。
- `providers_mount.rs`：G07 生活服务供应商动作面的纯 501 桩
  （`/api/v1/{utilities,reservations,retail,games,services}/actions/*`）。

## 为什么归档

- 两者都是「先鉴权再返回稳定 501」的诚实占位，媒体平面/供应商凭据未落地，
  没有任何 server 集成测试专属覆盖（归档前 grep `server/tests` 无引用）。
- Phase 0 双轨冻结把未接通的动作面移出活跃组合根，避免占位路由被误当成已实现能力。
  注意：`/api/live/{id}/leave|stop` 等平台直播路由由 `crates/platform/src/live.rs`
  真实挂载，**不在**这两个文件内，删除桩不影响它们。

## 历史文档说明

`docs/architecture/03-server-api.md`、`docs/win-*.md`、`docs/mobile-native/*`、
`apps/mobile-android/docs/ui-v2-contract-matrix.md` 等历史审计/矩阵文档中
`server/src/calls_mount.rs`、`server/src/providers_mount.rs` 的行号引用，指向的是
归档前路径；源码现保留在本目录。这些是带行号的历史证据记录，本 PR 不批量改写
（跨范围文档收敛另行处理）。

## 如何恢复

媒体平面/供应商通道正式立项时，把对应文件 `git mv` 回 `server/src/`，恢复
`server/src/lib.rs` 的 `pub mod`、`server/src/stack/mod.rs` 的 use/assemble/
`FeatureApps` 字段与 `server/src/feature_apps.rs` 的字段与 `.merge(...)`，并补齐
真实实现与集成测试（不要恢复成纯 501 桩后当作能力交付）。
