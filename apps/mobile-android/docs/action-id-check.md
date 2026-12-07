# 静态自检结果（scripts/check-static.py 生成）

## 1. CoreHandle.dispatch 通道 action id 核对（事实源 crates/cmd/src/catalog）

| action id | 结果 | CoreHandle/client-core 路由 |
|---|---|---|
| `conv.ack` | OK | router |
| `conv.history` | OK | router |
| `conv.list` | OK | router |
| `conv.unread` | OK | router |
| `me.info` | OK | router |
| `media.upload.complete` | OK | router |
| `media.upload.get` | OK | router |
| `media.upload.part` | OK | catalog-only（CoreHandle 通道未路由） |
| `media.upload.start` | OK | router |
| `msg.send` | OK | router |

> 说明：MVP 动作（登录/会话/消息/媒体/outbox）走 WxlikeClient 类型化方法；上表仅核对 CoreHandle 通用 JSON 通道保留的 action 常量。

## 2. WxlikeCore -> 生成绑定方法核对

| client 方法 | 结果 |
|---|---|
| `close` | OK |
| `connect` | OK |
| `conversations` | OK |
| `disconnect` | OK |
| `dropOutbox` | OK |
| `flushOutbox` | OK |
| `history` | OK |
| `identityLoginChallenge` | OK |
| `identityLoginResend` | OK |
| `identityLoginVerify` | OK |
| `liveInfo` | OK |
| `login` | OK |
| `logout` | OK |
| `markRead` | OK |
| `mediaBlobGet` | OK |
| `mediaUploadBegin` | OK |
| `mediaUploadComplete` | OK |
| `mediaUploadPart` | OK |
| `mediaUploadStatus` | OK |
| `outboxStatus` | OK |
| `qrLoginApprove` | OK |
| `qrLoginBind` | OK |
| `qrLoginCreate` | OK |
| `qrLoginExchange` | OK |
| `qrLoginPoll` | OK |
| `qrLoginReject` | OK |
| `qrLoginScan` | OK |
| `register` | OK |
| `registerPushToken` | OK |
| `retryOutbox` | OK |
| `sendImage` | OK |
| `sendText` | OK |
| `session` | OK |
| `unread` | OK |

## 3. 括号 / import 平衡

- 所有 .kt 文件括号平衡，import 行格式正常。

## 4. 结论

静态检查通过（未做 Kotlin 编译/APK 构建，本机无 Android SDK/NDK）。
