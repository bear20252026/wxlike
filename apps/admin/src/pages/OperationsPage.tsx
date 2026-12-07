import { useState } from "react";
import { api } from "../api/client";
import { useAsync, useMutation } from "../api/useAsync";
import type { HealthSummary, JsonRecord } from "../api/types";
import { privacyDownloadUrl } from "../api/client";
import {
  Badge,
  Button,
  Card,
  DataTable,
  ErrorBox,
  Field,
  JsonView,
  Notice,
  Pagination,
  Select,
  Spinner,
  TextArea,
  TextInput,
  fmtTime,
} from "../components/ui";

interface JobPage {
  total: number;
  rows: JsonRecord[];
}
interface JobsReply {
  page: JobPage;
}
interface PrivacyPage {
  total: number;
  limit: number;
  offset: number;
  rows: JsonRecord[];
}
interface PrivacyList {
  // 新契约：page 为真分页；requests 是旧版兼容字段（= 当前页 rows）。
  page?: PrivacyPage;
  requests?: JsonRecord[];
}
interface HealthReply {
  health: HealthSummary;
}

const JOB_KINDS = ["", "transcode", "push", "sync", "import", "privacy_export", "batch_suspend"];
const JOB_STATES = ["", "queued", "running", "succeeded", "failed", "cancelled"];
const JOBS_PAGE_SIZE = 20;
const PRIVACY_PAGE_SIZE = 20;
const PRIVACY_PAGE_SIZE_OPTIONS = [10, 20, 50];

export function OperationsPage() {
  return (
    <div className="page">
      <h1 className="page-title">运营作业 · 隐私请求 · 可观测（G14-05）</h1>
      <Notice tone="info">
        作业批处理幂等、可重试、可取消且全程审计；隐私导出/删除走状态机与合规留痕，取件令牌一次性；
        健康与指标为只读入口，不提供任意 shell 或配置写口。
      </Notice>

      <JobsCard />
      <PrivacyCard />
      <HealthCard />
    </div>
  );
}

function JobsCard() {
  const [filters, setFilters] = useState({ kind: "", state: "" });
  const [offset, setOffset] = useState(0);

  // 真实分页：limit/offset 发给后端，总数取 page.total；后端不支持时不伪造。
  const queryString = new URLSearchParams(
    Object.fromEntries(
      Object.entries({
        ...filters,
        limit: String(JOBS_PAGE_SIZE),
        offset: String(offset),
      }).filter(([, v]) => v !== ""),
    ) as Record<string, string>,
  ).toString();

  const jobs = useAsync<JobsReply>(
    () => api.get<JobsReply>(`/api/g14/jobs?${queryString}`),
    [filters, offset],
  );

  function updateFilter(patch: Partial<typeof filters>) {
    setFilters((f) => ({ ...f, ...patch }));
    setOffset(0);
  }

  function searchFirstPage() {
    setOffset(0);
    jobs.reload();
  }

  const retry = useMutation<{ id: string }, { job: JsonRecord }>(
    ({ id }) => api.post(`/api/g14/jobs/${encodeURIComponent(id)}/retry`),
    () => jobs.reload(),
  );
  const cancel = useMutation<{ id: string }, { job: JsonRecord }>(
    ({ id }) => api.post(`/api/g14/jobs/${encodeURIComponent(id)}/cancel`),
    () => jobs.reload(),
  );

  return (
    <Card title="运营作业（GET /api/g14/jobs · retry/cancel）">
      <div className="filter-grid">
        <Field label="作业类型 kind">
          <Select value={filters.kind} onChange={(e) => updateFilter({ kind: e.target.value })}>
            {JOB_KINDS.map((k) => <option key={k} value={k}>{k || "全部"}</option>)}
          </Select>
        </Field>
        <Field label="状态 state">
          <Select value={filters.state} onChange={(e) => updateFilter({ state: e.target.value })}>
            {JOB_STATES.map((s) => <option key={s} value={s}>{s || "全部"}</option>)}
          </Select>
        </Field>
        <div className="filter-actions"><Button variant="primary" onClick={searchFirstPage}>查询</Button></div>
      </div>

      {jobs.loading && <Spinner />}
      {jobs.error && <ErrorBox error={jobs.error} onRetry={jobs.reload} />}
      {jobs.data && !jobs.data.page && (
        <Notice tone="bad">后端未提供该列表的分页结构（响应缺少 page 字段），请确认 adminx 版本；可点「重试」。</Notice>
      )}
      {jobs.data?.page && (
        <>
          <DataTable<JsonRecord>
            rows={jobs.data.page.rows}
            rowKey={(r) => String(r.id)}
            emptyText="暂无作业（真实空结果，非假数据）"
            columns={[
              { key: "id", title: "作业 ID", render: (r) => <code>{String(r.id)}</code> },
              { key: "kind", title: "类型" },
              { key: "state", title: "状态", render: (r) => <Badge tone={r.state === "succeeded" ? "ok" : r.state === "failed" ? "bad" : "warn"}>{String(r.state)}</Badge> },
              { key: "attempts", title: "尝试次数" },
              { key: "created_at", title: "创建", render: (r) => fmtTime(r.created_at) },
              { key: "updated_at", title: "更新", render: (r) => fmtTime(r.updated_at) },
              {
                key: "actions",
                title: "操作",
                render: (r) => (
                  <div className="row-actions">
                    {(r.state === "failed" || r.state === "cancelled") && (
                      <Button disabled={retry.busy} onClick={() => retry.run({ id: String(r.id) })}>重试</Button>
                    )}
                    {(r.state === "queued" || r.state === "running") && (
                      <Button variant="danger" disabled={cancel.busy} onClick={() => cancel.run({ id: String(r.id) })}>取消</Button>
                    )}
                  </div>
                ),
              },
            ]}
          />
          <Pagination
            total={jobs.data.page.total}
            limit={JOBS_PAGE_SIZE}
            offset={offset}
            onPage={setOffset}
          />
        </>
      )}
      {(retry.error || cancel.error) && <ErrorBox error={retry.error ?? cancel.error} />}
      {(retry.data || cancel.data) && (
        <div className="mt">
          <JsonView value={(retry.data ?? cancel.data) as unknown} />
        </div>
      )}
    </Card>
  );
}

