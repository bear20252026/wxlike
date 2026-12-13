/**
 * 付款码页（对齐截图 attachment_1797089335_2 设计意图：绿卡 + 白色码区 + 条码/二维码 + 优先付款方式）。
 *
 * 能力现状（已审计 crates/features/commerce/src/http.rs 全量 action 分发表）：
 * - 后端**没有** `paycode.issue` / `paycode.refresh`，也没有面向线下扫码的无金额动态码；
 * - 现有 `payment.create` 是「带金额 + 收款方」的订单支付 intent，返回的 ticket 是该笔意图的
 *   HMAC 一次性票据（payments/intents.rs），语义不是付款码，**不得拿来冒充**；
 * - `entitlement.barcode` 是会员卡条码（{format,value}），也不是钱包付款码。
 *
 * 因此本页：
 * 1. 码区在无真实服务端 token 时显示明确「未接入支付码服务」占位，**绝不画静态条码/二维码**；
 * 2. 「优先付款方式 · 零钱」余额来自真实 wallet.balance.get；
 * 3. 刷新/更改在支付码服务接入前诚实禁用；
 * 4. 安全：付款码 token 只允许在内存中短暂持有，**不写日志、不写 localStorage/明文持久化**，
 *    过期由服务端拒绝（契约见报告「收款码/付款码」一节）。
 */
import { useEffect, useMemo, useState } from "react";
import { QrCode, RefreshCw, ShieldAlert, Wallet } from "lucide-react";
import {
  createCommerceClient,
  commerceErrorText,
  minorToYuan,
  type CommerceClient,
} from "../../service/commerce";
import { getWinCoreClient } from "../../service/singleton";
import { moneyColors, moneyStyles } from "./money-theme";

export interface PayCodePageProps {
  client?: CommerceClient;
  onBack?: () => void;
}

export function PayCodePage({ client: clientProp, onBack }: PayCodePageProps) {
  const client = useMemo(() => clientProp ?? createCommerceClient(getWinCoreClient()), [clientProp]);
  const [available, setAvailable] = useState<string | null>(null);
  const [balanceError, setBalanceError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    client
      .walletBalance()
      .then((b) => alive && setAvailable(b.available.minor))
      .catch((e) => alive && setBalanceError(commerceErrorText(e)));
    return () => {
      alive = false;
    };
  }, [client]);

  return (
    <div style={{ ...moneyStyles.page, background: moneyColors.switchOn }} data-testid="paycode-page">
      <div style={{ height: 48, flex: "0 0 48px", display: "flex", alignItems: "center", justifyContent: "space-between", padding: "0 12px", color: "#fff" }}>
        <button type="button" onClick={onBack} data-testid="paycode-back" style={{ border: "none", background: "transparent", color: "#fff", fontSize: 22, cursor: "pointer", padding: "4px 8px" }}>‹</button>
        <span style={{ fontSize: 17, fontWeight: 600 }}>付款码</span>
        <span style={{ width: 28 }} />
      </div>

      <div style={{ flex: 1, overflowY: "auto", padding: 16 }}>
        <div style={{ background: moneyColors.white, borderRadius: 12, padding: "18px 16px" }}>
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 14 }}>
            <span style={{ fontSize: 16, fontWeight: 600 }}>收付款 · 付款码</span>
            <QrCode size={20} color={moneyColors.ink2} />
          </div>

          {/* 码区：无真实 paycode token 时的明确占位，禁止静态假码 */}
          <div
            data-testid="paycode-placeholder"
            style={{
              border: `1.5px dashed ${moneyColors.placeholder}`,
              borderRadius: 12,
              minHeight: 232,
              display: "flex",
              flexDirection: "column",
              alignItems: "center",
              justifyContent: "center",
              gap: 10,
              padding: "20px",
              textAlign: "center",
              background: moneyColors.pageBg,
            }}
          >
            <ShieldAlert size={36} strokeWidth={1.6} color={moneyColors.ink3} />
            <div style={{ fontSize: 16, fontWeight: 600, color: moneyColors.ink }}>未接入支付码服务</div>
            <div style={{ fontSize: 12, color: moneyColors.ink2, lineHeight: 1.7, maxWidth: 300 }}>
              条码与二维码必须由服务端 <code>paycode.issue</code> 签发一次性支付 token，
              并经 <code>paycode.refresh</code> 过期刷新。当前后端无此 action，
              不展示静态占位码，也不使用本地随机字符串冒充。
            </div>
          </div>

          {/* 优先付款方式：零钱余额来自真实接口 */}
          <div style={{ display: "flex", alignItems: "center", gap: 12, padding: "14px 0", borderBottom: `1px solid ${moneyColors.hair}` }}>
            <div style={{ width: 34, height: 34, borderRadius: 17, background: "#F5D76E", display: "flex", alignItems: "center", justifyContent: "center", flex: "0 0 auto" }}>
              <Wallet size={18} color="#8A6D1A" strokeWidth={1.8} />
            </div>
            <div style={{ flex: 1, minWidth: 0 }}>
              <div style={{ fontSize: 12, color: moneyColors.ink2 }}>优先付款方式</div>
              <div style={{ fontSize: 15, color: moneyColors.ink, marginTop: 2, fontVariantNumeric: "tabular-nums" }} data-testid="paycode-balance">
                零钱
                {available !== null && ` · ¥${minorToYuan(available)}`}
                {available === null && balanceError === null && " · 加载中…"}
                {balanceError !== null && ` · 余额不可用（${balanceError}）`}
              </div>
            </div>
            <button
              type="button"
              disabled
              title="支付方式切换待付款码服务与绑卡通道接入"
              data-testid="paycode-change-method"
              style={{ border: "none", background: "transparent", color: moneyColors.ink3, fontSize: 14, cursor: "not-allowed" }}
            >
              更改 ›
            </button>
          </div>

          <button
            type="button"
            disabled
            data-testid="paycode-refresh"
            title="待 paycode.refresh 接入后启用"
            style={{ ...moneyStyles.ghostBtn, marginTop: 14, opacity: 0.55, cursor: "not-allowed" }}
          >
            <RefreshCw size={16} style={{ verticalAlign: -3, marginRight: 6 }} />
            刷新付款码（待接入）
          </button>
        </div>

        <div style={{ ...moneyStyles.caption, padding: "12px 6px", lineHeight: 1.7 }}>
          安全说明：付款码 token 仅在内存中短暂持有，不写入日志、不写入 localStorage 或任何明文持久化；
          码过期/被刷新后旧 token 必须被服务端拒绝。截图与日志按现有安全策略脱敏。
        </div>
      </div>
    </div>
  );
}
