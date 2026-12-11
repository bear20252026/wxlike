# WxLike v3 图标 + 功能按钮清单（11 页逐项）

> 视觉唯一基线：`/home/user/Doubao/chats/38455306599034882/ui-design-reference-v3/` 11 张 PNG（600×1336px = 360×800dp，**dp = px × 0.6**）。
> 图标几何 1:1 复刻，**禁止 Material 默认图标近似**；纯矢量 `WxIcons.kt`（ImageVector，viewport 24×24，调用处 `.size(dp)`），渐变/多层/Canvas 见 `WxBrandIcons.kt`，功能按钮见 `WxButtons.kt`。
> 页面组按本表 ID 实现；证据裁剪图：`/home/user/Doubao/chats/38455306599034882/v3-audit/icons/<页号-页名>/<ID>.png`；套合叠加：`v3-audit/icons/_fit/<ID>-fit.png`。

> **尺寸以补充实测为准（覆盖旧规范大尺寸）**：01 头像 40dp/角标约17dp；02 功能方块 **33dp**/圆角8；03 彩色线性图标 **18dp**、chevron16dp、短视频灰条110×7dp；04 头像 **57dp**、状态胶囊高 **21dp**(宽约53)、圆钮约22dp、二维码16dp；05 网格图标28dp；通用 chevron16dp/线宽1.6dp、红点7~8dp、1px 分割线@360dp=0.6dp。实现优先引用 `WxDimen` 令牌（icon=18/iconSquare=33/pill=21/avatarLg=57/iconSm=16/chevron=16）。

**统计：图标 IC 共 124 个；功能按钮 BT 共 128 个；合计 252 行。** 第二轮跨页补遗另增 IC-99-01..07（7 个，不计入 252 自检 ELEMENTS）。

## 按页统计

| 页 | 图标 IC | 按钮 BT | 小计 |
| --- | --- | --- | --- |
| 01 聊天列表 | 13 | 8 | 21 |
| 02 通讯录 | 15 | 17 | 32 |
| 03 发现 | 18 | 16 | 34 |
| 04 我 | 16 | 14 | 30 |
| 05 服务 | 20 | 17 | 37 |
| 06 收藏 | 7 | 9 | 16 |
| 07 动态主页 | 6 | 6 | 12 |
| 08 小店与卡包 | 18 | 14 | 32 |
| 09 精选表情 | 6 | 7 | 13 |
| 10 贴图作品页 | 1 | 3 | 4 |
| 11 设置 | 4 | 17 | 21 |


## 01 聊天列表（CHATS）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-01-01 | 01 | 顶栏左侧「••」更多 | 24,100→56,126px（14.4,60.0→33.6,75.6dp） | 24dp | #191919 | 2.2dp 圆点 | 0 | 无容器（顶栏 #EEEEEE） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.More |
| IC-01-02 | 01 | 顶栏搜索放大镜 | 483,99→515,131px（289.8,59.4→309.0,78.6dp） | 24dp | #191919 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Search |
| IC-01-03 | 01 | 顶栏加号圆圈 | 539,99→575,133px（323.4,59.4→345.0,79.8dp） | 24dp | #191919 | 1.8dp | 12dp(圆) | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.PlusCircle |
| IC-01-04 | 01 | 会话头像占位灰块 | 24,164→96,236px（14.4,98.4→57.6,141.6dp） | 40dp | #CED4DA | 0 | 6dp | 圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxPlaceholder（基础层） |
| IC-01-05 | 01 | 公众号蓝色方块+白色「公」 | 22,481→97,557px（13.2,288.6→58.2,334.2dp） | 45.6dp(实现 40dp) | #3C76E6 | 0 | 8dp(实测约10px) | 实心圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Contacts.Subscription（白字形） |
| IC-01-06 | 01 | 服务号蓝色方块+白色「服」 | 22,589→97,665px（13.2,353.4→58.2,399.0dp） | 45.6dp(实现 40dp) | #3C76E6 | 0 | 8dp | 实心圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Contacts.ServiceNotify（白字形） |
| IC-01-07 | 01 | 未读红色计数角标「25」 | 66,694→102,730px（39.6,416.4→61.2,438.0dp） | 17dp(实测约17) | #FA5151 | 0 | 9dp(圆) | 红底白字胶囊/圆 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxBrandIcons.WxUnreadBadge(count) |
| IC-01-08 | 01 | 公众号/服务号右上角红点 | 74,482→97,505px（44.4,289.2→58.2,303.0dp） | 实测约11dp(19px)；通用红点7~8dp | #FA5151 | 0 | 5dp(圆) | 纯红圆点 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxBrandIcons.WxUnreadBadge(dot) |
| IC-01-09 | 01 | 底部 Tab 品牌双气泡（绿渐变+红气泡+三白点） | 50,1222→136,1274px（30.0,733.2→81.6,764.4dp） | 46×24dp | 渐变 #8FE09A→#46B363；红 #FA5151；白点 #FFFFFF | — | 气泡圆角 | Canvas 多层（渐变+三点+角标） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxBrandIcons.WxTabChatIcon(selected,badge) |
| IC-01-10 | 01 | Tab 通讯录（人形+三条线）未选中 | 202,1229→247,1268px（121.2,737.4→148.2,760.8dp） | 24dp | #191919 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.Contacts |
| IC-01-11 | 01 | Tab 发现（罗盘）未选中 | 353,1229→395,1268px（211.8,737.4→237.0,760.8dp） | 24dp | #191919 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.Discover |
| IC-01-12 | 01 | Tab 我（人形）未选中 | 504,1229→544,1268px（302.4,737.4→326.4,760.8dp） | 24dp | #191919 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.Me |
| IC-01-13 | 01 | 会话分割线（头像右缘 inset 63dp） | 96,250→600,251px（57.6,150.0→360.0,150.6dp） | 0.6dp(1px@360dp) | #F0F0F0 | 1px | 0 | 满宽细线 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxDivider(insetStart=63dp)（基础层） |
| BT-01-01 | 01 | 顶栏左「••」点击热区 | 16,86→64,134px（9.6,51.6→38.4,80.4dp） | 36dp 热区/24dp 图标 | #191919 | — | 18dp 按压圆 | 透明热区 | 按压 #E9E9E9 圆罩；禁用 40% 透明 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-01-02 | 01 | 顶栏搜索点击热区 | 478,86→522,134px（286.8,51.6→313.2,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 同上 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-01-03 | 01 | 顶栏加号点击热区 | 534,86→578,134px（320.4,51.6→346.8,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 同上 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-01-04 | 01 | 底部 Tab「WxLike」项（品牌双气泡） | 40,1212→140,1300px（24.0,727.2→84.0,780.0dp） | 宽约 90dp/内容 45dp | 见 IC-01-09 | — | 0 | Tab 栏项 | 选中：品牌气泡+绿字；未选中：同图形灰阶；按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-01-05 | 01 | 底部 Tab「通讯录」项 | 180,1212→270,1300px（108.0,727.2→162.0,780.0dp） | 宽约 90dp/45dp | #191919 / 选中 #5BBE6C | — | 0 | Tab 栏项 | 选中 WxIcons.Tab.ContactsActive 绿；未选中描边；按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-01-06 | 01 | 底部 Tab「发现」项 | 330,1212→420,1300px（198.0,727.2→252.0,780.0dp） | 宽约 90dp/45dp | #191919 / 选中 #5BBE6C | — | 0 | Tab 栏项 | 选中 WxIcons.Tab.DiscoverActive；按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-01-07 | 01 | 底部 Tab「我」项 | 480,1212→570,1300px（288.0,727.2→342.0,780.0dp） | 宽约 90dp/45dp | #191919 / 选中 #5BBE6C | — | 0 | Tab 栏项 | 选中 WxIcons.Tab.MeActive；按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-01-08 | 01 | 会话行整行点击区（65dp） | 0,150→600,258px（0.0,90.0→360.0,154.8dp） | 65dp 高 | #FFFFFF 行底 | — | 0 | 白色列表行 | 按压 #E9E9E9 覆盖；无 ripple | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell（基础层）/整行热区 |

