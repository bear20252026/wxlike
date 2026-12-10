/* 发现 / 小程序 / 内容号 页面组本地演示数据（中性化，无真实品牌名）。
   data.ts 为禁改文件，本组页面专用 fixture 放在 discover/ 目录。 */

export type Tone = "brand" | "warning" | "danger" | "link";

export interface DiscoverEntry {
  id: string;
  name: string;
  icon: string;
  tone: Tone;
  to?: string;
  thumb?: boolean;
}

/* 发现九宫格入口（基线 10/11/30：动态 / 短视频 / 搜索 / 游戏 / 小程序） */
export const DISCOVER_ENTRIES: DiscoverEntry[] = [
  { id: "moments", name: "动态", icon: "image", tone: "brand", to: "/discover/moments", thumb: true },
  { id: "channels", name: "短视频", icon: "video", tone: "warning" },
  { id: "search", name: "搜索", icon: "search", tone: "danger", to: "/discover/search" },
  { id: "games", name: "游戏", icon: "play", tone: "link" },
  { id: "mini", name: "小程序", icon: "grid", tone: "link", to: "/discover/mini" },
];

export interface MiniAppItem {
  name: string;
  icon: string;
  tone: Tone;
}

/* 小程序 · 最近使用（基线 13 九格 / 29 四格） */
export const MINI_RECENT: MiniAppItem[] = [
  { name: "班级助手", icon: "grid", tone: "brand" },
  { name: "云文档", icon: "file", tone: "link" },
  { name: "我的花园", icon: "image", tone: "warning" },
  { name: "群收集", icon: "checkCircle", tone: "brand" },
  { name: "音乐台", icon: "video", tone: "link" },
  { name: "AI 助手", icon: "at", tone: "link" },
  { name: "投票", icon: "check", tone: "brand" },
  { name: "咖啡券", icon: "bookmark", tone: "warning" },
  { name: "代码仓", icon: "plugin", tone: "danger" },
];

/* 小程序 · 我的常用 */
export const MINI_MINE: MiniAppItem[] = [
  { name: "城市博物馆", icon: "article", tone: "warning" },
  { name: "云文档", icon: "file", tone: "link" },
  { name: "表单收集", icon: "folder", tone: "brand" },
  { name: "协作表格", icon: "grid", tone: "brand" },
  { name: "在线表格", icon: "box", tone: "link" },
  { name: "云文档", icon: "checkCircle", tone: "warning" },
  { name: "班级助手", icon: "grid", tone: "brand" },
  { name: "后勤服务", icon: "bell", tone: "danger" },
  { name: "云助手", icon: "link", tone: "link" },
];

export interface MiniGameItem {
  name: string;
  sub: string;
  rank?: boolean;
  tag: string;
  icon: string;
}

/* 小程序 · 小游戏（基线 13 六款 / 29 四款） */
export const MINI_GAMES: MiniGameItem[] = [
  { name: "海岛经营", sub: "PC小游戏榜第8名", rank: true, tag: "新游", icon: "image" },
  { name: "军团策略", sub: "策略 塔防", tag: "新游", icon: "play" },
  { name: "修行之路", sub: "畅销榜第9名", rank: true, tag: "新游", icon: "video" },
  { name: "工匠小能手", sub: "13.6万人推荐", tag: "新游", icon: "box" },
  { name: "斗气大陆", sub: "1.3万人推荐", tag: "IP授权", icon: "video" },
  { name: "魂将破晓", sub: "角色 回合", tag: "新游", icon: "play" },
];

/* 小程序 · 政务民生（基线 13/29 底部露出的分组） */
export const MINI_GOV: MiniAppItem[] = [
  { name: "政务服务", icon: "account", tone: "brand" },
  { name: "社保查询", icon: "storage", tone: "link" },
  { name: "公积金", icon: "file", tone: "warning" },
  { name: "医保凭证", icon: "checkCircle", tone: "brand" },
  { name: "交通出行", icon: "phone", tone: "link" },
  { name: "生活缴费", icon: "at", tone: "danger" },
];

/* 内容号 · 常看的号（基线 06 顶部横排） */
export interface ArticleSource {
  name: string;
  initial: string;
  tone: Tone;
  dot?: boolean;
}

