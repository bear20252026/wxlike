/**
 * G06 桌面端真实动作面面板（commerce.*）。
 *
 * 这些面板只经 features/commerce/actions.ts 的 core_dispatch 客户端调用桥碎片
 * （core_bridge/domains/commerce.inc）→ 服务端 /api/v1/commerce/actions/*。
 * 桥未注册 / 无真实支付供应商时，commerceCall 抛 NOT_IMPLEMENTED，面板如实展示原因，
 * 不伪造余额、支付成功、红包领取或订单履约。
 *
 * 与旧 WalletPage 内联面板的关系：旧面板走 /api/wallet/* 遗留钱包面（测试钉住），
 * 本文件是 G06 契约面（支付意图/充值提现退款/转账确认/红包并发/卡券票证/订单）。
 * 所有新面板均为显式按钮触发，不在挂载时自动发请求，避免与旧面板测试的传输夹具冲突。
 */

import { useCallback, useState, type ReactNode } from "react";
import { Banner, GhostButton, PrimaryButton } from "../content/ui";
import { formatMoney } from "../../lib/money";
import { idemKey } from "../../lib/http";
import {
  COMMERCE_ACTIONS,
  commerceCall,
  commerceErrorText,
  yuanToDecimalMinor,
  type CardWire,
  type CommerceActionId,
  type EntitlementBarcodeWire,
  type EntitlementRedeemWire,
  type EntitlementTokenWire,
  type EntitlementWire,
  type OrderWire,
  type PaymentIntentWire,
  type RedpacketClaimWire,
  type RedpacketDetailWire,
  type RedpacketWire,
  type RefundWire,
  type TopupWire,
  type TransferDraftWire,
  type TransferWire,
  type WithdrawalWire,
} from "./actions";

const inputCls =
  "mt-1 w-full rounded-lg border border-zinc-200 px-3 py-2 text-sm outline-none focus:border-emerald-500";

function Field({ label, children, hint }: { label: string; children: ReactNode; hint?: string }) {
  return (
    <label className="block text-xs text-zinc-500">
      {label}
      {children}
      {hint ? <span className="mt-0.5 block text-[11px] text-zinc-400">{hint}</span> : null}
    </label>
  );
}

function Money({ value }: { value: { minor: string; currency: string } }) {
  return (
    <span className="font-medium text-zinc-800">
      {formatMoney(value.minor)}
      <span className="ml-1 text-[10px] text-zinc-400">{value.currency}</span>
    </span>
  );
}

function useCommerceAction() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const run = useCallback(async <T,>(fn: () => Promise<T>): Promise<T | undefined> => {
    setBusy(true);
    setError("");
    try {
      return await fn();
    } catch (err) {
      setError(commerceErrorText(err));
      return undefined;
    } finally {
      setBusy(false);
    }
  }, []);
  return { busy, error, setError, run };
}

function PanelCard({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <section className="rounded-xl border border-zinc-200 bg-white p-4">
      <h3 className="text-sm font-semibold text-zinc-800">{title}</h3>
      {hint ? <p className="mt-0.5 text-[11px] leading-relaxed text-zinc-400">{hint}</p> : null}
      <div className="mt-3 space-y-2">{children}</div>
    </section>
  );
}

function ResultLine({ label, children }: { label: string; children: ReactNode }) {
  return (
    <p className="rounded-lg bg-zinc-50 px-3 py-2 text-xs text-zinc-600">
      <span className="text-zinc-400">{label}：</span>
      {children}
    </p>
  );
}

// ---------------------------------------------------------------------------
// G06-03 充值 / 提现 / 退款（同一支付意图状态机 + 幂等键）
// ---------------------------------------------------------------------------

