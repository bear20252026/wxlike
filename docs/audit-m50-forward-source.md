# M-50 转发请求携带源会话

## 问题

桌面转发对话框只发 `msg_ids` / `target_conv_ids`；Tauri 桥把每条转发组装成
`{conv_id: target, msg_id}`。服务端 `POST /api/conv/{target}/forward` 要求
`from_conv`，并且对源、目标两端都做鉴权与秘密会话检查；旧桥把目标会话当成
来源，既无法通过服务端校验，也让“秘密会话不能转发”的检查落在错误的对象上。

## 改动

- `apps/desktop-web/src/features/chat/forward-dialog.tsx`
  - 新增纯函数 `forwardRequest(sourceConvId, msgIds, targetConvIds)`，body 固定带
    `from_conv_id`，目标去重；没有源会话时调用方不提交。
  - 幂等键加入源会话，避免同一批消息从不同会话转发时复用同一个键。
- `apps/desktop-web/src/features/chat/chat-view.tsx` 把当前 `conv.conv_id` 作为
  `sourceConvId` 传入。
- `apps/desktop-web/src/shell/adapters/fixture/fixture-core.ts` 按源会话取消息；
  源会话不存在返回 `FORBIDDEN`，消息不在源会话返回 `VALIDATION`（不再从全部
  会话里按 ID 捞消息）。
- `ui/src-tauri/src/core_bridge/messaging.inc` 要求 `from_conv_id`，转发条目改为
  `{from_conv, conv_id: target, msg_id}`。
- `ui/src-tauri/src/app_state.rs::forward_message` 强制读取 `from_conv`，缺失即
  拒绝；同时拒绝秘密来源和秘密目标。

服务端已有契约（`server/src/lib.rs::forward_message` / `check_forward_access`）
不需要改动：`from_conv` 必填、两端鉴权、两端都不能是秘密会话。

## 测试与验证

- `apps/desktop-web/src/features/chat/forward-dialog.test.ts`：body 同时带源/目标、
  目标去重、空源会话保留空值由调用方拒绝。`vitest run` 2 passed。
- `apps/desktop-web` `tsc --noEmit` 通过。
- 旧 `ui/src-tauri` 测试在 Linux 缺 GTK3 开发包，本地无法编译；CI 的 `desktop`
  job 会构建旧 UI。桥接改动已通过 `cargo fmt` 与服务端契约测试，CI 若报错以
  `desktop` job 为准。

## 未做

- 新桌面 adapter 若改走 HTTP（而不是 Tauri bridge），必须继续转发
  `from_conv_id`；`wasm-core` 目前没有 `messaging.forward` 实现，走该 adapter 时
  会返回不可用，而不是静默成功。
