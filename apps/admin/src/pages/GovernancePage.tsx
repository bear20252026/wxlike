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
  Pagination,
  Select,
  Spinner,
  TextArea,
  TextInput,
  fmtTime,
} from "../components/ui";
import { TwoStage } from "../components/TwoStage";

interface CasePage {
  total: number;
  rows: JsonRecord[];
}
interface CaseListReply {
  page: CasePage;
}

const NEXT_STATES: Record<string, string[]> = {
  open: ["triaged", "rejected"],
  triaged: ["actioned", "rejected"],
  actioned: ["closed"],
  rejected: ["closed"],
  closed: [],
};

const CASE_KINDS = ["report", "appeal", "abuse", "privacy", "other"];
const SUBJECT_KINDS = ["user", "device", "group", "message", "order"];
const CASE_PAGE_SIZE = 20;

export function GovernancePage() {
  return (
    <div className="page">
      <h1 className="page-title">用户 · 设备 · 群 · 申诉（G14-02）</h1>
      <Notice tone="info">
        封禁/解封、设备踢出、群治理与批量封禁均为<strong>危险动作</strong>：先出预览（对象元数据投影、
        丢弃字段、内容可见性说明），再用一次性确认令牌执行；每个动作都有独立权限点与审计。
        后台不持有 E2EE 消息明文，也不提供绕过加密的读取入口。
      </Notice>

      <CasesSection />
      <DangerSection />
    </div>
  );
}

