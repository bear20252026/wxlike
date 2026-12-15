import {
  domainError,
  fail,
  ok,
  type ActionRequest,
  type ActionResponse,
  type CoreCapabilities,
  type CoreHandle,
  type ErrorCode,
  type EventCursor,
  type EventEnvelope,
  type ResumeAck,
  type ResumeResult,
  type SubscribeOptions,
  type Unsubscribe,
} from "../core-contract";
type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

interface RawResponse {
  ok?: boolean;
  data?: unknown;
  error?: { code?: string; message?: string; field_errors?: Record<string, string>; retryable?: boolean; retry_after_ms?: number };
}

/**
 * Tauri adapter. Rust owns transport, auth and projection; this layer only
 * normalises envelopes and never turns a failure into a success.
 */
export function createTauriCore(invoke: Invoke): CoreHandle {
  return {
    async dispatch<T>(request: ActionRequest): Promise<ActionResponse<T>> {
      let raw: RawResponse;
      try {
        raw = (await invoke("core_dispatch", { request })) as RawResponse;
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        if (/not found|unknown command/i.test(message)) {
          return fail(
            domainError("NOT_IMPLEMENTED", "宿主未挂载 core_dispatch（等待 G01-02 集成）", request.request_id),
          );
        }
        if (/offline|network|connection|timed out|timeout/i.test(message)) {
          return fail(domainError("OFFLINE", "核心不可达", request.request_id, { retryable: true }));
        }
        return fail(domainError("INTERNAL", message.slice(0, 300), request.request_id));
      }
      if (!raw || raw.ok !== true) {
        const error = raw?.error ?? {};
        return fail({
          code: normaliseCode(error.code),
          message: error.message ?? "核心返回未知错误",
          field_errors: error.field_errors,
          retryable: Boolean(error.retryable),
          retry_after_ms: error.retry_after_ms,
          request_id: request.request_id,
        });
      }
      return ok(raw.data as T);
    },

    subscribe(
      cursor: EventCursor | null,
      handler: (event: EventEnvelope) => void,
      options?: SubscribeOptions,
    ): Unsubscribe {
      let disposed = false;
      let unlisten: Unsubscribe | null = null;
      // withGlobalTauri:false：事件监听走 @tauri-apps/api/event；非宿主环境
      // （vitest / 纯 Web）没有 __TAURI_INTERNALS__，直接跳过，绝不调空桥。
      if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
        void import("@tauri-apps/api/event")
          .then(({ listen }) =>
            listen("core://event", (event) => {
              const envelope = event.payload as EventEnvelope | undefined;
              if (!envelope || typeof envelope.event_type !== "string") return;
              handler(envelope);
            }),
          )
          .then((fn) => {
            if (disposed) fn();
            else unlisten = fn;
          })
          .catch(() => undefined);
      }
      // 订阅（含断线恢复后的重新订阅）都要通知 Rust 侧开始/恢复事件推送。
      // 必须把回执交给调用方：gap=true 时上层要按 refetch 全量补拉；
      // NOT_IMPLEMENTED/坏回执按"续订未知"处理，绝不伪造 gap:false。
      void sendSubscribeAck(invoke, cursor, options, () => disposed);
      return () => {
        disposed = true;
        unlisten?.();
      };
    },

    async capabilities(): Promise<CoreCapabilities> {
      try {
        const raw = (await invoke("core_capabilities")) as Partial<CoreCapabilities> | undefined;
        return {
          contract_version: raw?.contract_version ?? null,
          transport: "tauri",
          actions: Array.isArray(raw?.actions) ? raw.actions : [],
          qr_login: Boolean(raw?.qr_login),
          secrets_os_backed: Boolean(raw?.secrets_os_backed),
          sync_range: Boolean(raw?.sync_range),
          notes: raw?.notes,
          // 平台能力段原样透传；缺失时平台层按“尚未探测”处理，不乐观默认。
          platform: raw?.platform,
        };
      } catch (err) {
        // 降级为"全部能力未知"，但必须保留原始失败根因，不许把原因丢掉。
        const reason = err instanceof Error ? err.message : String(err);
        return {
          contract_version: null,
          transport: "tauri",
          actions: [],
          qr_login: false,
          secrets_os_backed: false,
          sync_range: false,
          notes: [`core_capabilities 调用失败，按全部能力未知处理：${reason}`],
        };
      }
    },
  };
}

