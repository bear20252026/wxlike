import { useState } from "react";
import { api, downloadWithAuth } from "../api/client";
import { useAsync, useMutation } from "../api/useAsync";
import type { JsonRecord } from "../api/types";
import {
  Badge,
  Button,
  Card,
  DataTable,
  ErrorBox,
  Field,
  Notice,
  Pagination,
  Select,
  Spinner,
  TextInput,
  fmtCents,
  fmtTime,
} from "../components/ui";

interface ListReply {
  merchants?: JsonRecord[];
  cards?: JsonRecord[];
  refunds?: JsonRecord[];
  diffs?: JsonRecord[];
  entries?: JsonRecord[];
}
interface PageReply {
  total: number;
  rows: JsonRecord[];
}
interface OrdersReply {
  page: PageReply;
}

const ORDER_STATES = ["", "created", "paid", "refunded", "closed"];
const DIFF_DECISIONS = ["matched", "adjusted", "ignored"];

export function CommercePage() {
  return (
    <div className="page">
      <h1 className="page-title">商户 · 卡券 · 资金对账台（G14-04）</h1>
      <Notice tone="info">
        对账台为<strong>只读对账视图 + 差异挂起</strong>：历史分录归 G06 不可变账本所有，本台不提供
        编辑余额/改历史分录的入口；人工补账只能走借贷平衡的审批分录（ApproveMoney + 步进验证）。
        付款资料仅展示掩码，导出 CSV 带会话鉴权并做公式注入防护。
      </Notice>

      <MerchantCardsCard />
      <OrdersCard />
      <RefundsCard />
      <ReconCard />
      <JournalCard />
    </div>
  );
}

function MerchantCardsCard() {
  const [merchantId, setMerchantId] = useState("");
  const merchants = useAsync<ListReply>(() => api.get("/api/g14/commerce/merchants"), []);
  const cards = useAsync<ListReply>(
    () => api.get(`/api/g14/commerce/cards${merchantId ? `?merchant_id=${encodeURIComponent(merchantId)}` : ""}`),
    [merchantId],
  );

  return (
    <Card title="商户与卡券（GET /commerce/merchants · /commerce/cards）">
      {merchants.loading && <Spinner label="加载商户…" />}
      {merchants.error && <ErrorBox error={merchants.error} onRetry={merchants.reload} />}
      {merchants.data && (
        <DataTable<JsonRecord>
          rows={merchants.data.merchants ?? []}
          rowKey={(r) => String(r.id)}
          columns={[
            { key: "id", title: "商户 ID", render: (r) => <code>{String(r.id)}</code> },
            { key: "name", title: "名称" },
            { key: "payout_masked", title: "付款资料（掩码）", render: (r) => String(r.payout_masked ?? "—") },
            { key: "created_at", title: "创建时间", render: (r) => fmtTime(r.created_at) },
          ]}
        />
      )}
      <div className="filter-grid mt">
        <Field label="按商户过滤卡券 merchant_id">
          <TextInput value={merchantId} onChange={(e) => setMerchantId(e.target.value)} placeholder="留空查全部" />
        </Field>
      </div>
      {cards.loading && <Spinner label="加载卡券…" />}
      {cards.error && <ErrorBox error={cards.error} onRetry={cards.reload} />}
      {cards.data && (
        <DataTable<JsonRecord>
          rows={cards.data.cards ?? []}
          rowKey={(r) => String(r.id)}
          columns={[
            { key: "id", title: "卡券 ID", render: (r) => <code>{String(r.id)}</code> },
            { key: "merchant_id", title: "商户" },
            { key: "title", title: "卡券名称" },
            { key: "face_value_cents", title: "面值", render: (r) => fmtCents(r.face_value_cents) },
            { key: "state", title: "状态", render: (r) => <Badge tone={r.state === "redeemed" ? "ok" : "warn"}>{String(r.state)}</Badge> },
            { key: "issued_at", title: "发行时间", render: (r) => fmtTime(r.issued_at) },
          ]}
        />
      )}
      <p className="muted">卡券发行/核销写路径归 G06 商户运营域；管理台只做只读对账，不在此绕过账本写卡状态。</p>
    </Card>
  );
}