export const ARTICLE_SOURCES: ArticleSource[] = [
  { name: "都市晨报", initial: "都", tone: "danger", dot: true },
  { name: "前沿科技", initial: "前", tone: "warning", dot: true },
  { name: "周末观察", initial: "周", tone: "danger", dot: true },
  { name: "数据笔记", initial: "数", tone: "link" },
  { name: "协作工作台", initial: "协", tone: "brand", dot: true },
];

/* 内容号 · 文章卡片（基线 06 列表） */
export interface ArticleItem {
  id: string;
  source: string;
  initial: string;
  tone: Tone;
  time: string;
  title: string;
  more?: string;
  ad?: boolean;
  unread?: boolean;
  thumb?: string;
}

export const ARTICLES: ArticleItem[] = [
  {
    id: "a1",
    source: "前沿科技观察",
    initial: "前",
    tone: "danger",
    time: "2小时前",
    title: "芯片管制收紧，汽车智驾可能成为第一批受害者",
    more: "余下 1 篇",
    unread: true,
    thumb: "image",
  },
  {
    id: "a2",
    source: "都市快报",
    initial: "都",
    tone: "danger",
    time: "13小时前",
    title: "镜头对准女性私密部位，“看了很不舒服”；品牌紧急道歉：AI 自动生成，视频已下架",
    more: "余下 1 篇",
    unread: true,
    thumb: "video",
  },
  {
    id: "a3",
    source: "智能办公助手",
    initial: "智",
    tone: "brand",
    time: "",
    title: "智能办公下载 PC 客户端送 28 元会员！！",
    ad: true,
    thumb: "image",
  },
  {
    id: "a4",
    source: "周末观察",
    initial: "周",
    tone: "danger",
    time: "昨天",
    title: "老师怕被坑，作者怕被挂名，学校怕查不清：发论文多了道“槛”",
    more: "余下 1 篇",
    thumb: "image",
  },
  {
    id: "a5",
    source: "AI 助手",
    initial: "AI",
    tone: "brand",
    time: "18小时前",
    title: "AI 助手笔记年度民间使用报告",
    thumb: "image",
  },
];

/* 内容号 · 左列会话（基线 06 左栏：内容号选中 + 最近会话） */
export interface ArticleListRow {
  id: string;
  name: string;
  initial: string;
  sub: string;
  time: string;
  badge?: number;
  selected?: boolean;
}

export const ARTICLE_LIST_ROWS: ArticleListRow[] = [
  { id: "al0", name: "内容号", initial: "内", sub: "前沿科技观察：芯片管制收紧…", time: "21:22", selected: true },
  { id: "al1", name: "文件传输助手", initial: "文", sub: "https://craft.example.com/m/", time: "11/29" },
  { id: "al2", name: "妙手协作群", initial: "妙", sub: "“SZH-阿里 客如云&千问办公”…", time: "20:39" },
  { id: "al3", name: "服务通知", initial: "服", sub: "信用卡账单已出，点击查看…", time: "19:22" },
  { id: "al4", name: "体验交流群", initial: "懂", sub: "不可思议：[链接] 能用我的参…", time: "05:30" },
  { id: "al5", name: "培训二班", initial: "P", sub: "“半岛茶”邀请“墨染画卷200…", time: "04:57" },
  { id: "al6", name: "Bear", initial: "B", sub: "[链接]《今天是太阳雨》第24…", time: "04:43" },
  { id: "al7", name: "临时连接", initial: "O", sub: "孤星：有些是临时连接，不需…", time: "昨天 23:20" },
  { id: "al8", name: "Seven @北京飞…", initial: "S", sub: "老师，其实很多人不是不想用…", time: "昨天 22:51", badge: 2 },
  { id: "al9", name: "妈妈", initial: "妈", sub: "你那衣服太薄了", time: "昨天 17:40" },
];

/* 发现设置弹窗 · 左侧导航（基线 12） */
export const SETTINGS_NAV = [
  { id: "account", name: "账号与存储", icon: "account" },
  { id: "general", name: "通用", icon: "gear" },
  { id: "shortcut", name: "快捷键", icon: "keyboard" },
  { id: "notify", name: "通知", icon: "bell" },
  { id: "plugin", name: "插件", icon: "plugin" },
  { id: "about", name: "关于", icon: "info" },
];
