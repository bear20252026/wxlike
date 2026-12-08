# WxLike Windows v5 视觉规范（0.3.0-win）

基线：`ui-design-reference-windows/` 35 张截图 + `README.md`。旧 `design/ui-v2` 10 屏绿色桌面稿**作废**，不得引用。
实现承载：`apps/desktop-web/src/win/`（新 UI 层，入口 `win.html`），宿主 `ui/src-tauri`（Tauri 2，命令面保留）。
截图台：`win-audit/shoot.py`（Chromium 1x），对照台：`win-audit/compare.py`，用例表：`win-audit/cases.py`。

## 0. 分辨率与测量口径（重要）

35 张图的窗口宽度 850–2880 px 不等，rail 实测 80–120 px，说明截图来自**不同窗口宽度 + 不同 UI 缩放**。
因此本项目采用**结构比例对齐**，不逐像素对齐原始 PNG：

- 规范几何以 **1440 逻辑宽**为 Wide 基准：rail 56 / 列表 288 / 内容区自适应 / 右侧栏 260。
- 每张参考图在对照时先按 `rail_ref / 56` 归一化缩放，再与实现截图并排；差异报告注明归一化系数。
- 页面内部尺寸（头像、行高、按钮、弹窗）一律使用 `tokens.css` 的变量，**禁止页面里写死 px 颜色/尺寸**。

实测色（深色）：rail `#242424`、列表 `#2F2F2F`、内容 `#1E1E1E`、悬浮块 `#343434`。
实测色（浅色）：rail `#E0E0E0`、列表 `#EEEEEE`、内容 `#FAFAFA`、卡片 `#FFFFFF`、分割线 `#E7E7E7`。
品牌绿 `#07C160`；选中行（brand 态）整行铺绿 + 白字；选中行（轻态）`#E4FFF9`；红点/角标 `#FA5151`。

## 1. Token 表（唯一来源：`src/win/tokens.css`）

| token | light | dark |
|---|---|---|
| `--wx-bg-app` | `#F7F7F7` | `#1E1E1E` |
| `--wx-bg-rail` | `#E0E0E0` | `#242424` |
| `--wx-bg-list` | `#EEEEEE` | `#2F2F2F` |
| `--wx-bg-content` | `#FAFAFA` | `#1E1E1E` |
| `--wx-bg-card` | `#FFFFFF` | `#2C2C2C` |
| `--wx-bg-modal` | `#F7F7F7` | `#2B2B2B` |
| `--wx-bg-input` | `#FFFFFF` | `#3A3A3A` |
| `--wx-bg-hover` | `#E7E7E7` | `#3A3A3A` |
| `--wx-bg-selected` | `#E4FFF9` | `#123A2A` |
| `--wx-bg-selected-strong` | `#07C160` | `#07C160` |
| `--wx-text-primary` | `#191919` | `#D8D8D8` |
| `--wx-text-secondary` | `#7F7F7F` | `#8C8C8C` |
| `--wx-text-tertiary` | `#A6A6A6` | `#6F6F6F` |
| `--wx-border-divider` | `#E7E7E7` | `#3A3A3A` |
| `--wx-border-strong` | `#D6D6D6` | `#4A4A4A` |
| `--wx-brand` / hover / pressed | `#07C160` / `#06AD56` / `#059A4C` | `#07C160` / `#0AD06A` / `#06AD56` |
| `--wx-danger` | `#FA5151` | `#FA5151` |

深色规则（不是反色）：
1. 三层容器保持 **rail 最亮 → 列表次之 → 内容最暗**；弹窗比 card 再暗一档。
2. 文字不用纯白：主文 `#D8D8D8`，次要 `#8C8C8C`；品牌绿不变。
3. 分割线在深色降对比（`#3A3A3A`），hover 用整块提亮而不是描边。
4. 图片/头像占位块深色用 `#3D3D3D→#4A4A4A` 渐变，浅色用 `#D8D8D8→#C4C4C4`，尺寸/圆角不变。

## 2. 断点（CSS 媒体查询 + `data-bp`）

| 档 | 宽度 | rail | 列表 | 内容 | 右侧栏 | 说明 |
|---|---|---|---|---|---|---|
| Wide | ≥1080 | 56 | 288 | 自适应 | 260（群聊可开） | 三栏 + 右栏 |
| Medium | 760–1079 | 56 图标条 | 280 | 自适应 | 抽屉覆盖 | 右栏变抽屉 |
| Compact | 560–759 | 隐藏 | 整宽 | 整宽（二选一） | 全屏覆盖 | 列表↔内容切换 |
| Mini | 360–559 | 隐藏 | 整宽 | 整宽 | 全屏覆盖 | 单列，标题栏 32，输入栏常驻 |

窗口行为：`decorations:false` 自绘标题栏（pin/min/max/close，46×40 按钮，关闭 hover `#E81123`）；
拖动区 `data-tauri-drag-region`；双击最大化；边缘缩放由 Tauri 宿主处理；F11 全屏；窗口尺寸/位置记忆（`window-state.json`）；
最小 360×560；Win11 Snap（Win+方向键）依赖系统对无边框窗口的支持，若受记录在“未覆盖项”。

