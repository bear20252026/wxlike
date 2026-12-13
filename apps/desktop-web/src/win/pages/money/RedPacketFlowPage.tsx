/**
 * Windows 红包流程（与 Android `RedPacketFlowPage.kt` 同构，视觉同源 money-theme）。
 *
 * 两种模式：
 * - 发送模式（无 packetId）：金额/个数/祝福语/封面 → redpacket.create → 结果；
 * - 领取模式（传 packetId）：redpacket.get 裁定状态 → redpacket.claim，
 *   **领取金额只来自 claim 返回的 `amount`**，前端不按 total/count 估算。
 *
 * 微信式行为（报告逐条核对）：
 * 1. 红包金额只来自 `redpacket.claim` 返回（领取成功页）；发送页 total 来自 create 响应；
 * 2. 封面白名单仅 default（后端 config 白名单 ["default"]），非 default 未知 id 会被 400；
 * 3. 底部固定"24 小时未领完原路退回"提示；
 * 4. 金额全程字符串分，无浮点。
 */
import { useEffect, useMemo, useState } from "react";
import {
  commerceErrorText,
  createCommerceClient,
  formatMoney,
  isPositiveMinor,
  yuanToMinor,
  type CommerceClient,
  type RedPacket,
  type RedPacketClaim,
  type RedPacketDetail,
} from "../../service/commerce";
import { getWinCoreClient } from "../../service/singleton";
import { moneyColors, moneyStyles, sanitizeAmountInput } from "./money-theme";

export interface RedPacketFlowPageProps {
  client?: CommerceClient;
  /** 发送模式必填：会话 id（后端校验群成员）。 */
  conversationId?: string;
  /** 领取模式：红包 id；传入即进入领取/详情模式。 */
  packetId?: string;
  onBack?: () => void;
  /** 打开"我的红包封面"页（由宿主路由注入；未注入时仅提示）。 */
  onOpenCovers?: () => void;
  /** 宿主在封面页选定后回填的 cover_id（受控；缺省为空=默认封面）。 */
  coverId?: string;
  onDone?: (result: RedPacket | RedPacketClaim) => void;
}

export function RedPacketFlowPage({
  client: clientProp,
  conversationId,
  packetId,
  coverId,
  onBack,
  onOpenCovers,
  onDone,
}: RedPacketFlowPageProps) {
  const client = useMemo(
    () => clientProp ?? createCommerceClient(getWinCoreClient()),
    [clientProp],
  );
  const claimMode = Boolean(packetId);

  return claimMode ? (
    <ClaimMode
      client={client}
      packetId={packetId!}
      onBack={onBack}
      onDone={onDone ? (c) => onDone(c) : undefined}
    />
  ) : (
    <SendMode
      client={client}
      conversationId={conversationId}
      coverId={coverId}
      onBack={onBack}
      onOpenCovers={onOpenCovers}
      onDone={onDone ? (p) => onDone(p) : undefined}
    />
  );
}

/* ---------------- 发送模式 ---------------- */

