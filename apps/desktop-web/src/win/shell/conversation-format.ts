/**
 * 会话列表时间格式化（新桌面壳 win/shell 专用）。
 *
 * 沿用 `win/data.ts` fixture 里的微信风格：
 *   今天 HH:MM；昨天「昨天 HH:MM」；今年 M/D；跨年 YYYY/M/D。
 * 真实 `Conversation.last_at_ms` 是字符串化的毫秒时间戳（service 归一化保留原样），
 * 这里同时兼容数字、数字字符串与可被 Date 解析的字符串。
 */

function pad2(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

export function formatChatTime(value: string | number | null | undefined): string {
  if (value === null || value === undefined || value === "") return "";

  let date: Date;
  if (typeof value === "number") {
    date = new Date(value);
  } else if (/^\d+$/.test(value.trim())) {
    date = new Date(Number(value));
  } else {
    date = new Date(value);
  }
  if (Number.isNaN(date.getTime())) {
    // 后端若直接给了展示字符串（如 "昨天 23:20"），原样展示，不吞信息。
    return typeof value === "string" ? value : "";
  }

  const now = new Date();
  const sameDay = date.toDateString() === now.toDateString();
  if (sameDay) {
    return `${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
  }

  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  if (date.toDateString() === yesterday.toDateString()) {
    return `昨天 ${pad2(date.getHours())}:${pad2(date.getMinutes())}`;
  }

  if (date.getFullYear() === now.getFullYear()) {
    return `${date.getMonth() + 1}/${date.getDate()}`;
  }
  return `${date.getFullYear()}/${date.getMonth() + 1}/${date.getDate()}`;
}
