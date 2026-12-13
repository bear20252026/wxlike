/**
 * 二维码收款页（对齐截图 attachment_1797089335_0 设计意图：品牌黄底 + 白色大卡 + 个人收款码）。
 *
 * 能力现状（已审计 commerce http dispatch）：
 * - 后端**没有** `qrcode.personal` / `collection.code` 等个人收款码 ticket action；
 * - 现有 `payment.create` 是指定金额/收款方的订单支付 intent，不能作为「任意金额扫码收款」的个人码；
 * - 因此码区在无真实 ticket 时显示明确占位，**不画假二维码**；码中央头像与绿色勾必须叠在
 *   服务端签发、可真实扫码的码上，不能是前端装饰。
 *
 * 能先做真的部分：页面层级、姓名脱敏规则、真实头像渲染（由宿主注入 account）、
 * 无能力入口的诚实置灰与说明。姓名/头像缺失时显示空态，绝不照图填 Bear(**博)。
 */
import { QrCode, User, ChevronUp, Store, BadgeCheck, NotebookText, ImageDown, Settings2, MoreHorizontal } from "lucide-react";
import { moneyColors, moneyStyles } from "./money-theme";

export interface ReceiveAccount {
  /** 真实昵称/姓名（宿主从 identity.session.projection 或 relations.profile 注入）。 */
  displayName?: string;
  /** 真实头像 URL（仅渲染，不做本地持久化）。 */
  avatar?: string;
}

export interface ReceiveCodePageProps {
  account?: ReceiveAccount;
  onBack?: () => void;
}

/** 姓名脱敏：保留首字与末字，中间以 ** 替代；过短姓名只保留首字。 */
export function maskDisplayName(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return "";
  if (trimmed.length === 1) return trimmed;
  if (trimmed.length === 2) return `${trimmed[0]}*`;
  const head = trimmed.slice(0, Math.min(2, trimmed.length - 1));
  return `${head}**${trimmed[trimmed.length - 1]}`;
}