function SendMode({
  client,
  conversationId,
  coverId,
  onBack,
  onOpenCovers,
  onDone,
}: {
  client: CommerceClient;
  conversationId?: string;
  /** 宿主在封面页选定后回填；缺省空串=默认封面。 */
  coverId?: string;
  onBack?: () => void;
  onOpenCovers?: () => void;
  onDone?: (r: RedPacket) => void;
}) {
  const [amountInput, setAmountInput] = useState("");
  const [countInput, setCountInput] = useState("1");
  const [blessing, setBlessing] = useState("恭喜发财，大吉大利");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [created, setCreated] = useState<RedPacket | null>(null);

  const amountMinor = useMemo(() => {
    try {
      return yuanToMinor(amountInput);
    } catch {
      return "";
    }
  }, [amountInput]);
  const amountValid = isPositiveMinor(amountMinor);
  const count = Number(countInput);
  const countValid = Number.isInteger(count) && count >= 1 && count <= 100;
  const canSubmit = Boolean(conversationId && amountValid && countValid && !busy);

  async function handleCreate() {
    if (!conversationId) {
      setError("缺少会话上下文，无法发送红包（需要 conversation_id）");
      return;
    }
    if (!amountValid) {
      setError("请输入正确的红包金额");
      return;
    }
    if (!countValid) {
      setError("红包个数需为 1–100 的整数");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const packet = await client.redPacketCreate(
        conversationId,
        amountMinor,
        count,
        blessing.trim(),
        // 受控 coverId 缺省（宿主未回填）时归一为空串=默认封面，避免向客户端传 undefined。
        coverId ?? "",
      );
      setCreated(packet);
      onDone?.(packet);
    } catch (e) {
      setError(commerceErrorText(e));
    } finally {
      setBusy(false);
    }
  }

  if (created) {
    return (
      <div style={moneyStyles.page} data-testid="redpacket-sent">
        <div style={moneyStyles.navBar}>
          <button type="button" style={moneyStyles.navBtn} onClick={onBack}>‹ 返回</button>
          <span style={moneyStyles.navTitle}>红包已发出</span>
          <span style={{ width: 48 }} />
        </div>
        <div style={moneyStyles.body}>
          <div style={{ ...moneyStyles.card, textAlign: "center", padding: "28px 16px" }}>
            <div style={{ fontSize: 40 }}>🧧</div>
            <div style={{ fontSize: 18, fontWeight: 600, margin: "10px 0 6px" }}>
              红包已发出
            </div>
            {/* 发送总额来自 create 响应，不使用本地输入二次计算 */}
            <div style={{ fontSize: 26, fontWeight: 700, color: moneyColors.red }} data-testid="redpacket-created-total">
              {formatMoney(created.total)}
            </div>
            <div style={moneyStyles.caption}>
              共 {created.count} 个 · 单号 {created.packetId}
            </div>
            <div style={{ ...moneyStyles.caption, marginTop: 8 }}>
              状态：{created.status} · 24 小时未领完将原路退回
            </div>
          </div>
          <button type="button" style={moneyStyles.primaryBtn} onClick={onBack}>完成</button>
        </div>
      </div>
    );
  }

  return (
    <div style={moneyStyles.page} data-testid="redpacket-send">
      <div style={moneyStyles.navBar}>
        <button type="button" style={moneyStyles.navBtn} onClick={onBack}>‹ 返回</button>
        <span style={moneyStyles.navTitle}>发红包</span>
        <span style={{ width: 48 }} />
      </div>

      <div style={moneyStyles.body}>
        <div style={{ ...moneyStyles.card, background: moneyColors.red, color: "#fff" }}>
          <div style={{ display: "flex", alignItems: "baseline", justifyContent: "center", gap: 4, padding: "10px 0" }}>
            <span style={{ fontSize: 20 }}>¥</span>
            <input
              value={amountInput}
              onChange={(e) => setAmountInput(sanitizeAmountInput(e.target.value))}
              placeholder="0.00"
              inputMode="decimal"
              aria-label="红包金额"
              data-testid="redpacket-amount"
              style={{
                border: "none",
                outline: "none",
                background: "transparent",
                color: "#fff",
                fontSize: 34,
                fontWeight: 700,
                width: 200,
                textAlign: "center",
              }}
            />
          </div>
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", borderTop: "1px solid rgba(255,255,255,0.25)", paddingTop: 12 }}>
            <span style={{ fontSize: 14 }}>红包个数</span>
            <input
              value={countInput}
              onChange={(e) => setCountInput(e.target.value.replace(/[^\d]/g, "").slice(0, 3))}
              inputMode="numeric"
              aria-label="红包个数"
              data-testid="redpacket-count"
              style={{ width: 80, border: "none", borderRadius: 6, padding: "6px 8px", fontSize: 15, textAlign: "right" }}
            />
          </div>
        </div>

        <div style={moneyStyles.card}>
          <div style={moneyStyles.row}>
            <span style={moneyStyles.rowLabel}>祝福语</span>
            <input
              style={{ ...moneyStyles.field, width: 200, textAlign: "right" }}
              value={blessing}
              maxLength={30}
              onChange={(e) => setBlessing(e.target.value)}
              data-testid="redpacket-blessing"
            />
          </div>
          <div style={{ ...moneyStyles.row, borderBottom: "none" }}>
            <span style={moneyStyles.rowLabel}>红包封面</span>
            <button
              type="button"
              onClick={onOpenCovers}
              data-testid="redpacket-cover-row"
              style={{ border: "none", background: "transparent", color: moneyColors.ink2, fontSize: 15, cursor: "pointer" }}
            >
              {coverId || "默认封面"} ›
            </button>
          </div>
        </div>

        {error && <div style={moneyStyles.bannerError} data-testid="redpacket-error">{error}</div>}
        {!conversationId && (
          <div style={moneyStyles.bannerWarn}>缺少会话上下文：红包需在群聊/会话内发送（conversation_id）。</div>
        )}

        <button
          type="button"
          style={{ ...moneyStyles.redBtn, ...(canSubmit ? {} : { background: moneyColors.switchOff, cursor: "not-allowed" }) }}
          disabled={!canSubmit}
          onClick={handleCreate}
          data-testid="redpacket-submit"
        >
          {busy ? "塞钱中…" : "塞钱进红包"}
        </button>
        <div style={{ textAlign: "center", color: moneyColors.ink3, fontSize: 12, marginTop: 12 }}>
          未领取的红包，将于 24 小时后发起退款
        </div>
      </div>
    </div>
  );
}