function OrdersCard() {
  const [filters, setFilters] = useState({ merchant_id: "", state: "" });
  const [offset, setOffset] = useState(0);
  const limit = 20;
  const [refundForm, setRefundForm] = useState({ order_id: "", amount_cents: "", reason: "", idem: "" });
  const [exportError, setExportError] = useState<string | null>(null);

  const orders = useAsync<OrdersReply>(
    () =>
      api.get<OrdersReply>(
        `/api/g14/commerce/orders?limit=${limit}&offset=${offset}&${new URLSearchParams(
          Object.fromEntries(Object.entries(filters).filter(([, v]) => v !== "")) as Record<string, string>,
        ).toString()}`,
      ),
    [filters, offset],
  );

  const refund = useMutation<Record<string, unknown>, { refund: JsonRecord }>(
    (body) => api.post(`/api/g14/commerce/orders/${encodeURIComponent(refundForm.order_id)}/refunds`, body),
    () => {
      setRefundForm({ order_id: "", amount_cents: "", reason: "", idem: "" });
      orders.reload();
    },
  );

  async function exportCsv() {
    setExportError(null);
    try {
      const qs = new URLSearchParams(
        Object.fromEntries(Object.entries(filters).filter(([, v]) => v !== "")) as Record<string, string>,
      ).toString();
      await downloadWithAuth(`/api/g14/commerce/orders/export.csv${qs ? `?${qs}` : ""}`, "orders-export.csv");
    } catch (e) {
      setExportError(e instanceof Error ? e.message : String(e));
    }
  }

  return (
    <Card
      title="订单与导出（GET /commerce/orders · /orders/export.csv）"
      extra={<Button onClick={exportCsv}>导出 CSV（鉴权）</Button>}
    >
      <div className="filter-grid">
        <Field label="商户 ID"><TextInput value={filters.merchant_id} onChange={(e) => { setFilters({ ...filters, merchant_id: e.target.value }); setOffset(0); }} /></Field>
        <Field label="订单状态">
          <Select value={filters.state} onChange={(e) => { setFilters({ ...filters, state: e.target.value }); setOffset(0); }}>
            {ORDER_STATES.map((s) => <option key={s} value={s}>{s || "全部"}</option>)}
          </Select>
        </Field>
      </div>
      {exportError && <ErrorBox error={new Error(exportError)} />}
      {orders.loading && <Spinner />}
      {orders.error && <ErrorBox error={orders.error} onRetry={orders.reload} />}
      {orders.data && (
        <>
          <DataTable<JsonRecord>
            rows={orders.data.page.rows}
            rowKey={(r) => String(r.id)}
            columns={[
              { key: "id", title: "订单 ID", render: (r) => <code>{String(r.id)}</code> },
              { key: "merchant_id", title: "商户" },
              { key: "internal_no", title: "内部单号" },
              { key: "external_no", title: "外部单号" },
              { key: "amount_cents", title: "金额", render: (r) => fmtCents(r.amount_cents) },
              { key: "currency", title: "币种" },
              { key: "state", title: "状态", render: (r) => <Badge tone="info">{String(r.state)}</Badge> },
              { key: "created_at", title: "创建", render: (r) => fmtTime(r.created_at) },
            ]}
          />
          <Pagination total={orders.data.page.total} limit={limit} offset={offset} onPage={setOffset} />
        </>
      )}

      <div className="detail-box mt">
        <div className="detail-title">发起退款（POST /commerce/orders/{'{id}'}/refunds，幂等键防重）</div>
        <div className="form-grid">
          <Field label="订单 ID"><TextInput value={refundForm.order_id} onChange={(e) => setRefundForm({ ...refundForm, order_id: e.target.value })} /></Field>
          <Field label="退款金额（分）"><TextInput inputMode="numeric" value={refundForm.amount_cents} onChange={(e) => setRefundForm({ ...refundForm, amount_cents: e.target.value.replace(/\D/g, "") })} /></Field>
          <Field label="退款理由"><TextInput value={refundForm.reason} onChange={(e) => setRefundForm({ ...refundForm, reason: e.target.value })} /></Field>
          <Field label="幂等键 idem"><TextInput value={refundForm.idem} onChange={(e) => setRefundForm({ ...refundForm, idem: e.target.value })} /></Field>
        </div>
        {refund.error && <ErrorBox error={refund.error} />}
        <Button
          variant="danger"
          disabled={refund.busy || !refundForm.order_id || !refundForm.amount_cents || !refundForm.reason || !refundForm.idem}
          onClick={() =>
            refund.run({
              amount_cents: Number(refundForm.amount_cents),
              reason: refundForm.reason,
              idem: refundForm.idem,
            })
          }
        >
          {refund.busy ? "提交中…" : "申请退款"}
        </Button>
      </div>
    </Card>
  );
}