function PrivacyCard() {
  const [userId, setUserId] = useState("");
  const [pageSize, setPageSize] = useState(PRIVACY_PAGE_SIZE);
  const [offset, setOffset] = useState(0);

  // 真实分页：limit/offset 发给后端，总数取 page.total；后端不支持时不伪造。
  const privacyQuery = new URLSearchParams(
    Object.fromEntries(
      Object.entries({
        user_id: userId,
        limit: String(pageSize),
        offset: String(offset),
      }).filter(([, v]) => v !== ""),
    ) as Record<string, string>,
  ).toString();

  const requests = useAsync<PrivacyList>(
    () => api.get<PrivacyList>(`/api/g14/privacy/requests?${privacyQuery}`),
    [privacyQuery],
  );

  function changeUserFilter(value: string) {
    setUserId(value);
    setOffset(0); // 筛选条件变化回第 1 页
  }
  function changePageSize(size: number) {
    setPageSize(size);
    setOffset(0);
  }
  function searchFirstPage() {
    setOffset(0);
    requests.reload();
  }
  const [form, setForm] = useState({ user_id: "", kind: "export", reason: "" });
  const [created, setCreated] = useState<{ id: string; token: string } | null>(null);
  const [copied, setCopied] = useState(false);
  const [fulfillId, setFulfillId] = useState("");
  const [fulfillReason, setFulfillReason] = useState("");

  const create = useMutation<Record<string, unknown>, { request: JsonRecord; download_token: string }>(
    (body) => api.post("/api/g14/privacy/requests", body),
    (res) => {
      setCreated({ id: String(res.request.id), token: res.download_token });
      setCopied(false);
      setForm({ user_id: "", kind: "export", reason: "" });
      requests.reload();
    },
  );
  const refresh = useMutation<{ id: string }, { request: JsonRecord }>(
    ({ id }) => api.post(`/api/g14/privacy/requests/${encodeURIComponent(id)}/refresh`),
    () => requests.reload(),
  );
  const fulfill = useMutation<{ id: string; reason: string }, { request: JsonRecord }>(
    ({ id, reason }) => api.post(`/api/g14/privacy/requests/${encodeURIComponent(id)}/fulfill`, { reason }),
    () => { setFulfillReason(""); requests.reload(); },
  );

  async function copyToken() {
    if (!created) return;
    try {
      await navigator.clipboard.writeText(created.token);
      setCopied(true);
    } catch {
      // 剪贴板权限被拒时让用户手动选择文本复制。
      setCopied(false);
    }
  }

  return (
    <Card title="隐私请求（导出 / 删除状态机 · 合规留痕）">
      <div className="filter-grid">
        <Field label="按用户过滤 user_id"><TextInput value={userId} onChange={(e) => changeUserFilter(e.target.value)} /></Field>
        <div className="filter-actions"><Button variant="primary" onClick={searchFirstPage}>查询</Button></div>
      </div>

      {requests.loading && <Spinner />}
      {requests.error && <ErrorBox error={requests.error} onRetry={requests.reload} />}
      {requests.data && !requests.data.page && (
        <Notice tone="bad">后端未提供该列表的分页结构（响应缺少 page 字段），请确认 adminx 版本；可点「重试」。</Notice>
      )}
      {requests.data?.page && (
        <>
          <DataTable<JsonRecord>
            rows={requests.data.page.rows}
            rowKey={(r) => String(r.id)}
            emptyText="暂无隐私请求（真实空结果，非假数据）"
            columns={[
              { key: "id", title: "请求 ID", render: (r) => <code>{String(r.id)}</code> },
              { key: "user_id", title: "用户" },
              { key: "kind", title: "类型", render: (r) => <Badge tone={r.kind === "delete" ? "bad" : "info"}>{String(r.kind)}</Badge> },
              { key: "state", title: "状态", render: (r) => <Badge tone="warn">{String(r.state)}</Badge> },
              { key: "note", title: "理由" },
              { key: "requested_at", title: "创建", render: (r) => fmtTime(r.requested_at) },
              { key: "fulfilled_at", title: "完成", render: (r) => fmtTime(r.fulfilled_at) },
              {
                key: "actions",
                title: "操作",
                render: (r) => (
                  <div className="row-actions">
                    <Button onClick={() => refresh.run({ id: String(r.id) })}>复读域侧</Button>
                    <Button onClick={() => setFulfillId(String(r.id))}>交付/完成</Button>
                  </div>
                ),
              },
            ]}
          />
          <Pagination
            total={requests.data.page.total}
            limit={pageSize}
            offset={offset}
            onPage={setOffset}
            onPageSizeChange={changePageSize}
            pageSizeOptions={PRIVACY_PAGE_SIZE_OPTIONS}
          />
        </>
      )}
      {refresh.error && <ErrorBox error={refresh.error} />}

      <div className="detail-box mt">
        <div className="detail-title">发起隐私请求（POST /api/g14/privacy/requests）</div>
        <div className="form-grid">
          <Field label="用户 ID user_id"><TextInput value={form.user_id} onChange={(e) => setForm({ ...form, user_id: e.target.value })} /></Field>
          <Field label="类型 kind">
            <Select value={form.kind} onChange={(e) => setForm({ ...form, kind: e.target.value })}>
              <option value="export">export（导出，ExportPii + 步进）</option>
              <option value="delete">delete（删除，Destructive + 步进）</option>
            </Select>
          </Field>
          <Field label="合规理由 reason"><TextArea rows={2} value={form.reason} onChange={(e) => setForm({ ...form, reason: e.target.value })} /></Field>
        </div>
        {create.error && <ErrorBox error={create.error} />}
        <Button
          variant="primary"
          disabled={create.busy || !form.user_id || !form.reason}
          onClick={() => create.run(form)}
        >
          {create.busy ? "提交中…" : "发起请求"}
        </Button>

        {created && (
          <div className="token-box">
            <Notice tone="warn">
              download_token 仅在本次响应出现一次，请立即复制并交给申请者；令牌单次有效，过期/重复使用由后端拒绝。
            </Notice>
            <div className="token-row">
              <code className="token-text">{created.token}</code>
              <Button onClick={copyToken}>{copied ? "已复制" : "复制"}</Button>
              <a className="btn btn-primary" href={privacyDownloadUrl(created.id, created.token)} target="_blank" rel="noreferrer">
                浏览器取件
              </a>
            </div>
          </div>
        )}
      </div>

      <div className="detail-box mt">
        <div className="detail-title">交付 / 完成（POST /privacy/requests/{'{id}'}/fulfill）</div>
        <div className="form-grid">
          <Field label="请求 ID"><TextInput value={fulfillId} onChange={(e) => setFulfillId(e.target.value)} /></Field>
          <Field label="交付说明 reason（合规留痕）"><TextInput value={fulfillReason} onChange={(e) => setFulfillReason(e.target.value)} /></Field>
        </div>
        {fulfill.error && <ErrorBox error={fulfill.error} />}
        <Button variant="primary" disabled={fulfill.busy || !fulfillId || !fulfillReason} onClick={() => fulfill.run({ id: fulfillId, reason: fulfillReason })}>
          {fulfill.busy ? "提交中…" : "确认交付"}
        </Button>
      </div>
    </Card>
  );
}