function CasesSection() {
  const [filters, setFilters] = useState({ state: "", kind: "", subject_id: "" });
  const [offset, setOffset] = useState(0);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [createForm, setCreateForm] = useState({
    kind: "appeal",
    subject_kind: "user",
    subject_id: "",
    reporter: "",
    reason: "",
    appeal_of: "",
  });

  // 真实分页：limit/offset 发给后端，总数取 page.total；后端不支持时不伪造。
  const queryString = new URLSearchParams(
    Object.fromEntries(
      Object.entries({
        ...filters,
        limit: String(CASE_PAGE_SIZE),
        offset: String(offset),
      }).filter(([, v]) => v !== ""),
    ) as Record<string, string>,
  ).toString();

  const list = useAsync<CaseListReply>(
    () => api.get<CaseListReply>(`/api/g14/identity/cases?${queryString}`),
    [filters, offset],
  );

  function updateFilter(patch: Partial<typeof filters>) {
    setFilters((f) => ({ ...f, ...patch }));
    setOffset(0);
  }

  function searchFirstPage() {
    setOffset(0);
    list.reload();
  }

  const detail = useAsync<{ case: JsonRecord | null }>(
    () => (selectedId ? api.get(`/api/g14/identity/cases/${encodeURIComponent(selectedId)}`) : Promise.resolve({ case: null })),
    [selectedId],
  );

  const create = useMutation<Record<string, unknown>, { case: JsonRecord }>(
    (body) => api.post("/api/g14/identity/cases", body),
    () => {
      setCreateForm({ kind: "appeal", subject_kind: "user", subject_id: "", reporter: "", reason: "", appeal_of: "" });
      list.reload();
    },
  );

  const transition = useMutation<{ state: string; reason: string; assignee?: string }, { case: JsonRecord }>(
    (body) => api.post(`/api/g14/identity/cases/${encodeURIComponent(selectedId ?? "")}/transition`, body),
    () => {
      detail.reload();
      list.reload();
    },
  );

  const selected = detail.data?.case ?? null;
  const nextStates = selected ? NEXT_STATES[String(selected.state)] ?? [] : [];

  return (
    <Card title="申诉 / 举报工单（GET /api/g14/identity/cases）">
      <div className="filter-grid">
        <Field label="状态">
          <Select value={filters.state} onChange={(e) => updateFilter({ state: e.target.value })}>
            <option value="">全部</option>
            {["open", "triaged", "actioned", "rejected", "closed"].map((s) => (
              <option key={s} value={s}>{s}</option>
            ))}
          </Select>
        </Field>
        <Field label="类型">
          <Select value={filters.kind} onChange={(e) => updateFilter({ kind: e.target.value })}>
            <option value="">全部</option>
            {CASE_KINDS.map((k) => <option key={k} value={k}>{k}</option>)}
          </Select>
        </Field>
        <Field label="主体 ID">
          <TextInput value={filters.subject_id} onChange={(e) => updateFilter({ subject_id: e.target.value })} />
        </Field>
        <div className="filter-actions">
          <Button variant="primary" onClick={searchFirstPage}>查询</Button>
        </div>
      </div>

      {list.loading && <Spinner />}
      {list.error && <ErrorBox error={list.error} onRetry={list.reload} />}
      {list.data && !list.data.page && (
        <Notice tone="bad">后端未提供该列表的分页结构（响应缺少 page 字段），请确认 adminx 版本；可点「重试」。</Notice>
      )}
      {list.data?.page && (
        <>
          <DataTable<JsonRecord>
            rows={list.data.page.rows}
            rowKey={(r) => String(r.id)}
            emptyText="暂无申诉/工单（真实空结果，非假数据）"
            columns={[
              { key: "id", title: "工单号", render: (r) => <button className="link-btn" onClick={() => setSelectedId(String(r.id))}>{String(r.id)}</button> },
              { key: "kind", title: "类型" },
              { key: "subject", title: "主体", render: (r) => `${r.subject_kind}:${r.subject_id}` },
              { key: "state", title: "状态", render: (r) => <Badge tone={r.state === "closed" ? "ok" : r.state === "rejected" ? "bad" : "warn"}>{String(r.state)}</Badge> },
              { key: "reporter", title: "举报人" },
              { key: "assignee", title: "处理人", render: (r) => String(r.assignee || "—") },
              { key: "updated_at", title: "更新时间", render: (r) => fmtTime(r.updated_at) },
            ]}
          />
          <Pagination
            total={list.data.page.total}
            limit={CASE_PAGE_SIZE}
            offset={offset}
            onPage={setOffset}
          />
        </>
      )}

      {selected && (
        <div className="detail-box">
          <div className="detail-title">工单 {String(selected.id)} 详情</div>
          <DataTable<JsonRecord>
            rows={[selected]}
            columns={[
              { key: "reason", title: "申诉/举报理由" },
              { key: "decision_reason", title: "处理理由", render: (r) => String(r.decision_reason || "—") },
              { key: "appeal_of", title: "关联申诉", render: (r) => String(r.appeal_of || "—") },
              { key: "created_at", title: "创建", render: (r) => fmtTime(r.created_at) },
            ]}
          />
          {nextStates.length > 0 ? (
            <TransitionForm
              states={nextStates}
              busy={transition.busy}
              error={transition.error}
              onSubmit={(state, reason, assignee) => transition.run({ state, reason, assignee: assignee || undefined })}
            />
          ) : (
            <Notice tone="info">该工单已终态（closed），无可执行迁移。</Notice>
          )}
        </div>
      )}

      <details className="create-box">
        <summary>登记新工单（POST /api/g14/identity/cases）</summary>
        <div className="form-grid">
          <Field label="类型 kind">
            <Select value={createForm.kind} onChange={(e) => setCreateForm({ ...createForm, kind: e.target.value })}>
              {CASE_KINDS.map((k) => <option key={k} value={k}>{k}</option>)}
            </Select>
          </Field>
          <Field label="主体类型 subject_kind">
            <Select value={createForm.subject_kind} onChange={(e) => setCreateForm({ ...createForm, subject_kind: e.target.value })}>
              {SUBJECT_KINDS.map((k) => <option key={k} value={k}>{k}</option>)}
            </Select>
          </Field>
          <Field label="主体 ID subject_id">
            <TextInput value={createForm.subject_id} onChange={(e) => setCreateForm({ ...createForm, subject_id: e.target.value })} />
          </Field>
          <Field label="举报人 reporter（可空）">
            <TextInput value={createForm.reporter} onChange={(e) => setCreateForm({ ...createForm, reporter: e.target.value })} />
          </Field>
          <Field label="关联原申诉 appeal_of（可空）">
            <TextInput value={createForm.appeal_of} onChange={(e) => setCreateForm({ ...createForm, appeal_of: e.target.value })} />
          </Field>
          <Field label="理由 reason" >
            <TextArea rows={2} value={createForm.reason} onChange={(e) => setCreateForm({ ...createForm, reason: e.target.value })} />
          </Field>
        </div>
        {create.error && <ErrorBox error={create.error} />}
        <Button
          variant="primary"
          disabled={create.busy || !createForm.subject_id || !createForm.reason}
          onClick={() => create.run(createForm)}
        >
          {create.busy ? "提交中…" : "提交工单"}
        </Button>
      </details>
    </Card>
  );
}

function TransitionForm({ states, busy, error, onSubmit }: {
  states: string[];
  busy: boolean;
  error: unknown;
  onSubmit: (state: string, reason: string, assignee: string) => void;
}) {
  const [state, setState] = useState(states[0] ?? "");
  const [reason, setReason] = useState("");
  const [assignee, setAssignee] = useState("");
  // 选中工单变化（可选迁移集合变化）时重置默认目标状态。
  const statesKey = states.join(",");
  const [lastKey, setLastKey] = useState(statesKey);
  if (statesKey !== lastKey) {
    setLastKey(statesKey);
    setState(states[0] ?? "");
  }
  return (
    <div className="form-grid">
      <Field label="迁移到 state">
        <Select value={state} onChange={(e) => setState(e.target.value)}>
          {states.map((s) => <option key={s} value={s}>{s}</option>)}
        </Select>
      </Field>
      <Field label="处理理由 reason（必填，复核可见）">
        <TextInput value={reason} onChange={(e) => setReason(e.target.value)} placeholder="认领/审核/驳回依据" />
      </Field>
      <Field label="处理人 assignee（可空）">
        <TextInput value={assignee} onChange={(e) => setAssignee(e.target.value)} />
      </Field>
      {error ? <ErrorBox error={error} /> : null}
      <Button variant="primary" disabled={busy || !state || !reason} onClick={() => onSubmit(state, reason, assignee)}>
        {busy ? "提交中…" : "执行状态迁移"}
      </Button>
    </div>
  );
}

