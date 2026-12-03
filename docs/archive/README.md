# docs/archive — 历史审计快照（冻结）

> 本目录存放两类冻结 / 历史文档：
> 1. **2026-10 ~ 2026-12 各轮安全 / 质量审计的当时快照**（`audit-*.md`，86 篇）；
> 2. **2026-12-03 第二轮从 `docs/` 根迁入的历史规划 / 时点报告 / 合同文档**（12 篇，见文末"第二轮迁入"）。
>
> 它们只用于追溯当时发现了什么、如何关闭、当时如何规划，**不代表当前实现状态**。
> 当前事实以 `docs/code-quality-audit.md`（质量总账）、`scripts/unwrap-baseline.json`、
> `scripts/progress_snapshot.py`（UI v2 进度）与 `docs/architecture-boundaries.md`（新旧并存边界）为准。
>
> 2026-12-03 第一轮：86 篇 `audit-*.md` 由 `docs/` 根整体迁入，仓库内引用已同步改写为 `docs/archive/...`。
> 唯一例外：`docs/audit-report.md` 保留在 `docs/` 根，因为 `crates/video/src/live.rs` 注释引用它（Rust 代码本轮不改动）。
> 2026-12-03 第二轮：12 篇历史规划 / 时点 / 合同文档迁入（见文末），引用（含 `integration-requests/` YAML）已同步改写。

共 98 篇内容文档（86 篇 `audit-*.md` + 12 篇第二轮迁入），另本 README 索引；`find docs/archive -name '*.md' | wc -l` = 99。

## 第二轮迁入（2026-12-03）：历史规划 / 时点 / 合同文档（12 篇）

- [master-blueprint.md](master-blueprint.md) — 旧总蓝图（ADR-1~24、产品/技术树、路线表）；现行边界以 `docs/architecture-boundaries.md` 为准
- [feature-comparison.md](feature-comparison.md) — 2026-10 WP 视角功能对照底稿（被 feature-gap-matrix 扩展终版取代）
- [feature-gap-matrix.md](feature-gap-matrix.md) — 2026-10 四产品九域差距矩阵（时点快照）
- [wechat-parity-matrix.md](wechat-parity-matrix.md) — 旧微信功能对照矩阵（时点调研）
- [wechat-scene-gap.md](wechat-scene-gap.md) — 旧微信场景差距库（时点调研；IR G06 引用已改指本目录）
- [reference-projects.md](reference-projects.md) — 参考项目调研（2026-11-05 许可口径修订前的历史记录）
- [mars-network-assessment.md](mars-network-assessment.md) — Tencent Mars 弱网/保活调研（IR G03 引用已改指本目录）
- [task-ureq3-migration.md](task-ureq3-migration.md) — 旧 ureq3 迁移任务单（已完成的历史任务）
- [outsourcing-contract.md](outsourcing-contract.md) — 外包合同及附件清单（历史合同证据，归档不删除）
- [p3-communities.md](p3-communities.md) — P3 社群层阶段报告（时点快照；`docs/api.md` 链接已改指本目录）
- [security-audit-2026-10-22.md](security-audit-2026-10-22.md) — 2026-10-22 深度安全审计报告（时点快照）
- [task-order-audit-fixes.md](task-order-audit-fixes.md) — 外包审计修复批次任务单（第四轮审计之后的历史批次）

> 仍保留在 `docs/` 根的同类历史文档（task-assignment、WORK_BREAKDOWN、parallel-tracks、3 篇 handover、
> miniprogram-blueprint、reference-mirror、reference-quickmap、g14-delivery、p3-mailbox、p4-report、p5-report、
> audit-report）因被代码注释 / 根 README / THIRD-PARTY-NOTICES / .github 模板 / CI 测试引用而暂留，
> 原因见 `docs/README.md` 第 3、4 节。

## C 系列：关闭记录（旧 UI / 服务目录 / 浏览器 WS）

