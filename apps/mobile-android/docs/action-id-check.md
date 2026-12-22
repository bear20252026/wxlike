# 静态自检结果（scripts/check-static.py 生成）

## 1. CoreHandle.dispatch 通道 action id 核对（事实源 contracts/actions/registry.yaml）

| action id | 结果 | CoreHandle/client-core 路由 |
|---|---|---|
| （Kotlin 中未出现点分 action 字符串） | - | - |

> 说明：MVP 动作（登录/会话/消息/媒体/outbox）走 WxlikeClient 类型化方法；上表仅核对 CoreHandle 通用 JSON 通道保留的 action 常量。

## 2. WxlikeCore -> 生成绑定方法核对

| client 方法 | 结果 |
|---|---|
| （绑定缺失，跳过方法级 parity；检测到 77 个 client.<method> 调用） | SKIP |

> 跳过 WxlikeClient 方法核对：检测到 77 个 client.<method> 调用（callAccept, callDecline, callHangup, callIce, callInvite, clearToken, close, connect, conversations, directConvId, disconnect, dropOutbox, favoriteList, favoriteMessage, favoriteSearch, flushOutbox, forwardMessage, friendRequestAccept, friendRequestCreate, friendRequestDecline, friendRequestsIncoming, friendRequestsOutgoing, friends, history, identityLoginChallenge, identityLoginResend, identityLoginVerify, liveInfo, login, logout, markRead, me, mediaBlobGet, mediaUploadBegin, mediaUploadBeginVoice, mediaUploadComplete, mediaUploadCompleteVoice, mediaUploadPart, mediaUploadProgress, mediaUploadStatus, outboxStatus, profile, qrLoginApprove, qrLoginBind, qrLoginCreate, qrLoginExchange, qrLoginPoll, qrLoginReject, qrLoginScan, recallMessage, redPacketClaim, redPacketCreate, redPacketGet, refreshSession, register, registerPushToken, retryOutbox, searchMessages, sendImage, sendText, sendTextReply, sendVoice, session, sessionExpiresAt, sessionRefreshToken, sessionToken, setSessionCredentials, setToken, transferAccept, transferCreate, transferGet, transferPrepare, transferReject, unread, updateProfile, walletBalance, walletStatement），但 Kotlin 绑定文件缺失（crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt）；需先跑 crates/ffi/regenerate.sh 生成绑定后再做方法级 parity 核对。

## 3. 括号 / import 平衡

- 所有 .kt 文件括号平衡，import 行格式正常。

## 4. 结论

静态检查通过（未做 Kotlin 编译/APK 构建，本机无 Android SDK/NDK）。
