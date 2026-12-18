/**
 * win 桌面壳唯一业务出口的错误类型与幂等键工具。
 *
 * 为什么单独成文件：`CoreClient`（协议层）与 `DesktopAppService`（领域层）都要把
 * `CoreReply.Err` / invoke 异常归一到同一种 `ServiceError`，页面与 Wave 2 E2E 只认
 * 这一个类型，不许在各处 `catch { return null }` 把失败吞成假成功（旧 `win/bridge.ts`
 * 的 `invokeCmd` 就是这么干的，本轮要根除）。
 *
 * 码表与 `shell/core-contract.ts` 的 `ErrorCode` 对齐，但额外补了桌面壳明确要求的
 * `TIMEOUT` / `UNKNOWN`：
 * - 桥信封里的 `OFFLINE` / `DEPENDENCY_UNAVAILABLE` 归到可重试的连接类；
 * - invoke 直接 reject（宿主缺失、超时、网络断）按消息特征归 `TIMEOUT`；
 * - 任何没见过的码 / 非 Error 抛出一律 `UNKNOWN`，绝不静默成成功。
 */
import type { DomainError, ErrorCode } from "../../shell/core-contract";

/** win service 对外冻结的错误码（页面 switch 只允许依赖这组字面量）。 */
export type ServiceErrorCode =
  | "NOT_IMPLEMENTED"
  | "UNAUTHENTICATED"
  | "FORBIDDEN"
  | "NOT_FOUND"
  | "CONFLICT"
  | "TIMEOUT"
  | "UNKNOWN"
  | "VALIDATION"
  | "RATE_LIMITED"
  | "OFFLINE"
  | "CANCELLED"
  | "INTERNAL"
  | "IO_ERROR";

/** 可重试码集合：页面据此显示"重试"而不是"请检查输入"。 */
const RETRYABLE_CODES: ReadonlySet<ServiceErrorCode> = new Set<ServiceErrorCode>([
  "TIMEOUT",
  "OFFLINE",
  "RATE_LIMITED",
]);

/** 桥 `ErrorCode` → win `ServiceErrorCode` 的唯一映射表（冻结，新增码先改这里+契约文档）。 */
export function mapDomainCode(code: ErrorCode | string | undefined): ServiceErrorCode {
  switch (code) {
    case "NOT_IMPLEMENTED":
      return "NOT_IMPLEMENTED";
    case "UNAUTHENTICATED":
      return "UNAUTHENTICATED";
    case "FORBIDDEN":
      return "FORBIDDEN";
    case "NOT_FOUND":
      return "NOT_FOUND";
    case "CONFLICT":
      return "CONFLICT";
    case "VALIDATION":
      return "VALIDATION";
    case "RATE_LIMITED":
      return "RATE_LIMITED";
    case "OFFLINE":
      return "OFFLINE";
    // 依赖服务不可用（含桥到服务端的连接失败）在桌面壳统一按"可重试的超时/连接类"呈现，
    // 与 invoke reject 的 TIMEOUT 走同一套重试 UI。
    case "DEPENDENCY_UNAVAILABLE":
      return "TIMEOUT";
    case "CANCELLED":
      return "CANCELLED";
    case "INTERNAL":
      return "INTERNAL";
    // 本地文件系统 IO 失败（打开/读/写）：保留独立码，不折成 NOT_IMPLEMENTED。
    case "IO_ERROR":
      return "IO_ERROR";
    default:
      // 桥返回了目录外的新码：不假装认识，归 UNKNOWN 并保留原始码在 message/cause 里。
      return "UNKNOWN";
  }
}

/** invoke 直接抛错（没拿到 CoreReply）时的特征归类；命中超时/网络特征 → TIMEOUT。 */
function classifyTransportError(message: string): ServiceErrorCode {
  if (/timed?\s*out|timeout|offline|network|connection|refused|unreachable|reset|failed to fetch|load failed/i.test(message)) {
    return "TIMEOUT";
  }
  if (/not found|unknown command|core_dispatch/i.test(message)) {
    // 宿主没挂 core_dispatch：这是"能力未接入"，不是网络超时。
    return "NOT_IMPLEMENTED";
  }
  return "UNKNOWN";
}

