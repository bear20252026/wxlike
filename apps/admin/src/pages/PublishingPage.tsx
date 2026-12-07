import { useState } from "react";
import { api } from "../api/client";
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
  Select,
  Spinner,
  TextInput,
  fmtTime,
} from "../components/ui";

interface QueuePage {
  total: number;
  rows: JsonRecord[];
}
interface QueueReply {
  page: QueuePage;
}
interface RulesReply {
  rules: Array<{ kind: string; version: string }>;
}
interface ReleasesReply {
  releases: JsonRecord[];
}
interface ServicesReply {
  services: JsonRecord[];
}

const KINDS = ["content", "mini", "service"];
const ITEM_STATES = ["", "pending", "approved", "rejected", "taken_down"];
const DECISIONS = ["approve", "reject", "take_down", "restore"];

export function PublishingPage() {
  return (
    <div className="page">
      <h1 className="page-title">内容 · 小程序 · 服务发布审核（G14-03）</h1>
      <Notice tone="info">
        审核队列、规则版本、驳回理由、灰度撤回均走 adminx 真实路由；实体通过 id 关联 G05/G08/G07，
        管理台不复制其数据模型。<strong>审核角色不能签包</strong>：签名动作单独权限点
        <code> mini.sign_package</code>，且需步进验证。
      </Notice>

      <RulesCard />
      <QueueCard />
      <MiniReleaseCard />
      <ServicesCard />
    </div>
  );
}

function RulesCard() {
  const rules = useAsync<RulesReply>(() => api.get("/api/g14/publishing/rules"), []);
  return (
    <Card title="审核规则版本（GET /api/g14/publishing/rules）">
      {rules.loading && <Spinner />}
      {rules.error && <ErrorBox error={rules.error} onRetry={rules.reload} />}
      {rules.data && (
        <DataTable
          rows={rules.data.rules}
          rowKey={(r) => r.kind}
          columns={[
            { key: "kind", title: "审核域", render: (r) => <code>{r.kind}</code> },
            { key: "version", title: "规则版本", render: (r) => <Badge tone="info">{r.version}</Badge> },
          ]}
        />
      )}
    </Card>
  );
}

function QueueCard() {
  const [filters, setFilters] = useState({ kind: "", state: "" });
  const [submission, setSubmission] = useState({ kind: "content", subject_id: "", version: "", idem: "" });
  const [decide, setDecide] = useState({ item_id: "", decision: "approve", reason: "" });

  const queue = useAsync<QueueReply>(
    () =>
      api.get<QueueReply>(
        `/api/g14/publishing/queue?${new URLSearchParams(
          Object.fromEntries(Object.entries(filters).filter(([, v]) => v !== "")) as Record<string, string>,
        ).toString()}`,
      ),
    [filters],
  );

  const submit = useMutation<Record<string, unknown>, { item: JsonRecord }>(
    (body) => api.post("/api/g14/publishing/submissions", body),
    () => {
      setSubmission({ kind: "content", subject_id: "", version: "", idem: "" });
      queue.reload();
    },
  );

  const decideMut = useMutation<{ decision: string; reason: string }, { item: JsonRecord }>(
    (body) => api.post(`/api/g14/publishing/items/${encodeURIComponent(decide.item_id)}/decide`, body),
    () => {
      setDecide((d) => ({ ...d, reason: "" }));
      queue.reload();
    },
  );

  return (
    <Card title="发布审核队列（GET /api/g14/publishing/queue）">
      <div className="filter-grid">
        <Field label="审核域 kind">
          <Select value={filters.kind} onChange={(e) => setFilters({ ...filters, kind: e.target.value })}>
            <option value="">全部</option>
            {KINDS.map((k) => <option key={k} value={k}>{k}</option>)}
          </Select>
        </Field>
        <Field label="状态 state">
          <Select value={filters.state} onChange={(e) => setFilters({ ...filters, state: e.target.value })}>
            {ITEM_STATES.map((s) => <option key={s} value={s}>{s || "全部"}</option>)}
          </Select>
        </Field>
        <div className="filter-actions"><Button variant="primary" onClick={() => queue.reload()}>查询</Button></div>
      </div>

      {queue.loading && <Spinner />}
      {queue.error && <ErrorBox error={queue.error} onRetry={queue.reload} />}
      {queue.data && (
        <DataTable<JsonRecord>
          rows={queue.data.page.rows}
          rowKey={(r) => String(r.id)}
          columns={[
            { key: "id", title: "审核单", render: (r) => <code>{String(r.id)}</code> },
            { key: "kind", title: "域" },
            { key: "subject_id", title: "关联实体 ID（G05/G08/G07）", render: (r) => <code>{String(r.subject_id)}</code> },
            { key: "version", title: "版本" },
            { key: "state", title: "状态", render: (r) => <Badge tone={r.state === "approved" ? "ok" : r.state === "rejected" || r.state === "taken_down" ? "bad" : "warn"}>{String(r.state)}</Badge> },
            { key: "submitted_by", title: "提交人" },
            { key: "created_at", title: "提交时间", render: (r) => fmtTime(r.created_at) },
            {
              key: "actions",
              title: "决策",
              render: (r) => (
                <Button onClick={() => setDecide({ ...decide, item_id: String(r.id) })}>选择此单</Button>
              ),
            },
          ]}
        />
      )}

      <div className="form-grid mt">
        <Field label="提交审核 kind">
          <Select value={submission.kind} onChange={(e) => setSubmission({ ...submission, kind: e.target.value })}>
            {KINDS.map((k) => <option key={k} value={k}>{k}</option>)}
          </Select>
        </Field>
        <Field label="实体 ID subject_id"><TextInput value={submission.subject_id} onChange={(e) => setSubmission({ ...submission, subject_id: e.target.value })} /></Field>
        <Field label="版本 version"><TextInput value={submission.version} onChange={(e) => setSubmission({ ...submission, version: e.target.value })} /></Field>
        <Field label="幂等键 idem（重试不重复建单）"><TextInput value={submission.idem} onChange={(e) => setSubmission({ ...submission, idem: e.target.value })} /></Field>
      </div>
      {submit.error && <ErrorBox error={submit.error} />}
      <Button
        variant="primary"
        disabled={submit.busy || !submission.subject_id || !submission.version || !submission.idem}
        onClick={() => submit.run(submission)}
      >
        {submit.busy ? "提交中…" : "提交审核"}
      </Button>

      <div className="detail-box mt">
        <div className="detail-title">审核决策（POST /api/g14/publishing/items/{'{id}'}/decide）</div>
        <div className="form-grid">
          <Field label="审核单 ID">
            <TextInput value={decide.item_id} onChange={(e) => setDecide({ ...decide, item_id: e.target.value })} placeholder="选择上表行或手填" />
          </Field>
          <Field label="决策 decision">
            <Select value={decide.decision} onChange={(e) => setDecide({ ...decide, decision: e.target.value })}>
              {DECISIONS.map((d) => <option key={d} value={d}>{d}</option>)}
            </Select>
          </Field>
          <Field label="驳回/处置理由 reason（必填，审计留痕）">
            <TextInput value={decide.reason} onChange={(e) => setDecide({ ...decide, reason: e.target.value })} />
          </Field>
        </div>
        {decideMut.error && <ErrorBox error={decideMut.error} />}
        <Button
          variant="danger"
          disabled={decideMut.busy || !decide.item_id || !decide.reason}
          onClick={() => decideMut.run({ decision: decide.decision, reason: decide.reason })}
        >
          {decideMut.busy ? "提交中…" : "提交决策"}
        </Button>
      </div>
    </Card>
  );
}