function RefundsCard() {
  const refunds = useAsync<ListReply>(() => api.get("/api/g14/commerce/refunds"), []);
  const [note, setNote] = useState("");
  const [approveId, setApproveId] = useState("");
  const approve = useMutation<{ note: string }, { refund: JsonRecord }>(
    (body) => api.post(`/api/g14/commerce/refunds/${encodeURIComponent(approveId)}/approve`, body),
    () => { setNote(""); refunds.reload(); },
  );

  return (
    <Card title="退款审批（GET /commerce/refunds · POST /refunds/{'{id}'}/approve）">
      {refunds.loading && <Spinner />}
      {refunds.error && <ErrorBox error={refunds.error} onRetry={refunds.reload} />}
      {refunds.data && (
        <DataTable<JsonRecord>
          rows={refunds.data.refunds ?? []}
          rowKey={(r) => String(r.id)}
          columns={[
            { key: "id", title: "退款单", render: (r) => <code>{String(r.id)}</code> },
            { key: "order_id", title: "订单" },
            { key: "amount_cents", title: "金额", render: (r) => fmtCents(r.amount_cents) },
            { key: "state", title: "状态", render: (r) => <Badge tone={r.state === "approved" || r.state === "refunded" ? "ok" : "warn"}>{String(r.state)}</Badge> },
            { key: "approvals", title: "审批人数", render: (r) => String(r.approvals ?? "—") },
            { key: "created_at", title: "创建", render: (r) => fmtTime(r.created_at) },
            {
              key: "approve",
              title: "审批",
              render: (r) => (
                <Button onClick={() => setApproveId(String(r.id))}>选择审批</Button>
              ),
            },
          ]}
        />
      )}
      <div className="form-grid mt">
        <Field label="退款单 ID"><TextInput value={approveId} onChange={(e) => setApproveId(e.target.value)} placeholder="选择上表行或手填" /></Field>
        <Field label="审批备注 note（大额需双人审批，后端判定）"><TextInput value={note} onChange={(e) => setNote(e.target.value)} /></Field>
      </div>
      {approve.error && <ErrorBox error={approve.error} />}
      <Button variant="primary" disabled={approve.busy || !approveId || !note} onClick={() => approve.run({ note })}>
        {approve.busy ? "审批中…" : "批准退款"}
      </Button>
    </Card>
  );
}

function ReconCard() {
  const [batch, setBatch] = useState("");
  const diffs = useAsync<ListReply>(
    () => api.get(`/api/g14/commerce/recon${batch ? `?batch=${encodeURIComponent(batch)}` : ""}`),
    [batch],
  );
  const [resolve, setResolve] = useState({ id: "", decision: "matched", note: "" });
  const resolveMut = useMutation<{ decision: string; note: string }, { diff: JsonRecord }>(
    (body) => api.post(`/api/g14/commerce/recon/${encodeURIComponent(resolve.id)}/resolve`, body),
    () => { setResolve((r) => ({ ...r, note: "" })); diffs.reload(); },
  );

  return (
    <Card title="对账差异挂起（GET /commerce/recon · POST /recon/{'{id}'}/resolve）">
      <div className="filter-grid">
        <Field label="对账批次 batch"><TextInput value={batch} onChange={(e) => setBatch(e.target.value)} /></Field>
      </div>
      {diffs.loading && <Spinner />}
      {diffs.error && <ErrorBox error={diffs.error} onRetry={diffs.reload} />}
      {diffs.data && (
        <DataTable<JsonRecord>
          rows={diffs.data.diffs ?? []}
          rowKey={(r) => String(r.id)}
          columns={[
            { key: "id", title: "差异 ID", render: (r) => <code>{String(r.id)}</code> },
            { key: "batch", title: "批次" },
            { key: "external_no", title: "外部单号" },
            { key: "internal_no", title: "内部单号" },
            { key: "kind", title: "差异类型" },
            { key: "amount_delta_cents", title: "差额", render: (r) => fmtCents(r.amount_delta_cents) },
            { key: "state", title: "状态", render: (r) => <Badge tone={r.state === "open" ? "bad" : "ok"}>{String(r.state)}</Badge> },
            { key: "resolved_by", title: "处理人", render: (r) => String(r.resolved_by || "—") },
            { key: "resolved_at", title: "处理时间", render: (r) => fmtTime(r.resolved_at) },
            {
              key: "act",
              title: "处理",
              render: (r) => <Button onClick={() => setResolve({ ...resolve, id: String(r.id) })}>选择</Button>,
            },
          ]}
        />
      )}
      <div className="form-grid mt">
        <Field label="差异 ID"><TextInput value={resolve.id} onChange={(e) => setResolve({ ...resolve, id: e.target.value })} /></Field>
        <Field label="处理决策 decision">
          <Select value={resolve.decision} onChange={(e) => setResolve({ ...resolve, decision: e.target.value })}>
            {DIFF_DECISIONS.map((d) => <option key={d} value={d}>{d}</option>)}
          </Select>
        </Field>
        <Field label="处理说明 note（必填，复核可见）"><TextInput value={resolve.note} onChange={(e) => setResolve({ ...resolve, note: e.target.value })} /></Field>
      </div>
      {resolveMut.error && <ErrorBox error={resolveMut.error} />}
      <Button variant="primary" disabled={resolveMut.busy || !resolve.id || !resolve.note} onClick={() => resolveMut.run({ decision: resolve.decision, note: resolve.note })}>
        {resolveMut.busy ? "提交中…" : "挂起/处理差异"}
      </Button>
    </Card>
  );
}

