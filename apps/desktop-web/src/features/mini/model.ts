/**
 * Types for the mini-app feature (G11-05): mini.* — MiniAppPort contract
 * (`/miniapps`, `/miniapps/{id}/releases`, `/mini-installs`, `/mini-grants`).
 * The server has no mini-app surface yet (G08 upstream) — everything here is
 * the frozen contract shape the card prescribes.
 */

export interface MiniAppRelease {
  version: string;
  manifest_digest: string;
  signature: string;
  /** Where the signed package bytes come from (short-lived URL). */
  package_url: string;
  released_at: number;
  revoked: boolean;
}

export interface MiniAppRecord {
  /** 每张应用卡映射真实 app_id —— the card grid must render this value. */
  app_id: string;
  name: string;
  icon?: string;
  description?: string;
  /** 可信 origin（网页型小程序宿主 sandbox 检查依据）。 */
  origins: string[];
  latest?: MiniAppRelease;
  installed_version?: string;
}

export type MiniScope =
  | "profile.read"
  | "friends.read"
  | "media.upload"
  | "wallet.pay"
  | "location.read"
  | string;

export interface MiniGrant {
  app_id: string;
  scopes: MiniScope[];
  granted_at: number;
  expires_at?: number;
}

export type InstallStage = "idle" | "verifying" | "installing" | "installed" | "failed";

export interface RequestOpts {
  signal?: AbortSignal;
  idempotencyKey?: string;
}

export interface MiniPorts {
  list(opts?: RequestOpts): Promise<MiniAppRecord[]>;
  releases(appId: string, opts?: RequestOpts): Promise<MiniAppRelease[]>;
  install(appId: string, version: string, manifestDigest: string, opts?: RequestOpts): Promise<{ installed_version: string }>;
  grants(appId?: string, opts?: RequestOpts): Promise<MiniGrant[]>;
  grant(appId: string, scopes: MiniScope[], opts?: RequestOpts): Promise<MiniGrant>;
  revoke(appId: string, opts?: RequestOpts): Promise<void>;
  uninstall(appId: string, opts?: RequestOpts): Promise<void>;
}

/** Sandbox origin decision — pure and unit-testable. */
export type OriginDecision =
  | { ok: true }
  | { ok: false; reason: "not-https" | "not-allowlisted" | "unparseable" };

export function checkOrigin(rawUrl: string, allowlist: string[]): OriginDecision {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    return { ok: false, reason: "unparseable" };
  }
  if (parsed.protocol !== "https:") return { ok: false, reason: "not-https" };
  const host = parsed.host.toLowerCase();
  const allowed = allowlist.some((entry) => {
    const normalized = entry.toLowerCase();
    if (normalized.startsWith("*.")) {
      const suffix = normalized.slice(1); // "*.example.com" → ".example.com"
      return host.endsWith(suffix) || host === normalized.slice(2);
    }
    return host === normalized;
  });
  return allowed ? { ok: true } : { ok: false, reason: "not-allowlisted" };
}

/** iframe sandbox flags for a web mini-app: no same-origin, no top navigation. */
export const MINI_SANDBOX_ATTRS =
  "allow-scripts allow-forms allow-popups allow-modals";

// ---------------------------------------------------------------------------
// G08 契约面（mini-catalog.v1 / mini-host.v1 / mini-package.v1）。
// 这些类型描述桌面面板经 core_dispatch 发送的 mini.* action 数据形状；
// action id 集中在 ./actions.ts，本文件只放纯类型与纯函数。
// ---------------------------------------------------------------------------

export type MiniCategory = "productivity" | "shopping" | "games" | "tools";
export type MiniDecision = "confirm" | "deny" | "cancel";

/** mini-catalog.v1 `entry`：只来自审核目录源，前端不编造卡片。 */
export interface MiniCatalogEntry {
  app_id: string;
  name: string;
  version: string;
  published_versions: string[];
  category: MiniCategory;
  summary: string;
  publisher: string;
  capabilities: MiniScope[];
  featured?: boolean;
}

export interface MiniRecentEntry {
  app_id: string;
  last_used: number;
  launches: number;
}

export interface MiniRecentView {
  entries: MiniRecentEntry[];
  sync: "local_only" | "synced" | "degraded";
}

export interface MiniUpgradePlan {
  app_id: string;
  from_version: string;
  to_version: string;
  added_capabilities: string[];
  sensitive_added: string[];
  requires_confirmation: boolean;
}

export interface MiniWipedData {
  storage_keys: number;
  bytes: number;
}

export interface MiniUninstallReport {
  app_id: string;
  version: string;
  wiped: MiniWipedData;
}

export interface MiniInstallResult {
  app_id: string;
  version: string;
  already_installed: boolean;
}

export type MiniRuntimeStateName =
  | "idle"
  | "launching"
  | "running"
  | "paused"
  | "terminated"
  | "error";

/** 运行态：由 mini.host.launch/pause/resume/terminate/status 返回。 */
export interface MiniRuntimeState {
  app_id: string;
  state: MiniRuntimeStateName;
  session_id?: string;
  version?: string;
  budget?: {
    cpu_millis?: number;
    duration_millis?: number;
    memory_bytes?: number;
    bridge_calls?: number;
  };
  error?: { code: string; message: string };
  /** 撤销/下架后启动被拒时为 true，面板据此明确提示“无法启动”。 */
  revoked?: boolean;
}

/** mini-host.v1 一次访客能力调用的宿主信封（app/origin 由宿主会话附加）。 */
export interface MiniHostRequest {
  app_id: string;
  session_id: string;
  request_id: string;
  method: string;
  scope: string;
  params: Record<string, unknown>;
  origin: string;
}

export interface MiniHostResult {
  request_id: string;
  ok: boolean;
  result?: unknown;
  error?: { code: string; message: string };
}

export interface MiniReleaseVerification {
  app_id: string;
  version: string;
  digest: string;
  trust_root_id?: string | null;
  status: "verified" | "not_configured";
  reason?: string | null;
}

/**
 * G08 面板端口：在既有 MiniPorts（授权/卸载控制面）之上增加目录、运行态、
 * 宿主调用与发布验签。所有方法都由 ./actions.ts 的 core_dispatch 客户端实现。
 */
export interface MiniCatalogPorts {
  search(query: string, category?: MiniCategory, limit?: number): Promise<MiniCatalogEntry[]>;
  recommend(limit?: number): Promise<MiniCatalogEntry[]>;
  recent(limit?: number): Promise<MiniRecentView>;
  setFavorite(appId: string, favorite: boolean): Promise<boolean>;
  installCatalog(appId: string, version: string, deviceId: string): Promise<MiniInstallResult>;
  upgrade(
    appId: string,
    version: string,
    deviceId: string,
    decision: MiniDecision,
  ): Promise<MiniUpgradePlan>;
  uninstallCatalog(
    appId: string,
    deviceId: string,
    decision: MiniDecision,
  ): Promise<MiniUninstallReport>;
  launch(appId: string, deviceId: string): Promise<MiniRuntimeState>;
  pause(appId: string): Promise<MiniRuntimeState>;
  resume(appId: string): Promise<MiniRuntimeState>;
  terminate(appId: string): Promise<MiniRuntimeState>;
  runtimeStatus(appId: string): Promise<MiniRuntimeState>;
  hostRequest(request: MiniHostRequest): Promise<MiniHostResult>;
  verifyRelease(
    appId: string,
    version: string,
    manifestDigest: string,
    signature: string,
  ): Promise<MiniReleaseVerification>;
}

export type MiniPanelPorts = MiniPorts & MiniCatalogPorts;