function TopupCard() {
  const { busy, error, setError, run } = useCommerceAction();
  const [amount, setAmount] = useState("");
  const [topup, setTopup] = useState<TopupWire | null>(null);

  const create = async () => {
    let decimal: string;
    try {
      decimal = yuanToDecimalMinor(amount);
    } catch (e) {
      setError(e instanceof Error ? e.message : "金额不合法");
      return;
    }
    const result = await run(() =>
      commerceCall<TopupWire>(
        COMMERCE_ACTIONS.topupCreate,
        { amount: decimal, currency: "CNY" },
        idemKey("g06-topup"),
      ),
    );
    if (result) setTopup(result);
  };

  const confirm = async () => {
    if (!topup) return;
    const result = await run(() =>
      commerceCall<TopupWire>(COMMERCE_ACTIONS.topupConfirm, { topup_id: topup.topup_id }),
    );
    if (result) setTopup(result);
  };

  const refresh = async () => {
    if (!topup) return;
    const result = await run(() =>
      commerceCall<TopupWire>(COMMERCE_ACTIONS.topupGet, { topup_id: topup.topup_id }),
    );
    if (result) setTopup(result);
  };

  return (
    <PanelCard title="充值（零钱 → 支付意图）" hint="充值确认以核验回调 + 主动查询为准；跳转成功页不算到账。无真实渠道时如实报 NOT_IMPLEMENTED。">
      <div className="flex items-end gap-2">
        <Field label="充值金额（元）">
          <input className={inputCls} inputMode="decimal" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} data-testid="g06-topup-amount" />
        </Field>
        <PrimaryButton onClick={() => void create()} busy={busy} disabled={!amount.trim()}>
          创建充值单
        </PrimaryButton>
      </div>
      <Banner tone="error" text={error} />
      {topup ? (
        <div className="space-y-1.5" data-testid="g06-topup-result">
          <ResultLine label="充值单">{topup.topup_id}</ResultLine>
          <ResultLine label="金额"><Money value={topup.amount} /></ResultLine>
          <ResultLine label="状态">{topup.status}</ResultLine>
          <div className="flex gap-2">
            <GhostButton onClick={() => void confirm()} disabled={busy}>确认到账</GhostButton>
            <GhostButton onClick={() => void refresh()} disabled={busy}>查询状态</GhostButton>
          </div>
        </div>
      ) : null}
    </PanelCard>
  );
}

function WithdrawCard() {
  const { busy, error, setError, run } = useCommerceAction();
  const [accountRef, setAccountRef] = useState("");
  const [amount, setAmount] = useState("");
  const [withdrawal, setWithdrawal] = useState<WithdrawalWire | null>(null);

  const create = async () => {
    let decimal: string;
    try {
      decimal = yuanToDecimalMinor(amount);
    } catch (e) {
      setError(e instanceof Error ? e.message : "金额不合法");
      return;
    }
    const result = await run(() =>
      commerceCall<WithdrawalWire>(
        COMMERCE_ACTIONS.withdrawalCreate,
        { amount: decimal, currency: "CNY", account_ref: accountRef.trim() },
        idemKey("g06-withdraw"),
      ),
    );
    if (result) setWithdrawal(result);
  };

  const refresh = async () => {
    if (!withdrawal) return;
    const result = await run(() =>
      commerceCall<WithdrawalWire>(COMMERCE_ACTIONS.withdrawalRefresh, {
        withdrawal_id: withdrawal.withdrawal_id,
      }),
    );
    if (result) setWithdrawal(result);
  };

  return (
    <PanelCard title="提现（先冻结 → 供应商提交 → 终态落账/解冻）" hint="超时保持 processing，重试复用同一 payout 幂等键，不会重复出款；无真实出款渠道时返回 NOT_IMPLEMENTED。">
      <div className="flex items-end gap-2">
        <Field label="收款账户引用（银行卡/供应商账户）">
          <input className={inputCls} placeholder="account_ref" value={accountRef} onChange={(e) => setAccountRef(e.target.value)} data-testid="g06-withdraw-account" />
        </Field>
        <Field label="金额（元）">
          <input className={inputCls} inputMode="decimal" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} data-testid="g06-withdraw-amount" />
        </Field>
        <PrimaryButton onClick={() => void create()} busy={busy} disabled={!accountRef.trim() || !amount.trim()}>
          申请提现
        </PrimaryButton>
      </div>
      <Banner tone="error" text={error} />
      {withdrawal ? (
        <div className="space-y-1.5" data-testid="g06-withdraw-result">
          <ResultLine label="提现单">{withdrawal.withdrawal_id}</ResultLine>
          <ResultLine label="金额"><Money value={withdrawal.amount} /></ResultLine>
          <ResultLine label="状态">{withdrawal.status}</ResultLine>
          {withdrawal.provider_ref ? <ResultLine label="供应商流水">{withdrawal.provider_ref}</ResultLine> : null}
          <GhostButton onClick={() => void refresh()} disabled={busy}>刷新提现状态</GhostButton>
        </div>
      ) : null}
    </PanelCard>
  );
}