- [audit-c02-old-ui-retirement.md](audit-c02-old-ui-retirement.md) — C-02 关闭记录：旧 UI / raw IPC 的 E2EE 降级路径已移除
- [audit-c03-service-catalog-scope.md](audit-c03-service-catalog-scope.md) — C-03 关闭记录：服务目录不接外部 provider
- [audit-c04-browser-ws.md](audit-c04-browser-ws.md) — C-04 关闭记录：默认浏览器实时通道走 v3 二进制协议
- [audit-ci-baseline-recovery.md](audit-ci-baseline-recovery.md) — 审计整改后的 CI 基线恢复

## H 系列：高危安全与并发审计（H-01 ~ H-45）

- [audit-h01-redpacket-membership.md](audit-h01-redpacket-membership.md) — H-01 关闭记录：红包领取要求会话成员资格
- [audit-h02-h03-scope.md](audit-h02-h03-scope.md) — H-02/H-03 关闭记录：scope 交集收窄与 glob 后缀
- [audit-h05-redpacket-race.md](audit-h05-redpacket-race.md) — H-05 红包领取竞态：行锁 + 条件更新
- [audit-h06-h07-receipt-replay.md](audit-h06-h07-receipt-replay.md) — H-06 / H-07：回执归属与重放完整性
- [audit-h08-g14-mfa.md](audit-h08-g14-mfa.md) — H-08 G14 写操作 MFA
- [audit-h09-batch-stepup.md](audit-h09-batch-stepup.md) — H-09 批量封禁 step-up 与两阶段确认
- [audit-h10-h11-refund-race.md](audit-h10-h11-refund-race.md) — H-10 / H-11：退款审批竞态与累计超额
- [audit-h12-publishing-race.md](audit-h12-publishing-race.md) — H-12：发布 decide/sign/publish/revoke 状态竞态
- [audit-h13-admin-secrets.md](audit-h13-admin-secrets.md) — H-13：管理员 session token 与 TOTP seed 的静态保护
- [audit-h14-mfa-session-revocation.md](audit-h14-mfa-session-revocation.md) — H-14：TOTP disable/re-enrollment 不撤销旧 session/step-up
- [audit-h15-preference-seq.md](audit-h15-preference-seq.md) — H-15：偏好同 key 更新不推进 seq
- [audit-h16-directed-share.md](audit-h16-directed-share.md) — H-16：directed-share audience 存而不用
- [audit-h17-backup-manifest-bound.md](audit-h17-backup-manifest-bound.md) — H-17：backup manifest 未校验长度即分配
- [audit-h18-media-gc-races.md](audit-h18-media-gc-races.md) — H-18：媒体对象 GC、restore 与重传的竞态
- [audit-h19-video-process-limits.md](audit-h19-video-process-limits.md) — H-19：视频外部进程无 timeout / 资源控制
- [audit-h20-stale-video-job.md](audit-h20-stale-video-job.md) — H-20：stale running video job 不可 claim
- [audit-h21-streaming-upload.md](audit-h21-streaming-upload.md) — H-21：视频上传/作业源文件的流式落盘
- [audit-h22-video-callback-ssrf.md](audit-h22-video-callback-ssrf.md) — H-22：视频回调 SSRF TOCTOU 与终态回调被压制
- [audit-h23-desktop-workspace-generation.md](audit-h23-desktop-workspace-generation.md) — H-23：桌面工作区加载的代际污染
- [audit-h24-mobile-cold-start-lock.md](audit-h24-mobile-cold-start-lock.md) — H-24：移动端冷启动应用锁异步恢复
- [audit-h26-release-signing.md](audit-h26-release-signing.md) — H-26：release 缺签名不再回退 debug
- [audit-h29-redis-stream-retention.md](audit-h29-redis-stream-retention.md) — H-29：Redis Streams 裁剪不得删除未确认消息
- [audit-h30-megolm-replay-window.md](audit-h30-megolm-replay-window.md) — H-30：Megolm replay 水位持久化与 cap 记账修正
- [audit-h31-offline-lease-token.md](audit-h31-offline-lease-token.md) — H-31：offline lease 缺 ownership token
- [audit-h33-current-state.md](audit-h33-current-state.md) — H-33：危险操作预览的服务端当前态与确认绑定
- [audit-h34-token-sidecar-fail-closed.md](audit-h34-token-sidecar-fail-closed.md) — H-34：令牌侧车缺失时 fail closed
- [audit-h35-closure.md](audit-h35-closure.md) — H-35 收口：MQ 投递语义与背压
- [audit-h35-device-inbox.md](audit-h35-device-inbox.md) — H-35 子项：设备级离线补发
- [audit-h35-global-backlog.md](audit-h35-global-backlog.md) — H-35 子项：Redis Streams 全局 backlog 预算与背压
- [audit-h35-offline-budget.md](audit-h35-offline-budget.md) — H-35 子项：离线队列预算与发送中止
- [audit-h35-remote-receipts.md](audit-h35-remote-receipts.md) — H-35 子项：跨 hub 投递回执
- [audit-h36-handshake-budgets.md](audit-h36-handshake-budgets.md) — H-36：握手、预认证连接与注册的资源边界
- [audit-h37-video-job-submit-leak.md](audit-h37-video-job-submit-leak.md) — H-37：相同内容提交泄露他人完整 job
- [audit-h38-backup-logical-file-owner.md](audit-h38-backup-logical-file-owner.md) — H-38：后上传者的逻辑文件不进 backup
- [audit-h39-client-side-encryption.md](audit-h39-client-side-encryption.md) — H-39：ClientSide 加密可配但 payload 仍明文
- [audit-h40-desktop-account-local-state.md](audit-h40-desktop-account-local-state.md) — H-40：桌面/浏览器账号本地态的边界清理
- [audit-h41-core-send-contract.md](audit-h41-core-send-contract.md) — H-41：Core send 丢 quote、幂等键分裂、URL 编码损坏 UTF-8
- [audit-h42-scoped-cursors.md](audit-h42-scoped-cursors.md) — H-42：逐会话事件游标与重放
- [audit-h43-restore-drill-media.md](audit-h43-restore-drill-media.md) — H-43：restore drill 忽略媒体失败仍报 ok
- [audit-h44-release-workflow.md](audit-h44-release-workflow.md) — H-44：release workflow 输入未校验、可绕过主门禁
- [audit-h45-pg-schema-guard.md](audit-h45-pg-schema-guard.md) — H-45：PostgreSQL 启动只 `SELECT 1`，不校验 schema