/* ---------------- 领取模式 ---------------- */

function ClaimMode({
  client,
  packetId,
  onBack,
  onDone,
}: {
  client: CommerceClient;
  packetId: string;
  onBack?: () => void;
  onDone?: (r: RedPacketClaim) => void;
}) {
  const [detail, setDetail] = useState<RedPacketDetail | null>(null);
  const [claim, setClaim] = useState<RedPacketClaim | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    client
      .redPacketGet(packetId)
      .then((d) => alive && setDetail(d))
      .catch((e) => alive && setError(commerceErrorText(e)));
    return () => {
      alive = false;
    };
  }, [client, packetId]);

  async function handleClaim() {
    setBusy(true);
    setError(null);
    try {
      // 领取金额只取 claim 响应，绝不按 total/count 估算。
      const c = await client.redPacketClaim(packetId);
      setClaim(c);
      onDone?.(c);
      // 刷新详情以展示领取明细。
      client.redPacketGet(packetId).then(setDetail).catch(() => undefined);
    } catch (e) {
      setError(commerceErrorText(e));
      // 领完/过期后刷新状态，按钮区据此切换。
      client.redPacketGet(packetId).then(setDetail).catch(() => undefined);
    } finally {
      setBusy(false);
    }
  }

  const depleted = detail?.status === "claimed" || detail?.status === "depleted" || detail?.status === "expired";

  return (
    <div style={moneyStyles.page} data-testid="redpacket-claim">
      <div style={moneyStyles.navBar}>
        <button type="button" style={moneyStyles.navBtn} onClick={onBack}>‹ 返回</button>
        <span style={moneyStyles.navTitle}>红包</span>
        <span style={{ width: 48 }} />
      </div>

      <div style={moneyStyles.body}>
        <div style={{ ...moneyStyles.card, textAlign: "center", background: moneyColors.red, color: "#fff" }}>
          <div style={{ fontSize: 40 }}>🧧</div>
          <div style={{ fontSize: 16, margin: "8px 0" }}>{detail ? "恭喜发财，大吉大利" : "加载中…"}</div>
          {detail && (
            <div style={{ fontSize: 13, opacity: 0.9 }}>
              {detail.count} 个红包 · 总额 {formatMoney(detail.total)} · {detail.status}
            </div>
          )}
        </div>

        {claim ? (
          <div style={{ ...moneyStyles.card, textAlign: "center" }} data-testid="redpacket-claim-result">
            <div style={{ fontSize: 16, color: moneyColors.ink2 }}>领取成功</div>
            {/* 金额只来自 claim 返回 */}
            <div style={{ fontSize: 34, fontWeight: 700, color: moneyColors.red, margin: "8px 0" }} data-testid="claim-amount">
              {formatMoney(claim.amount)}
            </div>
            <div style={moneyStyles.caption}>领取时间 {claim.claimedAt}</div>
          </div>
        ) : (
          <button
            type="button"
            style={{ ...moneyStyles.redBtn, ...(depleted || busy ? { background: moneyColors.switchOff, cursor: "not-allowed" } : {}) }}
            disabled={depleted || busy || !detail}
            onClick={handleClaim}
            data-testid="redpacket-open"
          >
            {busy ? "开启中…" : depleted ? (detail?.status === "expired" ? "红包已过期" : "红包已被领完") : "开"}
          </button>
        )}

        {error && <div style={moneyStyles.bannerError} data-testid="redpacket-claim-error">{error}</div>}

        {detail && detail.claims.length > 0 && (
          <div style={moneyStyles.card}>
            <div style={{ fontWeight: 600, marginBottom: 8 }}>领取明细</div>
            {detail.claims.map((c) => (
              <div key={`${c.userId}-${c.claimedAt}`} style={{ ...moneyStyles.row, borderBottom: "none" }}>
                <span style={moneyStyles.rowLabel}>{c.userId}</span>
                <span style={moneyStyles.rowValue}>{formatMoney(c.amount)}</span>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