function RefundCard() {
  const { busy, error, setError, run } = useCommerceAction();
  const [intentId, setIntentId] = useState("");
  const [amount, setAmount] = useState("");
  const [refund, setRefund] = useState<RefundWire | null>(null);

  const create = async () => {
    let decimal: string;
    try {
      decimal = yuanToDecimalMinor(amount);
    } catch (e) {
      setError(e instanceof Error ? e.message : "金额不合法");
      return;
    }
    const result = await run(() =>
      commerceCall<RefundWire>(
        COMMERCE_ACTIONS.refundCreate,
        { intent_id: intentId.trim(), amount: decimal, currency: "CNY" },
        idemKey("g06-refund"),
      ),
    );
    if (result) setRefund(result);
  };

  const refresh = async () => {
    if (!refund) return;
    const result = await run(() =>
      commerceCall<RefundWire>(COMMERCE_ACTIONS.refundRefresh, { refund_id: refund.refund_id }),
    );
    if (result) setRefund(result);
  };

  return (
    <PanelCard title="退款（累计不超过可退额，支持部分退款）">
      <div className="flex items-end gap-2">
        <Field label="支付意图 ID">
          <input className={inputCls} placeholder="intent_id" value={intentId} onChange={(e) => setIntentId(e.target.value)} data-testid="g06-refund-intent" />
        </Field>
        <Field label="退款金额（元）">
          <input className={inputCls} inputMode="decimal" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} data-testid="g06-refund-amount" />
        </Field>
        <PrimaryButton onClick={() => void create()} busy={busy} disabled={!intentId.trim() || !amount.trim()}>
          申请退款
        </PrimaryButton>
      </div>
      <Banner tone="error" text={error} />
      {refund ? (
        <div className="space-y-1.5" data-testid="g06-refund-result">
          <ResultLine label="退款单">{refund.refund_id}</ResultLine>
          <ResultLine label="金额"><Money value={refund.amount} /></ResultLine>
          <ResultLine label="状态">{refund.status}</ResultLine>
          <GhostButton onClick={() => void refresh()} disabled={busy}>刷新退款状态</GhostButton>
        </div>
      ) : null}
    </PanelCard>
  );
}

export function SettlementPanel() {
  return (
    <div className="space-y-3" data-testid="g06-settlement-panel">
      <TopupCard />
      <WithdrawCard />
      <RefundCard />
    </div>
  );
}

// ---------------------------------------------------------------------------
// G06-04 转账：prepare（令牌绑定）→ create（幂等）→ accept/reject/expire
// ---------------------------------------------------------------------------