function HealthCard() {
  const health = useAsync<HealthReply>(() => api.get("/api/g14/health/summary"), []);
  return (
    <Card title="健康与指标只读入口（GET /api/g14/health/summary）">
      {health.loading && <Spinner />}
      {health.error && <ErrorBox error={health.error} onRetry={health.reload} />}
      {health.data && (
        <>
          <div className="health-grid">
            <div className="health-item">
              <span className="health-label">整体</span>
              <Badge tone={health.data.health.ok ? "ok" : "bad"}>{health.data.health.ok ? "OK" : "DEGRADED"}</Badge>
            </div>
            <div className="health-item">
              <span className="health-label">审计链</span>
              <Badge tone={health.data.health.audit_chain_ok ? "ok" : "bad"}>
                {health.data.health.audit_chain_ok ? `完整（${health.data.health.audit_entries} 条）` : `断裂 @${health.data.health.audit_broken_at}`}
              </Badge>
            </div>
            <div className="health-item">
              <span className="health-label">运行时长</span>
              <span>{Math.round(health.data.health.uptime_ms / 1000)} s</span>
            </div>
          </div>
          <JsonView value={health.data.health} />
          <p className="muted">
            健康面只返回脱敏计数与链状态；<code>withheld</code> 字段列出被刻意隐藏的敏感项，不泄漏配置 secret。
          </p>
        </>
      )}
    </Card>
  );
}