export function ReceiveCodePage({ account, onBack }: ReceiveCodePageProps) {
  const maskedName = account?.displayName ? maskDisplayName(account.displayName) : "";

  return (
    <div style={{ ...moneyStyles.page, background: "#F6B900" }} data-testid="receive-code-page">
      <div style={{ height: 48, flex: "0 0 48px", display: "flex", alignItems: "center", justifyContent: "space-between", padding: "0 12px", color: "#191919" }}>
        <button type="button" onClick={onBack} data-testid="receive-back" style={{ border: "none", background: "transparent", color: "#191919", fontSize: 22, cursor: "pointer", padding: "4px 8px" }}>‹</button>
        <span style={{ fontSize: 17, fontWeight: 600 }}>二维码收款</span>
        <span style={{ width: 28 }} />
      </div>

      <div style={{ flex: 1, overflowY: "auto", padding: "12px" }}>
        {/* 个人收款码白卡 */}
        <div style={{ background: moneyColors.white, borderRadius: 12, padding: "18px 16px 20px" }}>
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", paddingBottom: 14, borderBottom: `1px solid ${moneyColors.hair}` }}>
            <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
              <User size={24} color="#F6B900" strokeWidth={1.8} />
              <span style={{ fontSize: 18, fontWeight: 600 }}>个人收款码</span>
            </div>
            <ChevronUp size={20} color={moneyColors.ink3} />
          </div>

          {/* 真实姓名（脱敏）与真实头像；缺失即空态 */}
          <div style={{ display: "flex", flexDirection: "column", alignItems: "center", gap: 10, padding: "20px 0 8px" }}>
            {account?.avatar ? (
              <img
                src={account.avatar}
                alt="收款头像"
                data-testid="receive-avatar"
                style={{ width: 56, height: 56, borderRadius: 10, objectFit: "cover", border: `1px solid ${moneyColors.hair}` }}
              />
            ) : (
              <div style={{ width: 56, height: 56, borderRadius: 10, background: moneyColors.field, display: "flex", alignItems: "center", justifyContent: "center" }} data-testid="receive-avatar-empty">
                <User size={28} color={moneyColors.ink3} strokeWidth={1.6} />
              </div>
            )}
            <div style={{ fontSize: 19, fontWeight: 600, color: moneyColors.ink, minHeight: 26 }} data-testid="receive-name">
              {maskedName || "账户昵称未获取"}
            </div>
          </div>

          {/* 码区：无真实 qrcode.personal ticket 时占位，禁止假码 */}
          <div
            data-testid="receive-qr-placeholder"
            style={{
              margin: "12px auto 18px",
              width: 240,
              height: 240,
              border: `1.5px dashed ${moneyColors.placeholder}`,
              borderRadius: 12,
              display: "flex",
              flexDirection: "column",
              alignItems: "center",
              justifyContent: "center",
              gap: 10,
              padding: 18,
              textAlign: "center",
              background: moneyColors.pageBg,
            }}
          >
            <QrCode size={40} strokeWidth={1.5} color={moneyColors.ink3} />
            <div style={{ fontSize: 15, fontWeight: 600 }}>未接入收款码服务</div>
            <div style={{ fontSize: 12, color: moneyColors.ink2, lineHeight: 1.7 }}>
              个人收款码需服务端签发 <code>qrcode.personal</code> ticket（可刷新/可过期）。
              码中央头像与绿色勾必须叠加在真实可扫码上，当前不生成静态假码。
            </div>
          </div>

          {/* 收款设置 / 保存收款码 / 更多设置：无真实码前全部禁用 */}
          <div style={{ display: "flex", justifyContent: "space-around", paddingTop: 6 }}>
            <button type="button" disabled data-testid="receive-action-settings" title="待收款码服务接入" style={disabledAction}>
              <Settings2 size={17} />收款设置
            </button>
            <button type="button" disabled data-testid="receive-action-save" title="无真实收款码可保存" style={disabledAction}>
              <ImageDown size={17} />保存收款码
            </button>
            <button type="button" disabled data-testid="receive-action-more" title="待收款码服务接入" style={disabledAction}>
              <MoreHorizontal size={17} />更多设置
            </button>
          </div>

          {/* 扫码点单推广位：无经营能力，诚实置灰 */}
          <div data-testid="receive-promo-disabled" style={{ marginTop: 16, background: "#FFF6E5", borderRadius: 10, padding: "14px 14px", display: "flex", alignItems: "center", gap: 12, opacity: 0.7 }}>
            <QrCode size={26} color="#C88A12" strokeWidth={1.7} />
            <div style={{ flex: 1, fontSize: 13, color: "#8A6D1A", lineHeight: 1.6 }}>
              设置扫码点单，收款笔笔得「提现免费额度」（经营收款能力未接入，暂不可用）
            </div>
          </div>

          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", padding: "16px 2px 4px" }}>
            <span style={{ fontSize: 16 }}>收款小账本</span>
            <span style={{ color: moneyColors.ink3, fontSize: 13 }}>未接入 ›</span>
          </div>
        </div>

        {/* 经营收款码 */}
        <div style={{ background: moneyColors.white, borderRadius: 12, padding: "16px", marginTop: 12, display: "flex", alignItems: "center", justifyContent: "space-between" }} data-testid="receive-business-disabled">
          <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
            <Store size={22} color="#F6B900" strokeWidth={1.8} />
            <span style={{ fontSize: 17, fontWeight: 600 }}>经营收款码</span>
          </div>
          <span style={{ fontSize: 12, color: moneyColors.ink3 }}>未接入 ›</span>
        </div>

        {/* 官方收款码牌 */}
        <div style={{ background: "rgba(255,255,255,0.28)", borderRadius: 12, padding: "16px", marginTop: 12, display: "flex", alignItems: "center", gap: 12 }} data-testid="receive-official-disabled">
          <BadgeCheck size={26} color="#fff" strokeWidth={1.7} />
          <div style={{ flex: 1 }}>
            <div style={{ fontSize: 16, fontWeight: 600, color: "#191919" }}>
              官方收款码牌 <span style={{ background: moneyColors.red, color: "#fff", fontSize: 11, borderRadius: 4, padding: "1px 6px", marginLeft: 6 }}>NEW</span>
            </div>
            <div style={{ fontSize: 13, color: "#5C4A00", marginTop: 4 }}>1 元申请收款码（实物码牌/经营能力未接入）</div>
          </div>
          <NotebookText size={22} color="#5C4A00" strokeWidth={1.7} />
        </div>
      </div>
    </div>
  );
}

const disabledAction: React.CSSProperties = {
  border: "none",
  background: "transparent",
  color: moneyColors.ink3,
  fontSize: 14,
  cursor: "not-allowed",
  display: "flex",
  flexDirection: "column",
  alignItems: "center",
  gap: 5,
  padding: "4px 10px",
};
