# UI v2 页面结构审计

生成时间：2026-12-07 23:18:32 +08

| # | 页面 ID | Composable | 定义文件 | 行数区间 | 占位符 | 状态 |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | CHATS | ChatsPage | ChatsPage.kt | L72-351 (280 行) | 0 | OK |
| 2 | CHAT | ChatPage | PagesA.kt | L116-719 (604 行) | 0 | OK |
| 3 | CONTACTS | ContactsPage | PagesA.kt | L720-874 (155 行) | 0 | OK |
| 4 | PROFILE | ProfilePage | PagesA.kt | L875-1017 (143 行) | 0 | OK |
| 5 | NEWFRIENDS | NewFriendsPage | PagesA.kt | L1018-1136 (119 行) | 0 | OK |
| 6 | OFFICIAL | OfficialPage | PagesB.kt | L911-1002 (92 行) | 0 | OK |
| 7 | DISCOVER | DiscoverPage | PagesB.kt | L110-231 (122 行) | 0 | OK |
| 8 | MOMENTS | MomentsPage | PagesB.kt | L232-585 (354 行) | 0 | OK |
| 9 | CHANNELS | ChannelsPage | PagesB.kt | L586-910 (325 行) | 0 | OK |
| 10 | MINI | MiniPage | PagesC.kt | L107-242 (136 行) | 0 | OK |
| 11 | SEARCH | SearchPage | PagesC.kt | L243-517 (275 行) | 0 | OK |
| 12 | SCAN | ScanPage | PagesC.kt | L518-694 (177 行) | 0 | OK |
| 13 | READING | ReadingPage | PagesC.kt | L695-843 (149 行) | 0 | OK |
| 14 | LOCATION | LocationPage | PagesC.kt | L844-983 (140 行) | 0 | OK |
| 15 | ME | MePage | MePage.kt | L60-194 (135 行) | 0 | OK |
| 16 | STATUS | StatusPage | PagesD.kt | L846-983 (138 行) | 0 | OK |
| 17 | MYCODE | MyCodePage | PagesD.kt | L984-1112 (129 行) | 0 | OK |
| 18 | FAVORITES | FavoritesPage | PagesD.kt | L1113-1218 (106 行) | 0 | OK |
| 19 | CARDS | CardsPage | PagesD.kt | L1219-1326 (108 行) | 0 | OK |
| 20 | STICKERS | StickersPage | PagesD.kt | L1327-1407 (81 行) | 0 | OK |
| 21 | SETTINGS | SettingsPage | PagesD.kt | L1408-1492 (85 行) | 0 | OK |
| 22 | LOGIN | LoginPage | PagesD.kt | L115-845 (731 行) | 0 | OK |
| 23 | WALLET | WalletPage | PagesE.kt | L140-354 (215 行) | 0 | OK |
| 24 | PAY | PayPage | PagesE.kt | L355-536 (182 行) | 0 | OK |
| 25 | TRANSFER | TransferPage | PagesE.kt | L537-744 (208 行) | 0 | OK |
| 26 | REDPACKET | RedPacketPage | PagesE.kt | L745-985 (241 行) | 0 | OK |
| 27 | CALL | CallPage | PagesE.kt | L986-1155 (170 行) | 0 | OK |

## 全局检查

- ✅ 无 WxStubPage 残留（定义除外）：0 处
- ✅ 无 TODO() 占位：0 处
- ✅ 无外网图片/字体依赖：0 处
- ✅ 无第三方商标词（微信/WeChat/朋友圈/视频号/公众号/搜一搜）：0 处

## 页面文件体量

| 文件 | 行数 |
| --- | --- |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/ChatsPage.kt | 351 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/MePage.kt | 194 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesA.kt | 1136 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesB.kt | 1002 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesC.kt | 983 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesD.kt | 1492 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesE.kt | 1155 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/WxTheme.kt | 157 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/WxNav.kt | 169 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/components/WxComponents.kt | 756 |
| apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/data/WxMock.kt | 287 |

**结论：27/27 页面均有真实 Compose 实现，无占位、无外网依赖、无第三方商标。**