## M 系列：中危 / 质量 / 运维审计（M-01 ~ M-52）

- [audit-m01-schema-migrations.md](audit-m01-schema-migrations.md) — M-01：SQLite 迁移链版本化、单事务与并发启动
- [audit-m02-m03-mq-guards.md](audit-m02-m03-mq-guards.md) — M-02 / M-03：设备撤销的归属校验与无存储撤回
- [audit-m04-tofu-pins.md](audit-m04-tofu-pins.md) — M-04：TOFU pin 损坏时 fail closed，写入原子化
- [audit-m05-envelope-binding.md](audit-m05-envelope-binding.md) — M-05：EncryptedEnvelope 元数据与已认证身份严格绑定
- [audit-m06-login-throttle.md](audit-m06-login-throttle.md) — M-06：管理端登录退避、尝试留痕与来源地址
- [audit-m07-privacy-evidence.md](audit-m07-privacy-evidence.md) — M-07：隐私导出/注销从"记账占位"改为域侧终态 + 一次性取件
- [audit-m08-m10-admin-hardening.md](audit-m08-m10-admin-hardening.md) — M-08 / M-10：补账分录可删、后台页面可被 frame
- [audit-m09-audit-failure-counter.md](audit-m09-audit-failure-counter.md) — M-09：留痕写入失败计数重启归零
- [audit-m11-actor-attribution.md](audit-m11-actor-attribution.md) — M-11：上游 actor 硬编码、`submitted_by` 客户端可控
- [audit-m12-m13-media-video.md](audit-m12-m13-media-video.md) — M-12 / M-13：FFmpeg 管道死锁与匿名观看上报无界
- [audit-m14-chat-handoff.md](audit-m14-chat-handoff.md) — M-14：聊天导入与媒体回滚的交接点
- [audit-m15-video-error-leak.md](audit-m15-video-error-leak.md) — M-15：Video 500 泄露完整 anyhow 链
- [audit-m16-idb-transactions.md](audit-m16-idb-transactions.md) — M-16：IndexedDB 持久性 / 原子性不足
- [audit-m17-lease-renewal.md](audit-m17-lease-renewal.md) — M-17：跨 tab 租约续约不验证所有权
- [audit-m18-list-errors.md](audit-m18-list-errors.md) — M-18：conv.list 不再静默返回半份会话
- [audit-m19-media-download.md](audit-m19-media-download.md) — M-19：浏览器媒体下载鉴权面已随旧 UI 退役
- [audit-m20-backup-envelope.md](audit-m20-backup-envelope.md) — M-20 备份：加密 envelope + 导入校验 + 原子替换
- [audit-m21-lock-gate.md](audit-m21-lock-gate.md) — M-21 应用锁：总入口闸门与重启保持
- [audit-m22-queued-send.md](audit-m22-queued-send.md) — M-22 排队发送不再伪装成服务端已接收
- [audit-m23-server-switch.md](audit-m23-server-switch.md) — M-23 换服务端必须丢旧 bearer
- [audit-m24-wallet-idempotency.md](audit-m24-wallet-idempotency.md) — M-24：转账强制幂等键
- [audit-m28-m37-mobile-docs.md](audit-m28-m37-mobile-docs.md) — M-28 / M-37：移动端发布状态与文档真值
- [audit-m29-m33-import-lease-progress.md](audit-m29-m33-import-lease-progress.md) — M-29 / M-33：导入 run 租约、DSN 保护、序列校验与进度快照
- [audit-m30-sbom-evidence.md](audit-m30-sbom-evidence.md) — M-30：SBOM 必须有依赖图、license 证据与漏洞状态
- [audit-m31-delivery-checksums.md](audit-m31-delivery-checksums.md) — M-31：delivery checksum 按 Git blob 校验
- [audit-m32-release-freshness.md](audit-m32-release-freshness.md) — M-32：发布评审新鲜度必须是阻断项
- [audit-m34-benchmark.md](audit-m34-benchmark.md) — M-34：WP-13 benchmark 不再用残缺 tally 判 PASS
- [audit-m35-m40-readme-script-modes.md](audit-m35-m40-readme-script-modes.md) — M-35 / M-40：README 安全指导与 shell 可执行位
- [audit-m36-ws-revocation.md](audit-m36-ws-revocation.md) — M-36：封禁必须主动关闭本 hub 的 idle WS/QUIC 连接
- [audit-m41-codegen-coverage.md](audit-m41-codegen-coverage.md) — M-41：Codegen / source-audit 覆盖缺口
- [audit-m42-m43-ops.md](audit-m42-m43-ops.md) — M-42 / M-43：Backup、Compose 与 JetStream 运维一致性
- [audit-m45-release-binding.md](audit-m45-release-binding.md) — M-45：release manifest 绑定 artifact / 测试证据 / 签名指纹
- [audit-m46-token-debug.md](audit-m46-token-debug.md) — M-46：令牌结构体的 Debug 输出脱敏
- [audit-m47-m48-identity-jobs.md](audit-m47-m48-identity-jobs.md) — M-47 / M-48：开放作业唯一性与令牌序列号原子轮转
- [audit-m50-forward-source.md](audit-m50-forward-source.md) — M-50 转发请求携带源会话
- [audit-m51-test-truth.md](audit-m51-test-truth.md) — M-51：Test-only false green
- [audit-m52-design-prototype.md](audit-m52-design-prototype.md) — M-52 设计原型不得作为验收证据

## 轮次报告与基准（第四轮 / Tier0 / 进度 / CI 恢复）

- [audit-progress.md](audit-progress.md) — 审计 issue 整改进度（2026-10-21）
- [audit-round4-changes.md](audit-round4-changes.md) — 全部更改项清单（第四轮审计）
- [audit-round4-report.md](audit-round4-report.md) — wxlike 架构审计报告（第四轮）
- [audit-tier0-benchmark.md](audit-tier0-benchmark.md) — 第四轮审计 × Tier 0 参考项目对拍（问题域基准核查）
