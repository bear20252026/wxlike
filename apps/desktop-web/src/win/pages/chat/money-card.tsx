/**
 * 聊天历史资金卡（Windows 对齐 Android `MoneyCards.kt`）。
 *
 * 当历史消息 `kind = "transfer" | "redpacket"` 时渲染：
 * - 转账：待收款 / 已收款 / 已拒绝 / 已过期；收款人可见"收款/拒绝"；
 * - 红包：待领取 / 已领完 / 已过期；可"领取"，领取金额只来自 redpacket.claim 返回。
 *
 * 挂载点（待宿主接线，本文件不强行改别人的渲染文件）：
 *   `src/win/pages/chat/messages.tsx` 约 491–498 行气泡正文分支
 *   （当前为 `m.body.kind === "image" / "file" / else 文本`）。
 *   在 else 文本分支前加：
 *   ```tsx
 *   {(m.body.kind === "transfer" || m.body.kind === "redpacket") && (
 *     <MoneyChatCard kind={m.body.kind} body={m.body as Record<string, unknown>} myUserId={...} />
 *   )}
 *   ```
 *   若该文件被并行代理占用，则仅交付本组件，由宿主统一挂载（见报告"Windows 待挂载项"）。
 *
 * 注意：服务端 transfer/redpacket create 当前**未写会话卡片消息**，本组件只做
 * 历史前向兼容渲染；待服务端落库 kind=transfer/redpacket 消息后即自动生效。
 */
import { useMemo, useState } from "react";
import {
  asMoney,
  commerceErrorText,
  createCommerceClient,
  formatMoney,
  redpacketStatusText,
  transferStatusText,
  type CommerceClient,
  type RedPacketClaim,
  type Transfer,
} from "../../service/commerce";
import { getWinCoreClient } from "../../service/singleton";
import { moneyColors } from "../money/money-theme";

export interface MoneyChatCardProps {
  kind: "transfer" | "redpacket";
  /** 消息 body（MessageBody 索引签名）；也兼容直接传资金 payload。 */
  body?: Record<string, unknown>;
  /** 兜底：部分历史消息把 JSON 放在 text 里。 */
  text?: string;
  myUserId?: string;
  client?: CommerceClient;
}

function extractPayload(body: Record<string, unknown> | undefined, text?: string): Record<string, unknown> {
  if (body && (body.transfer_id || body.packet_id || body.amount || body.status)) return body;
  if (text) {
    try {
      const parsed = JSON.parse(text) as Record<string, unknown>;
      if (parsed && typeof parsed === "object") return parsed;
    } catch {
      /* 非 JSON 文本，忽略 */
    }
  }
  return body ?? {};
}

function readId(p: Record<string, unknown>, ...keys: string[]): string {
  for (const k of keys) {
    const v = p[k];
    if (typeof v === "string" && v) return v;
  }
  return "";
}

