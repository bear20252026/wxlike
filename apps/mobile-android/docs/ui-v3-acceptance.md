# WxLike v3 UI 交付说明与验收清单（0.2.1-ui）

> 基线：`ui-design-reference-v3/` 11 张 600×1336 PNG（dp = px × 0.6，画布 360×800dp）。
> 仓库：`wxlike-audit`（分支 main，HEAD `d5852b4` + 工作树改动，未 commit）。
> 生成时间：2026-12-08 04:4x（UTC+8）。

---

## 1. 交付物

| 项 | 值 |
|---|---|
| APK | `wxlike-0.2.1-ui-debug.apk`（工程内 `apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk`） |
| 字节大小 | **35,367,327 B**（33.7 MiB） |
| SHA-256 | `421293d49ea878dd2067ea9117bc10026328a448667733d838da122a2051706e` |
| 包名 / 版本 | `com.wxlike.mobile` / `versionCode 3` / `versionName 0.2.1-ui` |
| SDK | compileSdk 35 / targetSdk 35 / minSdk（见 manifest） |
| 启动 Activity | `com.wxlike.mobile.MainActivity`（`aapt2 dump badging` 的 launchable-activity） |
| ABI | `arm64-v8a`、`armeabi-v7a`、`x86_64`（三份 `libwxlike_ffi.so` 均打入） |
| 完整性 | `unzip -t` 全通过；13 个 `classes*.dex`；UI 符号（`WxPage`、`PagesFKt$MomentsHomePage` 等）均在 dex 中 |
| 构建 | `scripts/ui/build-apk.sh`（`:app:assembleDebug`，Gradle 8.11.1 / AGP 8.7.3 / Kotlin 2.0.21 / JDK17） |

**启动验证口径（重要）**：本机环境无 Android 模拟器/真机（SDK 仅含 build-tools、platform、platform-tools，无 system-image），因此 `0.2.1-ui` 的「启动验证」为**静态可启动性验证**：manifest 有 launchable-activity、APK 结构完整、dex 含全部页面符号、三 ABI native 库齐全、资源编译无错。真机安装后的首屏渲染由离屏渲染（Paparazzi，同 Compose 代码、同 360×800dp 配置）作为等价证据 —— 30/30 页渲染成功。若需真机启动截屏，请在有设备的环境执行 `adb install -r wxlike-0.2.1-ui-debug.apk`。

---

## 2. 30 个路由

`WxPage` 枚举 30 项，`WxNav` 全部分支可达（静态审计脚本 `audit-v3.sh`：30/30 分支 + 页面函数 PASS）。

- 主 Tab 4 个：`CHATS`(01) / `CONTACTS`(02) / `DISCOVER`(03) / `ME`(04)
- 二级页 23 个：`CHAT`、`PROFILE`、`NEW_FRIENDS`、`MOMENTS`、`CHANNELS`、`OFFICIAL`、`MINI`、`SEARCH`、`SCAN`、`READING`、`LOCATION`、`STATUS`、`MYCODE`、`CARDS`、`FAVORITES`(06)、`STICKERS`(09)、`SETTINGS`(11)、`LOGIN`、`WALLET`(05)、`PAY`、`TRANSFER`、`RED_PACKET`、`CALL`
- 新增 3 个：`MOMENTS_HOME`(07 动态主页) / `SHOP_CARDS`(08 小店与卡包) / `STICKER_WORK`(10 贴图作品页)
- 入口：底部 Tab 走 `switchTab`；「我」页三行 → 07/10/08（`MePage.kt:72-74`）；08「卡包」格 → `CARDS`；07 时间线首条 → `MOMENTS`（两个孤儿路由已接线）

---

## 3. 11 页 1:1 对照结果

对照图：`v3-audit/compare/<NN>-<Page>-compare.png`（左=设计稿，右=实现；右图顶部补 73px 状态栏色带以对齐 Paparazzi 无 inset 的差异）。
指标：`v3-audit/compare/diff-report.md`（MAE 仅作定位线索，不做验收结论）。