export function TransferG06Panel() {
  const { busy, error, setError, run } = useCommerceAction();
  const [payee, setPayee] = useState("");
  const [amount, setAmount] = useState("");
  const [memo, setMemo] = useState("");
  const [draft, setDraft] = useState<TransferDraftWire | null>(null);
  const [transfer, setTransfer] = useState<TransferWire | null>(null);
  const [queryId, setQueryId] = useState("");

  const prepare = async () => {
    let decimal: string;
    try {
      decimal = yuanToDecimalMinor(amount);
    } catch (e) {
      setError(e instanceof Error ? e.message : "金额不合法");
      return;
    }
    if (!payee.trim()) {
      setError("请填写收款人 ID");
      return;
    }
    if (memo.length > 20) {
      setError("备注最多 20 个字符");
      return;
    }
    const result = await run(() =>
      commerceCall<{ draft: TransferDraftWire }>(COMMERCE_ACTIONS.transferPrepare, {
        payee_id: payee.trim(),
        amount: decimal,
        currency: "CNY",
        memo: memo.trim(),
      }),
    );
    if (result) {
      setDraft(result.draft);
      setTransfer(null);
    }
  };

  const create = async () => {
    if (!draft) return;
    const result = await run(() =>
      commerceCall<{ transfer: TransferWire }>(
        COMMERCE_ACTIONS.transferCreate,
        { draft, confirmation_token: draft.confirmation_token },
        idemKey("g06-transfer"),
      ),
    );
    if (result) {
      setTransfer(result.transfer);
      setDraft(null);
    }
  };

  const query = async (id: string) => {
    const result = await run(() =>
      commerceCall<{ transfer: TransferWire }>(COMMERCE_ACTIONS.transferGet, { transfer_id: id }),
    );
    if (result) setTransfer(result.transfer);
  };

  const act = async (action: CommerceActionId, id: string) => {
    const result = await run(() => commerceCall<{ transfer: TransferWire }>(action, { transfer_id: id }));
    if (result) setTransfer(result.transfer);
  };

  return (
    <PanelCard title="转账（G06 确认令牌 + 幂等）" hint="prepare 无副作用；确认令牌绑定收款人/金额/币种/备注/nonce/过期。创建即冻结发送方资金，收款确认/拒收/超期退回。">
      <div className="grid grid-cols-2 gap-2">
        <Field label="收款人 ID">
          <input className={inputCls} value={payee} onChange={(e) => setPayee(e.target.value)} data-testid="g06-transfer-payee" />
        </Field>
        <Field label="金额（元）">
          <input className={inputCls} inputMode="decimal" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} data-testid="g06-transfer-amount" />
        </Field>
      </div>
      <Field label="备注（最多 20 字符）">
        <input className={inputCls} maxLength={20} value={memo} onChange={(e) => setMemo(e.target.value)} data-testid="g06-transfer-memo" />
      </Field>
      <PrimaryButton onClick={() => void prepare()} busy={busy} disabled={!payee.trim() || !amount.trim()}>
        生成确认令牌
      </PrimaryButton>
      <Banner tone="error" text={error} />

      {draft ? (
        <div className="rounded-lg border border-emerald-200 bg-emerald-50 p-3 text-sm" data-testid="g06-transfer-confirm">
          <p>收款人：<strong>{draft.payee_id}</strong></p>
          <p className="mt-1 text-lg font-semibold"><Money value={draft.amount} /></p>
          <p className="mt-1 text-xs text-zinc-500">备注：{draft.memo || "（无）"} · nonce {draft.nonce.slice(0, 8)}… · 令牌 {draft.confirmation_token.slice(0, 8)}…</p>
          <div className="mt-2 flex gap-2">
            <PrimaryButton onClick={() => void create()} busy={busy}>确认发起转账</PrimaryButton>
            <GhostButton onClick={() => setDraft(null)}>取消</GhostButton>
          </div>
        </div>
      ) : null}

      {transfer ? (
        <div className="space-y-1.5 rounded-lg bg-zinc-50 p-3 text-sm" data-testid="g06-transfer-result">
          <ResultLine label="转账单">{transfer.transfer_id}</ResultLine>
          <ResultLine label="收款人">{transfer.payee_id}</ResultLine>
          <ResultLine label="金额"><Money value={transfer.amount} /></ResultLine>
          <ResultLine label="状态">{transfer.status}</ResultLine>
          <div className="flex flex-wrap gap-2">
            <GhostButton onClick={() => void act(COMMERCE_ACTIONS.transferAccept, transfer.transfer_id)} disabled={busy}>收款确认</GhostButton>
            <GhostButton tone="danger" onClick={() => void act(COMMERCE_ACTIONS.transferReject, transfer.transfer_id)} disabled={busy}>拒收</GhostButton>
            <GhostButton onClick={() => void act(COMMERCE_ACTIONS.transferExpire, transfer.transfer_id)} disabled={busy}>标记过期退回</GhostButton>
          </div>
        </div>
      ) : null}

      <div className="flex items-end gap-2">
        <Field label="按转账单 ID 查询">
          <input className={inputCls} placeholder="transfer_id" value={queryId} onChange={(e) => setQueryId(e.target.value)} data-testid="g06-transfer-query" />
        </Field>
        <GhostButton onClick={() => void query(queryId.trim())} disabled={busy || !queryId.trim()}>查询</GhostButton>
      </div>
    </PanelCard>
  );
}

// ---------------------------------------------------------------------------
// G06-04 红包：创建 / 领取 / 详情（含领取记录）/ 过期退回
// ---------------------------------------------------------------------------

