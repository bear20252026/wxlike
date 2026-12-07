import { useState } from "react";
import { api } from "../api/client";
import { useAsync } from "../api/useAsync";
import type { AuditEntry, ChainReport, Grant } from "../api/types";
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
  TextInput,
  fmtTime,
} from "../components/ui";

interface AuditPage {
  total: number;
  rows: AuditEntry[];
}
interface AuditReply {
  page: AuditPage;
}
interface MatrixReply {
  grants: Grant[];
  roles: string[];
  step_up_ttl_ms: number;
}
interface VerifyReply {
  chain: ChainReport;
}

const OUTCOMES = ["", "success", "denied", "error"];

export function IdentityAuditPage() {
  const [draft, setDraft] = useState({ actor: "", action: "", object_id: "", outcome: "" });
  const [query, setQuery] = useState({ ...draft, limit: 20, offset: 0 });
  const [verify, setVerify] = useState<ChainReport | null>(null);
  const [verifyBusy, setVerifyBusy] = useState(false);
  const [verifyError, setVerifyError] = useState<string | null>(null);

  const matrix = useAsync<MatrixReply>(() => api.get("/api/g14/auth/matrix"), []);
  const audit = useAsync<AuditReply>(
    () =>
      api.get<AuditReply>(
        `/api/g14/audit?${new URLSearchParams(
          Object.fromEntries(Object.entries(query).filter(([, v]) => v !== "")) as Record<string, string>,
        ).toString()}`,
      ),
    [query],
  );

  function search(offset = 0) {
    setQuery({ ...draft, limit: query.limit, offset });
  }

  async function runVerify() {
    setVerifyBusy(true);
    setVerifyError(null);
    try {
      const d = await api.get<VerifyReply>("/api/g14/audit/verify");
      setVerify(d.chain);
    } catch (e) {
      setVerifyError(e instanceof Error ? e.message : String(e));
    } finally {
      setVerifyBusy(false);
    }
  }

  return (
    <div className="page">
      <h1 className="page-title">身份 · RBAC · 审计（G14-01）</h1>
      <Notice tone="info">
        管理面独立 audience：普通用户 token 无法访问 <code>/api/g14/*</code>；只读角色不能写；
        全部管理动作（谁/何时/对什么/结果/前后值摘要/trace）落 append-only 审计链。
      </Notice>

      <Card
        title="角色 × 资源 × 权限点矩阵（GET /api/g14/auth/matrix）"
        extra={matrix.data ? <Badge tone="info">{matrix.data.roles.join(" / ")}</Badge> : undefined}
      >
        {matrix.loading && <Spinner />}
        {matrix.error && <ErrorBox error={matrix.error} onRetry={matrix.reload} />}
        {matrix.data && (
          <>
            <p className="muted">
              敏感动作步进验证窗口：{Math.round(matrix.data.step_up_ttl_ms / 60000)} 分钟；
              <code>step_up=true</code> 的动作除角色授权外还需 TOTP 验码窗口。
            </p>
            <DataTable<Grant>
              rows={matrix.data.grants}
              rowKey={(r) => `${r.role}-${r.resource}-${r.action}`}
              columns={[
                { key: "role", title: "角色", render: (r) => <Badge tone="info">{r.role}</Badge> },
                { key: "resource", title: "资源", render: (r) => <code>{r.resource}</code> },
                { key: "action", title: "动作", render: (r) => <code>{r.action}</code> },
                {
                  key: "step_up",
                  title: "需步进验证",
                  render: (r) => (r.step_up ? <Badge tone="warn">是</Badge> : <Badge>否</Badge>),
                },
              ]}
            />
          </>
        )}
      </Card>

      <Card
        title="审计检索（GET /api/g14/audit）"
        extra={<Button onClick={() => audit.reload()}>刷新</Button>}
      >
        <div className="filter-grid">
          <Field label="操作人 actor">
            <TextInput value={draft.actor} onChange={(e) => setDraft({ ...draft, actor: e.target.value })} placeholder="如 admin" />
          </Field>
          <Field label="动作 action">
            <TextInput value={draft.action} onChange={(e) => setDraft({ ...draft, action: e.target.value })} placeholder="如 identity.suspend" />
          </Field>
          <Field label="对象 ID object_id">
            <TextInput value={draft.object_id} onChange={(e) => setDraft({ ...draft, object_id: e.target.value })} />
          </Field>
          <Field label="结果 outcome">
            <Select value={draft.outcome} onChange={(e) => setDraft({ ...draft, outcome: e.target.value })}>
              {OUTCOMES.map((o) => (
                <option key={o} value={o}>{o || "全部"}</option>
              ))}
            </Select>
          </Field>
          <div className="filter-actions">
            <Button variant="primary" onClick={() => search(0)}>查询</Button>
          </div>
        </div>

        {audit.loading && <Spinner />}
        {audit.error && <ErrorBox error={audit.error} onRetry={audit.reload} />}
        {audit.data && (
          <>
            <DataTable<AuditEntry>
              rows={audit.data.page.rows}
              rowKey={(r) => String(r.id)}
              columns={[
                { key: "at_ms", title: "时间", render: (r) => fmtTime(r.at_ms) },
                { key: "actor", title: "操作人", render: (r) => <code>{r.actor}</code> },
                { key: "action", title: "动作", render: (r) => <code>{r.action}</code> },
                { key: "object", title: "对象", render: (r) => <span>{r.object_kind}:{r.object_id}</span> },
                {
                  key: "outcome",
                  title: "结果",
                  render: (r) => (
                    <Badge tone={r.outcome === "success" ? "ok" : r.outcome === "denied" ? "bad" : "warn"}>
                      {r.outcome}
                    </Badge>
                  ),
                },
                { key: "reason", title: "理由", render: (r) => r.reason || "—" },
                { key: "trace", title: "trace", render: (r) => <code className="truncate">{r.trace}</code> },
              ]}
            />
            <Pagination
              total={audit.data.page.total}
              limit={query.limit}
              offset={query.offset}
              onPage={(off) => setQuery({ ...query, offset: off })}
            />
          </>
        )}
      </Card>

      <Card
        title="审计链完整性校验（GET /api/g14/audit/verify）"
        extra={<Button variant="primary" busy={verifyBusy} onClick={runVerify}>{verifyBusy ? "校验中…" : "校验哈希链"}</Button>}
      >
        {verifyError && <ErrorBox error={new Error(verifyError)} />}
        {verify && (
          <>
            <Notice tone={verify.broken_at === null ? "ok" : "bad"}>
              {verify.broken_at === null
                ? `链完整：${verify.entries} 条，head=${verify.head_hash.slice(0, 16)}…`
                : `链在第 ${verify.broken_at} 条断裂：${verify.detail}`}
            </Notice>
            <JsonView value={verify} />
          </>
        )}
      </Card>
    </div>
  );
}