function DangerSection() {
  const [userId, setUserId] = useState("");
  const [userReason, setUserReason] = useState("");
  const [untilMs, setUntilMs] = useState("");
  const [deviceId, setDeviceId] = useState("");
  const [deviceReason, setDeviceReason] = useState("");
  const [groupId, setGroupId] = useState("");
  const [groupAction, setGroupAction] = useState("freeze");
  const [groupReason, setGroupReason] = useState("");
  const [batchTargets, setBatchTargets] = useState("");
  const [batchReason, setBatchReason] = useState("");

  return (
    <Card title="危险处置（两阶段确认 · 独立权限点 · 全量审计）">
      <div className="form-grid">
        <div className="sub-card">
          <h3>封禁用户</h3>
          <Field label="用户 ID"><TextInput value={userId} onChange={(e) => setUserId(e.target.value)} placeholder="u_..." /></Field>
          <Field label="理由"><TextInput value={userReason} onChange={(e) => setUserReason(e.target.value)} /></Field>
          <Field label="封禁截止 until_ms（可空，毫秒时间戳）">
            <TextInput value={untilMs} onChange={(e) => setUntilMs(e.target.value.replace(/\D/g, ""))} inputMode="numeric" />
          </Field>
          <TwoStage
            path={`/api/g14/identity/users/${encodeURIComponent(userId)}/suspend`}
            buttonLabel="预览封禁"
            disabled={!userId || !userReason}
            buildBody={(confirm) => ({
              reason: userReason,
              ...(untilMs ? { until_ms: Number(untilMs) } : {}),
              ...(confirm ? { confirm } : {}),
            })}
          />
        </div>

        <div className="sub-card">
          <h3>解封用户</h3>
          <Field label="用户 ID"><TextInput value={userId} onChange={(e) => setUserId(e.target.value)} /></Field>
          <Field label="理由"><TextInput value={userReason} onChange={(e) => setUserReason(e.target.value)} /></Field>
          <TwoStage
            path={`/api/g14/identity/users/${encodeURIComponent(userId)}/unsuspend`}
            buttonLabel="预览解封"
            disabled={!userId || !userReason}
            buildBody={(confirm) => ({ reason: userReason, ...(confirm ? { confirm } : {}) })}
          />
        </div>

        <div className="sub-card">
          <h3>踢出设备（撤销会话）</h3>
          <Field label="设备 ID"><TextInput value={deviceId} onChange={(e) => setDeviceId(e.target.value)} placeholder="d_..." /></Field>
          <Field label="理由"><TextInput value={deviceReason} onChange={(e) => setDeviceReason(e.target.value)} /></Field>
          <TwoStage
            path={`/api/g14/identity/devices/${encodeURIComponent(deviceId)}/revoke`}
            buttonLabel="预览踢出"
            disabled={!deviceId || !deviceReason}
            buildBody={(confirm) => ({ reason: deviceReason, ...(confirm ? { confirm } : {}) })}
          />
        </div>

        <div className="sub-card">
          <h3>群治理</h3>
          <Field label="群 ID"><TextInput value={groupId} onChange={(e) => setGroupId(e.target.value)} placeholder="g_..." /></Field>
          <Field label="动作">
            <Select value={groupAction} onChange={(e) => setGroupAction(e.target.value)}>
              {["freeze", "unfreeze", "transfer", "dissolve"].map((a) => <option key={a} value={a}>{a}</option>)}
            </Select>
          </Field>
          <Field label="理由（transfer 需在预览/执行中携带新群主，按后端要求）">
            <TextInput value={groupReason} onChange={(e) => setGroupReason(e.target.value)} />
          </Field>
          <TwoStage
            path={`/api/g14/identity/groups/${encodeURIComponent(groupId)}/govern`}
            buttonLabel="预览群治理"
            disabled={!groupId || !groupReason}
            buildBody={(confirm) => ({ action: groupAction, reason: groupReason, ...(confirm ? { confirm } : {}) })}
          />
        </div>

        <div className="sub-card span-2">
          <h3>批量封禁（预览 → 确认 → 幂等作业回执）</h3>
          <Field label="目标用户 ID，每行一个">
            <TextArea rows={4} value={batchTargets} onChange={(e) => setBatchTargets(e.target.value)} placeholder={"u_1\nu_2"} />
          </Field>
          <Field label="批量理由"><TextInput value={batchReason} onChange={(e) => setBatchReason(e.target.value)} /></Field>
          <TwoStage
            path="/api/g14/identity/batch"
            buttonLabel="预览批量封禁"
            disabled={!batchTargets.trim() || !batchReason}
            buildBody={(confirm) => ({
              targets: batchTargets.split("\n").map((s) => s.trim()).filter(Boolean),
              reason: batchReason,
              ...(confirm ? { confirm } : {}),
            })}
          />
        </div>
      </div>
    </Card>
  );
}
