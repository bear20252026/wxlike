/**
 * Windows 转账流程（与 Android `TransferFlowPage.kt` 同构，视觉同源 money-theme）。
 *
 * 四阶段：选择收款人 → 输入金额/说明 → 确认（数据来自 transfer.prepare 返回的 draft）
 * → 结果（transfer.create 返回）。
 *
 * 微信式行为（报告逐条核对）：
 * 1. 确认页收款人/金额**只来自 `transfer.prepare` 返回的 draft**，不使用本地输入回显；
 * 2. 首次点"转账"生成一次 `idempotency_key`，create 失败重试**复用同一键**，不换新键；
 * 3. 余额不足时"转账"按钮真实禁用，并展示 `wallet.balance.available` 真实余额；
 * 4. 金额全程字符串分（yuanToMinor/minorToYuan），无浮点。
 */
import { useEffect, useMemo, useState } from "react";
import {
  createCommerceClient,
  commerceErrorText,
  formatMoney,
  isPositiveMinor,
  minorToYuan,
  newCommerceIdempotencyKey,
  yuanToMinor,
  type CommerceClient,
  type Transfer,
  type TransferDraft,
  type WalletBalance,
} from "../../service/commerce";
import { getWinCoreClient } from "../../service/singleton";
import { moneyColors, moneyStyles, sanitizeAmountInput } from "./money-theme";

export interface MoneyPayee {
  userId: string;
  name: string;
  remark?: string;
}

export interface TransferFlowPageProps {
  /** 测试注入；生产缺省用 getWinCoreClient() 构造。 */
  client?: CommerceClient;
  /** 通讯录/会话侧提供的收款人候选；为空时允许手动输入 userId。 */
  payees?: MoneyPayee[];
  initialPayeeId?: string;
  initialAmountMinor?: string;
  myUserId?: string;
  onBack?: () => void;
  onDone?: (transfer: Transfer) => void;
}

type Stage = "pick" | "entry" | "confirm" | "result";

function initialAmountYuan(minor?: string): string {
  if (!minor) return "";
  try {
    return minorToYuan(minor);
  } catch {
    return "";
  }
}