| # | 页面 | 参考图 | MAE | 关键数值达成（实测 dp） |
|---|---|---|---:|---|
| 01 | ChatsPage | 01-聊天列表 | 20.36 | 顶栏 44（+状态栏 85）、行高 65、头像 40、左距 15、divider inset 63、蓝方块 40、未读角标 17、Tab 49 |
| 02 | ContactsPage | 02-通讯录 | 18.24 | 行高 49、方块 33→功能行 36.5、divider 54/68、分组带 31、索引条 20 宽/10sp、无 chevron |
| 03 | DiscoverPage | 03-发现 | 9.53 | 10 行分组、行高 49、图标 18、组间 8、短视频灰条 120+96×7 |
| 04 | MePage | 04-我 | 6.32 | 头部 200、头像 57、胶囊 21、圆钮 22（内含 16dp C 弧）、QR 16、行高 49、divider 53 |
| 05 | WalletPage | 05-服务 | 21.48 | 绿卡 #56AC6F 128、白卡 8 圆角/8 外距、图标 28、网格标签 13sp |
| 06 | FavoritesPage | 06-收藏 | 12.31 | 搜索框 38（居中只读）、缩略图 66、卡片圆角 8 |
| 07 | MomentsHomePage | 07-朋友圈主页 | 20.31 | 封面 325、头像 40 压角 +2dp 白边、两方块 79×56、今天上留白 116 |
| 08 | ShopCardsPage | 08-小店与卡包 | 30.25 | 搜索 34、图标行 24/格宽 63、频道行、提示条 #FCF1ED/#E8542F、商品图 1:1、开启钮 126 宽 |
| 09 | StickersPage | 09-精选表情 | 31.45 | 搜索 32、轮播 304×160、行高 72、缩略 56、添加钮 22、下划线 78 |
| 10 | StickerWorkPage | 10-贴图作品页 | 11.80 | 主按钮 **168×42**、圆角 8、16sp 白字；空态 40 间距 |
| 11 | SettingsPage | 11-设置 | 11.40 | 搜索 32（居中只读）、分组带 31、行 49、Cell 底色白 #FFFFFF |

### 3.1 主导 MAE 的可解释因素（非版式偏差）
1. **第三方素材灰块化**：所有商品图/表情图/插画/二维码按约束替换为 `#CED4DA` 灰块 → 像素差最大来源（08/09 的 MAE 主要由此产生）。
2. **Paparazzi 无状态栏**：实现图顶部补 73px 色带，状态栏图标（时间/信号/电量）无法复刻。
3. **字体度量**：CJK 字重/字宽与设计稿渲染不同（如 08 销量「已售 8…」在窄列被省略）。
4. **mock 文案不同**：数据层演示文案与稿面示例文案不一致。

### 3.2 已知的「按裁决保留」差异
| 项 | 设计稿 | 实现 | 理由 |
|---|---|---|---|
| 07 封面 | 熊猫荷花插画 325dp | 灰底 + 「封面」12sp | 第三方插画禁止复用 |
| 08 商品图 | 真实商品照 | 1:1 灰块 | 同上 |
| 09 表情图 | 第三方表情包 | 灰块/渐变占位 | 同上 |
| 01 公众号/服务号 | 蓝底白字「公/服」 | 蓝底白字「订/服」 | 品牌中性化（订阅号/服务通知） |
| 05 Q币/腾讯公益 | — | 积分充值/公益 | 品牌中性化 |
| 08 开启钮高度 | 稿面约 30（被裁不完整） | 44dp | 取清单 BT-08 契约值 |
| 11 Cell 底色 | 清单写 #FCFCFC，PNG 实测 #FFFFFF | #FFFFFF | PNG 优先 |

---

## 4. 图标与功能性按钮 1:1

- 清单：`docs/ui-v3-icon-inventory.md`（**IC 124 + BT 128 = 252 条**，每条含位置 px→dp、尺寸、颜色、线宽、圆角、容器、正常/按压/禁用态、Compose 名）。
- 自检：`scripts/ui/icon-fit-check.py` 裁剪+套合+MD，**252/252 通过**；套合图在 `v3-audit/icons/_fit/`。
- 图标库：`WxIcons.kt`（**85 个 ImageVector**）、`WxBrandIcons.kt`（多色品牌图标 + 角标）、`WxButtons.kt`（14+ 按钮组件，含按压/禁用态）。
- 精修轮次（按稿面轮廓追踪 / 逐像素量取）：
  1. 5 个 05 钱包图标轮廓级重画（理财通/信用卡/积分/出行/火车）；
  2. 08 四图标（卡包双色、双爱心、秒杀描边、满减日历）+ 角标 small 模式；
  3. 03/04/07 一批（短视频蝶形、推荐星花、实心相机/锁、实心气泡、QR 三定位、两点 More）；
  4. 04 状态圆钮 C 弧接入（`WxIcons.Me.StatusArc` 16dp）。