export function RedpacketG06Panel() {
  const { busy, error, setError, run } = useCommerceAction();
  const [conversationId, setConversationId] = useState("");
  const [amount, setAmount] = useState("");
  const [count, setCount] = useState(1);
  const [memo, setMemo] = useState("");
  const [packet, setPacket] = useState<RedpacketWire | null>(null);
  const [detail, setDetail] = useState<RedpacketDetailWire | null>(null);
  const [claim, setClaim] = useState<RedpacketClaimWire | null>(null);
  const [queryId, setQueryId] = useState("");

  const create = async () => {
    let decimal: string;
    try {
      decimal = yuanToDecimalMinor(amount);
    } catch (e) {
      setError(e instanceof Error ? e.message : "金额不合法");
      return;
    }
    if (count < 1 || count > 100) {
      setError("红包份数需在 1..100 之间");
      return;
    }
    const result = await run(() =>
      commerceCall<RedpacketWire>(
        COMMERCE_ACTIONS.redpacketCreate,
        { conversation_id: conversationId.trim(), amount: decimal, currency: "CNY", count, memo: memo.trim() },
        idemKey("g06-redpacket"),
      ),
    );
    if (result) setPacket(result);
  };

  const claimPacket = async (id: string) => {
    const result = await run(() =>
      commerceCall<RedpacketClaimWire>(COMMERCE_ACTIONS.redpacketClaim, { packet_id: id }, idemKey("g06-redpacket-claim")),
    );
    if (result) setClaim(result);
  };

  const query = async (id: string) => {
    const result = await run(() =>
      commerceCall<RedpacketDetailWire>(COMMERCE_ACTIONS.redpacketGet, { packet_id: id }),
    );
    if (result) setDetail(result);
  };

  const expire = async (id: string) => {
    const result = await run(() =>
      commerceCall<RedpacketWire>(COMMERCE_ACTIONS.redpacketExpire, { packet_id: id }),
    );
    if (result) setPacket(result);
  };

  return (
    <PanelCard title="红包（服务端预分配 + 并发唯一领取）" hint="份数/总额/过期不可变；领取同事务校验群成员、唯一领取与剩余额；过期仅退未领余额。红包一经发出不可撤回。">
      <div className="grid grid-cols-3 gap-2">
        <Field label="群会话 ID">
          <input className={inputCls} value={conversationId} onChange={(e) => setConversationId(e.target.value)} data-testid="g06-rp-conv" />
        </Field>
        <Field label="总额（元）">
          <input className={inputCls} inputMode="decimal" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} data-testid="g06-rp-amount" />
        </Field>
        <Field label="份数（1..100）">
          <input className={inputCls} inputMode="numeric" value={String(count)} onChange={(e) => setCount(Math.max(1, Math.min(100, Number(e.target.value) || 1)))} data-testid="g06-rp-count" />
        </Field>
      </div>
      <Field label="祝福语（可选）">
        <input className={inputCls} maxLength={60} value={memo} onChange={(e) => setMemo(e.target.value)} data-testid="g06-rp-memo" />
      </Field>
      <PrimaryButton onClick={() => void create()} busy={busy} disabled={!conversationId.trim() || !amount.trim()}>
        发红包
      </PrimaryButton>
      <Banner tone="error" text={error} />

      {packet ? (
        <ResultLine label="红包已创建">
          {packet.packet_id} · <Money value={packet.total} /> · {packet.count} 份 · {packet.status}
        </ResultLine>
      ) : null}
      {claim ? (
        <ResultLine label="领取成功">
          {claim.packet_id} · <Money value={claim.amount} />
        </ResultLine>
      ) : null}

      <div className="flex items-end gap-2">
        <Field label="红包 ID 查询 / 领取">
          <input className={inputCls} placeholder="packet_id" value={queryId} onChange={(e) => setQueryId(e.target.value)} data-testid="g06-rp-query" />
        </Field>
        <GhostButton onClick={() => void query(queryId.trim())} disabled={busy || !queryId.trim()}>详情</GhostButton>
        <PrimaryButton onClick={() => void claimPacket(queryId.trim())} busy={busy} disabled={!queryId.trim()}>领取</PrimaryButton>
        <GhostButton tone="danger" onClick={() => void expire(queryId.trim())} disabled={busy || !queryId.trim()}>过期退回</GhostButton>
      </div>

      {detail ? (
        <div className="space-y-1 rounded-lg bg-zinc-50 p-3 text-xs" data-testid="g06-rp-detail">
          <p>{detail.packet_id} · <Money value={detail.total} /> · {detail.count} 份 · {detail.status}</p>
          <p className="text-zinc-500">领取记录（{detail.claims.length}）：</p>
          <ul className="space-y-0.5">
            {detail.claims.map((c) => (
              <li key={`${c.user_id}-${c.claimed_at}`} className="flex justify-between">
                <span>{c.user_id}</span>
                <Money value={c.amount} />
              </li>
            ))}
          </ul>
        </div>
      ) : null}
    </PanelCard>
  );
}

// ---------------------------------------------------------------------------
// G06-05 银行卡 / 会员卡 / 券 / 票证
// ---------------------------------------------------------------------------