export function MoneyChatCard({ kind, body, text, myUserId, client: clientProp }: MoneyChatCardProps) {
  const client = useMemo(() => clientProp ?? createCommerceClient(getWinCoreClient()), [clientProp]);
  const payload = useMemo(() => extractPayload(body, text), [body, text]);

  const [transfer, setTransfer] = useState<Transfer | null>(null);
  const [claim, setClaim] = useState<RedPacketClaim | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const isTransfer = kind === "transfer";
  const id = isTransfer
    ? readId(payload, "transfer_id", "transferId", "id")
    : readId(payload, "packet_id", "packetId", "id");
  const status = String(transfer?.status ?? payload.status ?? "pending");
  const amount = asMoney(payload.amount);
  const memo = String(payload.memo ?? payload.blessing ?? "");
  const payeeId = readId(payload, "payee_id", "payeeId");
  const isPayee = Boolean(myUserId && payeeId && myUserId === payeeId);
  const pending = status === "pending";

  async function onAccept() {
    if (!id || busy) return;
    setBusy(true);
    setError(null);
    try {
      const t = await client.transferAccept(id);
      setTransfer(t);
    } catch (e) {
      setError(commerceErrorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function onReject() {
    if (!id || busy) return;
    setBusy(true);
    setError(null);
    try {
      const t = await client.transferReject(id);
      setTransfer(t);
    } catch (e) {
      setError(commerceErrorText(e));
    } finally {
      setBusy(false);
    }
  }

  async function onClaim() {
    if (!id || busy) return;
    setBusy(true);
    setError(null);
    try {
      // 领取金额只来自 claim 返回。
      const c = await client.redPacketClaim(id);
      setClaim(c);
    } catch (e) {
      setError(commerceErrorText(e));
    } finally {
      setBusy(false);
    }
  }

  const cardBg = isTransfer ? "#F2F8F4" : "#FFF4F0";
  const accent = isTransfer ? moneyColors.switchOn : moneyColors.red;
  const title = isTransfer ? "转账" : "红包";
  const statusText = isTransfer ? transferStatusText(status) : redpacketStatusText(status);
  const claimedAmount = claim ? formatMoney(claim.amount) : null;

  return (
    <div
      data-testid={`money-card-${kind}`}
      style={{
        width: 248,
        borderRadius: 10,
        background: cardBg,
        border: `1px solid ${moneyColors.hair}`,
        overflow: "hidden",
        fontFamily: 'inherit',
      }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 10, padding: "12px 14px" }}>
        <div
          style={{
            width: 38,
            height: 38,
            borderRadius: 8,
            background: accent,
            color: "#fff",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            fontSize: 18,
            flex: "0 0 auto",
          }}
        >
          {isTransfer ? "¥" : "🧧"}
        </div>
        <div style={{ flex: 1, minWidth: 0 }}>
          <div style={{ fontSize: 15, fontWeight: 600, color: moneyColors.ink }}>{title}</div>
          <div style={{ fontSize: 12, color: moneyColors.ink2, marginTop: 2, whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
            {claimedAmount ?? (amount.minor !== "0" ? formatMoney(amount) : memo || statusText)}
          </div>
        </div>
      </div>

      <div style={{ padding: "0 14px 12px" }}>
        <div style={{ fontSize: 12, color: moneyColors.ink2, marginBottom: 8 }} data-testid="money-card-status">
          {claimedAmount ? `已领取 ${claimedAmount}` : statusText}
        </div>

        {isTransfer && pending && isPayee && (
          <div style={{ display: "flex", gap: 8 }}>
            <button
              type="button"
              onClick={onAccept}
              disabled={busy}
              data-testid="money-card-accept"
              style={{ flex: 1, height: 32, border: "none", borderRadius: 6, background: moneyColors.switchOn, color: "#fff", fontSize: 13, cursor: "pointer" }}
            >
              {busy ? "处理中…" : "收款"}
            </button>
            <button
              type="button"
              onClick={onReject}
              disabled={busy}
              data-testid="money-card-reject"
              style={{ flex: 1, height: 32, border: `1px solid ${moneyColors.hair}`, borderRadius: 6, background: "#fff", color: moneyColors.ink2, fontSize: 13, cursor: "pointer" }}
            >
              拒绝
            </button>
          </div>
        )}

        {!isTransfer && pending && (
          <button
            type="button"
            onClick={onClaim}
            disabled={busy}
            data-testid="money-card-claim"
            style={{ width: "100%", height: 32, border: "none", borderRadius: 6, background: moneyColors.red, color: "#fff", fontSize: 13, cursor: "pointer" }}
          >
            {busy ? "开启中…" : "领取红包"}
          </button>
        )}

        {error && (
          <div style={{ fontSize: 12, color: moneyColors.red, marginTop: 8 }} data-testid="money-card-error">
            {error}
          </div>
        )}
      </div>
    </div>
  );
}

/** 供宿主在无法解析 body 时安全渲染的纯文本兜底（不抛异常）。 */
export function MoneyChatCardFallback({ text }: { text?: string }) {
  return (
    <div data-testid="money-card-fallback" style={{ fontSize: 13, color: moneyColors.ink2, padding: "4px 0" }}>
      {text || "[转账/红包消息]"}
    </div>
  );
}