- **无 Material 默认图标**：页面层 0 处 Material 图标引用（静态审计 PASS），全部走 `WxIcons/WxBrandIcons`。
- 逐页差异核查报告（用户要求的「按钮/图标区单独差异检查」）：
  - `icon-button-audit/pages-01-02-05.md`（90 条：IC 48 + BT 42）
  - `icon-button-audit/pages-03-04-07.md`（28 项）
  - `icon-button-audit/pages-06-08-09-10-11.md`（86 条）
  - 附标注放大对照图：`icon-button-audit/crops/`

### 4.1 仍未 1:1 的图标（诚实清单）
| 项 | 现状 | 原因 |
|---|---|---|
| IC-05-18/19/20 购物消费三图标 | 语义矢量 | 05 稿面该区只有标题 + 骨架条，**无图标像素**，无法轮廓级复刻 |
| 08 双爱心白分隔线 | 单色 tint 无白缝 | 单色 ImageVector 限制；需再补一个硬编码双色 Brand 版 |
| 03 `Discover.Scan`、`Discover.Moments` 单色兜底版、`Me.ShopBag` 篷顶细节 | 近似 | 中等级，未列入本轮必修 |
| 通话类 4 枚（静音/扬声器/挂断/翻转） | 借 `Nav.Close`/`Discover.Listen`/`Wallet.PhoneRecharge` | 11 页稿面不含通话页，属语义补全，待设计稿 |

---

## 5. 后台能力接线（真接 / 演示）

依据 `docs/ui-v2-contract-matrix.md`（REAL 3 / PARTIAL 23 / MISSING 1）+ 新增 3 路由（DEMO-ONLY）：

- **真接（REAL）3 条链路**：登录（短信 CD `loginSmsChallenge/Verify/Resend`、扫码 `qrCreate/Poll/Exchange`、账密 `login`）、会话列表/历史/未读/已读、文本与图片发送 + 持久 outbox（`sendText/sendImage/outboxStatus/flushOutbox/retryOutbox`）。
- **PARTIAL 23 页**：只读字段真实渲染，写操作一律禁用或 `LocalWxToast` 演示提示，**不伪造成功态**（如转账/红包/通话/扫码结果）。
- **MISSING 1 页**：`DISCOVER` 无后端契约，纯导航枢纽（DEMO-ONLY）。
- **新增 3 路由**：DEMO-ONLY（本地 mock 数据驱动），文案与灰块占位符合规范。

---

## 6. 验证记录

| 项 | 结果 |
|---|---|
| Kotlin 编译 | `scripts/ui/compile-check.sh` → BUILD SUCCESSFUL（`:app:compileDebugKotlin`，0 error） |
| 离屏渲染 | `v3-snapshot/shoot-all.sh` → **OK=30 / FAILED=0**（8 个源文件组隔离渲染，600×1336） |
| 并排对照 | 30 张（11 张有参考图 + 19 张「无参考图」占位），`_index.png` 九宫格总览 |
| 结构审计 | `scripts/ui/audit-v3.sh` → 30 路由 PASS；禁用词 0（PagesC 三处已改中性词） |
| 静态合规 | `docs/ui-v3-page-audit.md`：页面层 0 Material 图标 / 0 裸色值 / 0 `WxStateBanner` / 0 外网请求 / 0 第三方素材 |
| 图标自检 | `icon-fit-check.py` 252/252 |
| APK | 见 §1 |

---

## 7. 文件索引

- 规范：`docs/ui-v3-spec.md`（令牌/11 页蓝图/品牌替换/状态提示/30 路由映射/图标硬标准，含本轮实测修正）
- 组件：`docs/ui-v3-components.md`、`docs/ui-v3-icon-inventory.md`（+三~五轮精修记录）
- 审计：`docs/ui-v3-page-audit.md`（静态合规三十页矩阵）
- 对照：`v3-audit/shots/`（30 张实现图）、`v3-audit/compare/`（30 张并排 + `diff-report.md` + `_index.png`）
- 图标核查：`icon-button-audit/`（3 份报告 + crops）
- 截图工程：`v3-snapshot/`（Paparazzi 1.3.5，软链只读引用源码，不动仓库）
- 构建/审计脚本：`scripts/ui/{compile-check.sh,build-apk.sh,audit-v3.sh,audit-pages-ui.sh,icon-fit-check.py}`