function CardsWallet() {
  const { busy, error, setError, run } = useCommerceAction();
  const [cards, setCards] = useState<CardWire[]>([]);
  const [pan, setPan] = useState("");
  const [cvv, setCvv] = useState("");
  const [brand, setBrand] = useState("");
  const [expMonth, setExpMonth] = useState("");
  const [expYear, setExpYear] = useState("");
  const [unbindId, setUnbindId] = useState("");

  const list = async () => {
    const result = await run(() => commerceCall<{ cards: CardWire[] }>(COMMERCE_ACTIONS.cardList, {}));
    if (result) setCards(result.cards);
  };

  const bind = async () => {
    const m = Number(expMonth);
    const y = Number(expYear);
    if (!pan.trim() || !cvv.trim() || !brand.trim() || !m || !y) {
      setError("请完整填写卡号/CVV/品牌/有效期");
      return;
    }
    const result = await run(() =>
      commerceCall<CardWire>(
        COMMERCE_ACTIONS.cardBind,
        { pan: pan.trim(), cvv: cvv.trim(), brand: brand.trim(), exp_month: m, exp_year: y },
        idemKey("g06-card-bind"),
      ),
    );
    if (result) {
      setCards((prev) => [result, ...prev]);
      setPan("");
      setCvv("");
    }
  };

  const unbind = async (cardId?: string) => {
    const target = (cardId ?? unbindId).trim();
    if (!target) return;
    const result = await run(() =>
      commerceCall<{ ok: boolean }>(COMMERCE_ACTIONS.cardUnbind, { card_id: target }),
    );
    if (result?.ok) {
      setCards((prev) => prev.filter((c) => c.card_id !== target));
      setUnbindId("");
    }
  };

  return (
    <PanelCard title="银行卡（只存供应商 token / 掩码）" hint="PAN/CVV 仅在绑定请求生命周期内存在，库内不存明文；解绑幂等。">
      <div className="flex items-center gap-2">
        <GhostButton onClick={() => void list()} disabled={busy}>刷新银行卡</GhostButton>
      </div>
      <Banner tone="error" text={error} />
      {cards.length > 0 ? (
        <ul className="space-y-1">
          {cards.map((c) => (
            <li key={c.card_id} className="flex items-center justify-between rounded-lg border border-zinc-200 px-3 py-2 text-sm">
              <span>{c.brand} ···· {c.last4} · {c.exp_month}/{c.exp_year} · {c.status}</span>
              <GhostButton tone="danger" onClick={() => void unbind(c.card_id)} disabled={busy}>解绑</GhostButton>
            </li>
          ))}
        </ul>
      ) : null}
      <div className="grid grid-cols-5 gap-2">
        <Field label="卡号"><input className={inputCls} inputMode="numeric" value={pan} onChange={(e) => setPan(e.target.value)} data-testid="g06-card-pan" /></Field>
        <Field label="CVV"><input className={inputCls} inputMode="numeric" value={cvv} onChange={(e) => setCvv(e.target.value)} data-testid="g06-card-cvv" /></Field>
        <Field label="品牌"><input className={inputCls} placeholder="Visa" value={brand} onChange={(e) => setBrand(e.target.value)} data-testid="g06-card-brand" /></Field>
        <Field label="月"><input className={inputCls} inputMode="numeric" value={expMonth} onChange={(e) => setExpMonth(e.target.value)} data-testid="g06-card-exp-m" /></Field>
        <Field label="年"><input className={inputCls} inputMode="numeric" value={expYear} onChange={(e) => setExpYear(e.target.value)} data-testid="g06-card-exp-y" /></Field>
      </div>
      <PrimaryButton onClick={() => void bind()} busy={busy}>绑定银行卡</PrimaryButton>
      <div className="flex items-end gap-2">
        <Field label="按 card_id 解绑">
          <input className={inputCls} value={unbindId} onChange={(e) => setUnbindId(e.target.value)} data-testid="g06-card-unbind-id" />
        </Field>
        <GhostButton tone="danger" onClick={() => void unbind()} disabled={busy || !unbindId.trim()}>解绑</GhostButton>
      </div>
    </PanelCard>
  );
}