## 02 通讯录（CONTACTS）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-02-01 | 02 | 新的朋友（橙方块+人+加号） | 21,151→87,217px（12.6,90.6→52.2,130.2dp） | 33dp | #EDA14D（实测角点 #F3A74F） | 0 | 8dp | 实心圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Contacts.NewFriend（白字形） |
| IC-02-02 | 02 | 仅聊天的朋友（橙方块+人） | 21,235→86,301px（12.6,141.0→51.6,180.6dp） | 33dp | #EDA14D | 0 | 8dp | 实心圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Contacts.ChatOnlyFriend（白字形） |
| IC-02-03 | 02 | 群聊（绿方块+双人） | 21,319→86,384px（12.6,191.4→51.6,230.4dp） | 33dp | #5BBE6C（实测 #67C571） | 0 | 8dp | 实心圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Contacts.GroupChat（白字形） |
| IC-02-04 | 02 | 标签（蓝方块+标签） | 21,403→86,469px（12.6,241.8→51.6,281.4dp） | 33dp | #3C76E6（实测 #4C84DB） | 0 | 8dp | 实心圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Contacts.Tag（白字形） |
| IC-02-05 | 02 | 订阅号（蓝方块+书；稿面文案「公众号」） | 21,487→86,553px（12.6,292.2→51.6,331.8dp） | 33dp | #3C76E6（实测 #5090FC） | 0 | 8dp | 实心圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Contacts.Subscription（白字形） |
| IC-02-06 | 02 | 服务通知（蓝方块+双菱形；稿面「服务号」） | 21,571→86,637px（12.6,342.6→51.6,382.2dp） | 33dp | #53B0FE（参考图实测；主题令牌 WxColor.blue=#3C76E6，页面组按稿取色） | 0 | 8dp | 实心圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Contacts.ServiceNotify（白字形） |
| IC-02-07 | 02 | 企业联系人（蓝方块+人+对话框） | 21,703→86,769px（12.6,421.8→51.6,461.4dp） | 33dp | #3C76E6（实测 #528DD9） | 0 | 8dp | 实心圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Contacts.Enterprise（白字形） |
| IC-02-08 | 02 | 右侧字母索引条（↑ ☆ A-Z） | 562,352→594,905px（337.2,211.2→356.4,543.0dp） | 宽 20dp | #B2B2B2；选中 #5BBE6C | 10sp 字 | 0 | 竖向索引条 | 触摸滑动联动滚动；按压字母 #E9E9E9 圆底 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxBrandIcons.WxAlphaIndexRail(onLetter) |
| IC-02-09 | 02 | 顶栏搜索放大镜 | 483,99→515,131px（289.8,59.4→309.0,78.6dp） | 24dp | #191919 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Search |
| IC-02-10 | 02 | 顶栏加号圆圈 | 539,99→575,133px（323.4,59.4→345.0,79.8dp） | 24dp | #191919 | 1.8dp | 12dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.PlusCircle |
| IC-02-11 | 02 | Tab 品牌双气泡（未选中形态） | 54,1226→134,1270px（32.4,735.6→80.4,762.0dp） | 46×24dp | 绿/红品牌色 | — | 气泡圆角 | Canvas 多层 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxBrandIcons.WxTabChatIcon(selected=false) |
| IC-02-12 | 02 | Tab 通讯录选中（绿人形+三线） | 201,1228→243,1269px（120.6,736.8→145.8,761.4dp） | 24dp | #5BBE6C | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.ContactsActive |
| IC-02-13 | 02 | Tab 发现未选中 | 353,1229→395,1268px（211.8,737.4→237.0,760.8dp） | 24dp | #191919 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.Discover |
| IC-02-14 | 02 | Tab 我未选中 | 504,1229→544,1268px（302.4,737.4→326.4,760.8dp） | 24dp | #191919 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.Me |
| IC-02-15 | 02 | 星标联系人头像灰块 | 24,838→96,910px（14.4,502.8→57.6,546.0dp） | 40dp | #CED4DA | 0 | 6dp | 圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxPlaceholder（基础层） |
| BT-02-01 | 02 | 顶栏搜索热区 | 478,86→522,134px（286.8,51.6→313.2,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-02-02 | 02 | 顶栏加号热区 | 534,86→578,134px（320.4,51.6→346.8,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-02-03 | 02 | 「新的朋友」功能行（49dp） | 0,140→600,222px（0.0,84.0→360.0,133.2dp） | 49dp 高 | #FFFFFF | — | 0 | 白色行 | 按压 #E9E9E9；整行热区 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell + WxIconSquare（基础层） |
| BT-02-04 | 02 | 「仅聊天的朋友」功能行 | 0,224→600,306px（0.0,134.4→360.0,183.6dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell + WxIconSquare |
| BT-02-05 | 02 | 「群聊」功能行 | 0,308→600,390px（0.0,184.8→360.0,234.0dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell + WxIconSquare |
| BT-02-06 | 02 | 「标签」功能行 | 0,392→600,474px（0.0,235.2→360.0,284.4dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell + WxIconSquare |
| BT-02-07 | 02 | 「订阅号」功能行 | 0,476→600,558px（0.0,285.6→360.0,334.8dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell + WxIconSquare |
| BT-02-08 | 02 | 「服务通知」功能行 | 0,560→600,642px（0.0,336.0→360.0,385.2dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell + WxIconSquare |
| BT-02-09 | 02 | 「企业联系人」功能行 | 0,692→600,774px（0.0,415.2→360.0,464.4dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell + WxIconSquare |
| BT-02-10 | 02 | 字母索引条触摸/滑动区 | 556,340→600,920px（333.6,204.0→360.0,552.0dp） | 宽 20dp+热区 | #B2B2B2 | — | 0 | 竖向热区 | 触摸/拖动联动滚动；按压字母圆底 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxBrandIcons.WxAlphaIndexRail |
| BT-02-11 | 02 | Tab「WxLike」项 | 40,1212→140,1300px（24.0,727.2→84.0,780.0dp） | 90×45dp | 品牌色 | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-02-12 | 02 | Tab「通讯录」项（选中） | 180,1212→270,1300px（108.0,727.2→162.0,780.0dp） | 90×45dp | #5BBE6C | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-02-13 | 02 | Tab「发现」项 | 330,1212→420,1300px（198.0,727.2→252.0,780.0dp） | 90×45dp | #191919 | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-02-14 | 02 | Tab「我」项 | 480,1212→570,1300px（288.0,727.2→342.0,780.0dp） | 90×45dp | #191919 | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-02-15 | 02 | 分组带「我的企业及企业联系人」 | 0,648→600,680px（0.0,388.8→360.0,408.0dp） | 31dp 高 | #ECECEC 底/#4F4F4F 字 | — | 0 | 满宽 band | 非按钮；按压无 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSectionBandV3 |
| BT-02-16 | 02 | 分组带「星标朋友」 | 0,782→600,814px（0.0,469.2→360.0,488.4dp） | 31dp | #ECECEC/#4F4F4F | — | 0 | 满宽 band | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSectionBandV3 |
| BT-02-17 | 02 | 分组带「A」 | 0,920→600,952px（0.0,552.0→360.0,571.2dp） | 31dp | #ECECEC/#4F4F4F | — | 0 | 满宽 band | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSectionBandV3 |

## 03 发现（DISCOVER）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-03-01 | 03 | 动态（彩色同心圆环/光圈） | 24,167→59,201px（14.4,100.2→35.4,120.6dp） | 18dp | 多色：红#FA5151 橙#F5A623 黄#F7D046 绿#5BBE6C 蓝#3C76E6 紫#8A6ED6 | 1.6dp 弧段 | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxBrandIcons.WxDiscoverMomentsIcon（多层 Canvas） |
| IC-03-02 | 03 | 短视频（橙色双环/蝶形） | 24,265→59,296px（14.4,159.0→35.4,177.6dp） | 18dp | #E8A33D（实测 #DDA141） | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Discover.ShortVideo |
| IC-03-03 | 03 | 直播（红圈+中心圆点） | 24,347→59,382px（14.4,208.2→35.4,229.2dp） | 18dp | #FA5151 | 1.8dp | 12dp(圆) | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Discover.Live |
| IC-03-04 | 03 | 扫一扫（蓝框+四角标） | 25,445→58,478px（15.0,267.0→34.8,286.8dp） | 18dp | #3C76E6 | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Discover.Scan |
| IC-03-05 | 03 | 听一听（红色音符） | 31,529→55,562px（18.6,317.4→33.0,337.2dp） | 18dp | #FA5151 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Discover.Listen |
| IC-03-06 | 03 | 推荐（黄色六边形花） | 25,624→58,658px（15.0,374.4→34.8,394.8dp） | 18dp | #E8B53C | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Discover.Recommend |
| IC-03-07 | 03 | 搜索（红色放射星芒） | 28,716→60,752px（16.8,429.6→36.0,451.2dp） | 18dp | #FA5151 | 2.0dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Discover.Search |
| IC-03-08 | 03 | 附近的人（蓝色双人） | 26,805→56,841px（15.6,483.0→33.6,504.6dp） | 18dp | #3C76E6 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Discover.Nearby |
| IC-03-09 | 03 | 游戏（多彩菱形方块） | 24,902→59,937px（14.4,541.2→35.4,562.2dp） | 18dp | 多色：蓝#3C76E6 绿#5BBE6C 橙#F5A623 红#FA5151 | 1.6dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxBrandIcons.WxDiscoverGameIcon（多层 Canvas） |
| IC-03-10 | 03 | 小程序（紫色 S 弧+圆） | 24,999→59,1033px（14.4,599.4→35.4,619.8dp） | 18dp | #7A5AF0（实测 #6563A4） | 1.7dp | 12dp(圆) | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Discover.MiniProgram |
| IC-03-18 | 03 | 短视频行右侧两条占位灰条 | 312,258→512,296px（187.2,154.8→307.2,177.6dp） | 110×7dp/条，间距6dp | #CED4DA | 0 | 3.5dp | 圆角横条 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxPlaceholder（基础层） |
| IC-03-11 | 03 | 右箭头 chevron（全局通用） | 556,172→576,196px（333.6,103.2→345.6,117.6dp） | 16dp | #C9C9C9 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Common.ChevronRight |
| IC-03-12 | 03 | 顶栏搜索放大镜 | 483,99→515,131px（289.8,59.4→309.0,78.6dp） | 24dp | #191919 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Search |
| IC-03-13 | 03 | 顶栏加号圆圈 | 539,99→575,133px（323.4,59.4→345.0,79.8dp） | 24dp | #191919 | 1.8dp | 12dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.PlusCircle |
| IC-03-14 | 03 | Tab 品牌双气泡 | 54,1226→134,1270px（32.4,735.6→80.4,762.0dp） | 46×24dp | 品牌色 | — | 气泡圆角 | Canvas | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxBrandIcons.WxTabChatIcon |
| IC-03-15 | 03 | Tab 通讯录未选中 | 202,1229→247,1268px（121.2,737.4→148.2,760.8dp） | 24dp | #191919 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.Contacts |
| IC-03-16 | 03 | Tab 发现选中（绿圆+白指针） | 353,1227→395,1270px（211.8,736.2→237.0,762.0dp） | 24dp(绿圆 26dp) | #5BBE6C 底/#FFFFFF 指针 | 0 | 13dp(圆) | 绿色圆底 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxButtons.WxTabBarItem(selected) + WxIcons.Tab.DiscoverActive |
| IC-03-17 | 03 | Tab 我未选中 | 504,1229→544,1268px（302.4,737.4→326.4,760.8dp） | 24dp | #191919 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.Me |
| BT-03-01 | 03 | 「动态」行点击区 | 0,150→600,222px（0.0,90.0→360.0,133.2dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell（基础层） |
| BT-03-02 | 03 | 「短视频」行（含右侧两条灰占位条） | 0,244→600,316px（0.0,146.4→360.0,189.6dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-03-03 | 03 | 「直播」行 | 0,330→600,402px（0.0,198.0→360.0,241.2dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-03-04 | 03 | 「扫一扫」行 | 0,428→600,500px（0.0,256.8→360.0,300.0dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-03-05 | 03 | 「听一听」行 | 0,512→600,584px（0.0,307.2→360.0,350.4dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-03-06 | 03 | 「推荐」行 | 0,608→600,680px（0.0,364.8→360.0,408.0dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-03-07 | 03 | 「搜索」行 | 0,700→600,772px（0.0,420.0→360.0,463.2dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-03-08 | 03 | 「附近的人」行 | 0,790→600,862px（0.0,474.0→360.0,517.2dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-03-09 | 03 | 「游戏」行 | 0,886→600,958px（0.0,531.6→360.0,574.8dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-03-10 | 03 | 「小程序」行 | 0,982→600,1054px（0.0,589.2→360.0,632.4dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-03-11 | 03 | 顶栏搜索热区 | 478,86→522,134px（286.8,51.6→313.2,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-03-12 | 03 | 顶栏加号热区 | 534,86→578,134px（320.4,51.6→346.8,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-03-13 | 03 | Tab「WxLike」项 | 40,1212→140,1300px（24.0,727.2→84.0,780.0dp） | 90×45dp | 品牌色 | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-03-14 | 03 | Tab「通讯录」项 | 180,1212→270,1300px（108.0,727.2→162.0,780.0dp） | 90×45dp | #191919 | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-03-15 | 03 | Tab「发现」项（选中） | 330,1212→420,1300px（198.0,727.2→252.0,780.0dp） | 90×45dp | #5BBE6C | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-03-16 | 03 | Tab「我」项 | 480,1212→570,1300px（288.0,727.2→342.0,780.0dp） | 90×45dp | #191919 | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |

