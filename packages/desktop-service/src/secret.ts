/**
 * 秘密聊天客户端（desktop-web）：只经 typed CoreClient 调 secret.* 桥动作。
 *
 * 服务端是会话开关/TTL 的真相；`secret.session.status` 在离线时回退到最近一次
 * 服务端确认的本地缓存并标注 source。启用/关闭走真实 `/api/secret/{conv}` +
 * 本机 Olm 身份发布，绝不本地假装成功。
 */
import type { CoreClient } from "../../../apps/desktop-web/src/win/service/core-client";

export interface SecretPolicy {
  screenshotBlocked: boolean;
  forwardDisabled: boolean;
  copyDisabled: boolean;
  exitClear: boolean;
  burnAfterRead: boolean;
  contentE2ee: string;
  enforcement: string;
}

export interface SecretSessionStatus {
  convId: string;
  enabled: boolean;
  ttlMs: number;
  agreement: string;
  identityReady: boolean;
  source: string;
  reason: string | null;
  policy: SecretPolicy;
}

export interface SecretClient {
  status(convId: string): Promise<SecretSessionStatus>;
  enable(convId: string, ttlMs: number): Promise<SecretSessionStatus>;
  disable(convId: string): Promise<{ disabled: boolean; clearedBurns: number }>;
  agree(convId: string): Promise<{ fingerprint: string; agreement: string }>;
  exitClear(): Promise<{ cleared: boolean; burns: number }>;
  burn(convId: string, msgId: string, ttlMs?: number): Promise<{ burnAtMs: number; ttlMs: number }>;
  tick(nowMs?: number): Promise<{ destroyed: { convId: string; msgId: string }[]; count: number }>;
}

const DEFAULT_POLICY: SecretPolicy = {
  screenshotBlocked: true,
  forwardDisabled: true,
  copyDisabled: true,
  exitClear: true,
  burnAfterRead: true,
  contentE2ee: "olm_dm_prekey_bundle",
  enforcement: "e2ee_dm_for_content_ui_only_for_screenshot",
};

function asRecord(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" ? (v as Record<string, unknown>) : {};
}

function normalizePolicy(raw: unknown): SecretPolicy {
  const p = asRecord(raw);
  return {
    screenshotBlocked: p.screenshot_blocked !== false,
    forwardDisabled: p.forward_disabled !== false,
    copyDisabled: p.copy_disabled !== false,
    exitClear: p.exit_clear !== false,
    burnAfterRead: p.burn_after_read !== false,
    contentE2ee: typeof p.content_e2ee === "string" ? p.content_e2ee : DEFAULT_POLICY.contentE2ee,
    enforcement: typeof p.enforcement === "string" ? p.enforcement : DEFAULT_POLICY.enforcement,
  };
}

function normalizeStatus(raw: unknown): SecretSessionStatus {
  const r = asRecord(raw);
  return {
    convId: typeof r.conv_id === "string" ? r.conv_id : "",
    enabled: r.enabled === true,
    ttlMs: typeof r.ttl_ms === "number" && Number.isFinite(r.ttl_ms) ? r.ttl_ms : 0,
    agreement: typeof r.agreement === "string" ? r.agreement : "prekey_bundle",
    identityReady: r.identity_ready === true,
    source: typeof r.source === "string" ? r.source : "unknown",
    reason: typeof r.reason === "string" ? r.reason : null,
    policy: normalizePolicy(r.policy),
  };
}

export function createSecretClient(client: CoreClient): SecretClient {
  return {
    async status(convId) {
      const data = await client.call<unknown>("secret.session.status", { conv_id: convId });
      return normalizeStatus(data);
    },
    async enable(convId, ttlMs) {
      const data = await client.call<unknown>(
        "secret.session.enable",
        { conv_id: convId, ttl_ms: ttlMs },
        { idempotencyKey: `secret.session.enable:${convId}:${ttlMs}` },
      );
      return normalizeStatus({ ...asRecord(data), conv_id: convId, source: "server" });
    },
    async disable(convId) {
      const data = asRecord(
        await client.call<unknown>(
          "secret.session.disable",
          { conv_id: convId },
          { idempotencyKey: `secret.session.disable:${convId}` },
        ),
      );
      return {
        disabled: data.disabled === true,
        clearedBurns: typeof data.cleared_burns === "number" ? data.cleared_burns : 0,
      };
    },
    async agree(convId) {
      const data = asRecord(
        await client.call<unknown>(
          "secret.session.agree",
          { conv_id: convId },
          { idempotencyKey: `secret.session.agree:${convId}` },
        ),
      );
      return {
        fingerprint: typeof data.fingerprint === "string" ? data.fingerprint : "",
        agreement: typeof data.agreement === "string" ? data.agreement : "prekey_bundle",
      };
    },
    async exitClear() {
      const data = asRecord(
        await client.call<unknown>(
          "secret.session.exit_clear",
          {},
          { idempotencyKey: "secret.session.exit_clear" },
        ),
      );
      return {
        cleared: data.cleared === true,
        burns: typeof data.burns === "number" ? data.burns : 0,
      };
    },
    async burn(convId, msgId, ttlMs = 60_000) {
      const data = asRecord(
        await client.call<unknown>(
          "secret.message.burn",
          { conv_id: convId, msg_id: msgId, ttl_ms: ttlMs },
          { idempotencyKey: `secret.message.burn:${convId}:${msgId}` },
        ),
      );
      return {
        burnAtMs: typeof data.burn_at_ms === "number" ? data.burn_at_ms : 0,
        ttlMs: typeof data.ttl_ms === "number" ? data.ttl_ms : ttlMs,
      };
    },
    async tick(nowMs) {
      const params = nowMs == null ? {} : { now_ms: nowMs };
      const data = asRecord(await client.call<unknown>("secret.message.tick", params));
      const destroyed = Array.isArray(data.destroyed)
        ? data.destroyed.map((item) => {
            const r = asRecord(item);
            return {
              convId: typeof r.conv_id === "string" ? r.conv_id : "",
              msgId: typeof r.msg_id === "string" ? r.msg_id : "",
            };
          })
        : [];
      return { destroyed, count: destroyed.length };
    },
  };
}

export { DEFAULT_POLICY };
