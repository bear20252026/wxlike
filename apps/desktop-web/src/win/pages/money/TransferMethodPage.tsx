/**
 * 转账方式选择页（对齐截图 attachment_1797089335_1 设计意图：白底 + 绿色细线图标 + 两入口 + 底部手机号收款设置）。
 *
 * 能力现状（已审计 commerce http dispatch 与 cards.rs）：
 * - 站内转账 `transfer.prepare/create` 仅接受 `payee_id`（站内用户），**没有**向银行卡转账的 action；
 *   `card.bind/list/unbind` 只保存供应商令牌与掩码卡（cards.rs 明确不落 PAN/CVV），服务于充值/提现，
 *   不构成「转账到对方银行账户」通道；
 * - **没有**手机号→用户解析、也没有手机号收款设置 action；
 * 因此两个入口与底部设置点击后只展示「缺失能力层 + 所需契约」，不进入任何造假成功的表单。
 */
import { useState } from "react";
import { CreditCard, Smartphone, ChevronRight, X, PhoneCall } from "lucide-react";
import { moneyColors, moneyStyles } from "./money-theme";

export interface TransferMethodPageProps {
  onBack?: () => void;
}

type MethodKey = "bank" | "phone" | "phoneSetting" | null;

interface MissingInfo {
  title: string;
  body: string;
  contract: string;
}

const MISSING: Record<Exclude<MethodKey, null>, MissingInfo> = {
  bank: {
    title: "向银行卡转账 · 未接入",
    body: "当前转账仅支持站内收款人（transfer.prepare 的 payee_id）。后端没有「转账至对方银行账户」的通道；card.bind 仅保存掩码卡用于充值/提现，不能用于向他人银行卡出金。",
    contract:
      "待补契约：bank.transfer.prepare/create（入参：收款方姓名/卡号掩码或卡 token、金额 minor 字符串、币种、幂等键；出参：transfer_id、状态、预计到账；含风控与限额、失败码映射）。",
  },
  phone: {
    title: "向手机号转账 · 未接入",
    body: "当前没有手机号到站内用户的解析能力，也没有以手机号为收款方的转账路由，无法输入手机号后转账到对方零钱。",
    contract:
      "待补契约：contact.resolveByPhone（入参 phone、是否允许暴露；出参 user_id/脱敏昵称/头像）+ transfer.prepare 支持 phone 收款方；并需手机号收款授权与隐私同意。",
  },
  phoneSetting: {
    title: "手机号收款设置 · 未接入",
    body: "后端暂无手机号收款开关/绑定/解绑能力，无法在此开启「允许通过手机号向我转账」。",
    contract:
      "待补契约：phone.receive.set/get（入参 enabled、手机号验证 token；出参状态、脱敏手机号），含验证码校验、风控与撤回。",
  },
};

export function TransferMethodPage({ onBack }: TransferMethodPageProps) {
  const [active, setActive] = useState<MethodKey>(null);
  const info = active ? MISSING[active] : null;

  return (
    <div style={{ ...moneyStyles.page, background: moneyColors.white }} data-testid="transfer-method-page">
      <div style={moneyStyles.navBar}>
        <button type="button" style={moneyStyles.navBtn} onClick={onBack} data-testid="transfer-method-back">‹ 返回</button>
        <span style={moneyStyles.navTitle}>请选择转账方式</span>
        <span style={{ width: 40 }} />
      </div>

      <div style={{ flex: 1, overflowY: "auto", background: moneyColors.white }}>
        <MethodRow
          testId="method-bank"
          icon={<CreditCard size={26} strokeWidth={1.7} color={moneyColors.switchOn} />}
          title="向银行卡转账"
          sub="输入银行卡号，可转账至对方银行账户。"
          onClick={() => setActive("bank")}
        />
        <MethodRow
          testId="method-phone"
          icon={<Smartphone size={26} strokeWidth={1.7} color={moneyColors.switchOn} />}
          title="向手机号转账"
          sub="输入手机号，可转账至对方微信零钱。"
          onClick={() => setActive("phone")}
        />
      </div>

      <div style={{ padding: "18px 0 28px", textAlign: "center" }}>
        <button
          type="button"
          data-testid="method-phone-setting"
          onClick={() => setActive("phoneSetting")}
          style={{ border: "none", background: "transparent", color: moneyColors.link, fontSize: 15, cursor: "pointer" }}
        >
          <PhoneCall size={15} style={{ verticalAlign: -2, marginRight: 6 }} />
          手机号收款设置
        </button>
      </div>

      {info && (
        <div style={moneyStyles.sheetMask} data-testid="transfer-method-missing" onClick={() => setActive(null)}>
          <div style={moneyStyles.sheet} onClick={(e) => e.stopPropagation()}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 10 }}>
              <span style={{ fontSize: 16, fontWeight: 700 }}>{info.title}</span>
              <button type="button" onClick={() => setActive(null)} aria-label="关闭" style={{ border: "none", background: "transparent", cursor: "pointer", color: moneyColors.ink2 }}>
                <X size={20} />
              </button>
            </div>
            <p style={{ fontSize: 14, color: moneyColors.ink, lineHeight: 1.7, margin: "0 0 12px" }}>{info.body}</p>
            <div style={{ background: moneyColors.field, borderRadius: 8, padding: "10px 12px", fontSize: 12, color: moneyColors.ink2, lineHeight: 1.7, marginBottom: 16 }}>
              {info.contract}
            </div>
            <button type="button" style={moneyStyles.primaryBtn} onClick={() => setActive(null)} data-testid="transfer-method-missing-ok">
              我知道了
            </button>
          </div>
        </div>
      )}
    </div>
  );
}

function MethodRow({ testId, icon, title, sub, onClick }: { testId: string; icon: React.ReactNode; title: string; sub: string; onClick: () => void }) {
  return (
    <button
      type="button"
      data-testid={testId}
      onClick={onClick}
      style={{
        width: "100%",
        display: "flex",
        alignItems: "center",
        gap: 16,
        padding: "20px 18px",
        border: "none",
        borderBottom: `1px solid ${moneyColors.hair}`,
        background: moneyColors.white,
        textAlign: "left",
        cursor: "pointer",
      }}
    >
      <div style={{ width: 34, display: "flex", justifyContent: "center", flex: "0 0 auto" }}>{icon}</div>
      <div style={{ flex: 1, minWidth: 0 }}>
        <div style={{ fontSize: 18, color: moneyColors.ink, marginBottom: 6 }}>{title}</div>
        <div style={{ fontSize: 13, color: moneyColors.ink2, lineHeight: 1.5 }}>{sub}</div>
      </div>
      <ChevronRight size={20} color={moneyColors.chevron} />
    </button>
  );
}
