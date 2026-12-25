# 并行开发轨道（已废止）

> **状态：已废止（2026-12-25）。** 本文原规则（含“新增 crate 优先”“热点文件不碰”）是架构双轨蔓延的直接诱因，不再具有执行效力。
>
> 保留本路径仅为兼容 `crates/admin` 等处的历史注释引用。

现行规则见 [`architecture/roadmap.md`](architecture/roadmap.md)：

- 热点文件（`platform/storage.rs`、`server/src/lib.rs`、`server/src/message_backend.rs`、`mq_hub/**`、`client-core/**`、`transport-client/**`、`ui/desktop-core/src/app_state/**`、`ui/src-tauri/src/callrtc/**`）由阶段 owner 串行修改；
- 新路径落地必须同时删除旧路径，否则不算完成；
- 不再为“避免冲突”新增 parallel crate/adapter/wrapper；
- 范围按 Phase 0 + A→B→C→D 冻结，不再多轨并行推进功能面。