# 静态自检结果（scripts/check-static.py 生成）

## 1. CoreHandle.dispatch 通道 action id 核对（事实源 contracts/actions/registry.yaml）

| action id | 结果 | CoreHandle/client-core 路由 |
|---|---|---|
| `favorite.list` | OK | registry 已登记（CoreHandle 通道未显式路由） |
| `favorite.search` | OK | registry 已登记（CoreHandle 通道未显式路由） |

> 说明：MVP 动作（登录/会话/消息/媒体/outbox）走 WxlikeClient 类型化方法；上表仅核对 CoreHandle 通用 JSON 通道保留的 action 常量。

## 2. WxlikeCore -> 生成绑定方法核对

| client 方法 | 结果 |
|---|---|
| （未检测到 client.<method> 调用或绑定缺失） | - |

> 跳过 WxlikeClient 方法核对：Kotlin 绑定未生成（先跑 crates/ffi/regenerate.sh）

## 3. 括号 / import 平衡

- 所有 .kt 文件括号平衡，import 行格式正常。

## 4. 结论

静态检查通过（未做 Kotlin 编译/APK 构建，本机无 Android SDK/NDK）。