function EntitlementWallet() {
  const { busy, error, setError, run } = useCommerceAction();
  const [entitlementId, setEntitlementId] = useState("");
  const [entitlement, setEntitlement] = useState<EntitlementWire | null>(null);
  const [token, setToken] = useState<EntitlementTokenWire | null>(null);
  const [barcode, setBarcode] = useState<EntitlementBarcodeWire | null>(null);
  const [redeemToken, setRedeemToken] = useState("");
  const [redeem, setRedeem] = useState<EntitlementRedeemWire | null>(null);

  const get = async () => {
    const result = await run(() =>
      commerceCall<EntitlementWire>(COMMERCE_ACTIONS.entitlementGet, { entitlement_id: entitlementId.trim() }),
    );
    if (result) setEntitlement(result);
  };

  const claim = async () => {
    const result = await run(() =>
      commerceCall<EntitlementWire>(COMMERCE_ACTIONS.entitlementClaim, { entitlement_id: entitlementId.trim() }),
    );
    if (result) setEntitlement(result);
  };

  const requestToken = async () => {
    const result = await run(() =>
      commerceCall<EntitlementTokenWire>(COMMERCE_ACTIONS.entitlementToken, { entitlement_id: entitlementId.trim() }),
    );
    if (result) setToken(result);
  };

  const makeBarcode = async () => {
    const result = await run(() =>
      commerceCall<EntitlementBarcodeWire>(COMMERCE_ACTIONS.entitlementBarcode, { entitlement_id: entitlementId.trim() }),
    );
    if (result) setBarcode(result);
  };

  const doRedeem = async () => {
    if (!redeemToken.trim()) {
      setError("请输入商户核销令牌");
      return;
    }
    const result = await run(() =>
      commerceCall<EntitlementRedeemWire>(
        COMMERCE_ACTIONS.entitlementRedeem,
        { token: redeemToken.trim() },
        idemKey("g06-redeem"),
      ),
    );
    if (result) setRedeem(result);
  };

  return (
    <PanelCard title="会员卡 / 券 / 票证（生命周期 + 一次性核销令牌）" hint="核销需联网（离线明确拒绝）；同一令牌只成功一次。票证条码只含权益 ID 与短签名，不含用户 ID/手机号/永久凭据。">
      <div className="flex items-end gap-2">
        <Field label="权益 ID（卡/券/票）">
          <input className={inputCls} value={entitlementId} onChange={(e) => setEntitlementId(e.target.value)} data-testid="g06-ent-id" />
        </Field>
        <GhostButton onClick={() => void get()} disabled={busy || !entitlementId.trim()}>查询</GhostButton>
        <GhostButton onClick={() => void claim()} disabled={busy || !entitlementId.trim()}>认领</GhostButton>
        <GhostButton onClick={() => void requestToken()} disabled={busy || !entitlementId.trim()}>核销令牌</GhostButton>
        <GhostButton onClick={() => void makeBarcode()} disabled={busy || !entitlementId.trim()}>票证条码</GhostButton>
      </div>
      <Banner tone="error" text={error} />
      {entitlement ? (
        <div className="space-y-1 rounded-lg bg-zinc-50 p-3 text-xs" data-testid="g06-ent-detail">
          <p>{entitlement.entitlement_id} · {entitlement.kind} · {entitlement.status} · 规则 v{entitlement.rule_version}</p>
          <p className="text-zinc-500">有效期 {new Date(entitlement.valid_from).toLocaleDateString("zh-CN")} ~ {new Date(entitlement.valid_to).toLocaleDateString("zh-CN")}</p>
        </div>
      ) : null}
      {token ? <ResultLine label="核销令牌（5 分钟有效）">{token.token} · 至 {new Date(token.expires_at).toLocaleTimeString("zh-CN")}</ResultLine> : null}
      {barcode ? (
        <ResultLine label={`条码（${barcode.format}）`}>
          <span className="break-all font-mono">{barcode.value}</span>
        </ResultLine>
      ) : null}
      <div className="flex items-end gap-2">
        <Field label="核销令牌（商户扫码后服务端原子确认）">
          <input className={inputCls} value={redeemToken} onChange={(e) => setRedeemToken(e.target.value)} data-testid="g06-redeem-token" />
        </Field>
        <PrimaryButton onClick={() => void doRedeem()} busy={busy} disabled={!redeemToken.trim()}>核销</PrimaryButton>
      </div>
      {redeem ? <ResultLine label="核销成功">{redeem.redemption_id} · 权益 {redeem.entitlement_id}</ResultLine> : null}
    </PanelCard>
  );
}

export function EntitlementsG06Panel() {
  return (
    <div className="space-y-3" data-testid="g06-entitlements-panel">
      <CardsWallet />
      <EntitlementWallet />
    </div>
  );
}

// ---------------------------------------------------------------------------
// G06-05 订单：创建 / 详情 / 支付 / 取消（支付成功 ≠ 履约成功）
// ---------------------------------------------------------------------------