## 04 我（ME）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-04-01 | 04 | 服务（绿圆+绿勾） | 24,372→60,408px（14.4,223.2→36.0,244.8dp） | 24dp | #5BBE6C | 1.8dp | 12dp(圆) | 无容器（圆勾线） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Me.Service |
| IC-04-02 | 04 | 收藏（彩色立方） | 25,470→58,506px（15.0,282.0→34.8,303.6dp） | 24dp | 红#FA5151 蓝#3C76E6 黄#F5C542 | 1.6dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxBrandIcons.WxMeFavoritesCube（多层 Canvas） |
| IC-04-03 | 04 | 动态（蓝框山；稿面「朋友圈」） | 24,557→59,586px（14.4,334.2→35.4,351.6dp） | 24dp | #3C76E6 | 1.7dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Me.Moments |
| IC-04-04 | 04 | 作品（蓝色叠层） | 25,637→58,673px（15.0,382.2→34.8,403.8dp） | 24dp | #3C76E6（实测 #5EACEC） | 1.7dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Me.Works |
| IC-04-05 | 04 | 小店与卡包（红色袋/篷） | 25,723→59,756px（15.0,433.8→35.4,453.6dp） | 24dp | #FA5151 | 1.7dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Me.ShopBag |
| IC-04-06 | 04 | 表情（黄色笑脸） | 24,806→59,841px（14.4,483.6→35.4,504.6dp） | 24dp | #F2C230 | 1.7dp | 12dp(圆) | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Me.Emoji |
| IC-04-07 | 04 | 设置（灰齿轮） | 24,903→59,938px（14.4,541.8→35.4,562.8dp） | 24dp | #7D7D7D（稿面偏蓝灰 #528DCF） | 1.7dp | 3dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Me.Settings |
| IC-04-08 | 04 | 右上角二维码（四格） | 548,140→576,168px（328.8,84.0→345.6,100.8dp） | 16dp | #4A5568 | 1.6dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Me.QrCode |
| IC-04-09 | 04 | 状态胶囊「＋ 状态」 | 150,262→258,296px（90.0,157.2→154.8,177.6dp） | 高 21dp/宽约53dp/圆角10.5dp | 描边 #DCDCDC；字 #191919 | 1px #DCDCDC | 14dp | 透明描边胶囊 | 正常：白底 1px #DCDCDC；按压 #E9E9E9；禁用 40% | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxPillButton(text="＋ 状态") |
| IC-04-10 | 04 | 圆形状态按钮「○」 | 270,262→304,296px（162.0,157.2→182.4,177.6dp） | 22dp | 描边 #DCDCDC；图标 #7D7D7D | 1px #DCDCDC | 14dp(圆) | 透明描边圆钮 | 按压 #E9E9E9；禁用 40% | 【二轮精修】圆钮内部为右上开口粗 C 形弧（约270°、1.9dp 圆头，tint #7D7D7D），由 WxIcons.Me.StatusArc 提供；外圆描边 #DCDCDC 属 WxPillButton(round=true) 边框。正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxPillButton(round=true) + WxIcons.Me.StatusArc（圆钮内 C 弧） |
| IC-04-11 | 04 | 头像行右 chevron | 556,214→576,238px（333.6,128.4→345.6,142.8dp） | 16dp | #C9C9C9 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Common.ChevronRight |
| IC-04-12 | 04 | 个人头像占位灰块 | 36,145→144,253px（21.6,87.0→86.4,151.8dp） | 57dp | #CED4DA | 0 | 8dp | 圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxPlaceholder（基础层） |
| IC-04-13 | 04 | Tab 品牌双气泡 | 54,1226→134,1270px（32.4,735.6→80.4,762.0dp） | 46×24dp | 品牌色 | — | 气泡圆角 | Canvas | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxBrandIcons.WxTabChatIcon |
| IC-04-14 | 04 | Tab 通讯录未选中 | 202,1229→247,1268px（121.2,737.4→148.2,760.8dp） | 24dp | #191919 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.Contacts |
| IC-04-15 | 04 | Tab 发现未选中 | 353,1229→395,1268px（211.8,737.4→237.0,760.8dp） | 24dp | #191919 | 1.7dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.Discover |
| IC-04-16 | 04 | Tab 我选中（绿色实心人） | 503,1228→545,1269px（301.8,736.8→327.0,761.4dp） | 24dp | #5BBE6C | 0(填充) | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Tab.MeActive |
| BT-04-01 | 04 | 二维码点击热区 | 540,132→584,176px（324.0,79.2→350.4,105.6dp） | 36dp/24dp | #4A5568 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-04-02 | 04 | 「＋状态」胶囊按钮 | 146,258→262,300px（87.6,154.8→157.2,180.0dp） | 高 28dp | #DCDCDC 描边 | 1px | 14dp | 描边胶囊 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxPillButton |
| BT-04-03 | 04 | 圆形「○」状态按钮 | 266,258→308,300px（159.6,154.8→184.8,180.0dp） | 28dp | #DCDCDC 描边 | 1px | 14dp | 描边圆钮 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxPillButton(round) |
| BT-04-04 | 04 | 「服务」行 | 0,356→600,424px（0.0,213.6→360.0,254.4dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-04-05 | 04 | 「收藏」行 | 0,452→600,520px（0.0,271.2→360.0,312.0dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-04-06 | 04 | 「动态」行 | 0,540→600,608px（0.0,324.0→360.0,364.8dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-04-07 | 04 | 「作品」行 | 0,622→600,690px（0.0,373.2→360.0,414.0dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-04-08 | 04 | 「小店与卡包」行 | 0,708→600,776px（0.0,424.8→360.0,465.6dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-04-09 | 04 | 「表情」行 | 0,792→600,860px（0.0,475.2→360.0,516.0dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-04-10 | 04 | 「设置」行 | 0,888→600,956px（0.0,532.8→360.0,573.6dp） | 49dp | #FFFFFF | — | 0 | 白色行 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-04-11 | 04 | Tab「WxLike」项 | 40,1212→140,1300px（24.0,727.2→84.0,780.0dp） | 90×45dp | 品牌色 | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-04-12 | 04 | Tab「通讯录」项 | 180,1212→270,1300px（108.0,727.2→162.0,780.0dp） | 90×45dp | #191919 | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-04-13 | 04 | Tab「发现」项 | 330,1212→420,1300px（198.0,727.2→252.0,780.0dp） | 90×45dp | #191919 | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |
| BT-04-14 | 04 | Tab「我」项（选中） | 480,1212→570,1300px（288.0,727.2→342.0,780.0dp） | 90×45dp | #5BBE6C | — | 0 | Tab 栏项 | 正常：未选中 ink 描边图标+10sp ink 文案；选中：green 实心/绿字（品牌 Tab 恒为双气泡）；按压：#E9E9E9；禁用：40% 透明度 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTabBarItem |

## 05 服务（WALLET）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-05-01 | 05 | 收付款（白色扫码框） | 140,232→200,288px（84.0,139.2→120.0,172.8dp） | 28dp | #FFFFFF | 2.0dp | 2dp | 无容器（绿卡上） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.ScanFrame |
| IC-05-02 | 05 | 钱包（白色钱包） | 392,232→452,288px（235.2,139.2→271.2,172.8dp） | 28dp | #FFFFFF | 1.9dp | 3dp | 无容器（绿卡上） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Wallet |
| IC-05-03 | 05 | 信用卡还款（绿卡+箭头） | 66,506→110,541px（39.6,303.6→66.0,324.6dp） | 28dp | #3FA866 | 1.8dp | 2dp | 无容器 | 【二轮精修·像素轮廓 EvenOdd】cv2 追踪稿面绿色掩码：卡片描边矩形（右下开口）+内部粗横条+右下角实心右向三角箭头，纯填充路径，tint=#3FA866；矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.CreditCard |
| IC-05-04 | 05 | 理财通（蓝水滴+白菱） | 208,503→251,546px（124.8,301.8→150.6,327.6dp） | 28dp | #3FA9F5 | 1.8dp | 14dp(圆) | 无容器 | 【二轮精修·像素轮廓 EvenOdd】实心蓝漩涡/逗号（右侧厚月牙、左侧细弧），中央白色水滴负形+蓝色小菱形，tint=#3FA9F5；矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Finance |
| IC-05-05 | 05 | 保险服务（橙盾/人） | 350,500→390,546px（210.0,300.0→234.0,327.6dp） | 28dp | #E3A337 | 1.8dp | 3dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Insurance |
| IC-05-06 | 05 | 手机充值（蓝手机+¥） | 73,741→104,786px（43.8,444.6→62.4,471.6dp） | 28dp | #306FE1 | 1.7dp | 3dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.PhoneRecharge |
| IC-05-07 | 05 | 生活缴费（绿圆勾） | 209,741→249,786px（125.4,444.6→149.4,471.6dp） | 28dp | #4EB26C | 1.8dp | 14dp(圆) | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Utility |
| IC-05-08 | 05 | 积分充值（蓝云；稿面 Q币充值） | 349,741→390,785px（209.4,444.6→234.0,471.0dp） | 28dp | #4BA6F7 | 1.8dp | 14dp(云) | 无容器 | 【二轮精修·像素轮廓 EvenOdd】云朵描边（圆顶、两侧鼓包、底部双瓣中央上凹、侧下小内勾），tint=#4BA6F7；矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Points |
| IC-05-09 | 05 | 城市服务（绿楼宇+弧） | 489,742→532,785px（293.4,445.2→319.2,471.0dp） | 28dp | #4AB066 | 1.7dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.City |
| IC-05-10 | 05 | 公益（红花；稿面腾讯公益） | 68,881→109,922px（40.8,528.6→65.4,553.2dp） | 28dp | #EC554E | 1.6dp | 14dp(花) | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Charity |
| IC-05-11 | 05 | 医疗健康（橙急救箱+） | 208,883→250,921px（124.8,529.8→150.0,552.6dp） | 28dp | #E89A2E | 1.8dp | 3dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Medical |
| IC-05-12 | 05 | 出行服务（蓝圆纸飞机） | 67,1124→111,1168px（40.2,674.4→66.6,700.8dp） | 28dp | #3B86E1 | 1.8dp | 14dp(圆) | 无容器 | 【二轮精修·像素轮廓 EvenOdd】右上/右侧带缺口的断环 + 实心纸飞机（机内白色折痕负形），tint=#3B86E1；矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Travel |
| IC-05-13 | 05 | 火车票机票（绿高铁） | 205,1129→251,1164px（123.0,677.4→150.6,698.4dp） | 28dp | #4FC150 | 1.8dp | 2dp | 无容器 | 【二轮精修·像素轮廓 EvenOdd】横向绿色条带车身+右侧圆鼻+右上小机翼，条间留白，tint=#4FC150；矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Train |
| IC-05-14 | 05 | 酒店民宿（绿床+月） | 349,1122→392,1167px（209.4,673.2→235.2,700.2dp） | 28dp | #4CBC68 | 1.8dp | 3dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Wallet.Hotel |
| IC-05-15 | 05 | 通用勾选 Check（生活缴费圆勾同形） | 222,752→238,772px（133.2,451.2→142.8,463.2dp） | 16dp | #5BBE6C | 2.2dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Common.Check |
| IC-05-16 | 05 | 顶栏返回箭头 | 20,96→48,124px（12.0,57.6→28.8,74.4dp） | 24dp | #191919 | 2.0dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Back |
| IC-05-17 | 05 | 顶栏更多「•••」 | 548,100→576,124px（328.8,60.0→345.6,74.4dp） | 24dp | #191919 | 2.2dp 圆点 | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.More |
| IC-05-18 | 05 | 购物消费-购物袋（稿面折叠区外，待补图） | 稿面未展示（滚动折叠区外，待设计补图） | 约28dp(网格) | #FF6B35(建议色，待设计确认) | 1.7dp | 0 | 彩色线性网格图标（参考图未展示） | 【二轮复核】05-服务.png 底部「购物消费」仅标题+一条灰色圆角骨架横条（约 x200–430,y1310–1328），无三图标像素；现保留最小语义矢量，无法 1:1，待完整长截图/设计稿。正常：彩色线性图标 tint；按压：#E9E9E9 格底；禁用 40% 透明 | 按压 #E9E9E9；禁用 40% | WxIcons.Wallet.ShoppingBag |
| IC-05-19 | 05 | 购物消费-优惠券（稿面折叠区外，待补图） | 稿面未展示（滚动折叠区外，待设计补图） | 约28dp(网格) | #FA5151(建议色，待设计确认) | 1.7dp | 0 | 彩色线性网格图标（参考图未展示） | 【二轮复核】05-服务.png 底部「购物消费」仅标题+一条灰色圆角骨架横条（约 x200–430,y1310–1328），无三图标像素；现保留最小语义矢量，无法 1:1，待完整长截图/设计稿。正常：彩色线性图标 tint；按压：#E9E9E9 格底；禁用 40% 透明 | 按压 #E9E9E9；禁用 40% | WxIcons.Wallet.Coupon |
| IC-05-20 | 05 | 购物消费-礼品（稿面折叠区外，待补图） | 稿面未展示（滚动折叠区外，待设计补图） | 约28dp(网格) | #3C76E6(建议色，待设计确认) | 1.7dp | 0 | 彩色线性网格图标（参考图未展示） | 【二轮复核】05-服务.png 底部「购物消费」仅标题+一条灰色圆角骨架横条（约 x200–430,y1310–1328），无三图标像素；现保留最小语义矢量，无法 1:1，待完整长截图/设计稿。正常：彩色线性图标 tint；按压：#E9E9E9 格底；禁用 40% 透明 | 按压 #E9E9E9；禁用 40% | WxIcons.Wallet.Gift |
| BT-05-01 | 05 | 绿卡「收付款」格 | 24,200→292,380px（14.4,120.0→175.2,228.0dp） | 约 134×128dp | #FFFFFF 图标/文字 | — | 8dp | 绿卡内两列 | 按压 12% 黑罩；禁用 40% | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell |
| BT-05-02 | 05 | 绿卡「钱包」格（含 ¥***） | 308,200→576,380px（184.8,120.0→345.6,228.0dp） | 约 134×128dp | #FFFFFF | — | 8dp | 绿卡内两列 | 按压 12% 黑罩 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell |
| BT-05-03 | 05 | 金融理财-信用卡还款格 | 24,470→140,575px（14.4,282.0→84.0,345.0dp） | 28dp 图标+13sp | #FFFFFF 卡 | — | 8dp | 白卡三列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-04 | 05 | 金融理财-理财通格 | 180,470→296,575px（108.0,282.0→177.6,345.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡三列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-05 | 05 | 金融理财-保险服务格 | 336,470→452,575px（201.6,282.0→271.2,345.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡三列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-06 | 05 | 生活服务-手机充值格 | 24,710→140,815px（14.4,426.0→84.0,489.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡四列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-07 | 05 | 生活服务-生活缴费格 | 170,710→286,815px（102.0,426.0→171.6,489.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡四列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-08 | 05 | 生活服务-积分充值格 | 316,710→432,815px（189.6,426.0→259.2,489.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡四列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-09 | 05 | 生活服务-城市服务格 | 462,710→578,815px（277.2,426.0→346.8,489.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡四列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-10 | 05 | 生活服务-公益格 | 24,850→140,955px（14.4,510.0→84.0,573.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡四列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-11 | 05 | 生活服务-医疗健康格 | 170,850→286,955px（102.0,510.0→171.6,573.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡四列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-12 | 05 | 交通出行-出行服务格 | 24,1090→140,1195px（14.4,654.0→84.0,717.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡三列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-13 | 05 | 交通出行-火车票机票格 | 180,1090→296,1195px（108.0,654.0→177.6,717.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡三列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-14 | 05 | 交通出行-酒店民宿格 | 336,1090→452,1195px（201.6,654.0→271.2,717.0dp） | 28dp | #FFFFFF | — | 8dp | 白卡三列 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-05-15 | 05 | 顶栏返回热区 | 12,86→56,134px（7.2,51.6→33.6,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-05-16 | 05 | 顶栏更多热区 | 540,86→584,134px（324.0,51.6→350.4,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-05-17 | 05 | 服务页绿卡容器 | 13,182→587,395px（7.8,109.2→352.2,237.0dp） | 344×128dp | #56AC6F | — | 8dp | 绿色圆角卡 | 非按钮；内部两格可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCard(radius=8dp) 绿底 |

## 06 收藏（FAVORITES）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-06-01 | 06 | 顶栏返回箭头 | 20,96→48,124px（12.0,57.6→28.8,74.4dp） | 24dp | #191919 | 2.0dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Back |
| IC-06-02 | 06 | 顶栏加号圆圈 | 539,99→575,133px（323.4,59.4→345.0,79.8dp） | 24dp | #191919 | 1.8dp | 12dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.PlusCircle |
| IC-06-03 | 06 | 搜索框放大镜 | 250,168→272,190px（150.0,100.8→163.2,114.0dp） | 20dp | #B2B2B2 | 1.8dp | 0 | 无容器（白搜索框内） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Search |
| IC-06-04 | 06 | 筛选行下拉箭头 | 556,238→576,258px（333.6,142.8→345.6,154.8dp） | 16dp | #7D7D7D | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.ChevronDown |
| IC-06-05 | 06 | 筛选选中态「最近使用」 | 28,240→110,262px（16.8,144.0→66.0,157.2dp） | 15sp SemiBold | #4F5B78（实测 #5E687E） | — | 0 | 横向筛选页签 | 选中加粗深色；未选 #7D7D7D；按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxFilterTabV3(selected=true) |
| IC-06-06 | 06 | 收藏卡右侧缩略图灰块 | 462,318→588,430px（277.2,190.8→352.8,258.0dp） | 66dp | #CED4DA | 0 | 6dp | 圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxPlaceholder（基础层） |
| IC-06-07 | 06 | 收藏卡标题占位灰条 | 36,326→208,340px（21.6,195.6→124.8,204.0dp） | 高 7dp | #CED4DA | 0 | 3.5dp | 圆角横条 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxPlaceholder（基础层） |
| BT-06-01 | 06 | 顶栏返回热区 | 12,86→56,134px（7.2,51.6→33.6,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-06-02 | 06 | 顶栏加号热区 | 534,86→578,134px（320.4,51.6→346.8,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-06-03 | 06 | 收藏搜索框（38dp） | 12,150→588,205px（7.2,90.0→352.8,123.0dp） | 高 38dp | #FFFFFF 底/#B2B2B2 图标 | — | 8dp | 白色圆角搜索框 | 按压 #E9E9E9 内罩；禁用 40% | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSearchFieldV3(height=38dp) |
| BT-06-04 | 06 | 筛选页签横向滚动行 | 12,228→588,272px（7.2,136.8→352.8,163.2dp） | 高约 40dp | 选中 #4F5B78/未选 #7D7D7D | — | 0 | 横向页签行 | 选中加粗；按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxFilterTabV3 行 |
| BT-06-05 | 06 | 收藏卡片 1（单行标题+图） | 12,296→588,492px（7.2,177.6→352.8,295.2dp） | 卡高约 110dp | #FFFFFF | — | 8dp | 白色圆角卡 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCard(radius=8dp) |
| BT-06-06 | 06 | 收藏卡片 2 | 12,500→588,696px（7.2,300.0→352.8,417.6dp） | 约 110dp | #FFFFFF | — | 8dp | 白色圆角卡 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCard |
| BT-06-07 | 06 | 收藏卡片 3（两行标题+图） | 12,704→588,900px（7.2,422.4→352.8,540.0dp） | 约 110dp | #FFFFFF | — | 8dp | 白色圆角卡 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCard |
| BT-06-08 | 06 | 收藏卡片 4（文件变体） | 12,908→588,1104px（7.2,544.8→352.8,662.4dp） | 约 110dp | #FFFFFF | — | 8dp | 白色圆角卡 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCard |
| BT-06-09 | 06 | 收藏卡片 5 | 12,1112→588,1300px（7.2,667.2→352.8,780.0dp） | 约 110dp | #FFFFFF | — | 8dp | 白色圆角卡 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCard |

## 07 动态主页（MOMENTS_HOME）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-07-01 | 07 | 封面返回箭头（白色） | 20,96→48,124px（12.0,57.6→28.8,74.4dp） | 24dp | #FFFFFF | 2.0dp | 0 | 无容器（悬浮于封面） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Back(tint=white) |
| IC-07-02 | 07 | 封面右上聊天气泡按钮 | 548,92→578,118px（328.8,55.2→346.8,70.8dp） | 24dp | #FFFFFF | 1.8dp | 4dp | 白色气泡（悬浮） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Moments.ChatBubble（描边，06/阅读页）；WxIcons.Moments.BubbleSolid（07 封面实心白泡，新增） |
| IC-07-03 | 07 | 发表相机图标 | 172,762→212,792px（103.2,457.2→127.2,475.2dp） | 24dp | #6B7AA8（稿面蓝灰） | 1.8dp | 2dp | 无容器（浅灰块内） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Moments.Camera（实心版，键名/签名不变） |
| IC-07-04 | 07 | 私密发表锁图标 | 316,764→346,792px（189.6,458.4→207.6,475.2dp） | 24dp | #6B7AA8 | 1.8dp | 2dp | 无容器（浅灰块内） | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Moments.Lock（实心版，键名/签名不变） |
| IC-07-05 | 07 | 封面抽象占位（不使用第三方插画） | 0,0→600,542px（0.0,0.0→360.0,325.2dp） | 250dp(实测 325dp) | #CED4DA 渐变感灰底 | 0 | 0 | 全宽封面 | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxPlaceholder（基础层）/本地抽象 |
| IC-07-06 | 07 | 时间线缩略图灰块 | 104,1228→232,1336px（62.4,736.8→139.2,801.6dp） | 66dp | #CED4DA | 0 | 6dp | 圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxPlaceholder |
| BT-07-01 | 07 | 封面返回热区（白） | 12,86→56,134px（7.2,51.6→33.6,80.4dp） | 36dp/24dp | #FFFFFF | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton(tint=white) |
| BT-07-02 | 07 | 聊天气泡按钮热区 | 536,84→584,132px（321.6,50.4→350.4,79.2dp） | 36dp/24dp | #FFFFFF | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-07-03 | 07 | 「发表」88dp 方形浅灰块 | 116,724→264,812px（69.6,434.4→158.4,487.2dp） | 88dp | #F7F7F7 底/#6B7AA8 图标 | — | 8dp | 浅灰圆角方块 | 按压 #E9E9E9；禁用 40% | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSquareActionTile(kind=Publish) |
| BT-07-04 | 07 | 「私密发表」88dp 方形块 | 258,724→406,812px（154.8,434.4→243.6,487.2dp） | 88dp | #F7F7F7 | — | 8dp | 浅灰圆角方块 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSquareActionTile(kind=Private) |
| BT-07-05 | 07 | 「前往设置」文字按钮 | 270,1018→330,1040px（162.0,610.8→198.0,624.0dp） | 12sp | #576B95 | — | 0 | 纯文字 | 按压 12% 黑罩 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTextLinkV3 |
| BT-07-06 | 07 | 封面区域（250dp 高） | 0,0→600,542px（0.0,0.0→360.0,325.2dp） | 250dp | #CED4DA | — | 0 | 全宽封面 | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxPlaceholder 容器 |

## 08 小店与卡包（SHOP_CARDS）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-08-01 | 08 | 订单（橙红剪贴板） | 38,268→74,310px（22.8,160.8→44.4,186.0dp） | 24dp | #E8603C | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Shop.Order |
| IC-08-02 | 08 | 购物车（橙车+角标 2） | 141,257→196,309px（84.6,154.2→117.6,185.4dp） | 24dp | #E8893C；角标 #FA5151 | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Shop.Cart + WxUnreadBadge |
| IC-08-03 | 08 | 卡包（蓝绿叠卡） | 251,271→293,308px（150.6,162.6→175.8,184.8dp） | 24dp | #3C76E6/#3FA866 | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Shop.CardPack（矢量内显式 #3C76E6/#3FA866 双色）；WxWalletActionCell 对该键自动改渲染 WxBrandIcons.WxShopCardPackIcon（Canvas 硬编码、tint 免疫） |
| IC-08-04 | 08 | 限时秒杀（红闪电） | 365,262→400,300px（219.0,157.2→240.0,180.0dp） | 24dp | #E8542F | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Shop.FlashSale |
| IC-08-05 | 08 | 「1元抢」红色小气泡 | 388,255→432,280px（232.8,153.0→259.2,168.0dp） | 约 26×14dp | #FA5151 底/#FFFFFF 字 | 0 | 7dp | 红色小胶囊 | 非按钮（随秒杀格可点） | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxBrandIcons.WxFlashBubble |
| IC-08-06 | 08 | 满减专区（橙日历/标签） | 448,272→486,306px（268.8,163.2→291.6,183.6dp） | 24dp | #E8893C | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Shop.Discount |
| IC-08-07 | 08 | 签到（橙色图标，露出半项） | 573,277→592,306px（343.8,166.2→355.2,183.6dp） | 24dp | #E8893C | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Shop.SignIn |
| IC-08-08 | 08 | 顶栏返回 | 20,96→48,124px（12.0,57.6→28.8,74.4dp） | 24dp | #191919 | 2.0dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Back |
| IC-08-09 | 08 | 顶栏铃铛 | 470,98→498,126px（282.0,58.8→298.8,75.6dp） | 24dp | #191919 | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Bell |
| IC-08-10 | 08 | 顶栏更多「•••」 | 548,100→576,124px（328.8,60.0→345.6,74.4dp） | 24dp | #191919 | 2.2dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.More |
| IC-08-11 | 08 | 搜索框左放大镜 | 120,182→142,204px（72.0,109.2→85.2,122.4dp） | 20dp | #B2B2B2 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Search |
| IC-08-12 | 08 | 搜索框右相机 | 536,180→562,206px（321.6,108.0→337.2,123.6dp） | 22dp | #B2B2B2 | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Camera |
| IC-08-13 | 08 | 平台保障盾牌勾 | 36,928→60,954px（21.6,556.8→36.0,572.4dp） | 18dp | #C9A24B | 1.7dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Shop.Shield |
| IC-08-14 | 08 | 推荐双爱心 | 416,599→479,650px（249.6,359.4→287.4,390.0dp） | 32dp | #E8542F | 1.6dp | 4dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Shop.Heart（双心：大实心+小描边叠压，期望 tint #E8542F） |
| IC-08-15 | 08 | 提示条关闭 ✕ | 540,486→560,506px（324.0,291.6→336.0,303.6dp） | 16dp | #B2B2B2 | 2.0dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Close |
| IC-08-16 | 08 | 提示条左侧票券图标 | 32,486→66,515px（19.2,291.6→39.6,309.0dp） | 22dp | #E8542F | 1.8dp | 2dp | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Shop.BannerTicket |
| IC-08-17 | 08 | 频道选中黑色短下划线（3dp） | 28,424→86,429px（16.8,254.4→51.6,257.4dp） | 宽约 34dp/高 3dp | #191919 | 3dp | 1.5dp | 下划线 | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSegmentTab(underline) |
| BT-08-01 | 08 | 顶栏返回热区 | 12,86→56,134px（7.2,51.6→33.6,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-08-02 | 08 | 铃铛热区 | 462,86→506,134px（277.2,51.6→303.6,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-08-03 | 08 | 更多热区 | 540,86→584,134px（324.0,51.6→350.4,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-08-04 | 08 | 小店搜索框（34dp，右相机） | 12,160→588,215px（7.2,96.0→352.8,129.0dp） | 高 34dp | #F2F2F2 底/#B2B2B2 | — | 8dp | 浅灰圆角搜索框 | 按压 #E9E9E9；禁用 40% | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSearchFieldV3(height=34dp,trailing=Camera) |
| BT-08-05 | 08 | 图标行-订单格 | 20,246→110,330px（12.0,147.6→66.0,198.0dp） | 24dp 图标+12sp | #FFFFFF | — | 8dp | 横向图标格 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-08-06 | 08 | 图标行-购物车格（角标2） | 120,246→210,330px（72.0,147.6→126.0,198.0dp） | 24dp | #FFFFFF | — | 8dp | 横向图标格 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-08-07 | 08 | 图标行-卡包格 | 230,246→320,330px（138.0,147.6→192.0,198.0dp） | 24dp | #FFFFFF | — | 8dp | 横向图标格 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-08-08 | 08 | 图标行-限时秒杀格（含1元抢） | 340,246→450,330px（204.0,147.6→270.0,198.0dp） | 24dp | #FFFFFF | — | 8dp | 横向图标格 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-08-09 | 08 | 图标行-满减专区格 | 440,246→540,330px（264.0,147.6→324.0,198.0dp） | 24dp | #FFFFFF | — | 8dp | 横向图标格 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-08-10 | 08 | 图标行-签到格（半项露出） | 550,246→600,330px（330.0,147.6→360.0,198.0dp） | 24dp | #FFFFFF | — | 8dp | 横向图标格 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxWalletActionCell(grid) |
| BT-08-11 | 08 | 频道页签横向滚动行 | 12,388→588,436px（7.2,232.8→352.8,261.6dp） | 高约 40dp | 选中 #191919/未选 #7D7D7D | — | 0 | 横向页签 | 选中 17sp SemiBold+3dp 黑下划线；按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSegmentTab(频道) |
| BT-08-12 | 08 | 平台提示条（warmBg+关闭） | 12,472→588,528px（7.2,283.2→352.8,316.8dp） | 高约 36dp | #FCF1ED 底/#E8542F 字 | — | 8dp | 暖底圆角条 | 关闭 ✕ 热区 36dp；按压 12% 黑罩 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxShopBannerV3(onClose) |
| BT-08-13 | 08 | 「开启」灰色按钮 | 350,812→560,862px（210.0,487.2→336.0,517.2dp） | 高 44dp | #F2F2F2 底/#191919 字 | — | 8dp | 浅灰圆角按钮 | 按压 #E5E5E5；禁用 40% | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxShopOpenButtonV3 |
| BT-08-14 | 08 | 双列瀑布流商品卡 | 16,560→296,1300px（9.6,336.0→177.6,780.0dp） | 宽约 168dp | #FFFFFF | — | 8dp | 白色圆角卡 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCard(radius=8dp) 瀑布流 |
| IC-08-18 | 08 | 商品图灰块（1:1，圆角 8） | 24,590→288,830px（14.4,354.0→172.8,498.0dp） | 约 160dp 见方 | #CED4DA(参考图为实拍商品图) | 0 | 8dp | 圆角方块 | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxPlaceholder（基础层） |

