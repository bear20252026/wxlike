/**
 * 钱包页（对齐截图 attachment_1797088373_1 设计意图）。
 *
 * 白底分组列表 + 灰带分隔；每行 24dp 细线彩色图标 + 标题 + 右侧数值/chevron。
 *
 * 数据红线：
 * - 「零钱」右侧余额只来自 walletBalance.available（字符串分），无数据显示 —，
 *   绝不照图填 ¥29.72；
 * - 「零钱通」收益率 1.01% 等无真实接口，**不展示收益率**，置灰标「未接入」；
 * - 银行卡/亲属卡/支付分/支付设置/身份信息/客服中心当前无后端能力，统一置灰；
 * - 站内已实现的转账/红包保留可用入口。
 */
import { useEffect, useMemo, useState } from "react";
import {
  CircleDollarSign,
  ArrowLeftRight,
  Gift,
  Gem,
  CreditCard,
  Users,
  BadgeCheck,
  Settings,
  IdCard,
  Headphones,
  ChevronRight,
  type LucideIcon,
} from "lucide-react";
import {
  createCommerceClient,
  commerceErrorText,
  formatMoney,
  type CommerceClient,
  type WalletBalance,
} from "../../service/commerce";
import { getWinCoreClient } from "../../service/singleton";
import { moneyColors, moneyStyles } from "./money-theme";

export interface WalletPageProps {
  client?: CommerceClient;
  onBack?: () => void;
  onOpenBill?: () => void;
  onTransfer?: () => void;
  onRedPacket?: () => void;
}

interface WalletRow {
  key: string;
  label: string;
  icon: LucideIcon;
  color: string;
  available: boolean;
  /** 右侧真实值（仅零钱）。 */
  value?: string;
  action?: "bill" | "transfer" | "redpacket";
  /** 置灰行右侧说明。 */
  disabledHint?: string;
}

export function WalletPage({ client: clientProp, onBack, onOpenBill, onTransfer, onRedPacket }: WalletPageProps) {
  const client = useMemo(() => clientProp ?? createCommerceClient(getWinCoreClient()), [clientProp]);
  const [balance, setBalance] = useState<WalletBalance | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    client
      .walletBalance("CNY")
      .then((b) => alive && setBalance(b))
      .catch((e) => alive && setError(commerceErrorText(e)));
    return () => {
      alive = false;
    };
  }, [client]);

  const group1: WalletRow[] = [
    {
      key: "cash",
      label: "零钱",
      icon: CircleDollarSign,
      color: "#F5B400",
      available: true,
      value: balance ? formatMoney(balance.available) : error ? "不可用" : "—",
      action: "bill",
    },
    { key: "transfer", label: "转账", icon: ArrowLeftRight, color: moneyColors.switchOn, available: true, action: "transfer" },
    { key: "redpacket", label: "红包", icon: Gift, color: moneyColors.red, available: true, action: "redpacket" },
    { key: "lingqiantong", label: "零钱通", icon: Gem, color: "#F5B400", available: false, disabledHint: "未接入" },
    { key: "bankcard", label: "银行卡", icon: CreditCard, color: "#3B9BFF", available: false, disabledHint: "未接入" },
    { key: "family", label: "亲属卡", icon: Users, color: "#F59E0B", available: false, disabledHint: "未接入" },
  ];

  const group2: WalletRow[] = [
    { key: "score", label: "支付分", icon: BadgeCheck, color: moneyColors.switchOn, available: false, disabledHint: "未接入" },
    { key: "settings", label: "支付设置", icon: Settings, color: "#3B9BFF", available: false, disabledHint: "未接入" },
    { key: "identity", label: "身份信息", icon: IdCard, color: "#3B9BFF", available: false, disabledHint: "未接入" },
    { key: "service", label: "客服中心", icon: Headphones, color: moneyColors.switchOn, available: false, disabledHint: "未接入" },
  ];

  function handle(row: WalletRow) {
    if (!row.available) return;
    if (row.action === "bill") onOpenBill?.();
    if (row.action === "transfer") onTransfer?.();
    if (row.action === "redpacket") onRedPacket?.();
  }

  return (
    <div style={moneyStyles.page} data-testid="wallet-page">
      <div style={moneyStyles.navBar}>
        <button type="button" style={moneyStyles.navBtn} onClick={onBack}>‹ 返回</button>
        <span style={moneyStyles.navTitle}>钱包</span>
        <button type="button" style={moneyStyles.navBtn} onClick={onOpenBill} data-testid="wallet-open-bill">
          账单
        </button>
      </div>

      <div style={moneyStyles.body}>
        <div style={{ ...moneyStyles.card, padding: "4px 16px" }}>
          {group1.map((row, i) => (
            <WalletRowView key={row.key} row={row} last={i === group1.length - 1} onClick={() => handle(row)} />
          ))}
        </div>

        <div style={{ height: 10, background: moneyColors.pageBg, margin: "4px -12px" }} />

        <div style={{ ...moneyStyles.card, padding: "4px 16px" }}>
          {group2.map((row, i) => (
            <WalletRowView key={row.key} row={row} last={i === group2.length - 1} onClick={() => handle(row)} />
          ))}
        </div>

        {error && <div style={moneyStyles.bannerError}>{error}</div>}
        <div style={{ ...moneyStyles.caption, padding: "8px 4px", lineHeight: 1.6 }}>
          零钱余额来自钱包接口；零钱通收益率、银行卡、亲属卡、支付分、支付设置、身份信息、客服中心当前无后端能力，已置灰。
        </div>
      </div>
    </div>
  );
}

function WalletRowView({ row, last, onClick }: { row: WalletRow; last: boolean; onClick: () => void }) {
  const Icon = row.icon;
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={!row.available}
      data-testid={`wallet-row-${row.key}`}
      style={{
        width: "100%",
        display: "flex",
        alignItems: "center",
        gap: 14,
        padding: "15px 0",
        border: "none",
        borderBottom: last ? "none" : `1px solid ${moneyColors.hair}`,
        background: "transparent",
        cursor: row.available ? "pointer" : "not-allowed",
        opacity: row.available ? 1 : 0.5,
        textAlign: "left",
      }}
    >
      <Icon size={24} strokeWidth={1.7} color={row.color} />
      <span style={{ fontSize: 16, color: moneyColors.ink }}>{row.label}</span>
      <span style={{ marginLeft: "auto", display: "flex", alignItems: "center", gap: 6, color: moneyColors.ink2, fontSize: 15, fontVariantNumeric: "tabular-nums" }}>
        {row.value ?? row.disabledHint}
        {row.available && <ChevronRight size={18} color={moneyColors.chevron} />}
      </span>
    </button>
  );
}