export function OrdersG06Panel() {
  const { busy, error, setError, run } = useCommerceAction();
  const [payee, setPayee] = useState("");
  const [quoteRef, setQuoteRef] = useState("");
  const [amount, setAmount] = useState("");
  const [order, setOrder] = useState<OrderWire | null>(null);
  const [queryId, setQueryId] = useState("");
  const [intent, setIntent] = useState<PaymentIntentWire | null>(null);

  const create = async () => {
    let decimal: string;
    try {
      decimal = yuanToDecimalMinor(amount);
    } catch (e) {
      setError(e instanceof Error ? e.message : "金额不合法");
      return;
    }
    const result = await run(() =>
      commerceCall<{ order: OrderWire }>(
        COMMERCE_ACTIONS.orderCreate,
        { payee_id: payee.trim(), quote_ref: quoteRef.trim(), amount: decimal, currency: "CNY" },
        idemKey("g06-order"),
      ),
    );
    if (result) setOrder(result.order);
  };

  const get = async (id: string) => {
    const result = await run(() =>
      commerceCall<{ order: OrderWire }>(COMMERCE_ACTIONS.orderGet, { order_id: id }),
    );
    if (result) setOrder(result.order);
  };

  const pay = async () => {
    if (!order) return;
    const result = await run(() =>
      commerceCall<{ order: OrderWire }>(
        COMMERCE_ACTIONS.orderPay,
        { order_id: order.order_id },
        idemKey("g06-order-pay"),
      ),
    );
    if (result) setOrder(result.order);
  };

  const cancel = async () => {
    if (!order) return;
    const result = await run(() =>
      commerceCall<{ order: OrderWire }>(COMMERCE_ACTIONS.orderCancel, { order_id: order.order_id }),
    );
    if (result) setOrder(result.order);
  };

  const payment = async () => {
    if (!order) return;
    const result = await run(() =>
      commerceCall<{ intent: PaymentIntentWire | null }>(COMMERCE_ACTIONS.orderPayment, { order_id: order.order_id }),
    );
    if (result) setIntent(result.intent);
  };

  return (
    <PanelCard title="订单（状态机 + 对账导出由服务端负责）" hint="支付成功只推进到 paid；履约由商户/G07 服务交付协作，不自动等于交付成功。已支付/已交付订单须走退款，不能直接取消。">
      <div className="grid grid-cols-3 gap-2">
        <Field label="收款方 ID"><input className={inputCls} value={payee} onChange={(e) => setPayee(e.target.value)} data-testid="g06-order-payee" /></Field>
        <Field label="报价引用 quote_ref"><input className={inputCls} value={quoteRef} onChange={(e) => setQuoteRef(e.target.value)} data-testid="g06-order-quote" /></Field>
        <Field label="金额（元）"><input className={inputCls} inputMode="decimal" placeholder="0.00" value={amount} onChange={(e) => setAmount(e.target.value)} data-testid="g06-order-amount" /></Field>
      </div>
      <PrimaryButton onClick={() => void create()} busy={busy} disabled={!payee.trim() || !quoteRef.trim() || !amount.trim()}>创建订单</PrimaryButton>
      <Banner tone="error" text={error} />

      <div className="flex items-end gap-2">
        <Field label="按订单 ID 查询">
          <input className={inputCls} placeholder="order_id" value={queryId} onChange={(e) => setQueryId(e.target.value)} data-testid="g06-order-query" />
        </Field>
        <GhostButton onClick={() => void get(queryId.trim())} disabled={busy || !queryId.trim()}>查询详情</GhostButton>
      </div>

      {order ? (
        <div className="space-y-1.5 rounded-lg bg-zinc-50 p-3 text-sm" data-testid="g06-order-detail">
          <ResultLine label="订单号">{order.order_id}</ResultLine>
          <ResultLine label="收款方">{order.payee_id}</ResultLine>
          <ResultLine label="金额"><Money value={order.amount} /></ResultLine>
          <ResultLine label="状态">{order.status}</ResultLine>
          <ResultLine label="报价引用">{order.quote_ref}</ResultLine>
          {order.payment_intent_id ? <ResultLine label="支付意图">{order.payment_intent_id}</ResultLine> : null}
          {order.provider_order_ref ? <ResultLine label="履约流水">{order.provider_order_ref}</ResultLine> : null}
          <div className="flex flex-wrap gap-2">
            <PrimaryButton onClick={() => void pay()} busy={busy}>支付订单</PrimaryButton>
            <GhostButton tone="danger" onClick={() => void cancel()} disabled={busy}>取消订单</GhostButton>
            <GhostButton onClick={() => void payment()} disabled={busy}>查看支付意图</GhostButton>
          </div>
          {intent ? (
            <ResultLine label="支付意图">
              {intent.intent_id} · {intent.status} · <Money value={intent.amount} />
            </ResultLine>
          ) : null}
        </div>
      ) : null}
    </PanelCard>
  );
}