function MiniReleaseCard() {
  const [appId, setAppId] = useState("");
  const [queriedApp, setQueriedApp] = useState("");
  const [releaseForm, setReleaseForm] = useState({ version: "", idem: "" });
  const [revokeReason, setRevokeReason] = useState("");

  const releases = useAsync<ReleasesReply>(
    () => (queriedApp ? api.get(`/api/g14/publishing/mini/${encodeURIComponent(queriedApp)}/releases`) : Promise.resolve({ releases: [] })),
    [queriedApp],
  );

  const create = useMutation<{ version: string; idem: string }, { release: JsonRecord }>(
    (body) => api.post(`/api/g14/publishing/mini/${encodeURIComponent(queriedApp)}/releases`, body),
    () => {
      setReleaseForm({ version: "", idem: "" });
      releases.reload();
    },
  );

  const action = useMutation<{ id: string; path: string; body?: unknown }, { release: JsonRecord }>(
    ({ path, body }) => api.post(path, body),
    () => releases.reload(),
  );

  function act(id: string, kind: "sign" | "publish" | "revoke" | "reconcile") {
    const base = `/api/g14/publishing/mini/releases/${encodeURIComponent(id)}`;
    if (kind === "revoke") {
      if (!revokeReason.trim()) return;
      action.run({ id, path: `${base}/revoke`, body: { reason: revokeReason } });
    } else {
      action.run({ id, path: `${base}/${kind}` });
    }
  }

  return (
    <Card title="小程序版本发布（签名 / 发布 / 撤回 / 对账）">
      <div className="filter-grid">
        <Field label="小程序 App ID">
          <TextInput value={appId} onChange={(e) => setAppId(e.target.value)} placeholder="wx..." />
        </Field>
        <div className="filter-actions">
          <Button variant="primary" disabled={!appId} onClick={() => setQueriedApp(appId.trim())}>查询版本</Button>
        </div>
      </div>

      {releases.loading && <Spinner />}
      {releases.error && <ErrorBox error={releases.error} onRetry={releases.reload} />}
      {releases.data && (
        <DataTable<JsonRecord>
          rows={releases.data.releases}
          rowKey={(r) => String(r.id)}
          columns={[
            { key: "id", title: "版本 ID", render: (r) => <code>{String(r.id)}</code> },
            { key: "version", title: "版本" },
            { key: "state", title: "状态", render: (r) => <Badge tone="info">{String(r.state)}</Badge> },
            { key: "signed_by", title: "签名人", render: (r) => String(r.signed_by || "—") },
            { key: "published_at", title: "发布时间", render: (r) => fmtTime(r.published_at) },
            {
              key: "actions",
              title: "操作",
              render: (r) => (
                <div className="row-actions">
                  <Button onClick={() => act(String(r.id), "sign")}>签名</Button>
                  <Button onClick={() => act(String(r.id), "publish")}>发布</Button>
                  <Button variant="danger" onClick={() => act(String(r.id), "revoke")}>撤回</Button>
                  <Button onClick={() => act(String(r.id), "reconcile")}>对账</Button>
                </div>
              ),
            },
          ]}
        />
      )}
      <Field label="撤回理由（点「撤回」前填写，审计必填）">
        <TextInput value={revokeReason} onChange={(e) => setRevokeReason(e.target.value)} />
      </Field>
      {action.error && <ErrorBox error={action.error} />}

      {queriedApp && (
        <div className="form-grid mt">
          <Field label="新版本号 version"><TextInput value={releaseForm.version} onChange={(e) => setReleaseForm({ ...releaseForm, version: e.target.value })} /></Field>
          <Field label="幂等键 idem"><TextInput value={releaseForm.idem} onChange={(e) => setReleaseForm({ ...releaseForm, idem: e.target.value })} /></Field>
          <Button
            variant="primary"
            disabled={create.busy || !releaseForm.version || !releaseForm.idem}
            onClick={() => create.run(releaseForm)}
          >
            {create.busy ? "创建中…" : "创建发布版本"}
          </Button>
        </div>
      )}
    </Card>
  );
}