## 3. 页面 × 主题 × 断点覆盖矩阵

✅=截图有直接依据；△=同 token 推导（必须实现、对照时标注“推导”）；—=该档不适用（自动降级为相邻档）。

| # | 页面/状态 | 参考图 | 路由 | light | dark | Wide | Medium | Compact | Mini |
|---|---|---|---|---|---|---|---|---|---|
| 1 | 手机登录确认 | 01 | `/login?state=phone-confirm` | ✅ | △ | — | — | — | ✅ |
| 2 | 手机新设备提醒 | 02 | `/login?state=phone-reminder` | ✅ | △ | — | — | — | ✅ |
| 3 | 手机验证通过 | 03 | `/login?state=phone-success` | ✅ | △ | — | — | — | ✅ |
| 4 | 扫码登录等待 | 04 | `/login?state=waiting` | ✅ | △ | ✅ | ✅ | ✅ | ✅ |
| 5 | 扫码需手机确认 | 35 | `/login?state=confirm` | △ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 6 | 聊天空态 | 05、22 | `/chats` | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 7 | 单聊 | 23、26 | `/chats/c4` | ✅ | △ | ✅ | ✅ | ✅ | ✅ |
| 8 | 群聊 | 07 | `/chats/c7` | △ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 9 | 群聊右侧成员栏 | 17 | `/chats/c7?panel=members` | ✅ | △ | ✅ | 抽屉 | 覆盖 | 覆盖 |
| 10 | 群聊设置弹窗 | 21 | `/chats/c7?modal=group-settings` | ✅ | △ | ✅ | ✅ | ✅ | 全屏 |
| 11 | 发送图片预览 | 33 | `/chats/c4?preview=1` | ✅ | △ | ✅ | ✅ | ✅ | ✅ |
| 12 | 通讯录 | 18、08、24、25 | `/contacts` | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 13 | 收藏（全部） | 09、27 | `/favorites` | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 14 | 收藏（链接） | 19、28 | `/favorites/link` | ✅ | △ | ✅ | ✅ | ✅ | ✅ |
| 15 | 发现 | 10、11、30 | `/discover` | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 16 | 发现设置弹窗 | 12 | `/discover?modal=settings` | △ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 17 | 朋友圈 | 20、16 | `/discover/moments` | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 18 | 小程序 | 13、29 | `/discover/mini` | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 19 | 公众号 | 06 | `/discover/articles` | △ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 20 | 设置·通用 | 14 | `/settings?tab=general` | △ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 21 | 设置·快捷键 | 15 | `/settings?tab=shortcuts` | △ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 22 | 桌面通知弹层 | 34 | `/chats?notify=1` | ✅ | △ | ✅ | ✅ | ✅ | ✅ |
| 23 | 悬浮窗 | 31 | `/float` | ✅ | △ | — | — | — | ✅ |
| 24 | 悬浮聊天（窄窗） | 32 | `/chats/c4` @400×560 | ✅ | △ | — | — | — | ✅ |

设置弹窗内还有二级 tab：账号与存储 / 通用 / 快捷键 / 通知 / 插件 / 关于（左侧 180 导航，选中铺绿）。
所有弹窗/抽屉/菜单必须复用 `ui.tsx` 的 `Modal/Menu/Drawer` 语义组件，不自造遮罩。

## 4. 组件库（`src/win/ui.tsx`，页面只能用这些）

`Avatar` `Badge` `IconButton` `Btn` `Switch` `Search` `Row` `SectionTitle` `SettingRow` `Pill` `Divider`
`Modal` `Menu` `EmptyState` `Kbd` `useToast`；图标统一 `Icon name="..."`（`icons.tsx`，24 网格 1.6 描边）。
状态要求：hover（提亮一档）/ pressed（再提亮或位移 0）/ disabled（40% 透明 + 禁用光标）/ focus-visible（2px 品牌绿描边）。
页面禁止：写死颜色、写死间距之外的组件尺寸、引入新的 UI 依赖、内联 Material 图标。

## 5. 路由与真实入口

Rail：聊天 `/chats` · 通讯录 `/contacts` · 收藏 `/favorites` · 发现 `/discover`；底部手机/更多（更多→`/settings`）。
列表行 → 详情；聊天 header 的更多 → 群设置弹窗；header 头像区 → 成员栏；发现九宫格 → 朋友圈/小程序/公众号；
设置内“外观”三态（跟随系统/浅色/深色）写 `localStorage.wx.theme`，即时生效。
缺失后台能力只允许 toast「演示态」或禁用，不伪造成功。

## 6. 验收口径

- `win-audit/shoot.py` 产出 35 张实现截图（`win-shots/`）+ 5 种窗口尺寸（`size-shots/`）。
- `win-audit/compare.py` 产出 `compare/<name>.png`（左参考/右实现/差异热区）与 `diff-report.md`（MAE、归一化系数、主要差异）。
- 构建：BEAR（Windows）`npm run build` + `npx tauri build`，产物 `.msi` + NSIS `.exe`，SHA-256 记录。
- 未覆盖项写进 `deliverable-0.3.0/docs/未覆盖项.md`，不隐瞒。