export interface ServiceErrorInit {
  code: ServiceErrorCode;
  message: string;
  actionId: string;
  requestId: string;
  retryable?: boolean;
  /** 原始桥错误码 / 原始异常，仅用于日志与 E2E 断言，不直接展示给用户。 */
  rawCode?: string;
  cause?: unknown;
}

/**
 * 领域服务抛出的唯一错误类型。
 * 注意：`retryable` 以桥显式标记优先，其次按码表推断；`NOT_IMPLEMENTED`/`UNAUTHENTICATED`
 * 等默认不可重试，避免页面无脑重试把服务端打穿。
 */
export class ServiceError extends Error {
  readonly code: ServiceErrorCode;
  readonly retryable: boolean;
  readonly actionId: string;
  readonly requestId: string;
  readonly rawCode?: string;
  readonly cause?: unknown;

  constructor(init: ServiceErrorInit) {
    super(init.message);
    this.name = "ServiceError";
    this.code = init.code;
    this.actionId = init.actionId;
    this.requestId = init.requestId;
    this.rawCode = init.rawCode;
    this.cause = init.cause;
    this.retryable = init.retryable ?? RETRYABLE_CODES.has(init.code);
  }

  /** 桥信封 `{ok:false,error:DomainError}` → ServiceError（不吞错）。 */
  static fromDomainError(actionId: string, error: DomainError): ServiceError {
    const code = mapDomainCode(error.code);
    return new ServiceError({
      code,
      message: error.message || `核心返回错误（${error.code}）`,
      actionId,
      requestId: error.request_id || "unknown",
      retryable: error.retryable,
      rawCode: error.code,
    });
  }

  /** `core.dispatch` reject（宿主异常 / 网络层抛错）→ ServiceError。 */
  static fromTransport(actionId: string, requestId: string, thrown: unknown): ServiceError {
    const message = thrown instanceof Error ? thrown.message : String(thrown);
    const code = classifyTransportError(message);
    return new ServiceError({
      code,
      message: message || "核心调用失败",
      actionId,
      requestId,
      retryable: code === "TIMEOUT",
      cause: thrown,
    });
  }
}

/**
 * 确定性幂等键：`${actionId}:${part1}:${part2}...`。
 *
 * 为什么必须确定性：同一逻辑操作（发同一条消息、置顶同一个会话、保存同一份草稿）在
 * 失败重试时必须复用**同一个** key，服务端才能去重；若每次重试都 `randomUUID()`，
 * 服务端会把重试当成新操作重复执行（重复发消息 / 重复置顶）。
 *
 * 规则：
 * - 只保留 `[A-Za-z0-9._:=-]`，其余字符（中文、空格、路径分隔符）替换成 `_`，避免键里
 *   出现分隔符歧义；截断到 180 字符防超长；
 * - `null/undefined` 段归一为空串，保证 `convId` 缺失与否不产生两种键；
 * - 读操作（list/get/page）不需要幂等键，本函数只服务写操作。
 */
export function stableIdempotencyKey(
  actionId: string,
  ...parts: Array<string | number | boolean | null | undefined>
): string {
  // 每段先做长度前缀编码再拼接，避免用 ":" 裸 join 时 "a:b"+"c" 与 "a"+"b:c"
  // 碰撞成同一个键（issue #637 P1-5）。长度前缀使拼接结果在清洗前可唯一切分。
  const segments = [actionId, ...parts].map((part) => {
    const s = part === null || part === undefined ? "" : String(part);
    return `${s.length}:${s}`;
  });
  const cleaned = segments.join(":").replace(/[^a-zA-Z0-9._:=-]/g, "_").slice(0, 180);
  return cleaned || actionId;
}
