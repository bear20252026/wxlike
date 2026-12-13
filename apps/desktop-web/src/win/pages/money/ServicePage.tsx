/**
 * 服务页（对齐截图 attachment_1797088373_0 设计意图）。
 *
 * 视觉：顶部绿色大卡（收付款 / 钱包），下方白卡分组（金融理财/生活服务/交通出行/购物消费），
 * 4 列网格、细线彩色图标（lucide 描边，不做实心填充/渐变底板）、标签居中、轻圆角留白。
 *
 * 红线（用户明确）：
 * - 钱包余额必须来自 walletBalance 真实接口；无数据显示 "—"，绝不照图填 ¥29.72。
 * - 没有后端能力的入口（收付款/理财/充值/出行等）一律置灰 + "未接入"，不许只画图标点亮。
 * - 已实现的站内能力（钱包/转账/红包）才允许点击跳转。
 */
import { useEffect, useMemo, useState } from "react";
import {
  CreditCard,
  TrendingUp,
  ShieldCheck,
  Smartphone,
  Zap,
  Wallet as WalletIcon,
  Building2,
  HeartHandshake,
  Stethoscope,
  Navigation,
  TrainFront,
  BedDouble,
  ShoppingBag,
  ScanLine,
  ArrowLeftRight,
  Gift,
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
import { moneyColors, moneyRadius, moneyStyles } from "./money-theme";

export interface ServicePageProps {
  client?: CommerceClient;
  onBack?: () => void;
  /** 进入钱包（零钱/账单/转账/红包）。 */
  onOpenWallet?: () => void;
  onOpenTransfer?: () => void;
  onOpenRedPacket?: () => void;
}

interface ServiceEntry {
  label: string;
  icon: LucideIcon;
  color: string;
  /** true=已有真实后端能力；false=置灰并标注未接入。 */
  available: boolean;
  /** available 时的点击动作 key。 */
  action?: "wallet" | "transfer" | "redpacket";
}

interface ServiceGroup {
  title: string;
  entries: ServiceEntry[];
}

const GROUPS: ServiceGroup[] = [
  {
    title: "金融理财",
    entries: [
      { label: "信用卡还款", icon: CreditCard, color: "#07C160", available: false },
      { label: "理财通", icon: TrendingUp, color: "#3B9BFF", available: false },
      { label: "保险服务", icon: ShieldCheck, color: "#F59E0B", available: false },
    ],
  },
  {
    title: "生活服务",
    entries: [
      { label: "手机充值", icon: Smartphone, color: "#3B9BFF", available: false },
      { label: "生活缴费", icon: Zap, color: "#07C160", available: false },
      { label: "充值", icon: WalletIcon, color: "#3B9BFF", available: false },
      { label: "城市服务", icon: Building2, color: "#07C160", available: false },
      { label: "腾讯公益", icon: HeartHandshake, color: "#FA5151", available: false },
      { label: "医疗健康", icon: Stethoscope, color: "#F59E0B", available: false },
    ],
  },
  {
    title: "交通出行",
    entries: [
      { label: "出行服务", icon: Navigation, color: "#3B9BFF", available: false },
      { label: "火车票机票", icon: TrainFront, color: "#07C160", available: false },
      { label: "酒店民宿", icon: BedDouble, color: "#07C160", available: false },
    ],
  },
  {
    title: "购物消费",
    entries: [
      { label: "购物", icon: ShoppingBag, color: "#FA5151", available: false },
    ],
  },
];

export function ServicePage({ client: clientProp, onBack, onOpenWallet, onOpenTransfer, onOpenRedPacket }: ServicePageProps) {
  const client = useMemo(() => clientProp ?? createCommerceClient(getWinCoreClient()), [clientProp]);
  const [balance, setBalance] = useState<WalletBalance | null>(null);
  const [balanceError, setBalanceError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    client
      .walletBalance("CNY")
      .then((b) => alive && setBalance(b))
      .catch((e) => alive && setBalanceError(commerceErrorText(e)));
    return () => {
      alive = false;
    };
  }, [client]);

  function handleEntry(e: ServiceEntry) {
    if (!e.available) {
      setNotice(`「${e.label}」暂未接入（BLOCKED）：当前桌面核心桥/后端无对应能力，不展示为可用。`);
      return;
    }
    if (e.action === "wallet") onOpenWallet?.();
    if (e.action === "transfer") onOpenTransfer?.();
    if (e.action === "redpacket") onOpenRedPacket?.();
  }

  return (
    <div style={moneyStyles.page} data-testid="service-page">
      <div style={moneyStyles.navBar}>
        <button type="button" style={moneyStyles.navBtn} onClick={onBack}>‹ 返回</button>
        <span style={moneyStyles.navTitle}>服务</span>
        <span style={{ width: 48 }} />
      </div>

      <div style={moneyStyles.body}>
        {/* 顶部绿色大卡：收付款 / 钱包 */}
        <div
          style={{
            borderRadius: moneyRadius.card,
            background: moneyColors.switchOn,
            color: "#fff",
            display: "grid",
            gridTemplateColumns: "1fr 1fr",
            padding: "22px 0",
            marginBottom: 12,
          }}
        >
          <button
            type="button"
            onClick={() => setNotice("「收付款」扫码/付款码依赖外部支付与扫码能力，当前 BLOCKED，未接入。")}
            data-testid="service-pay-qr"
            style={{ border: "none", background: "transparent", color: "#fff", cursor: "pointer", display: "flex", flexDirection: "column", alignItems: "center", gap: 8 }}
          >
            <ScanLine size={34} strokeWidth={1.6} />
            <span style={{ fontSize: 16 }}>收付款</span>
          </button>
          <button
            type="button"
            onClick={onOpenWallet}
            data-testid="service-wallet"
            style={{ border: "none", background: "transparent", color: "#fff", cursor: "pointer", display: "flex", flexDirection: "column", alignItems: "center", gap: 8 }}
          >
            <WalletIcon size={34} strokeWidth={1.6} />
            <span style={{ fontSize: 16 }}>钱包</span>
            {/* 余额只来自真实接口；加载失败/无数据显示 —，不造假数 */}
            <span style={{ fontSize: 13, opacity: 0.92, fontVariantNumeric: "tabular-nums" }} data-testid="service-wallet-balance">
              {balance ? formatMoney(balance.available) : balanceError ? "余额不可用" : "—"}
            </span>
          </button>
        </div>

        {/* 站内已实现能力入口（真实可用） */}
        <div style={moneyStyles.card}>
          <div style={{ display: "grid", gridTemplateColumns: "repeat(4,1fr)", gap: 8 }}>
            <EnabledEntry icon={ArrowLeftRight} color={moneyColors.switchOn} label="转账" onClick={onOpenTransfer} testid="service-transfer" />
            <EnabledEntry icon={Gift} color={moneyColors.red} label="红包" onClick={onOpenRedPacket} testid="service-redpacket" />
          </div>
        </div>

        {notice && (
          <div style={moneyStyles.bannerWarn} data-testid="service-notice" onClick={() => setNotice(null)}>
            {notice}（点击关闭）
          </div>
        )}

        {GROUPS.map((group) => (
          <div key={group.title} style={moneyStyles.card}>
            <div style={{ color: moneyColors.ink2, fontSize: 14, marginBottom: 14 }}>{group.title}</div>
            <div style={{ display: "grid", gridTemplateColumns: "repeat(4,1fr)", rowGap: 18, columnGap: 8 }}>
              {group.entries.map((e) => (
                <button
                  key={e.label}
                  type="button"
                  onClick={() => handleEntry(e)}
                  data-testid={`service-entry-${e.label}`}
                  style={{
                    border: "none",
                    background: "transparent",
                    cursor: "pointer",
                    display: "flex",
                    flexDirection: "column",
                    alignItems: "center",
                    gap: 7,
                    opacity: e.available ? 1 : 0.45,
                  }}
                >
                  <e.icon size={26} strokeWidth={1.7} color={e.color} />
                  <span style={{ fontSize: 13, color: moneyColors.ink, textAlign: "center", lineHeight: 1.25 }}>{e.label}</span>
                  {!e.available && <span style={{ fontSize: 10, color: moneyColors.ink3 }}>未接入</span>}
                </button>
              ))}
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}

function EnabledEntry({
  icon: Icon,
  color,
  label,
  onClick,
  testid,
}: {
  icon: LucideIcon;
  color: string;
  label: string;
  onClick?: () => void;
  testid: string;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      data-testid={testid}
      style={{ border: "none", background: "transparent", cursor: "pointer", display: "flex", flexDirection: "column", alignItems: "center", gap: 7 }}
    >
      <Icon size={26} strokeWidth={1.7} color={color} />
      <span style={{ fontSize: 13, color: moneyColors.ink }}>{label}</span>
    </button>
  );
}
