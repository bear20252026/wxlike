/** Neutral demo fixtures for the Windows shell (no real brand, no real user data). */
export interface ChatItem {
  id: string;
  name: string;
  preview: string;
  time: string;
  unread?: number;
  muted?: boolean;
  type?: "single" | "group" | "official" | "service" | "file";
  draft?: boolean;
}

export const CHATS: ChatItem[] = [
  { id: "c1", name: "ClawBot AI", preview: "", time: "", type: "single" },
  { id: "c2", name: "天安门城楼参观预约", preview: "", time: "", muted: true, type: "official" },
  { id: "c3", name: "乐考2026届高三火箭班", preview: "", time: "", type: "group" },
  { id: "c4", name: "Bear", preview: "[草稿] [图片]", time: "21:41", draft: true, type: "single" },
  { id: "c5", name: "公众号", preview: "[20条] 南方周末：凌晨求助的…", time: "21:28", unread: 1, type: "official" },
  { id: "c6", name: "文件传输助手", preview: "https://craft.qq.com/m/", time: "11/29", type: "file" },
  { id: "c7", name: "妙手（CatPaw）…", preview: "“SZH-阿里 客如云&千问办公”…", time: "20:39", unread: 3, type: "group" },
  { id: "c8", name: "服务号", preview: "招商银行信用卡-急用钱别慌…", time: "19:22", unread: 1, type: "service" },
  { id: "c9", name: "懂了鸭用户体验@群", preview: "不可思议：[链接] 能用我的参…", time: "05:30", type: "group" },
  { id: "c10", name: "PPT夜校培训班", preview: "“半岛茶”邀请“墨染画卷200…", time: "04:57", type: "group" },
  { id: "c11", name: "OrcaTerm交…", preview: "孤星：有些是临时连接，不需…", time: "昨天 23:20", muted: true, type: "group" },
  { id: "c12", name: "Seven @北京飞…", preview: "老师，其实很多人不是不想用…", time: "昨天 22:51", unread: 2, type: "group" },
  { id: "c13", name: "妈妈", preview: "你那衣服太薄了", time: "昨天 17:40", type: "single" },
];

export const GROUP_MEMBERS = [
  "妙手0…", "CatPa…", "客服助…", "风轻云…", "张宇婷", "陈胜", "童", "文仔", "百事可…", "王刚",
  "志荣", "八一…", "lkn", "Mr.T …",
];

export const CONTACTS = {
  新的朋友: 2,
  群聊: 9,
  标签: 0,
  公众号: 6,
};

export const CONTACT_GROUPS: { letter: string; people: { name: string; sub?: string }[] }[] = [
  { letter: "B", people: [{ name: "Bear", sub: "WxLike 账号" }, { name: "百事可乐", sub: "" }] },
  { letter: "C", people: [{ name: "陈胜" }, { name: "CatPaw 客服" }] },
  { letter: "L", people: [{ name: "乐考火箭班" }, { name: "林曦" }] },
  { letter: "M", people: [{ name: "妈妈" }, { name: "Mr.T" }] },
  { letter: "W", people: [{ name: "王刚" }, { name: "文仔" }] },
  { letter: "Z", people: [{ name: "张宇婷" }, { name: "志荣" }] },
];

export const FAVORITES = [
  { id: "recent", name: "最近使用", icon: "clock" },
  { id: "link", name: "链接", icon: "link" },
  { id: "media", name: "图片与视频", icon: "image" },
  { id: "file", name: "文件", icon: "file" },
  { id: "chat", name: "聊天记录", icon: "chat" },
  { id: "voice", name: "语音", icon: "mic" },
  { id: "channels", name: "视频号", icon: "video" },
  { id: "mini", name: "小程序", icon: "grid" },
];

export const FAVORITE_LINKS = [
  { title: "WxLike 桌面端设计说明 v5", source: "WxLike 团队", tag: "链接", time: "12/07" },
  { title: "构建可维护的跨端 UI 令牌体系", source: "设计系统笔记", tag: "链接", time: "12/07" },
  { title: "Windows 高 DPI 截图对照方法", source: "工程博客", tag: "链接", time: "12/06" },
  { title: "桌面端窗口记忆与贴靠行为整理", source: "产品文档", tag: "链接", time: "12/05" },
  { title: "深色主题对比度检查清单", source: "可访问性小组", tag: "链接", time: "12/04" },
  { title: "托盘与通知的最佳实践", source: "系统集成指南", tag: "链接", time: "12/03" },
];