export function TransferFlowPage({
  client: clientProp,
  payees = [],
  initialPayeeId,
  initialAmountMinor,
  myUserId,
  onBack,
  onDone,
}: TransferFlowPageProps) {
  const client = useMemo(
    () => clientProp ?? createCommerceClient(getWinCoreClient()),
    [clientProp],
  );

  const [stage, setStage] = useState<Stage>(initialPayeeId ? "entry" : "pick");
  const [payee, setPayee] = useState<MoneyPayee | null>(null);
  const [manualPayee, setManualPayee] = useState("");
  const [amountInput, setAmountInput] = useState(initialAmountYuan(initialAmountMinor));
  const [note, setNote] = useState("");
  const [noteSheetOpen, setNoteSheetOpen] = useState(false);
  const [draft, setDraft] = useState<TransferDraft | null>(null);
  const [createKey, setCreateKey] = useState<string>("");
  const [transfer, setTransfer] = useState<Transfer | null>(null);
  const [balance, setBalance] = useState<WalletBalance | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // 初始收款人：优先在候选里匹配，否则用 initialPayeeId 构造一个占位收款人。
  useEffect(() => {
    if (!initialPayeeId) return;
    const found = payees.find((p) => p.userId === initialPayeeId);
    setPayee(found ?? { userId: initialPayeeId, name: initialPayeeId });
  }, [initialPayeeId, payees]);

  // 进入金额页后拉取真实可用余额（失败不阻断，仅不做本地禁用）。
  useEffect(() => {
    if (stage !== "entry" || !payee) return;
    let alive = true;
    client
      .walletBalance("CNY")
      .then((b) => alive && setBalance(b))
      .catch(() => alive && setBalance(null));
    return () => {
      alive = false;
    };
  }, [stage, payee, client]);

  const amountMinor = useMemo(() => {
    try {
      return yuanToMinor(amountInput);
    } catch {
      return "";
    }
  }, [amountInput]);
  const amountValid = isPositiveMinor(amountMinor);
  const insufficient =
    Boolean(balance) &&
    Boolean(amountMinor) &&
    BigInt(amountMinor) > BigInt(balance!.available.minor);
  const selfTransfer = Boolean(payee && myUserId && payee.userId === myUserId);
  const canPrepare = Boolean(payee && amountValid && !insufficient && !selfTransfer && !busy);

  function selectPayee(p: MoneyPayee) {
    setPayee(p);
    setError(null);
    setStage("entry");
  }

  function confirmManualPayee() {
    const id = manualPayee.trim();
    if (!id) {
      setError("请输入收款人 userId");
      return;
    }
    selectPayee({ userId: id, name: id });
  }

  function pressKey(key: string) {
    setError(null);
    if (key === "back") {
      setAmountInput((v) => v.slice(0, -1));
      return;
    }
    if (key === ".") {
      setAmountInput((v) => (v.includes(".") ? v : v === "" ? "0." : `${v}.`));
      return;
    }
    setAmountInput((v) => sanitizeAmountInput(v + key));
  }

  async function handlePrepare() {
    if (!payee || !amountValid) return;
    if (selfTransfer) {
      setError("不能给自己转账");
      return;
    }
    if (insufficient) {
      setError(`余额不足，当前可用 ${formatMoney(balance?.available)}`);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      // prepare 无状态：返回草稿（含 confirmation_token），确认页只展示它。
      const d = await client.transferPrepare(payee.userId, amountMinor, note.trim());
      setDraft(d);
      // 幂等键在首次进入确认页时生成一次；create 失败重试复用，绝不重新 random。
      setCreateKey(newCommerceIdempotencyKey());
      setStage("confirm");
    } catch (e) {
      setError(commerceErrorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function handleCreate() {
    if (!draft || !createKey || busy) return;
    setBusy(true);
    setError(null);
    try {
      // 原样回传 prepare 草稿 + 同一 confirmation_token + 同一 idempotency_key。
      const t = await client.transferCreate(draft, draft.confirmationToken, createKey);
      setTransfer(t);
      setStage("result");
      onDone?.(t);
    } catch (e) {
      // 不重置 createKey：用户点"确认转账"重试时仍复用同一键，服务端幂等去重。
      setError(commerceErrorText(e));
    } finally {
      setBusy(false);
    }
  }

  const title =
    stage === "pick"
      ? "选择收款人"
      : stage === "entry"
        ? `转账给 ${payee?.name ?? ""}`
        : stage === "confirm"
          ? "确认转账"
          : "转账结果";

  return (
    <div style={moneyStyles.page} data-testid="transfer-flow">
      <div style={moneyStyles.navBar}>
        <button type="button" style={moneyStyles.navBtn} onClick={onBack} data-testid="transfer-back">
          ‹ 返回
        </button>
        <span style={moneyStyles.navTitle}>{title}</span>
        <span style={{ width: 48 }} />
      </div>

      {stage === "pick" && (
        <div style={moneyStyles.body}>
          <div style={moneyStyles.card}>
            {payees.length === 0 && (
              <div style={{ display: "flex", gap: 8, marginBottom: 12 }}>
                <input
                  style={moneyStyles.field}
                  placeholder="输入收款人 userId"
                  value={manualPayee}
                  onChange={(e) => setManualPayee(e.target.value)}
                  data-testid="transfer-manual-payee"
                />
                <button type="button" style={{ ...moneyStyles.primaryBtn, width: 72, flex: "0 0 72px" }} onClick={confirmManualPayee}>
                  确定
                </button>
              </div>
            )}
            {payees.map((p) => (
              <div
                key={p.userId}
                style={{ ...moneyStyles.row, cursor: "pointer" }}
                onClick={() => selectPayee(p)}
                data-testid={`payee-${p.userId}`}
              >
                <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
                  <div style={moneyStyles.avatar}>{p.name.slice(0, 1)}</div>
                  <div>
                    <div style={moneyStyles.rowLabel}>{p.name}</div>
                    <div style={moneyStyles.caption}>{p.userId}{p.remark ? ` · ${p.remark}` : ""}</div>
                  </div>
                </div>
                <span style={moneyStyles.chevron}>›</span>
              </div>
            ))}
            {payees.length === 0 && (
              <div style={moneyStyles.muted}>暂无联系人候选，可直接输入收款人 userId（生产由通讯录域注入）。</div>
            )}
          </div>
        </div>
      )}

      {stage === "entry" && payee && (
        <>
          <div style={moneyStyles.body}>
            <div style={moneyStyles.card}>
              <div style={{ display: "flex", alignItems: "center", gap: 12 }}>
                <div style={moneyStyles.avatar}>{payee.name.slice(0, 1)}</div>
                <div>
                  <div style={{ fontSize: 16, fontWeight: 600 }}>{payee.name}</div>
                  <div style={moneyStyles.caption}>{payee.userId}</div>
                </div>
              </div>
              <div style={moneyStyles.amountLine}>
                <span style={moneyStyles.amountSymbol}>¥</span>
                <span style={moneyStyles.amountValue} data-testid="transfer-amount-display">
                  {amountInput || "0.00"}
                </span>
              </div>
              <div style={moneyStyles.row} onClick={() => setNoteSheetOpen(true)} role="button">
                <span style={moneyStyles.rowLabel}>{note ? "转账说明" : "添加转账说明"}</span>
                <span style={moneyStyles.rowValue}>{note || "收付款双方可见，最多60个字"}</span>
              </div>
              {balance && (
                <div style={{ ...moneyStyles.row, borderBottom: "none" }}>
                  <span style={moneyStyles.caption}>当前可用余额</span>
                  <span style={moneyStyles.caption} data-testid="transfer-balance">
                    {formatMoney(balance.available)}
                  </span>
                </div>
              )}
            </div>

            {error && <div style={moneyStyles.bannerError} data-testid="transfer-error">{error}</div>}
            {insufficient && (
              <div style={moneyStyles.bannerWarn} data-testid="transfer-insufficient">
                余额不足，当前可用 {formatMoney(balance?.available)}；充值/提现为外部支付能力，当前版本 BLOCKED。
              </div>
            )}
            {selfTransfer && <div style={moneyStyles.bannerError}>不能给自己转账</div>}
          </div>

          <div style={{ padding: "0 12px 12px" }}>
            <button
              type="button"
              style={{ ...moneyStyles.primaryBtn, ...(canPrepare ? {} : moneyStyles.disabledBtn) }}
              disabled={!canPrepare}
              onClick={handlePrepare}
              data-testid="transfer-submit"
            >
              {busy ? "处理中…" : "转账"}
            </button>
          </div>

          <Keypad onPress={pressKey} />
        </>
      )}

      {stage === "confirm" && draft && (
        <div style={moneyStyles.body}>
          <div style={moneyStyles.card}>
            <div style={{ textAlign: "center", padding: "8px 0 16px" }}>
              <div style={moneyStyles.muted}>转账给</div>
              <div style={{ fontSize: 18, fontWeight: 600, margin: "4px 0 10px" }} data-testid="confirm-payee">
                {payee?.name ?? draft.payeeId}
              </div>
              <div style={moneyStyles.amountLine}>
                <span style={moneyStyles.amountSymbol}>¥</span>
                {/* 金额只来自 prepare 返回的 draft，不读本地 amountInput */}
                <span style={moneyStyles.amountValue} data-testid="confirm-amount">
                  {minorToYuan(draft.amount.minor)}
                </span>
              </div>
            </div>
            <div style={moneyStyles.row}>
              <span style={moneyStyles.rowLabel}>收款人</span>
              <span style={moneyStyles.rowValue}>{draft.payeeId}</span>
            </div>
            <div style={moneyStyles.row}>
              <span style={moneyStyles.rowLabel}>转账说明</span>
              <span style={moneyStyles.rowValue}>{draft.memo || "—"}</span>
            </div>
            <div style={{ ...moneyStyles.row, borderBottom: "none" }}>
              <span style={moneyStyles.rowLabel}>有效期至</span>
              <span style={moneyStyles.rowValue}>{draft.expiresAt || "—"}</span>
            </div>
          </div>

          {error && <div style={moneyStyles.bannerError} data-testid="confirm-error">{error}</div>}

          <button
            type="button"
            style={{ ...moneyStyles.primaryBtn, ...(busy ? moneyStyles.disabledBtn : {}) }}
            disabled={busy}
            onClick={handleCreate}
            data-testid="confirm-create"
          >
            {busy ? "处理中…" : "确认转账"}
          </button>
          <button
            type="button"
            style={{ ...moneyStyles.ghostBtn, marginTop: 10 }}
            onClick={() => setStage("entry")}
            disabled={busy}
          >
            返回修改
          </button>
        </div>
      )}

      {stage === "result" && transfer && (
        <div style={moneyStyles.body}>
          <div style={{ ...moneyStyles.card, textAlign: "center", padding: "28px 16px" }}>
            <div
              style={{
                width: 64,
                height: 64,
                borderRadius: 32,
                background: moneyColors.switchOn,
                color: "#fff",
                fontSize: 34,
                lineHeight: "64px",
                margin: "0 auto 14px",
              }}
            >
              ✓
            </div>
            <div style={{ fontSize: 18, fontWeight: 600 }} data-testid="transfer-result-status">
              {transfer.status === "pending" ? "转账已提交，等待对方收款" : transfer.status}
            </div>
            <div style={{ ...moneyStyles.amountLine, padding: "14px 0" }}>
              <span style={moneyStyles.amountSymbol}>¥</span>
              <span style={moneyStyles.amountValue}>{minorToYuan(transfer.amount.minor)}</span>
            </div>
            <div style={moneyStyles.caption}>转账单号 {transfer.transferId}</div>
            {transfer.memo && <div style={{ ...moneyStyles.muted, marginTop: 8 }}>{transfer.memo}</div>}
          </div>
          <button type="button" style={moneyStyles.primaryBtn} onClick={onBack} data-testid="transfer-done">
            完成
          </button>
        </div>
      )}

      {noteSheetOpen && (
        <div style={moneyStyles.sheetMask} onClick={() => setNoteSheetOpen(false)}>
          <div style={moneyStyles.sheet} onClick={(e) => e.stopPropagation()}>
            <div style={moneyStyles.sheetTitle}>转账说明</div>
            <textarea
              style={{ ...moneyStyles.field, minHeight: 88, resize: "none" }}
              maxLength={60}
              placeholder="收付款双方可见，最多60个字"
              value={note}
              onChange={(e) => setNote(e.target.value.slice(0, 60))}
              data-testid="transfer-note-input"
            />
            <div style={{ textAlign: "right", color: moneyColors.ink3, fontSize: 12, margin: "6px 2px 12px" }}>
              {note.length}/60
            </div>
            <div style={{ display: "flex", gap: 10 }}>
              <button type="button" style={moneyStyles.ghostBtn} onClick={() => setNoteSheetOpen(false)}>
                取消
              </button>
              <button
                type="button"
                style={moneyStyles.primaryBtn}
                onClick={() => setNoteSheetOpen(false)}
                data-testid="transfer-note-ok"
              >
                确定
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function Keypad({ onPress }: { onPress: (key: string) => void }) {
  const keys = ["1", "2", "3", "4", "5", "6", "7", "8", "9", ".", "0", "back"];
  return (
    <div style={moneyStyles.keypad} data-testid="transfer-keypad">
      {keys.map((k) => (
        <button
          key={k}
          type="button"
          style={{ ...moneyStyles.key, ...(k === "back" ? moneyStyles.keyAction : {}) }}
          onClick={() => onPress(k)}
          data-testid={`key-${k}`}
          aria-label={k === "back" ? "退格" : k}
        >
          {k === "back" ? "⌫" : k}
        </button>
      ))}
    </div>
  );
}
