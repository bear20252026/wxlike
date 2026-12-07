// 后端响应的最小前端类型。字段名与 crates/admin 各 handler 的 serde 输出逐字对齐；
// 列表行多用宽松的 Record<string, unknown>，页面按列取值，不臆造后端没有的字段。

export type JsonRecord = Record<string, unknown>;

export interface SessionInfo {
  account_id: string;
  actor: string;
  role: string;
  mfa: boolean;
  expires_at: number;
}

export interface LoginReply {
  /** 兼容旧字段：平台签发时等于 access_token，本地回退时为本地会话令牌。 */
  token: string;
  session: SessionInfo;
  /** 是否为平台签发的 admin 会话对。 */
  platform?: boolean;
  access_token?: string;
  refresh_token?: string;
  expires_at?: number;
  audience?: string;
  sid?: string;
}

export interface RefreshReply {
  access_token: string;
  refresh_token: string;
  expires_at: number;
  audience: string;
  sid: string;
}

export interface RevokeReply {
  revoked: boolean;
  idempotent?: boolean;
  scope?: string;
  sid?: string;
}

export interface MeReply {
  session: SessionInfo;
  account: JsonRecord;
  report_sla_ms: number;
}

export interface Page<T = JsonRecord> {
  total: number;
  rows: T[];
  limit?: number;
  offset?: number;
}

export interface Grant {
  role: string;
  resource: string;
  action: string;
  step_up: boolean;
}

export interface StepUpState {
  actor: string;
  verified_at_ms: number;
  valid_until_ms: number;
  ttl_ms: number;
  method: string;
}

export interface AuditEntry {
  id: number;
  at_ms: number;
  actor: string;
  role: string;
  action: string;
  object_kind: string;
  object_id: string;
  reason: string;
  before_digest: string;
  after_digest: string;
  trace: string;
  outcome: string;
  detail: JsonRecord;
  prev_hash: string;
  hash: string;
}

export interface ChainReport {
  entries: number;
  broken_at: number | null;
  detail: string;
  head_hash: string;
  append_failures?: number;
}

export interface HealthSummary {
  ok: boolean;
  audit_chain_ok: boolean;
  audit_broken_at: number | null;
  audit_entries: number;
  uptime_ms: number;
  counts: Record<string, number>;
  withheld: string;
}
