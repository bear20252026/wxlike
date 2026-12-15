/**
 * 钱包/转账/红包视觉令牌（Windows 与 Android `WxColor`/`WxType` 同源）。
 * 不引入第二套设计语言：色值、字号、圆角语义与 apps/mobile-android 的
 * ui/v2/theme 保持一致；桌面壳仅把 dp 映射为 px（1:1 近似）。
 */
import type { CSSProperties } from "react";

export const moneyColors = {
  switchOn: "#07C160", // 微信绿（转账主按钮/收款）
  red: "#FA5151", // 红包红
  pageBg: "#EEEEEE",
  white: "#FFFFFF",
  ink: "#191919",
  ink2: "#7D7D7D",
  ink3: "#B2B2B2",
  hair: "#F0F0F0",
  field: "#F2F2F2",
  blueGray: "#6383A7",
  chevron: "#B2B2B2",
  link: "#576B95",
  switchOff: "#E5E5E5",
  mask: "rgba(0,0,0,0.5)",
  greenSoft: "#5BBE6C",
  placeholder: "#CED4DA",
  bubble: "#95EC69",
  gold: "#F9D9A8", // 红包封面暖金（仅封面装饰）
} as const;

export const moneyRadius = {
  card: 12,
  button: 6,
  sheet: 16,
  avatar: 8,
} as const;

export const moneyFont = {
  title: 17,
  body: 15,
  sub: 13,
  caption: 12,
  amount: 34,
} as const;

export const moneyStyles: Record<string, CSSProperties> = {
  page: {
    position: "absolute",
    inset: 0,
    background: moneyColors.pageBg,
    color: moneyColors.ink,
    fontFamily:
      '-apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif',
    display: "flex",
    flexDirection: "column",
    overflow: "hidden",
  },
  navBar: {
    height: 48,
    flex: "0 0 48px",
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    padding: "0 12px",
    background: moneyColors.white,
    borderBottom: `1px solid ${moneyColors.hair}`,
  },
  navTitle: { fontSize: moneyFont.title, fontWeight: 600, color: moneyColors.ink },
  navBtn: {
    border: "none",
    background: "transparent",
    color: moneyColors.ink,
    fontSize: moneyFont.body,
    cursor: "pointer",
    padding: "6px 8px",
  },
  body: { flex: 1, overflowY: "auto", padding: "12px" },
  card: {
    background: moneyColors.white,
    borderRadius: moneyRadius.card,
    padding: "16px",
    marginBottom: "12px",
  },
  row: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
    padding: "14px 0",
    borderBottom: `1px solid ${moneyColors.hair}`,
  },
  rowLast: { borderBottom: "none" },
  rowLabel: { fontSize: moneyFont.body, color: moneyColors.ink },
  rowValue: { fontSize: moneyFont.body, color: moneyColors.ink2, textAlign: "right" },
  primaryBtn: {
    width: "100%",
    height: 48,
    border: "none",
    borderRadius: moneyRadius.button,
    background: moneyColors.switchOn,
    color: "#fff",
    fontSize: moneyFont.title,
    fontWeight: 600,
    cursor: "pointer",
  },
  redBtn: {
    width: "100%",
    height: 48,
    border: "none",
    borderRadius: moneyRadius.button,
    background: moneyColors.red,
    color: "#fff",
    fontSize: moneyFont.title,
    fontWeight: 600,
    cursor: "pointer",
  },
  disabledBtn: { background: moneyColors.switchOff, color: "#fff", cursor: "not-allowed" },
  ghostBtn: {
    width: "100%",
    height: 44,
    border: `1px solid ${moneyColors.hair}`,
    borderRadius: moneyRadius.button,
    background: moneyColors.white,
    color: moneyColors.ink,
    fontSize: moneyFont.body,
    cursor: "pointer",
  },
  amountLine: {
    display: "flex",
    alignItems: "baseline",
    justifyContent: "center",
    gap: 4,
    padding: "18px 0 6px",
  },
  amountSymbol: { fontSize: 20, color: moneyColors.ink, fontWeight: 600 },
  amountValue: { fontSize: moneyFont.amount, color: moneyColors.ink, fontWeight: 600, fontVariantNumeric: "tabular-nums" },
  field: {
    width: "100%",
    border: "none",
    outline: "none",
    background: moneyColors.field,
    borderRadius: moneyRadius.button,
    padding: "12px 14px",
    fontSize: moneyFont.body,
    color: moneyColors.ink,
    boxSizing: "border-box",
  },
  banner: {
    borderRadius: moneyRadius.button,
    padding: "10px 12px",
    fontSize: moneyFont.sub,
    lineHeight: 1.5,
    marginBottom: 12,
  },
  bannerError: { background: "#FDECEC", color: moneyColors.red },
  bannerInfo: { background: "#EAF4FF", color: moneyColors.blueGray },
  bannerWarn: { background: "#FFF6E5", color: "#B26A00" },
  muted: { color: moneyColors.ink2, fontSize: moneyFont.sub },
  caption: { color: moneyColors.ink3, fontSize: moneyFont.caption },
  sheetMask: {
    position: "absolute",
    inset: 0,
    background: moneyColors.mask,
    display: "flex",
    alignItems: "flex-end",
    zIndex: 30,
  },
  sheet: {
    width: "100%",
    background: moneyColors.white,
    borderTopLeftRadius: moneyRadius.sheet,
    borderTopRightRadius: moneyRadius.sheet,
    padding: "16px 16px 24px",
    boxSizing: "border-box",
  },
  sheetTitle: { fontSize: moneyFont.body, fontWeight: 600, textAlign: "center", marginBottom: 12 },
  sheetAction: {
    width: "100%",
    height: 48,
    border: "none",
    background: moneyColors.white,
    borderBottom: `1px solid ${moneyColors.hair}`,
    fontSize: moneyFont.body,
    color: moneyColors.ink,
    cursor: "pointer",
  },
  keypad: {
    display: "grid",
    gridTemplateColumns: "repeat(3, 1fr)",
    gap: 1,
    background: moneyColors.hair,
    borderTop: `1px solid ${moneyColors.hair}`,
  },
  key: {
    height: 52,
    border: "none",
    background: moneyColors.white,
    fontSize: 22,
    color: moneyColors.ink,
    cursor: "pointer",
  },
  keyAction: { background: moneyColors.field, fontSize: moneyFont.body },
  avatar: {
    width: 44,
    height: 44,
    borderRadius: moneyRadius.avatar,
    background: moneyColors.blueGray,
    color: "#fff",
    display: "flex",
    alignItems: "center",
    justifyContent: "center",
    fontSize: 18,
    fontWeight: 600,
    flex: "0 0 auto",
  },
} as const;

/** 金额输入框只允许数字与一个小数点（不做浮点运算，仅约束输入字符）。 */
export function sanitizeAmountInput(raw: string): string {
  let s = raw.replace(/[^\d.]/g, "");
  const firstDot = s.indexOf(".");
  if (firstDot >= 0) {
    s = s.slice(0, firstDot + 1) + s.slice(firstDot + 1).replace(/\./g, "");
    const [i, f = ""] = s.split(".");
    s = `${i}.${f.slice(0, 2)}`;
  }
  return s;
}