## 09 精选表情（STICKERS）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-09-01 | 09 | 顶栏返回 | 20,96→48,124px（12.0,57.6→28.8,74.4dp） | 24dp | #191919 | 2.0dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Back |
| IC-09-02 | 09 | 顶栏更多「•••」 | 548,100→576,124px（328.8,60.0→345.6,74.4dp） | 24dp | #191919 | 2.2dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.More |
| IC-09-03 | 09 | 搜索框放大镜 | 250,168→272,190px（150.0,100.8→163.2,114.0dp） | 20dp | #B2B2B2 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Search |
| IC-09-04 | 09 | 「精选表情」页签 3dp 黑下划线 | 163,131→292,137px（97.8,78.6→175.2,82.2dp） | 宽约 78dp/高 3dp | #191919 | 3dp | 1.5dp | 下划线 | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSegmentTab(underline) |
| IC-09-05 | 09 | 表情列表缩略图灰块 | 40,588→122,670px（24.0,352.8→73.2,402.0dp） | 56dp | #CED4DA | 0 | 6dp | 圆角方块 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxPlaceholder |
| IC-09-06 | 09 | 轮播卡占位（灰块+渐变感色块） | 12,215→520,485px（7.2,129.0→312.0,291.0dp） | 340×160dp | #CED4DA(参考图为表情插画) | 0 | 8dp | 大圆角卡 | 非按钮（不复制第三方表情图） | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxPlaceholder（基础层） |
| BT-09-01 | 09 | 顶栏返回热区 | 12,86→56,134px（7.2,51.6→33.6,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-09-02 | 09 | 顶栏更多热区 | 540,86→584,134px（324.0,51.6→350.4,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-09-03 | 09 | 精选表情搜索框（32dp） | 12,150→588,200px（7.2,90.0→352.8,120.0dp） | 高 32dp | #FFFFFF | — | 8dp | 白色圆角搜索框 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSearchFieldV3(height=32dp) |
| BT-09-04 | 09 | 双页签（精选表情/更多表情） | 120,86→480,140px（72.0,51.6→288.0,84.0dp） | 高 44dp | 选中 #191919/未选 #7D7D7D | — | 0 | 顶栏双页签 | 选中 17sp SemiBold+3dp 黑下划线；按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSegmentTab(twoTabs) |
| BT-09-05 | 09 | 「添加」按钮（#F2F2F2/6dp/13sp） | 470,612→556,648px（282.0,367.2→333.6,388.8dp） | 内边距 16×7dp | #F2F2F2 底/#191919 字 | — | 6dp | 浅灰小胶囊/圆角钮 | 按压 #E5E5E5；禁用 40% | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxAddButton |
| BT-09-06 | 09 | 表情列表行（72dp） | 16,560→584,690px（9.6,336.0→350.4,414.0dp） | 72dp | #FFFFFF | — | 0 | 白色行 | 按压 #E9E9E9；分割线自 88dp 起 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell（行高 72dp） |
| BT-09-07 | 09 | 横向轮播卡（340×160dp） | 12,215→520,485px（7.2,129.0→312.0,291.0dp） | 340×160dp | #FFFFFF 卡/占位 | — | 8dp | 大圆角卡 | 按压 12% 黑罩 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCard(radius=8dp) 轮播 |

## 10 贴图作品页（STICKER_WORK）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-10-01 | 10 | 顶栏返回（白色页面无标题） | 20,96→48,124px（12.0,57.6→28.8,74.4dp） | 24dp | #191919 | 2.0dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Back |
| BT-10-01 | 10 | 返回热区 | 12,86→56,134px（7.2,51.6→33.6,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-10-02 | 10 | 「添加第1个作品」绿色按钮 | 159,415→440,493px（95.4,249.0→264.0,295.8dp） | **168×42dp**（281×78px） | #5BBE6C 底/#FFFFFF 16sp | — | 8dp | 绿色圆角主按钮 | 按压 #4FAE60（12% 黑罩）；禁用 40% 透明 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxGreenButton |
| BT-10-03 | 10 | 「什么是贴图？」文字链接 | 360,300→452,322px（216.0,180.0→271.2,193.2dp） | 14sp | #576B95 | — | 0 | 纯文字链接 | 按压 12% 黑罩 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxTextLinkV3 |

## 11 设置（SETTINGS）

| ID | 页面 | 元素 | 设计稿位置(px→dp) | 尺寸(dp) | 颜色(hex) | 线宽/描边 | 圆角 | 容器形状 | 正常态 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-11-01 | 11 | 顶栏返回 | 20,96→48,124px（12.0,57.6→28.8,74.4dp） | 24dp | #191919 | 2.0dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Back |
| IC-11-02 | 11 | 搜索框放大镜 | 250,168→272,190px（150.0,100.8→163.2,114.0dp） | 20dp | #B2B2B2 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Nav.Search |
| IC-11-03 | 11 | 行右箭头 chevron | 556,322→576,346px（333.6,193.2→345.6,207.6dp） | 16dp | #C9C9C9 | 1.8dp | 0 | 无容器 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxIcons.Common.ChevronRight |
| IC-11-04 | 11 | 设置搜索框（32dp） | 24,150→576,200px（14.4,90.0→345.6,120.0dp） | 高 32dp | #FFFFFF | — | 8dp | 白色圆角搜索框 | 矢量图标：tint/色值见颜色列，调用处 .size(dp)；viewport 24×24，禁止 Material 默认图标 | 图标本身无独立按压态；由外层 WxNavIconButton / WxTabBarItem / WxWalletActionCell 提供 #E9E9E9 按压；禁用 40% 透明 | WxButtons.WxSearchFieldV3(height=32dp) |
| BT-11-01 | 11 | 顶栏返回热区 | 12,86→56,134px（7.2,51.6→33.6,80.4dp） | 36dp/24dp | #191919 | — | 18dp | 透明热区 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxNavIconButton |
| BT-11-02 | 11 | 设置搜索框 | 24,150→576,200px（14.4,90.0→345.6,120.0dp） | 高 32dp | #FFFFFF | — | 8dp | 白色圆角搜索框 | 正常：见底色/描边/字重；按压：#E9E9E9 覆盖（无 ripple 光圈）；禁用：整体 40% 透明度、不可点 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSearchFieldV3 |
| BT-11-03 | 11 | 分组带「账号」 | 0,232→600,268px（0.0,139.2→360.0,160.8dp） | 31dp | #ECECEC 底/#4F4F4F 字 | — | 0 | 满宽 band | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSectionBandV3 |
| BT-11-04 | 11 | 分组带「通用」 | 0,548→600,584px（0.0,328.8→360.0,350.4dp） | 31dp | #ECECEC/#4F4F4F | — | 0 | 满宽 band | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSectionBandV3 |
| BT-11-05 | 11 | 分组带「功能」 | 0,1010→600,1046px（0.0,606.0→360.0,627.6dp） | 31dp | #ECECEC/#4F4F4F | — | 0 | 满宽 band | 非按钮 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxButtons.WxSectionBandV3 |
| BT-11-06 | 11 | 「个人资料」行 | 0,272→600,354px（0.0,163.2→360.0,212.4dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell(cardAlt) |
| BT-11-07 | 11 | 「账号安全」行 | 0,356→600,438px（0.0,213.6→360.0,262.8dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-08 | 11 | 「个人信息与权限」行 | 0,440→600,522px（0.0,264.0→360.0,313.2dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-09 | 11 | 「通知」行 | 0,588→600,670px（0.0,352.8→360.0,402.0dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-10 | 11 | 「界面与显示」行 | 0,672→600,754px（0.0,403.2→360.0,452.4dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-11 | 11 | 「朋友权限」行 | 0,756→600,838px（0.0,453.6→360.0,502.8dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-12 | 11 | 「存储空间」行 | 0,840→600,922px（0.0,504.0→360.0,553.2dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-13 | 11 | 「更多」行 | 0,924→600,1006px（0.0,554.4→360.0,603.6dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-14 | 11 | 「聊天」行 | 0,1050→600,1132px（0.0,630.0→360.0,679.2dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-15 | 11 | 「音视频通话」行 | 0,1134→600,1216px（0.0,680.4→360.0,729.6dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-16 | 11 | 「聊天记录管理」行 | 0,1218→600,1300px（0.0,730.8→360.0,780.0dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell |
| BT-11-17 | 11 | 「关于与演示数据」行（新增末组） | 0,1302→600,1336px（0.0,781.2→360.0,801.6dp） | 49dp | #FCFCFC | — | 0 | 浅白卡行 | 按压 #E9E9E9 | 正常：按颜色列 tint（ImageVector 24vp 画布，调用处 .size(dp)）；按压：热区 12% 黑罩 / #E9E9E9；禁用：40% 透明度 | WxCell（点击开 WxSheet） |

## 通用组件（跨页复用，ID 落在首次出现页）

- 右箭头 chevron：`IC-03-11` → `WxIcons.Common.ChevronRight`（16dp / #C9C9C9 / 1.8dp）。
- 未读红点/计数角标：`IC-01-07`、`IC-01-08` → `WxBrandIcons.WxUnreadBadge`（红 #FA5151 底白字，计数圆/胶囊；红点纯圆）。
- 字母索引条：`IC-02-08` / `BT-02-10` → `WxBrandIcons.WxAlphaIndexRail`（↑ ☆ A-Z，可滚动联动回调）。
- 勾选：`IC-05-15` → `WxIcons.Common.Check`（2.2dp 圆头勾）。
- 分割线：`IC-01-13` → 基础层 `WxDivider`（1px #F0F0F0，inset 按页：01=63dp，02/11=16dp，其余 0）。
- 顶栏图标按钮统一：`WxButtons.WxNavIconButton`（36dp 热区 / 24dp 图标 / 按压 #E9E9E9）。
- 底部 Tab 统一：`WxButtons.WxTabBarItem`（图标 24dp + 10sp 文案；未选中 ink 描边，选中 green 实心/绿字；品牌 Tab 用 `WxBrandIcons.WxTabChatIcon`）。

