/**
 * 会话/设备安全管理客户端（desktop-web）：只经 typed CoreClient 调 identity 桥动作。
 *
 * - `identity.session.list` → `GET /api/sessions` 返回 `{sessions, push_devices}`，
 *   这里只取脱敏的 `sessions`（不把 `push_devices` 里的推送令牌带进 UI 状态）。
 * - `identity.device.list` → `GET /api/devices` 返回脱敏 `DeviceView[]`。
 * - 撤销需要 step-up 语义，契约固定 `step_up_purpose: "device.revoke"`。
 * - 撤销失败原样抛出（例如服务端要求 step-up 或已失效），绝不本地假装成功。
 */
import type { CoreClient } from "../../../apps/desktop-web/src/win/service/core-client";

export interface SessionInfo {
  sid: string;
  deviceId: string;
  deviceName: string;
  ip: string;
  createdAt: number;
  lastSeen: number;
  current: boolean;
}

export interface DeviceInfo {
  deviceId: string;
  platform: string;
  lastSeen: number;
  pushEnabled: boolean;
  current: boolean;
}

export interface SessionList {
  sessions: SessionInfo[];
}

export interface RevokeOthersResult {
  revoked: number;
  failed: { sid: string; message: string }[];
}

export interface SecurityClient {
  sessions(includeExpired?: boolean): Promise<SessionList>;
  devices(includeRevoked?: boolean): Promise<DeviceInfo[]>;
  revokeSession(sid: string): Promise<void>;
  revokeDevice(deviceId: string): Promise<void>;
  revokeOtherSessions(): Promise<RevokeOthersResult>;
}

function asRecord(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" ? (v as Record<string, unknown>) : {};
}

function num(v: unknown): number {
  return typeof v === "number" && Number.isFinite(v) ? v : 0;
}

function str(v: unknown): string {
  return typeof v === "string" ? v : "";
}

function normalizeSession(raw: unknown): SessionInfo {
  const r = asRecord(raw);
  return {
    sid: str(r.sid),
    deviceId: str(r.device_id),
    deviceName: str(r.device_name),
    ip: str(r.ip),
    createdAt: num(r.created_at),
    lastSeen: num(r.last_seen),
    current: r.current === true,
  };
}

function normalizeDevice(raw: unknown): DeviceInfo {
  const r = asRecord(raw);
  return {
    deviceId: str(r.device_id),
    platform: str(r.platform),
    lastSeen: num(r.last_seen),
    pushEnabled: r.push_enabled === true,
    current: r.current === true,
  };
}

function pickArray(v: unknown, key: string): unknown[] {
  if (Array.isArray(v)) return v;
  const r = asRecord(v);
  return Array.isArray(r[key]) ? (r[key] as unknown[]) : [];
}

function errText(e: unknown): string {
  if (e && typeof e === "object" && "message" in e && typeof (e as { message?: unknown }).message === "string") {
    return (e as { message: string }).message;
  }
  return String(e);
}

export function createSecurityClient(client: CoreClient): SecurityClient {
  const listSessions = async (includeExpired: boolean): Promise<SessionList> => {
    const data = await client.call<unknown>(
      "identity.session.list",
      includeExpired ? { include_expired: true } : {},
    );
    return { sessions: pickArray(data, "sessions").map(normalizeSession) };
  };
  const revokeSession = async (sid: string): Promise<void> => {
    if (!sid) throw new Error("缺少会话编号");
    await client.call<unknown>(
      "identity.session.revoke",
      { sid, step_up_purpose: "device.revoke" },
      { idempotencyKey: `identity.session.revoke:${sid}` },
    );
  };
  return {
    sessions(includeExpired = false) {
      return listSessions(includeExpired);
    },
    async devices(includeRevoked = false) {
      const data = await client.call<unknown>(
        "identity.device.list",
        includeRevoked ? { include_revoked: true } : {},
      );
      return pickArray(data, "devices").map(normalizeDevice);
    },
    revokeSession,
    async revokeDevice(deviceId: string) {
      if (!deviceId) throw new Error("缺少设备编号");
      await client.call<unknown>(
        "identity.device.revoke",
        { device_id: deviceId, step_up_purpose: "device.revoke" },
        { idempotencyKey: `identity.device.revoke:${deviceId}` },
      );
    },
    async revokeOtherSessions() {
      const { sessions } = await listSessions(false);
      const failed: { sid: string; message: string }[] = [];
      let revoked = 0;
      for (const s of sessions) {
        if (s.current || !s.sid) continue;
        try {
          await revokeSession(s.sid);
          revoked += 1;
        } catch (e) {
          failed.push({ sid: s.sid, message: errText(e) });
        }
      }
      return { revoked, failed };
    },
  };
}