function ServicesCard() {
  const services = useAsync<ServicesReply>(() => api.get("/api/g14/publishing/services"), []);
  const [form, setForm] = useState({ id: "", title: "", category: "", regions: "", enabled: true, key_ref: "" });
  const upsert = useMutation<Record<string, unknown>, { service: JsonRecord }>(
    (body) => api.put(`/api/g14/publishing/services/${encodeURIComponent(form.id)}`, body),
    () => services.reload(),
  );

  return (
    <Card title="服务目录配置（GET/PUT /api/g14/publishing/services）">
      {services.loading && <Spinner />}
      {services.error && <ErrorBox error={services.error} onRetry={services.reload} />}
      {services.data && (
        <DataTable<JsonRecord>
          rows={services.data.services}
          rowKey={(r) => String(r.id)}
          columns={[
            { key: "id", title: "服务 ID", render: (r) => <code>{String(r.id)}</code> },
            { key: "title", title: "名称" },
            { key: "category", title: "分类" },
            { key: "regions", title: "可用区域", render: (r) => Array.isArray(r.regions) ? (r.regions as string[]).join(", ") : String(r.regions ?? "—") },
            { key: "enabled", title: "启用", render: (r) => (r.enabled ? <Badge tone="ok">是</Badge> : <Badge>否</Badge>) },
            { key: "key_ref", title: "密钥引用", render: (r) => <code>{String(r.key_ref ?? "—")}</code> },
            { key: "version", title: "配置版本" },
          ]}
        />
      )}

      <div className="form-grid mt">
        <Field label="服务 ID（PUT 路径）"><TextInput value={form.id} onChange={(e) => setForm({ ...form, id: e.target.value })} /></Field>
        <Field label="标题 title"><TextInput value={form.title} onChange={(e) => setForm({ ...form, title: e.target.value })} /></Field>
        <Field label="分类 category"><TextInput value={form.category} onChange={(e) => setForm({ ...form, category: e.target.value })} /></Field>
        <Field label="可用区域 regions（逗号分隔）"><TextInput value={form.regions} onChange={(e) => setForm({ ...form, regions: e.target.value })} /></Field>
        <Field label="启用 enabled">
          <Select value={form.enabled ? "true" : "false"} onChange={(e) => setForm({ ...form, enabled: e.target.value === "true" })}>
            <option value="true">启用</option>
            <option value="false">停用</option>
          </Select>
        </Field>
        <Field label="密钥引用 key_ref（仅接受 vault://，禁止明文密钥）">
          <TextInput value={form.key_ref} onChange={(e) => setForm({ ...form, key_ref: e.target.value })} placeholder="vault://services/xxx" />
        </Field>
      </div>
      {upsert.error && <ErrorBox error={upsert.error} />}
      <Button
        variant="primary"
        disabled={upsert.busy || !form.id || !form.title || !form.category || !form.key_ref}
        onClick={() =>
          upsert.run({
            title: form.title,
            category: form.category,
            regions: form.regions.split(",").map((s) => s.trim()).filter(Boolean),
            enabled: form.enabled,
            key_ref: form.key_ref,
          })
        }
      >
        {upsert.busy ? "保存中…" : "保存服务配置"}
      </Button>
    </Card>
  );
}
