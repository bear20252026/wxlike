# 静态自检结果（scripts/check-static.py 生成）

## 1. Kotlin 中的 action id 核对（事实源 contracts/actions/registry.yaml）

| action id | 结果 | client-core 路由 |
|---|---|---|
| （Kotlin 中未出现点分 action 字符串） | - | - |

> 说明：业务动作（登录/会话/消息/媒体/outbox/群管理）走 WxlikeClient 类型化方法；CoreHandle 通用 JSON 通道已删除，realtime.* 事件 kind 不属于 action。

## 2. WxlikeCore -> 生成绑定方法核对

| client 方法 | 结果 |
|---|---|
| `callAccept` | OK |
| `callDecline` | OK |
| `callHangup` | OK |
| `callIce` | OK |
| `callInvite` | OK |
| `callLivekitToken` | OK |
| `clearToken` | OK |
| `close` | OK |
| `connect` | OK |
| `conversations` | OK |
| `directConvId` | OK |
| `disconnect` | OK |
| `dropOutbox` | OK |
| `favoriteList` | OK |
| `favoriteMessage` | OK |
| `favoriteSearch` | OK |
| `flushOutbox` | OK |
| `forwardMessage` | OK |
| `friendRequestAccept` | OK |
| `friendRequestCreate` | OK |
| `friendRequestDecline` | OK |
| `friendRequestsIncoming` | OK |
| `friendRequestsOutgoing` | OK |
| `friends` | OK |
| `groupCreate` | OK |
| `groupInfo` | OK |
| `groupRename` | OK |
| `history` | OK |
| `identityLoginChallenge` | OK |
| `identityLoginResend` | OK |
| `identityLoginVerify` | OK |
| `liveInfo` | OK |
| `login` | OK |
| `logout` | OK |
| `markRead` | OK |
| `me` | OK |
| `mediaBlobGet` | OK |
| `mediaUploadBegin` | OK |
| `mediaUploadBeginVoice` | OK |
| `mediaUploadComplete` | OK |
| `mediaUploadCompleteVoice` | OK |
| `mediaUploadPart` | OK |
| `mediaUploadProgress` | OK |
| `mediaUploadStatus` | OK |
| `outboxStatus` | OK |
| `persistSessionNow` | OK |
| `profile` | OK |
| `qrLoginApprove` | OK |
| `qrLoginBind` | OK |
| `qrLoginCreate` | OK |
| `qrLoginExchange` | OK |
| `qrLoginPoll` | OK |
| `qrLoginReject` | OK |
| `qrLoginScan` | OK |
| `recallMessage` | OK |
| `redPacketClaim` | OK |
| `redPacketCreate` | OK |
| `redPacketGet` | OK |
| `refreshSession` | OK |
| `register` | OK |
| `registerPushToken` | OK |
| `restoreSession` | OK |
| `retryOutbox` | OK |
| `searchMessages` | OK |
| `sendImage` | OK |
| `sendText` | OK |
| `sendTextReply` | OK |
| `sendVoice` | OK |
| `session` | OK |
| `sessionExpiresAt` | OK |
| `sessionPersistenceError` | OK |
| `sessionRefreshToken` | OK |
| `sessionToken` | OK |
| `setSessionCredentials` | OK |
| `setToken` | OK |
| `startRealtime` | OK |
| `stopRealtime` | OK |
| `subscribeEvents` | OK |
| `transferAccept` | OK |
| `transferCreate` | OK |
| `transferGet` | OK |
| `transferPrepare` | OK |
| `transferReject` | OK |
| `unread` | OK |
| `updateProfile` | OK |
| `walletBalance` | OK |
| `walletStatement` | OK |

## 3. 括号 / import 平衡

- 所有 .kt 文件括号平衡，import 行格式正常。

## 4. 结论

静态检查通过（未做 Kotlin 编译/APK 构建，本机无 Android SDK/NDK）。