/** 把桥 core_subscribe 回执归一为 ResumeAck；形状不符返回 null（上层按未知处理）。 */
function parseResumeAck(raw: unknown): ResumeAck | null {
  if (!raw || typeof raw !== "object") return null;
  const outer = raw as Record<string, unknown>;
  // 兼容被 { ok:true, data:{...} } 包一层的回执；裸回执（Rust 直接返回 ack）也接受。
  const candidate =
    outer.ok === true && outer.data && typeof outer.data === "object"
      ? (outer.data as Record<string, unknown>)
      : outer;
  const cursor = asEventCursor(candidate.cursor);
  if (!cursor) return null;
  // head / replayed_from / replayed_to 在 Rust 回执里是 u64 序号（JSON number），
  // 只有 cursor 是 {stream_id,cursor} 对象；缺失或非 number 一律按坏回执（BAD_ACK）处理，不默认 0 冒充。
  const head = asSeqNumber(candidate.head);
  const replayedFrom = asSeqNumber(candidate.replayed_from);
  const replayedTo = asSeqNumber(candidate.replayed_to);
  if (head === null || replayedFrom === null || replayedTo === null) return null;
  return {
    subscribed: Boolean(candidate.subscribed),
    stream_id: typeof candidate.stream_id === "string" ? candidate.stream_id : cursor.stream_id,
    cursor,
    head,
    replayed: typeof candidate.replayed === "number" ? candidate.replayed : 0,
    replayed_from: replayedFrom,
    replayed_to: replayedTo,
    gap: Boolean(candidate.gap),
    reason: typeof candidate.reason === "string" ? candidate.reason : null,
    refetch: Array.isArray(candidate.refetch)
      ? candidate.refetch.filter((item): item is string => typeof item === "string")
      : [],
  };
}

function asEventCursor(value: unknown): EventCursor | null {
  if (!value || typeof value !== "object") return null;
  const cursor = value as Record<string, unknown>;
  if (typeof cursor.stream_id !== "string" || typeof cursor.cursor !== "string") return null;
  return { stream_id: cursor.stream_id, cursor: cursor.cursor };
}

/** u64 序号字段归一：必须是非负有限整数；对象/字符串/null/缺失都视为坏回执（返回 null）。 */
function asSeqNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 ? value : null;
}

/** 发 core_subscribe 并把回执/失败经 onResume 上交；调用方已卸载则丢弃结果。 */
async function sendSubscribeAck(
  invoke: Invoke,
  cursor: EventCursor | null,
  options: SubscribeOptions | undefined,
  isDisposed: () => boolean,
): Promise<void> {
  let raw: unknown;
  try {
    raw = await invoke("core_subscribe", { cursor });
  } catch (error) {
    if (isDisposed()) return;
    const message = error instanceof Error ? error.message : String(error);
    const code = /not found|unknown command|NOT_IMPLEMENTED/i.test(message)
      ? "NOT_IMPLEMENTED"
      : "SUBSCRIBE_FAILED";
    const result: ResumeResult = { unavailable: true, code, message: message.slice(0, 300) };
    options?.onResume?.(result);
    return;
  }
  if (isDisposed()) return;
  const ack = parseResumeAck(raw);
  if (!ack) {
    options?.onResume?.({
      unavailable: true,
      code: "BAD_ACK",
      message: "core_subscribe 回执缺少 cursor 或 head/replayed_from/replayed_to 序号字段，按续订未知处理",
    });
    return;
  }
  options?.onResume?.(ack);
}

function normaliseCode(code: string | undefined): ErrorCode {
  const allowed = [
    "UNAUTHENTICATED",
    "FORBIDDEN",
    "VALIDATION",
    "CONFLICT",
    "RATE_LIMITED",
    "REQUIRES_CONFIRMATION",
    "DEPENDENCY_UNAVAILABLE",
    "NOT_IMPLEMENTED",
    "OFFLINE",
    "CANCELLED",
    "INTERNAL",
  ] as const;
  const raw = code ?? "";
  // 业务域码（如 TRANSLATION_*）由 Rust BridgeError::Domain 原样透传，
  // 不许在 Tauri 适配层被白名单塌缩成 INTERNAL；ServiceError.rawCode 保留原值。
  if ((allowed as readonly string[]).includes(raw) || raw.startsWith("TRANSLATION_")) {
    return raw as ErrorCode;
  }
  return "INTERNAL";
}