interface JournalLine {
  account: string;
  direction: "debit" | "credit";
  amount_cents: string;
}

function JournalCard() {
  const journal = useAsync<ListReply>(() => api.get("/api/g14/commerce/journal"), []);
  const [form, setForm] = useState({ entry_no: "", memo: "", source: "" });
  const [lines, setLines] = useState<JournalLine[]>([
    { account: "", direction: "debit", amount_cents: "" },
    { account: "", direction: "credit", amount_cents: "" },
  ]);
  const post = useMutation<Record<string, unknown>, { entries: JsonRecord[] }>(
    (body) => api.post("/api/g14/commerce/journal", body),
    () => { setForm({ entry_no: "", memo: "", source: "" }); setLines([{ account: "", direction: "debit", amount_cents: "" }, { account: "", direction: "credit", amount_cents: "" }]); journal.reload(); },
  );

  function updateLine(i: number, patch: Partial<JournalLine>) {
    setLines((ls) => ls.map((l, idx) => (idx === i ? { ...l, ...patch } : l)));
  }

  return (
    <Card title="只读日记账与平衡补账分录（GET /commerce/journal · POST /commerce/journal）">
      {journal.loading && <Spinner />}
      {journal.error && <ErrorBox error={journal.error} onRetry={journal.reload} />}
      {journal.data && (
        <DataTable<JsonRecord>
          rows={journal.data.entries ?? []}
          rowKey={(r, i) => `${String(r.entry_no ?? i)}-${i}`}
          columns={[
            { key: "entry_no", title: "分录号", render: (r) => <code>{String(r.entry_no)}</code> },
            { key: "memo", title: "摘要" },
            { key: "source", title: "来源" },
            { key: "lines", title: "分录行", render: (r) => <pre className="inline-json">{JSON.stringify(r.lines)}</pre> },
            { key: "created_at", title: "时间", render: (r) => fmtTime(r.created_at) },
          ]}
        />
      )}

      <div className="detail-box mt">
        <div className="detail-title">人工补账（借贷必须平衡；不改历史分录，只追加新分录）</div>
        <div className="form-grid">
          <Field label="分录号 entry_no（幂等）"><TextInput value={form.entry_no} onChange={(e) => setForm({ ...form, entry_no: e.target.value })} /></Field>
          <Field label="摘要 memo"><TextInput value={form.memo} onChange={(e) => setForm({ ...form, memo: e.target.value })} /></Field>
          <Field label="来源 source"><TextInput value={form.source} onChange={(e) => setForm({ ...form, source: e.target.value })} placeholder="admin-recon" /></Field>
        </div>
        {lines.map((line, i) => (
          <div className="line-row" key={i}>
            <TextInput placeholder="科目 account（如 cash / merchant_payable）" value={line.account} onChange={(e) => updateLine(i, { account: e.target.value })} />
            <Select value={line.direction} onChange={(e) => updateLine(i, { direction: e.target.value as "debit" | "credit" })}>
              <option value="debit">借 debit</option>
              <option value="credit">贷 credit</option>
            </Select>
            <TextInput inputMode="numeric" placeholder="金额（分）" value={line.amount_cents} onChange={(e) => updateLine(i, { amount_cents: e.target.value.replace(/\D/g, "") })} />
            <Button onClick={() => setLines((ls) => ls.filter((_, idx) => idx !== i))}>删除</Button>
          </div>
        ))}
        <Button onClick={() => setLines((ls) => [...ls, { account: "", direction: "debit", amount_cents: "" }])}>加一行</Button>
        {post.error && <ErrorBox error={post.error} />}
        <Button
          variant="primary"
          disabled={post.busy || !form.entry_no || !form.memo || !form.source || lines.some((l) => !l.account || !l.amount_cents)}
          onClick={() =>
            post.run({
              ...form,
              lines: lines.map((l) => ({ account: l.account, direction: l.direction, amount_cents: Number(l.amount_cents) })),
            })
          }
        >
          {post.busy ? "提交中…" : "提交平衡分录"}
        </Button>
      </div>
    </Card>
  );
}