## 页面组调用速查（Compose 实现名 → 清单 ID）

> 页面组按 `WxIcons.<分组>.<图标>` / `WxBrandIcons.<组件>` / `WxButtons.<组件>` 调用；同一实现名覆盖的 ID 如下。

- `WxIcons.Nav.More` — IC-01-01, IC-05-17, IC-08-10, IC-09-02
- `WxIcons.Nav.Search` — IC-01-02, IC-02-09, IC-03-12, IC-06-03, IC-08-11, IC-09-03, IC-11-02
- `WxIcons.Nav.PlusCircle` — IC-01-03, IC-02-10, IC-03-13, IC-06-02
- `WxPlaceholder` — IC-01-04, IC-02-15, IC-03-18, IC-04-12, IC-06-06, IC-06-07, IC-07-05, IC-07-06, IC-08-18, IC-09-05, IC-09-06
- `WxIcons.Contacts.Subscription` — IC-01-05, IC-02-05
- `WxIcons.Contacts.ServiceNotify` — IC-01-06, IC-02-06
- `WxBrandIcons.WxUnreadBadge` — IC-01-07, IC-01-08
- `WxBrandIcons.WxTabChatIcon` — IC-01-09, IC-02-11, IC-03-14, IC-04-13
- `WxIcons.Tab.Contacts` — IC-01-10, IC-03-15, IC-04-14
- `WxIcons.Tab.Discover` — IC-01-11, IC-02-13, IC-04-15
- `WxIcons.Tab.Me` — IC-01-12, IC-02-14, IC-03-17
- `WxDivider` — IC-01-13
- `WxButtons.WxNavIconButton` — BT-01-01, BT-01-02, BT-01-03, BT-02-01, BT-02-02, BT-03-11, BT-03-12, BT-04-01, BT-05-15, BT-05-16, BT-06-01, BT-06-02, BT-07-01, BT-07-02, BT-08-01, BT-08-02, BT-08-03, BT-09-01, BT-09-02, BT-10-01, BT-11-01
- `WxButtons.WxTabBarItem` — BT-01-04, BT-01-05, BT-01-06, BT-01-07, BT-02-11, BT-02-12, BT-02-13, BT-02-14, IC-03-16, BT-03-13, BT-03-14, BT-03-15, BT-03-16, BT-04-11, BT-04-12, BT-04-13, BT-04-14
- `WxCell` — BT-01-08, BT-03-01, BT-03-02, BT-03-03, BT-03-04, BT-03-05, BT-03-06, BT-03-07, BT-03-08, BT-03-09, BT-03-10, BT-04-04, BT-04-05, BT-04-06, BT-04-07, BT-04-08, BT-04-09, BT-04-10, BT-09-06, BT-11-06, BT-11-07, BT-11-08, BT-11-09, BT-11-10, BT-11-11, BT-11-12, BT-11-13, BT-11-14, BT-11-15, BT-11-16, BT-11-17
- `WxIcons.Contacts.NewFriend` — IC-02-01
- `WxIcons.Contacts.ChatOnlyFriend` — IC-02-02
- `WxIcons.Contacts.GroupChat` — IC-02-03
- `WxIcons.Contacts.Tag` — IC-02-04
- `WxIcons.Contacts.Enterprise` — IC-02-07
- `WxBrandIcons.WxAlphaIndexRail` — IC-02-08, BT-02-10
- `WxIcons.Tab.ContactsActive` — IC-02-12
- `WxCell + WxIconSquare` — BT-02-03, BT-02-04, BT-02-05, BT-02-06, BT-02-07, BT-02-08, BT-02-09
- `WxButtons.WxSectionBandV3` — BT-02-15, BT-02-16, BT-02-17, BT-11-03, BT-11-04, BT-11-05
- `WxBrandIcons.WxDiscoverMomentsIcon` — IC-03-01
- `WxIcons.Discover.ShortVideo` — IC-03-02
- `WxIcons.Discover.Live` — IC-03-03
- `WxIcons.Discover.Scan` — IC-03-04
- `WxIcons.Discover.Listen` — IC-03-05
- `WxIcons.Discover.Recommend` — IC-03-06
- `WxIcons.Discover.Search` — IC-03-07
- `WxIcons.Discover.Nearby` — IC-03-08
- `WxBrandIcons.WxDiscoverGameIcon` — IC-03-09
- `WxIcons.Discover.MiniProgram` — IC-03-10
- `WxIcons.Common.ChevronRight` — IC-03-11, IC-04-11, IC-11-03
- `WxIcons.Me.Service` — IC-04-01
- `WxBrandIcons.WxMeFavoritesCube` — IC-04-02
- `WxIcons.Me.Moments` — IC-04-03
- `WxIcons.Me.Works` — IC-04-04
- `WxIcons.Me.ShopBag` — IC-04-05
- `WxIcons.Me.Emoji` — IC-04-06
- `WxIcons.Me.Settings` — IC-04-07
- `WxIcons.Me.QrCode` — IC-04-08
- `WxButtons.WxPillButton` — IC-04-09, IC-04-10, BT-04-02, BT-04-03
- `WxIcons.Tab.MeActive` — IC-04-16
- `WxIcons.Wallet.ScanFrame` — IC-05-01
- `WxIcons.Wallet.Wallet` — IC-05-02
- `WxIcons.Wallet.CreditCard` — IC-05-03
- `WxIcons.Wallet.Finance` — IC-05-04
- `WxIcons.Wallet.Insurance` — IC-05-05
- `WxIcons.Wallet.PhoneRecharge` — IC-05-06
- `WxIcons.Wallet.Utility` — IC-05-07
- `WxIcons.Wallet.Points` — IC-05-08
- `WxIcons.Wallet.City` — IC-05-09
- `WxIcons.Wallet.Charity` — IC-05-10
- `WxIcons.Wallet.Medical` — IC-05-11
- `WxIcons.Wallet.Travel` — IC-05-12
- `WxIcons.Wallet.Train` — IC-05-13
- `WxIcons.Wallet.Hotel` — IC-05-14
- `WxIcons.Common.Check` — IC-05-15
- `WxIcons.Nav.Back` — IC-05-16, IC-06-01, IC-07-01, IC-08-08, IC-09-01, IC-10-01, IC-11-01
- `WxIcons.Wallet.ShoppingBag` — IC-05-18
- `WxIcons.Wallet.Coupon` — IC-05-19
- `WxIcons.Wallet.Gift` — IC-05-20
- `WxButtons.WxWalletActionCell` — BT-05-01, BT-05-02, BT-05-03, BT-05-04, BT-05-05, BT-05-06, BT-05-07, BT-05-08, BT-05-09, BT-05-10, BT-05-11, BT-05-12, BT-05-13, BT-05-14, BT-08-05, BT-08-06, BT-08-07, BT-08-08, BT-08-09, BT-08-10
- `WxCard` — BT-05-17, BT-06-05, BT-06-06, BT-06-07, BT-06-08, BT-06-09, BT-08-14, BT-09-07
- `WxIcons.Nav.ChevronDown` — IC-06-04
- `WxButtons.WxFilterTabV3` — IC-06-05
- `WxButtons.WxSearchFieldV3` — BT-06-03, BT-08-04, BT-09-03, IC-11-04, BT-11-02
- `WxButtons.WxFilterTabV3 行` — BT-06-04
- `WxIcons.Moments.ChatBubble` — IC-07-02
- `WxIcons.Moments.Camera` — IC-07-03
- `WxIcons.Moments.Lock` — IC-07-04
- `WxButtons.WxSquareActionTile` — BT-07-03, BT-07-04
- `WxButtons.WxTextLinkV3` — BT-07-05, BT-10-03
- `WxPlaceholder 容器` — BT-07-06
- `WxIcons.Shop.Order` — IC-08-01
- `WxIcons.Shop.Cart + WxUnreadBadge` — IC-08-02
- `WxIcons.Shop.CardPack` — IC-08-03
- `WxIcons.Shop.FlashSale` — IC-08-04
- `WxBrandIcons.WxFlashBubble` — IC-08-05
- `WxIcons.Shop.Discount` — IC-08-06
- `WxIcons.Shop.SignIn` — IC-08-07
- `WxIcons.Nav.Bell` — IC-08-09
- `WxIcons.Nav.Camera` — IC-08-12
- `WxIcons.Shop.Shield` — IC-08-13
- `WxIcons.Shop.Heart` — IC-08-14
- `WxIcons.Nav.Close` — IC-08-15
- `WxIcons.Shop.BannerTicket` — IC-08-16
- `WxButtons.WxSegmentTab` — IC-08-17, BT-08-11, IC-09-04, BT-09-04
- `WxButtons.WxShopBannerV3` — BT-08-12
- `WxButtons.WxShopOpenButtonV3` — BT-08-13
- `WxButtons.WxAddButton` — BT-09-05
- `WxButtons.WxGreenButton` — BT-10-02

## 跨页补遗（第二轮形状精修新增，IC-99 续编，不重排已有编号）

> 下列矢量为页面组已在借用、但 11 页参考稿中无对应像素的跨页补全。除 IC-99-07（IC-04-10 圆钮内弧，按 04 稿面量取）外，均为标准语义手绘（`vStroke`/`vFill`，圆头，线宽 1.7–1.9dp），**非稿面 1:1 复刻**，待对应页面设计稿补齐后再做轮廓级精修。