export const DISCOVER = [
  { id: "moments", name: "朋友圈", icon: "image" },
  { id: "channels", name: "视频号", icon: "video" },
  { id: "search", name: "搜一搜", icon: "search" },
  { id: "games", name: "游戏", icon: "play" },
  { id: "mini", name: "小程序", icon: "grid" },
];

export const MINI_APPS = {
  recent: [
    { name: "用车服务", sub: "出行" },
    { name: "快递助手", sub: "生活" },
    { name: "会议预约", sub: "办公" },
    { name: "表单收集", sub: "效率" },
    { name: "天气日历", sub: "工具" },
    { name: "记账本", sub: "财务" },
  ],
  mine: [
    { name: "我的收藏夹", sub: "收藏" },
    { name: "团队看板", sub: "协作" },
    { name: "设计稿预览", sub: "设计" },
  ],
};

export const ARTICLES = [
  { title: "桌面客户端的多主题实现方式", source: "WxLike 设计", time: "今天", unread: true },
  { title: "为什么窗口记忆比想象中难", source: "工程手记", time: "昨天", unread: true },
  { title: "一次真实的像素对齐复盘", source: "设计系统小组", time: "12/06", unread: false },
  { title: "从截图到令牌：视觉基线的落地", source: "WxLike 设计", time: "12/05", unread: false },
  { title: "深色模式不是反色", source: "可访问性小组", time: "12/04", unread: false },
];

export const MOMENTS = [
  { who: "Bear", text: "今天把 Windows 版的窗口记忆跑通了，窄窗 360×560 也不塌。", time: "10 分钟前", likes: 3 },
  { who: "张宇婷", text: "整理了一版深色主题的对比度清单，文字对比度都过 4.5。", time: "1 小时前", likes: 5 },
  { who: "陈胜", text: "顺手把右栏成员抽屉的动效统一成 120ms。", time: "3 小时前", likes: 1 },
];

export const GROUP_INFO = {
  name: "妙手（CatPaw）用户交流群11（157）",
  announcement: "CatPaw 用户交流群公告",
  remark: "群聊的备注仅自己可见",
  myNick: "Bear",
};

export interface Msg {
  id: string;
  who?: string;
  text?: string;
  self?: boolean;
  system?: boolean;
  time?: string;
}

export const MESSAGES: Msg[] = [
  { id: "m0", system: true, text: "17:56" },
  { id: "m1", who: "哈吉咪面", text: "这个流程我按昨天的版本又跑了一遍，还是卡在第二步。", self: false },
  { id: "m2", who: "奋斗的小白", text: "可以中断，让他自己回忆并继续打工", self: false },
  { id: "m3", who: "哈吉咪面", text: "那个中断的点不了", self: false },
  { id: "m4", system: true, text: "19:33" },
  { id: "m5", system: true, text: "“泓水老张”通过扫描“妙手007@美团”分享的二维码加入群聊" },
  { id: "m6", system: true, text: "19:41" },
  { id: "m7", system: true, text: "“T”通过扫描“妙手007@美团”分享的二维码加入群聊" },
  { id: "m8", system: true, text: "20:39" },
  { id: "m9", system: true, text: "“SZH-阿里 客如云&千问办公”通过扫描“妙手007@美团”分享的二维码加入群聊" },
];

export const SELF_MSGS: Msg[] = [
  { id: "s1", system: true, text: "21:38" },
  { id: "s2", who: "Bear", text: "Windows 版的视觉基线我看过了，按 35 张图来。", self: true },
  { id: "s3", who: "ClawBot AI", text: "收到。先出 token 表、断点和页面×主题×断点矩阵，再分组实现。", self: false },
  { id: "s4", who: "Bear", text: "深色不要简单反色，保持层级和品牌绿。", self: true },
  { id: "s5", who: "ClawBot AI", text: "明白，窗口记忆、边缘缩放、双击最大化、F11 都会一起做。", self: false },
];

export const SHORTCUTS = [
  { name: "发送消息", keys: ["Enter"] },
  { name: "换行", keys: ["Shift", "Enter"] },
  { name: "搜索", keys: ["Ctrl", "F"] },
  { name: "截图", keys: ["Alt", "A"] },
  { name: "打开设置", keys: ["Ctrl", ","] },
  { name: "全屏", keys: ["F11"] },
  { name: "锁定", keys: ["Ctrl", "L"] },
];
