# WxLike UI v3 结构审计

生成时间：2026-12-08 10:50:28

## 1. 路由覆盖（46 个）

| 路由 | 枚举 | 导航分支 | 页面函数 | 结论 |
| --- | --- | --- | --- | --- |
| CHATS | ✓ | ✓ | ✓ | PASS |
| CHAT | ✓ | ✓ | ✓ | PASS |
| CONTACTS | ✓ | ✓ | ✓ | PASS |
| PROFILE | ✓ | ✓ | ✓ | PASS |
| NEWFRIENDS | ✓ | ✓ | ✓ | PASS |
| OFFICIAL | ✓ | ✓ | ✓ | PASS |
| DISCOVER | ✓ | ✓ | ✓ | PASS |
| MOMENTS | ✓ | ✓ | ✓ | PASS |
| CHANNELS | ✓ | ✓ | ✓ | PASS |
| MINI | ✓ | ✓ | ✓ | PASS |
| SEARCH | ✓ | ✓ | ✓ | PASS |
| SCAN | ✓ | ✓ | ✓ | PASS |
| READING | ✓ | ✓ | ✓ | PASS |
| LOCATION | ✓ | ✓ | ✓ | PASS |
| ME | ✓ | ✓ | ✓ | PASS |
| STATUS | ✓ | ✓ | ✓ | PASS |
| MYCODE | ✓ | ✓ | ✓ | PASS |
| FAVORITES | ✓ | ✓ | ✓ | PASS |
| CARDS | ✓ | ✓ | ✓ | PASS |
| STICKERS | ✓ | ✓ | ✓ | PASS |
| SETTINGS | ✓ | ✓ | ✓ | PASS |
| LOGIN | ✓ | ✓ | ✓ | PASS |
| WALLET | ✓ | ✓ | ✓ | PASS |
| PAY | ✓ | ✓ | ✓ | PASS |
| TRANSFER | ✓ | ✓ | ✓ | PASS |
| REDPACKET | ✓ | ✓ | ✓ | PASS |
| CALL | ✓ | ✓ | ✓ | PASS |
| MOMENTS_HOME | ✓ | ✓ | ✓ | PASS |
| SHOP_CARDS | ✓ | ✓ | ✓ | PASS |
| STICKER_WORK | ✓ | ✓ | ✓ | PASS |
| GROUP_INFO | ✓ | ✓ | ✓ | PASS |
| SETTINGS_OTHER | ✓ | ✓ | ✓ | PASS |
| CHAT_HISTORY | ✓ | ✓ | ✓ | PASS |
| AV_CALL_SETTINGS | ✓ | ✓ | ✓ | PASS |
| CHAT_SETTINGS | ✓ | ✓ | ✓ | PASS |
| MORE_SETTINGS | ✓ | ✓ | ✓ | PASS |
| STORAGE | ✓ | ✓ | ✓ | PASS |
| FRIEND_PERMISSIONS | ✓ | ✓ | ✓ | PASS |
| DISPLAY_SETTINGS | ✓ | ✓ | ✓ | PASS |
| NOTIFICATION_SETTINGS | ✓ | ✓ | ✓ | PASS |
| PRIVACY_PERMISSIONS | ✓ | ✓ | ✓ | PASS |
| ACCOUNT_SECURITY | ✓ | ✓ | ✓ | PASS |
| PROFILE_EDIT | ✓ | ✓ | ✓ | PASS |
| PAY_CHAT | ✓ | ✓ | ✗ | FAIL |
| CHAT_EMPTY_STATE | ✓ | ✓ | ✗ | FAIL |
| CHAT_ATTACHMENT_SHEET | ✓ | ✓ | ✗ | FAIL |

## 2. 品牌词检查

```
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/AccountSecurityPage.kt:33: * 组 3 WxLike 安全中心 + 下方说明。品牌词中性化（微信安全中心→WxLike 安全中心）。
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/FriendPermissionsPage.kt:30: * 分区标题「朋友权限」；组 3 仅聊天 / 动态 / 视频号 / 看一看 / WxLike 运动；组 4 通讯录黑名单。
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/FriendPermissionsPage.kt:31: * 品牌词按 ui-v4-spec 第 4 节中性化（朋友圈→动态、微信运动→WxLike 运动）。
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/FriendPermissionsPage.kt:74:                label = "视频号",
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/FriendPermissionsPage.kt:78:                label = "看一看",
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PaymentChatPage.kt:56: * 品牌中性化：微信支付 → WxLike 支付；零钱保留；图标一律中性占位。写操作仅 toast。
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/SettingsOtherPage.kt:19: * 组1：朋友圈 / 听一听；组2：发现页管理 / 辅助功能。
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/SettingsOtherPage.kt:20: * 朋友圈进入动态主页，其余写操作仅 toast（演示态）。
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/SettingsOtherPage.kt:29:                label = "朋友圈",
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/StoragePage.kt:36: * 顶部：分段进度条（微信已用 / 其他App已用 / 手机剩余可用）+ 图例 + 微信已用空间大数字；
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/StoragePage.kt:95:                StorageLegendDot(WxColor.switchOn, "微信已用")
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/StoragePage.kt:102:                text = "微信已用空间",
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/StoragePage.kt:129:            desc = "缓存是使用微信过程中产生的临时数据，清理缓存不会影响微信的正常使用。",
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/StoragePage.kt:157:            desc = "包含微信部分功能运行时所需的资源文件。",
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/StoragePage.kt:171:            desc = "包含微信运行所需的必要文件，该类别的大小因当前微信的使用状态而异。",
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxComponents.kt:880:                            // 微信：品牌双气泡（含红色未读气泡），实测 43×23dp
/home/user/Doubao/chats/38455306599034882/wxlike-audit/apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxIcons.kt:385:        /** 动态：蓝框山（稿面「朋友圈」）。IC-04-03 */
```
结果：**命中禁用词**

## 3. 外网资源检查

结果：PASS（页面/组件无外网地址）

## 4. 残留组件检查

- WxStateBanner 调用：PASS（0 处）
- 渐变头像/图片：PASS（0 处）

## 5. 裸色值统计（页面层，仅提示）

页面层 `Color(0x...)` 出现次数：2（组件层白名单之外应为 0）

## 6. 汇总

- 路由总数：46
- 硬失败项：4
- 警告项：0

**结论：FAIL（4 项）**