| ID | 页面 | 元素 | 设计稿位置 | 尺寸(dp) | 颜色 | 线宽/描边 | 圆角 | 容器形状 | 正常态 / 形状说明 | 按压/禁用态 | Compose 实现名 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| IC-99-01 | 跨页 ScanPage | 相册 | 无稿面（语义补全） | 24vp 画布 | tint | 1.8dp | 2dp | 无 | 圆角相框外框 + 圆形太阳 + 山形折线，描边圆头 | 外层热区按压 #E9E9E9；禁用 40% | WxIcons.Nav.Album |
| IC-99-02 | 跨页 ScanPage | 手电筒 | 无稿面（语义补全） | 24vp 画布 | tint | 1.8dp | 1dp | 无 | 梯形灯头 + 矩形灯身 + 开关短横 + 顶部三条光线，描边圆头 | 同上 | WxIcons.Nav.Flashlight |
| IC-99-03 | 跨页 LocationPage | 定位针 | 无稿面（语义补全） | 24vp 画布 | tint | 1.8dp | 0 | 无 | 水滴形针身（尖底）+ 中心内圆，描边圆头 | 同上 | WxIcons.Common.Location |
| IC-99-04 | 跨页 ReadingPage | 评论气泡 | 无稿面（语义补全） | 24vp 画布 | tint | 1.8dp | 3.2dp | 无 | 圆角气泡 + 左下尾尖 + 内部三个实心圆点 | 同上 | WxIcons.Moments.Comment |
| IC-99-05 | 跨页 ReadingPage | 收藏星（独立版） | 无稿面（语义补全） | 24vp 画布 | tint | 1.8dp | 0 | 无 | 五角星描边，圆角连接（StrokeJoin.Round） | 同上 | WxIcons.Favorites.Star |
| IC-99-06 | 跨页 ReadingPage | 收藏心（独立版） | 无稿面（语义补全） | 24vp 画布 | tint | 1.8dp | 0 | 无 | 心形描边，圆头曲线 | 同上 | WxIcons.Favorites.Heart |
| IC-99-07 | 04 我（IC-04-10 内部 glyph） | 状态胶囊圆钮内 C 弧 | 270,273→290,295px（约 20×22px） | 24vp 画布（实际约 16dp） | #7D7D7D | 1.9dp | 0 | 无（外圆描边属 WxPillButton） | 右上开口粗 C 形圆弧（约 270°，开口约 64° 朝 1 点方向，半径约 7.4vp），圆头端点 | 随圆钮按压/禁用 | WxIcons.Me.StatusArc |

> **IC-05-18 / IC-05-19 / IC-05-20 购物消费**：第二轮以 `05-服务.png` 为唯一依据复核，底部「购物消费」区仅标题 + 一条灰色圆角骨架横条（约 x200–430、y1310–1328px），**不存在三个图标像素**。现保留 `WxIcons.Wallet.ShoppingBag` / `Coupon` / `Gift` 最小可编译语义矢量，**无法 1:1**；需用户提供完整 05 长截图或设计稿后再做轮廓追踪精修。

## 第二轮新增 / 精修 API 索引（供页面组调用）

- `WxIcons.Wallet.CreditCard` — IC-05-03 信用卡（二轮像素轮廓 EvenOdd 填充，键名/签名不变）
- `WxIcons.Wallet.Finance` — IC-05-04 理财通（同上）
- `WxIcons.Wallet.Points` — IC-05-08 积分云（同上）
- `WxIcons.Wallet.Travel` — IC-05-12 出行服务（同上）
- `WxIcons.Wallet.Train` — IC-05-13 火车票机票（同上）
- `WxIcons.Me.StatusArc` — IC-04-10 圆钮内 C 弧（新增）
- `WxIcons.Nav.Album` — IC-99-01 相册（新增）
- `WxIcons.Nav.Flashlight` — IC-99-02 手电筒（新增）
- `WxIcons.Common.Location` — IC-99-03 定位针（新增）
- `WxIcons.Moments.Comment` — IC-99-04 评论气泡（新增）
- `WxIcons.Favorites.Star` — IC-99-05 收藏星（新增）
- `WxIcons.Favorites.Heart` — IC-99-06 收藏心（新增）


---

## 第三~五轮形状精修记录（2026-12-08，仅改 WxIcons.kt / WxBrandIcons.kt / WxButtons.kt）

> 本轮按 05/01/08/03/04/07 稿面局部放大 + PIL/cv2 量取重画；`icon-fit-check.py` 仍 252/252 通过、偏差 0；`compile-check.sh` BUILD SUCCESSFUL。

### 05 钱包 / 01 顶栏（第三轮）
- **IC-05-05 `WxIcons.Wallet.Insurance`**：橙盾 + 盾内人形（实心圆头 + 肩弧），替换原盾内对勾；期望 tint `#F09A2E`（稿面橙，页面可传 WxColor.orange）。
- **IC-05-04 `WxIcons.Wallet.Finance`**：改为 3.4vp 粗描边开放月牙漩涡（270° 弧、圆头）+ 中央蓝色菱形，保证白水滴负形与菱形可见，不再是实心蓝块；期望 tint `#3FA9F5`（稿面品牌蓝，非 WxColor.blue #3C76E6）。
- **IC-05-03 `WxIcons.Wallet.CreditCard`**：改回描边卡片（右上/右下开口）+ 内部粗横条（实心圆角条）+ 右下实心三角箭头；期望 tint `#3FA866`。
- **IC-05-10 `WxIcons.Wallet.Charity`**：5 个实心花瓣（圆心距 6.85vp、半径 4.35vp，外廓约 22.4vp≈22.8dp），替换原 5 个空心圆；期望 tint `#F0504E`（稿面红，页面可传 WxColor.red）。
- **新增 `WxIcons.Nav.MoreTwo`**：01 聊天列表顶栏左上两点（实测 bbox 20×6px，两点 r≈1.8vp、中心 x=8/16）；`WxIcons.Nav.More` 三点保持不动（05/08/09/11 仍用）。

### 08 小店与卡包（第四轮）
- **IC-08-03 `WxIcons.Shop.CardPack`**：矢量内显式双色（前卡 `#3C76E6`、后卡 `#3FA866`，`vStroke(color=...)`）。因 `Icon(tint)` 会覆盖矢量内色，另增 **`WxBrandIcons.WxShopCardPackIcon`**（Canvas 硬编码双色、tint 免疫）；`WxButtons.WxWalletActionCell` 检测到 `icon === WxIcons.Shop.CardPack` 时自动渲染该 Canvas，页面无需改动。
- **IC-08-14 `WxIcons.Shop.Heart`**：重画为双心（大实心 + 右下小描边心叠压），期望 tint `#E8542F`（WxColor.warmFg）。单色 tint 下两心同色，稿面白分隔线需双色时可再补 Brand 版。
- **IC-08-04 `WxIcons.Shop.FlashSale`**：闪电由 `vFill` 实心改为 `vStroke(1.8f)` 描边；期望 tint `#E8542F`。
- **IC-08-06 `WxIcons.Shop.Discount`**：由菱形改为圆角标签/日历形（圆角矩形 + 顶部分隔线 + 挂孔 + 两条优惠线）；期望 tint `#E8893C`。注：脚本登记的 IC-08-06 声明框实际裁到价格「12.」文字（注册偏差），形状按用户口述标签形重画，建议后续校正 ELEMENTS bbox。
- **`WxBrandIcons.WxUnreadBadge`**：新增 `small: Boolean = false`；`small=true` 时计数胶囊高 11dp/字号 8sp/横距 3dp、红点 6dp；默认 `false` 行为（17dp/11sp/8dp 红点）完全不变，01 未读角标不受影响。

### 03 / 04 / 07（第五轮）
- **IC-03-02 `WxIcons.Discover.ShortVideo`**：重画为横向蝶形/双椭圆环（两个 10.2×13.2vp 椭圆交叠，外廓约 20.4×13.2vp≈26dp 宽），替换原极小 ∞；期望 tint `#E8A33D`（页面传 yellowRec）。
- **IC-03-06 `WxIcons.Discover.Recommend`**：由橙六边形改为八瓣星花（外 R9.7/内 R4.3 八角星 + 中心圆）；期望 tint `#E8B53C`（页面传 yellowRec）。
- **BT-07-03/04 `WxButtons.WxSquareActionTile`**：`size: Dp` 改为 `width: Dp = 88.dp, height: Dp = 88.dp`（页面可传 79×56dp）；底色由硬编码 `#F7F7F7` 改为令牌 `WxColor.pageTint`（#F7F7F7，最接近稿面 #F8F8F8）；图标 tint 仍 `#6B7AA8`。
- **IC-07-03 `WxIcons.Moments.Camera` / IC-07-04 `WxIcons.Moments.Lock`**：改为实心版（相机 EvenOdd 挖镜头孔、锁体 EvenOdd 挖钥匙孔 + 粗描边锁梁），键名/签名不变，页面无需改。
- **新增 `WxIcons.Moments.BubbleSolid`**：07 封面右上实心白气泡（圆角泡 + 尾尖，无三点）；原 `WxIcons.Moments.ChatBubble` 保留给 06/阅读页。
- **`WxIcons.Nav.Plus`**：线宽 2.0 → 1.8（与 03 顶栏其他图标一致）；`Nav.Search` 本就是 1.8。
- **IC-04-08 `WxIcons.Me.QrCode`**：改为经典三定位方块 QR（左上/右上/左下外框 + 实心内核，右下若干数据点）。

### 本轮新增 API 键清单（供页面组接线）
- `WxIcons.Nav.MoreTwo` — 01 顶栏两点（新增）
- `WxIcons.Moments.BubbleSolid` — 07 实心白气泡（新增）
- `WxBrandIcons.WxShopCardPackIcon(modifier, iconSize)` — 08 双色卡包（新增，tint 免疫；WxWalletActionCell 自动特判）
- `WxBrandIcons.WxUnreadBadge(count, modifier, dot, height, small)` — 新增 `small` 形参（默认不变）
- 其余为既有键的形状/填充修正，键名与签名均未变。

### 中等级遗留（本轮未改，建议下轮按稿面补）
- `Discover.Moments`（单色兜底版仍为双圆+四短杠；彩色版页面用 `WxBrandIcons.WxDiscoverMomentsIcon` 弧段光圈，已贴合）。
- `Discover.Scan`（四角框+中横线，缺内部扫码主体，稿面为带主体的扫描框）。
- `Discover.MiniProgram`（S 弧+圆已接近，颜色由页面 tint）。
- `Me.ShopBag`（现为手提袋，稿面为篷顶袋+微笑，差异较小）。
- `Me.FavoritesCube` 彩色版 `WxBrandIcons.WxMeFavoritesCube` 已是三面实心立方，单色 `WxIcons.Me.Favorites` 为线稿兜底。
- `Moments` 类其余 4 个（ChatBubble 描边/Comment 等）维持现状。
