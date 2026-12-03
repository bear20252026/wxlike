# M-22 排队发送不再伪装成服务端已接收

审计原文（`AUDIT-60895e18.md:594`）：

> `app_state.rs:569-617`、`messaging.inc:685-712`、`support_events.inc:158-166`
> 网络失败/outbox enqueue 仍返回 success/event。
> 修复/验收：区分 queued/accepted/delivered；断网 UI 不显示 server accepted。

## 修了什么

1. **传输结果变成显式返回值**：`AppState::send_body_with_echo_status` 返回
   `Result<(Envelope, bool), String>`；`bool` 只表示本次 `client.send()` 是否
   真的成功。`send_text_status` / `send_image_status` / `send_file_status` /
   `send_voice_status` / `send_sticker_status` 全部沿这条链返回 `bool`。
2. **旧 API 保留但不吞状态**：`send_text` / `send_image` / ... 仍返回
   `Result<(), String>`，只是丢弃 `bool`，给不需要区分状态的老调用点用；
   桥层不再用这些包装。
3. **桥层按真实状态回包**：`messaging.inc::send_body_by_kind` 返回
   `Result<bool, BridgeError>`；`message_send` 在 `accepted=false` 时直接回
   `{ "client_msg_id": ..., "state": "LOCAL_QUEUED" }`。
4. **不再伪造事件**：`accepted=false` 分支不调用 `notify_sent_message`，
   因此不会发 `message.created`，也不会把 `SERVER_ACCEPTED` 推给 UI。
   真正的服务端接收仍由原有 hub 回执/事件路径产生。
5. **重试仍是同一条 envelope**：`queue_for_retry` 继续用 `msg_id` 作为 outbox
   `task_id`，服务端按 `msg_id` 去重；后台泵重发成功后才会有服务端事件。

## 验证路径

- 静态：`app_state.rs` 的 `match wait(client.send(&env))` 只有 `Ok(())` 分支
  返回 `true` 并 `append_own_echo`；`Err` 分支走 `queue_for_retry` 返回 `false`。
- 桥：`message_send` 的 `accepted=false` 早返回，`notify_sent_message` 只在
  `accepted=true` 后调用。
- 新桌面 UI 已有 `LOCAL_QUEUED` 状态与“排队中”文案
  （`apps/desktop-web/src/features/chat/message-row.tsx`），不会把排队显示成
  “已发送”（`SERVER_ACCEPTED` 才显示对勾）。

## 测试与限制

本批补了 `ui/src-tauri/tests/lock_gate.rs`（M-21/M-23）。M-22 的“断网”场景需要
在真实 QUIC 流已建立后切断 hub；现有 `tests/support.rs` 的 `Stack` 把 hub
leak 到进程退出（M-11 的常驻设计），测试进程内没有可关闭的 hub 句柄，
因此没有伪造一个“假断网”单测。CI 的 `desktop` job 会编译并跑桥层测试，
`e2e` 覆盖正常发送；M-22 的验收以代码路径 + 现有 UI 状态机为准。

后续如要让断网可测，应给 `Stack` 暴露可控的 `shutdown_hub()` 测试钩子，
再补一条 `send_body_with_echo_status -> (_, false)` + outbox 有行的集成测试。
