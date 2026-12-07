import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import {
  ACTIONS,
  domainError,
  newRequest,
  type ActionResponse,
  type ConnectionWatermarkClearData,
  type ConnectionWatermarkClearParams,
  type CoreCapabilities,
  type CoreHandle,
  type DomainError,
  type EventCursor,
  type EventEnvelope,
  type ResumeResult,
  type Unsubscribe,
} from "./core-contract";
import type {
  ChatMessage,
  Contact,
  Conversation,
  FriendRequest,
  Page,
  Preferences,
  QrChallenge,
  SessionProjection,
} from "./models";
import type { FixtureCore } from "./adapters/fixture/fixture-core";
import type { PlatformCapabilities, PlatformPort } from "./platform/port";
import { ConnectionManager } from "./connection-manager";
import {
  clearStoredCursor,
  loadStoredCursor,
  saveStoredCursor,
  type CursorScope,
} from "./cursor-store";
import {
  notifyResume,
  __setResumeToastSink,
  type ResumeContext,
  type ResumeReason,
} from "./resume-registry";
import { setLockStateSource } from "./lock-policy";
import {
  clearAccountBrowserState,
  clearCoreLocalState,
  coreSessionSnapshot,
  installCoreSession,
  resetCoreSession,
  uninstallCoreSession,
  type AccountLocalPurge,
} from "../lib/core-transport";

/** 早到 FORBIDDEN 等待 locked 投影的最长时间；超时按普通错误兜底一次。 */
const LOCK_DENIAL_PENDING_MS = 15_000;

export interface Toast {
  id: number;
  tone: "info" | "error";
  text: string;
}

/** app.server.config.get/set 的 data 形状（契约 §app.server.config）。 */
export interface ServerConfigState {
  base_url: string;
  default_base_url: string;
  source: "default" | "env" | "saved";
  configurable: boolean;
}

export type ConnectionPhase = "unknown" | "online" | "connecting" | "offline";

/** 顶部连接状态条与重连痕迹的唯一数据源；unknown 表示尚未探测，不伪装在线。 */
export interface ConnectionState {
  phase: ConnectionPhase;
  baseUrl: string | null;
  attempts: number;
  lastError: string | null;
  lastEventAtMs: number | null;
  lastRecoveryAtMs: number | null;
}

/** app.connection 事件 payload（字段防御性读取，契约字段名为准）。 */
export interface ConnectionEventPayload {
  state?: string;
  base_url?: string | null;
  attempts?: number;
  last_error?: string | null;
  last_event_at_ms?: number | string;
}

/** core_subscribe 续订回执的可观察痕迹：正常续上 / 缺口补拉 / 老桥不可用。 */
export interface ResumeStatus {
  atMs: number;
  kind: "resumed" | "gap" | "unavailable";
  gap: boolean;
  reason: string | null;
  refetchCount: number;
  replayed: number;
}

/** 锁定态下业务 dispatch 被 FORBIDDEN 时的提示（shell 只负责状态与解锁入口，不重画锁屏）。 */
export interface LockPrompt {
  atMs: number;
  actionId: string | null;
  message: string;
}

/**
 * 锁定提示早到竞态：FORBIDDEN 可能早于 session.phase==="locked" 投影到达。
 * 非 locked 时先入队（按 action_id+文案去重），等 locked 投影合并提示；
 * 解锁则丢弃；15s 仍未 locked 则按普通错误兜底一次。
 */
export interface PendingLockDenial {
  actionId: string | null;
  message: string;
  atMs: number;
}

/** app.connection.watermark.clear 的前端归一化报告（字段对齐第七轮 A2 冻结回执）。 */
export interface WatermarkClearReport {
  attempted: boolean;
  ok: boolean;
  scope: "current" | "all" | "account";
  cleared: boolean;
  watermarks: number;
  events: number;
  server: string | null;
  /** 清理目标账号："account" 为切换前旧账号，"current" 为当前账号，"all" 为 null。 */
  account: string | null;
  /** 实际清掉的不同 server+账号 scope 数；"current" 恒为 1，"account"/"all" 为真实值。 */
  scopes: number;
  code?: string;
  message?: string;
}

/** 连接管理器回写 store 的最小接口（connection-manager.ts 实现）。 */
export interface ConnectionFailureSink {
  handleDispatchFailure(error: DomainError): void;
  handleConnectionEvent(payload: ConnectionEventPayload): void;
}

/** 会话边界的种类：卡面要求的"服务器切换/账号切换/退出"三条，外加锁定这道复核边界。 */
export type SessionBoundaryReason = "logout" | "account-switch" | "lock" | "server-switch";

/** 一次清理做了哪些事——留在 state 里，好让界面与用例都能读到，不靠注释自证。 */
export interface SessionBoundaryReport {
  reason: SessionBoundaryReason;
  generation: number;
  /** 切换时还在途、因此被作废的旧会话请求条数。 */
  dropped: number;
  /** 实际从 localStorage 抹掉的遗留会话键。 */
  clearedKeys: string[];
  /** localStorage 中账号级密钥/设备 id/旧服务器地址实际删掉的键。 */
  localStateKeys: string[];
  /** IndexedDB（ outbox/事件/敏感缓存）是否已被核心清空。 */
  localStatePurged: boolean;
  /** 浏览器 sessionStorage/内存里清掉的会话级 secret 条目数。 */
  localStateSecrets: number;
  /** 核心清空失败的原因；成功为 undefined。 */
  localStateError?: string;
  /** 被清掉的各域内存态条目数（会话列表/消息/联系人/申请/偏好）。 */
  clearedDomains: number;
  /** 换服务器时显式 app.connection.watermark.clear 的结果；未尝试为 null。 */
  watermarkClear?: WatermarkClearReport | null;
}

export interface AppState {
  bootstrapped: boolean;
  session: SessionProjection;
  capabilities: CoreCapabilities | null;
  preferences: Preferences | null;
  conversations: Conversation[];
  unreadTotal: number;
  messages: Record<string, ChatMessage[]>;
  contacts: Contact[];
  requests: FriendRequest[];
  qr: QrChallenge | null;
  searchEpoch: number;
  toasts: Toast[];
  sessionBoundary: SessionBoundaryReport | null;
  /** app.server.config.get 的最近一次结果；null=桥未实现/尚未探测，不伪造默认地址。 */
  serverConfig: ServerConfigState | null;
  /** source=="default" 且连不上时置 true，首启引导填写服务器地址。 */
  serverSetupRequired: boolean;
  /** 断线重连真实状态（顶部状态条 + toast 的数据源）。 */
  connection: ConnectionState;
  /** 每次断线恢复 +1；AppProvider 据此重新 core_subscribe 并补拉工作区。 */
  connectionEpoch: number;
  /** core_capabilities.platform 派生的平台能力快照；null=尚未探测。 */
  platformCapabilities: PlatformCapabilities | null;
  /** 最近一次 core_subscribe 续订结果（gap/不可用/正常），null=尚未订阅回执。 */
  resumeStatus: ResumeStatus | null;
  /** 锁定态下 FORBIDDEN 的待处理提示（含解锁入口）；null=无。 */
  lockPrompt: LockPrompt | null;
  /** 早于 locked 投影到达的 FORBIDDEN 队列（去重）；投影 locked 后合并提示，解锁丢弃。 */
  pendingLockDenials: PendingLockDenial[];
}

type Listener = () => void;

const initialState: AppState = {
  bootstrapped: false,
  session: { phase: "loading" },
  capabilities: null,
  preferences: null,
  conversations: [],
  unreadTotal: 0,
  messages: {},
  contacts: [],
  requests: [],
  qr: null,
  searchEpoch: 0,
  toasts: [],
  sessionBoundary: null,
  serverConfig: null,
  serverSetupRequired: false,
  connection: {
    phase: "unknown",
    baseUrl: null,
    attempts: 0,
    lastError: null,
    lastEventAtMs: null,
    lastRecoveryAtMs: null,
  },
  connectionEpoch: 0,
  platformCapabilities: null,
  resumeStatus: null,
  lockPrompt: null,
  pendingLockDenials: [],
};

function sortedConversations(rows: Conversation[]): Conversation[] {
  return [...rows].sort(
    (a, b) => Number(b.pinned) - Number(a.pinned) || b.last_at_ms.localeCompare(a.last_at_ms),
  );
}

/**
 * 投影里"当前是哪个人"。只有 authenticated 才算有身份——锁定/退出都不再是某个
 * 账号的活动会话，因此也不该继续消费上一个账号的缓存。
 */
function accountOf(projection: SessionProjection): string | null {
  return projection.phase === "authenticated" ? projection.account?.user_id ?? null : null;
}

function mergeById<T>(rows: T[], item: T, key: (row: T) => string): T[] {
  const index = rows.findIndex((row) => key(row) === key(item));
  if (index < 0) return [...rows, item];
  const copy = [...rows];
  copy[index] = item;
  return copy;
}

/** 桥 refetch 清单里能被 shell 工作区直接覆盖的 action（loadWorkspace 四格）。 */
const WORKSPACE_REFETCH_ACTIONS = new Set<string>([
  ACTIONS.conversationsList,
  ACTIONS.relationsList,
  ACTIONS.requestsIncoming,
  ACTIONS.preferencesGet,
]);

const KNOWN_ACTION_IDS = new Set<string>(Object.values(ACTIONS));

export interface RefetchPlan {
  /** 能映射到 ACTIONS 常量的 action_id。 */
  known: string[];
  /** 桥给了但前端 ACTIONS 目录里没有的 id。 */
  unknown: string[];
  /** 落在 shell 工作区四格内、loadWorkspace 可直接覆盖的 id。 */
  workspace: string[];
  /** 映射到其它业务域（钱包/通话/视频等），shell 不臆造参数，交给对应页面。 */
  otherDomains: string[];
}

/** 把 core_subscribe 回执的 refetch 清单映射到前端 ACTIONS 目录，便于分类补拉。 */
export function planRefetch(refetch: string[]): RefetchPlan {
  const known: string[] = [];
  const unknown: string[] = [];
  for (const id of refetch) {
    if (KNOWN_ACTION_IDS.has(id)) known.push(id);
    else unknown.push(id);
  }
  return {
    known,
    unknown,
    workspace: known.filter((id) => WORKSPACE_REFETCH_ACTIONS.has(id)),
    otherDomains: known.filter((id) => !WORKSPACE_REFETCH_ACTIONS.has(id)),
  };
}

/** gap.reason 的中文解释；未知 reason 给通用文案，不编造具体含义。 */
export function gapReasonText(reason: string | null): string {
  switch (reason) {
    case "stream_reset":
      return "核心进程重启过，事件流已重置";
    case "journal_truncated":
      return "补发窗口已滚过，早期事件无法补放";
    case "journal_lost":
      return "持久层缺失或损坏，历史事件确实补不出来";
    case "retention_expired":
      return "已超出事件保留窗口，早期事件无法补放";
    case "invalid_cursor":
      return "游标不可信，已改为全量重新同步";
    case "cursor_ahead":
      return "游标超前于核心日志，已改为全量重新同步";
    default:
      return "事件补发存在缺口";
  }
}

/** 即使回执 gap 标志缺失，这些 reason 也必须按全量重同步处理（进程重启/持久层丢失等）。 */
const HARD_RESET_REASONS = new Set<string>([
  "stream_reset",
  "journal_truncated",
  "journal_lost",
  "retention_expired",
  "invalid_cursor",
  "cursor_ahead",
]);

/** 桥回执 reason（string|null）映射到 resume registry 的七种 ResumeReason；未知归 unknown。 */
export function toResumeReason(reason: string | null | undefined): ResumeReason {
  switch (reason) {
    case "stream_reset":
    case "journal_truncated":
    case "journal_lost":
    case "retention_expired":
    case "invalid_cursor":
    case "cursor_ahead":
      return reason;
    default:
      return "unknown";
  }
}

export class AppStore {
  private state: AppState = initialState;
  private listeners = new Set<Listener>();
  private toastSeq = 0;

  /** 本会话边界发起的本地态清理；新账号加载工作区前必须 await 它。 */
  private accountPurge: Promise<AccountLocalPurge> | null = null;

  /** 断线重连管理器（AppProvider 挂载）；dispatch 失败与 app.connection 事件都喂给它。 */
  private connectionSink: ConnectionFailureSink | null = null;

  /**
   * 最近一条 core://event 携带的续传游标（内存）。每次收到 envelope.cursor 同步更新，
   * 并持久化到 sessionStorage（按服务器+账号隔离）；重订阅/断线恢复时回传 core_subscribe。
   * 会话边界（退出/切号/切服务器/锁定）清空，杜绝跨服务器/账号复用。
   */
  private lastCursor: EventCursor | null = null;

  /** 最近一次回执对应的 resume 上下文，断线恢复补拉后用于 notifyResume；null=尚无回执。 */
  private lastResumeContext: ResumeContext | null = null;

  /**
   * 会话边界后下一次 core_subscribe 强制冷订阅（发 null）。
   * 换服务器/退出/切号/锁定都已清内存 + sessionStorage 游标；此标志再兜一道，
   * 防止旧订阅在 effect 重订阅前的在途事件把游标重新记回。
   */
  private forceColdSubscribe = false;

  /** 早到 FORBIDDEN 队列的 15s 兜底定时器；投影进入 locked/解锁时清除。 */
  private lockDenialTimer: ReturnType<typeof setTimeout> | null = null;

  attachConnectionSink(sink: ConnectionFailureSink): void {
    this.connectionSink = sink;
  }

  detachConnectionSink(sink: ConnectionFailureSink): void {
    if (this.connectionSink === sink) this.connectionSink = null;
  }

  setPlatformCapabilities(caps: PlatformCapabilities): void {
    this.set({ platformCapabilities: caps });
  }

  updateConnection(patch: Partial<ConnectionState>): void {
    this.set({ connection: { ...this.state.connection, ...patch } });
  }

  /** 断线恢复：清退避计数、bump epoch（触发重订阅 + 补拉）、留 toast 痕迹。 */
  noteConnectionRecovered(baseUrl?: string | null): void {
    this.set({
      connection: {
        ...this.state.connection,
        phase: "online",
        attempts: 0,
        lastError: null,
        lastRecoveryAtMs: Date.now(),
        baseUrl: baseUrl ?? this.state.connection.baseUrl,
      },
      connectionEpoch: this.state.connectionEpoch + 1,
    });
    this.toast("连接已恢复，正在补拉会话与未读", "info");
  }

  /** 进入离线/重连：状态条与 toast 都要有真实痕迹，不允许静默。 */
  noteConnectionOffline(message: string, attempts: number): void {
    const previous = this.state.connection.phase;
    this.set({
      connection: { ...this.state.connection, phase: "offline", attempts, lastError: message },
    });
    if (previous !== "offline" && previous !== "connecting") {
      this.toast("与服务器连接断开，正在自动重连…", "error");
    }
  }

  /** 订阅 effect 重订阅时读取：断线恢复/边界后都用它，不许固定发 null。 */
  getLastCursor(): EventCursor | null {
    return this.lastCursor;
  }

  /** 收到事件 envelope.cursor：更新内存并按当前服务器+账号持久化。 */
  rememberCursor(cursor: EventCursor | undefined | null): void {
    if (!cursor || typeof cursor.stream_id !== "string" || typeof cursor.cursor !== "string") return;
    if (!cursor.stream_id || !cursor.cursor) return;
    this.lastCursor = cursor;
    saveStoredCursor(this.cursorScope(), cursor);
  }

  /** 会话边界：内存游标 + sessionStorage 本前缀全部清掉，杜绝跨服务器/账号复用。 */
  clearLastCursor(): void {
    this.lastCursor = null;
    clearStoredCursor();
  }

  /** 启动/恢复工作区时从 sessionStorage 回填（同服务器+账号刷新页面后可续传）。 */
  hydrateCursor(accountId?: string | null): void {
    if (this.lastCursor) return;
    const stored = loadStoredCursor(this.cursorScope(accountId));
    if (stored) this.lastCursor = stored;
  }

  private cursorScope(accountId?: string | null): CursorScope {
    return {
      serverBaseUrl: this.state.serverConfig?.base_url || this.state.connection.baseUrl || null,
      accountId: accountId ?? this.currentAccount(),
    };
  }

  /**
   * core_subscribe 回执处理（订阅 effect 的 onResume 回调驱动）：
   * - 老桥 NOT_IMPLEMENTED / 坏回执（unavailable）：不伪造 gap:false，提示并全量刷新，
   *   刷新后 notifyResume(unknown) 让已挂载页面也重拉；
   * - gap=true（或 stream_reset/journal_lost 等硬重置 reason）：不假装续上，重置到桥确认的
   *   cursor，按 refetch 清单分类后全量补拉，给带 reason 中文解释的 toast；先 loadWorkspace
   *   再 notifyResume，避免页面拿到旧 store；
   * - gap=false：记住回执 cursor，留 resumed 状态痕迹（恢复 toast 由 noteConnectionRecovered 发出），
   *   并记录 resume 上下文供断线恢复补拉后 notify。
   */
  async handleResume(core: CoreHandle, result: ResumeResult): Promise<void> {
    if ("unavailable" in result) {
      this.set({
        resumeStatus: {
          atMs: Date.now(),
          kind: "unavailable",
          gap: false,
          reason: result.code,
          refetchCount: 0,
          replayed: 0,
        },
      });
      this.toast("续订能力不可用（老桥未返回 core_subscribe 回执），已全量刷新会话与未读", "error");
      await this.loadWorkspace(core);
      this.lastResumeContext = { reason: "unknown", refetch: [] };
      await notifyResume(this.lastResumeContext);
      return;
    }
    const ack = result;
    // 桥确认的最新位点：无论是否 gap 都先记住，避免下次仍发旧游标。
    this.rememberCursor(ack.cursor);
    // 进程重启/持久层丢失等 reason 即使 gap 标志缺失也必须全量刷新，不能因本地有 cursor 就跳过。
    const hardReset = ack.reason ? HARD_RESET_REASONS.has(ack.reason) : false;
    if (ack.gap || hardReset) {
      const plan = planRefetch(ack.refetch);
      this.set({
        resumeStatus: {
          atMs: Date.now(),
          kind: "gap",
          gap: true,
          reason: ack.reason,
          refetchCount: ack.refetch.length,
          replayed: ack.replayed,
        },
      });
      this.toast(
        `事件补发出现缺口（${gapReasonText(ack.reason)}），已按 ${ack.refetch.length} 项清单重新同步（识别 ${plan.known.length} 个核心 action）`,
        "error",
      );
      // shell 工作区四格（会话/联系人/申请/偏好）由 loadWorkspace 全量补拉；
      // refetch 映射到的其它域（钱包/通话/视频等）由各自页面在可见时刷新，shell 不臆造参数；
      // 未映射 action 同样落到 loadWorkspace 兜底。
      await this.loadWorkspace(core);
      // 先 loadWorkspace 落地新 store，再通知已挂载页面按各自挂载逻辑重拉。
      this.lastResumeContext = { reason: toResumeReason(ack.reason), refetch: [...ack.refetch] };
      await notifyResume(this.lastResumeContext);
      return;
    }
    this.lastResumeContext = { reason: toResumeReason(ack.reason), refetch: [...ack.refetch] };
    this.set({
      resumeStatus: {
        atMs: Date.now(),
        kind: "resumed",
        gap: false,
        reason: null,
        refetchCount: 0,
        replayed: ack.replayed,
      },
    });
  }

  /** 断线恢复补拉完成后调用：把最近一次 resume 上下文广播给已挂载页面；无回执则保守 unknown。 */
  async notifyReconnectResume(): Promise<void> {
    const ctx: ResumeContext = this.lastResumeContext ?? { reason: "unknown", refetch: [] };
    await notifyResume(ctx);
  }

  /** 订阅 effect 读取：边界后第一次订阅强制 null（冷订阅），消费一次即恢复正常游标续传。 */
  consumeColdSubscribe(): boolean {
    if (!this.forceColdSubscribe) return false;
    this.forceColdSubscribe = false;
    return true;
  }

  /** 锁定态 FORBIDDEN：写提示状态，由 AppView 的 LockPromptHost 渲染解锁入口（shell 不重画锁屏）。 */
  raiseLockPrompt(actionId: string | null, message: string): void {
    this.presentLockDenials([{ actionId, message, atMs: Date.now() }]);
  }

  clearLockPrompt(): void {
    if (this.state.lockPrompt) this.set({ lockPrompt: null });
  }

  /** 清除早到 FORBIDDEN 队列的 15s 兜底定时器。 */
  private clearLockDenialTimer(): void {
    if (this.lockDenialTimer !== null) {
      clearTimeout(this.lockDenialTimer);
      this.lockDenialTimer = null;
    }
  }

  /**
   * 非 locked 投影下收到 FORBIDDEN：先入 pending（按 action_id+文案去重），
   * 不弹 banner、不落普通 toast；等 locked 投影合并，或 15s 后按普通错误兜底。
   */
  private queueLockDenial(actionId: string | null, message: string): void {
    const key = `${actionId ?? ""}::${message}`;
    const exists = this.state.pendingLockDenials.some(
      (d) => `${d.actionId ?? ""}::${d.message}` === key,
    );
    if (!exists) {
      this.set({
        pendingLockDenials: [
          ...this.state.pendingLockDenials,
          { actionId, message, atMs: Date.now() },
        ],
      });
    }
    if (this.lockDenialTimer === null) {
      this.lockDenialTimer = setTimeout(() => {
        this.lockDenialTimer = null;
        this.expirePendingLockDenials();
      }, LOCK_DENIAL_PENDING_MS);
    }
  }

  /** 投影进入 locked：把 pending 与本次拒绝合并成一次锁定提示（含解锁入口），随后清空。 */
  private presentLockDenials(denials: PendingLockDenial[]): void {
    this.clearLockDenialTimer();
    if (denials.length === 0) return;
    const first = denials[0]!;
    const message =
      denials.length > 1
        ? `锁定状态下有 ${denials.length} 个操作被拒绝：${first.message}`
        : first.message;
    this.set({
      pendingLockDenials: [],
      lockPrompt: { atMs: Date.now(), actionId: first.actionId, message },
    });
  }

  /** 15s 内投影始终没进 locked：说明是别的 FORBIDDEN 原因，按普通错误处理一次，不永久憋着。 */
  private expirePendingLockDenials(): void {
    const pending = this.state.pendingLockDenials;
    if (pending.length === 0) return;
    this.set({ pendingLockDenials: [] });
    console.warn(
      "[lock] FORBIDDEN 但会话未进入锁定态，按普通错误处理一次：",
      pending.map((d) => d.actionId).filter(Boolean),
    );
    const first = pending[0]!;
    const text =
      pending.length > 1
        ? `有 ${pending.length} 个操作被拒绝：${first.message}`
        : first.message;
    this.toast(text, "error");
  }

  /** session 投影阶段切换：locked 合并早到拒绝；回到 authenticated（解锁）丢弃 pending。 */
  private handleSessionPhaseTransition(nextPhase: string): void {
    if (nextPhase === "locked") {
      this.presentLockDenials(this.state.pendingLockDenials);
    } else if (nextPhase === "authenticated") {
      // 解锁：丢弃 pending，不重复弹、不补弹。
      this.clearLockDenialTimer();
      if (this.state.pendingLockDenials.length > 0) this.set({ pendingLockDenials: [] });
    }
  }

  getSnapshot = (): AppState => this.state;

  subscribe = (listener: Listener): (() => void) => {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  };

  private set(patch: Partial<AppState>): void {
    const prevPhase = this.state.session.phase;
    this.state = { ...this.state, ...patch };
    if (patch.session && patch.session.phase !== prevPhase) {
      this.handleSessionPhaseTransition(patch.session.phase);
    }
    for (const listener of this.listeners) listener();
  }

  toast(text: string, tone: Toast["tone"] = "info"): void {
    this.toastSeq += 1;
    const toast: Toast = { id: this.toastSeq, tone, text };
    this.set({ toasts: [...this.state.toasts.slice(-2), toast] });
    const id = toast.id;
    setTimeout(() => this.dismissToast(id), tone === "error" ? 6000 : 3500);
  }

  dismissToast(id: number): void {
    this.set({ toasts: this.state.toasts.filter((toast) => toast.id !== id) });
  }

  /**
   * 会话边界：退出 / 换账号 / 锁定 / 服务器切换。这条方法存在的全部意义是
   * "旧用户的状态不会带进新会话"，而且每一件都留了可比的读数：
   *
   * 1. `resetCoreSession()` —— 核心代次 +1，因此上一个账号还在途的钱包请求（转账、
   *    领红包）落地时被丢弃，并且顺手抹掉 localStorage 里残留的 bearer/base/身份；
   * 2. 各域内存态（会话列表/消息/联系人/好友申请/偏好/二维码）整片清空；
   * 3. `sessionBoundary` 读数写进 state，界面与用例都能读到"清了什么、清了几条"。
   *
   * 断言在 `src/shell/session-boundary.test.tsx`（真渲染 App 走退出/切号）与
   * `src/lib/core-transport.test.ts`（代次作废的行为）。注释不算验收。
   */
  sessionBoundary(
    reason: SessionBoundaryReason,
    extra: { watermarkClear?: WatermarkClearReport | null } = {},
  ): SessionBoundaryReport {
    const current = this.state;
    const clearedDomains =
      (current.conversations.length > 0 ? 1 : 0) +
      (Object.keys(current.messages).length > 0 ? 1 : 0) +
      (current.contacts.length > 0 ? 1 : 0) +
      (current.requests.length > 0 ? 1 : 0) +
      (current.preferences ? 1 : 0);
    const reset = resetCoreSession(reason);
    // 本地 key/secret 立即清；核心 IndexedDB 清空串行执行，避免上一个账号的
    // 清空晚到、把新账号刚写回的数据又抹掉。
    const local = clearAccountBrowserState();
    const purge = (this.accountPurge ?? Promise.resolve())
      .then(() => clearCoreLocalState())
      .then((status) => ({ ...local, ...status }));
    this.accountPurge = purge;
    this.workspaceFor = null;
    this.workspaceFailureNoted = false;
    // 服务器切换/退出/切号/锁定：旧服务器/旧账号的事件游标必须作废，不能串到新会话。
    this.clearLastCursor();
    // 下一次订阅一律冷订阅（发 null）+ 全量刷新；桥侧换服务器/退出/切号也会清持久水位，
    // 前端冷订阅是保守对齐（即便桥侧清理失败，发 null 也不会复用旧游标）。
    this.forceColdSubscribe = true;
    // 退出/切号/切服务器是新会话：丢弃早到 FORBIDDEN 队列；lock 边界保留队列，
    // 因为紧接着的 locked 投影要把它合并成一次锁定提示。
    if (reason !== "lock") this.clearLockDenialTimer();
    const report: SessionBoundaryReport = {
      reason,
      generation: reset.generation,
      dropped: reset.dropped,
      clearedKeys: reset.clearedKeys,
      clearedDomains,
      localStateKeys: local.keys,
      localStatePurged: false,
      localStateSecrets: local.secretsCleared,
      watermarkClear: extra.watermarkClear ?? null,
    };
    this.set({
      sessionBoundary: report,
      conversations: [],
      messages: {},
      contacts: [],
      requests: [],
      preferences: null,
      unreadTotal: 0,
      qr: null,
      pendingLockDenials: reason === "lock" ? this.state.pendingLockDenials : [],
    });
    // H-40：核心清 IndexedDB 是异步的；报告先按“待完成”写，落地后再更新。
    // 新账号加载工作区会在 loadWorkspace 的 await accountPurge 处等它。
    void purge.then((result) => {
      if (this.state.sessionBoundary?.generation !== report.generation) return;
      // 保留可能已被异步回写的 watermarkClear（applyEvent 事件路径在边界落报告后补发
      // scope:"account" 清理并补丁进同一份报告）；不能用闭包旧 report 把它覆盖成 null。
      const current = this.state.sessionBoundary;
      this.set({
        sessionBoundary: {
          ...(current ?? report),
          localStateKeys: result.keys,
          localStatePurged: result.core,
          localStateSecrets: result.secretsCleared,
          localStateError: result.error,
        },
      });
    });
    return report;
  }

  /** 等本会话边界的 IndexedDB 清理落地；测试与组合根用它避免竞态。 */
  async awaitAccountPurge(): Promise<AccountLocalPurge> {
    return this.accountPurge ?? { keys: [], secretsCleared: 0, core: false, error: "no session boundary yet" };
  }

  applyEvent(event: EventEnvelope, core?: CoreHandle): void {
    // 每条 core://event 都可能带新游标；先记内存+sessionStorage，再分发业务事件。
    this.rememberCursor(event.cursor);
    switch (event.event_type) {
      case "session.state": {
        const projection = event.payload as SessionProjection;
        const previous = accountOf(this.state.session);
        const next = accountOf(projection);
        if (projection.phase === "signed_out") {
          // 退出：先做完整边界清理（核心代次 + 遗留 storage + 各域缓存），再落投影。
          // 账号级水位清理异步补发（scope:"account" + 切换前账号），不阻断登出；结果回写报告。
          const boundary = this.sessionBoundary("logout");
          this.set({ session: projection });
          this.scheduleAccountWatermarkPatch(core, "logout", previous, boundary.generation);
        } else if (projection.phase === "locked" && this.state.session.phase === "authenticated") {
          this.sessionBoundary("lock");
          this.set({ session: projection });
        } else if (previous && next && previous !== next) {
          // 同进程里换了一个人：上一个账号的会话/联系人/草稿缓存一条都不能留。
          const boundary = this.sessionBoundary("account-switch");
          this.set({ session: projection });
          this.scheduleAccountWatermarkPatch(core, "account-switch", previous, boundary.generation);
        } else {
          this.set({ session: projection });
          // 登录/恢复事件在投影落地前记游标时账号还是 anon；投影落地后按正确
          // 服务器+账号 scope 再持久化一次，保证 sessionStorage 键不落在 anon 下。
          if (this.lastCursor) saveStoredCursor(this.cursorScope(), this.lastCursor);
        }
        return;
      }
      case "preferences.updated":
        this.set({ preferences: event.payload as Preferences });
        return;
      case "conversation.upsert": {
        const conversation = event.payload as Conversation;
        this.set({ conversations: sortedConversations(mergeById(this.state.conversations, conversation, (row) => row.conv_id)) });
        return;
      }
      case "message.created":
      case "message.updated": {
        const message = event.payload as ChatMessage;
        const rows = this.state.messages[message.conv_id] ?? [];
        const next = mergeById(rows, message, (row) => row.msg_id).sort(
          (a, b) => Number(a.seq) - Number(b.seq),
        );
        this.set({ messages: { ...this.state.messages, [message.conv_id]: next } });
        return;
      }
      case "unread.updated": {
        const payload = event.payload as { total?: number };
        this.set({ unreadTotal: payload.total ?? 0 });
        return;
      }
      case "contact.updated": {
        const contact = event.payload as Partial<Contact> & { imported?: boolean };
        if (contact.imported || !contact.user_id) return;
        this.set({ contacts: mergeById(this.state.contacts, contact as Contact, (row) => row.user_id) });
        return;
      }
      case "friend_request.updated": {
        const request = event.payload as FriendRequest;
        this.set({ requests: mergeById(this.state.requests, request, (row) => row.request_id) });
        return;
      }
      case "group.members.updated":
      case "group.updated":
      case "search.invalidated":
        this.set({ searchEpoch: this.state.searchEpoch + 1 });
        return;
      case "qr.state":
        this.set({ qr: event.payload as QrChallenge });
        return;
      case "app.connection":
        // 连接状态事件交给重连管理器：它负责退避定时器、状态字段与恢复补拉。
        this.connectionSink?.handleConnectionEvent(event.payload as ConnectionEventPayload);
        return;
      default:
        return;
    }
  }

  /**
   * 读取服务器地址配置（app.server.config.get）。桥未实现/失败时返回 null，
   * 绝不伪造 default 地址或把失败当成功；配置结果写进 state 供设置页/状态栏使用。
   */
  async loadServerConfig(core: CoreHandle): Promise<ServerConfigState | null> {
    let response: ActionResponse<Partial<ServerConfigState>>;
    try {
      response = await core.dispatch<Partial<ServerConfigState>>(
        newRequest(ACTIONS.serverConfigGet, {}),
      );
    } catch {
      return null;
    }
    if (!response.ok) return null;
    const data = response.data ?? {};
    const config: ServerConfigState = {
      base_url: typeof data.base_url === "string" ? data.base_url : "",
      default_base_url: typeof data.default_base_url === "string" ? data.default_base_url : "",
      source: data.source === "env" || data.source === "saved" ? data.source : "default",
      configurable: Boolean(data.configurable),
    };
    this.set({ serverConfig: config });
    return config;
  }

  /**
   * 保存服务器地址（app.server.config.set）。成功后：
   * 1. sessionBoundary("server-switch") 清掉旧服务器的会话/消息/联系人/未读/本地缓存；
   * 2. 重新 bootstrap：重拉当前身份投影与会话列表/未读，绝不沿用旧服务器缓存。
   * 失败原样返回错误响应，由调用方展示桥 message，不伪报成功。
   */
  async saveServerConfig(
    core: CoreHandle,
    baseUrl: string,
  ): Promise<ActionResponse<{ base_url?: string }>> {
    const response = await core.dispatch<{ base_url?: string }>(
      newRequest(ACTIONS.serverConfigSet, { base_url: baseUrl }),
    );
    if (!response.ok) return response;
    // 显式清水位用 scope:"current"（第六轮账号级 scope）：app.server.config.set 已在 set_server 前
    // 按“旧服务器+新服务器 × 当前账号”清过两个 key，这里是对当前 server+账号 key 的二次确认；
    // "all" 语义是跨账号全清，换服务器不该用。失败不回滚已持久化的地址（桥已 set_server），
    // 但报告 ok:false + 警告 toast，绝不静默；随后 sessionBoundary 仍强制冷订阅兜底。
    const watermarkClear = await this.clearServerWatermark(core);
    if (!watermarkClear.ok) {
      this.toast(
        `服务器地址已保存，但持久水位未显式清理（${
          watermarkClear.message ?? watermarkClear.code ?? "未知原因"
        }），已按冷订阅处理`,
        "error",
      );
    } else if (watermarkClear.watermarks + watermarkClear.events > 0) {
      const accountPart = watermarkClear.account ? `，账号 ${watermarkClear.account}` : "";
      this.toast(
        `已清理当前账号持久水位（${watermarkClear.watermarks} 条游标、${watermarkClear.events} 条事件、${watermarkClear.scopes} 个 scope${accountPart}）`,
        "info",
      );
    }
    this.sessionBoundary("server-switch", { watermarkClear });
    this.set({ serverSetupRequired: false });
    await this.bootstrap(core);
    return response;
  }

  /**
   * 调 app.connection.watermark.clear 显式清当前 server+账号的持久水位（scope:"current"），
   * 归一化成 WatermarkClearReport。account/scopes 严格按桥回执类型归一化（非 string→null、
   * 非 number→0），不编造。桥未实现（NOT_IMPLEMENTED）/传输异常都不抛：返回 ok:false
   * 由调用方如实提示并走冷订阅。
   */
  private async clearServerWatermark(core: CoreHandle): Promise<WatermarkClearReport> {
    const scope = "current" as const;
    try {
      const response = await core.dispatch<ConnectionWatermarkClearData>(
        newRequest(ACTIONS.connectionWatermarkClear, { scope }),
      );
      if (response.ok) {
        const d = response.data ?? ({} as ConnectionWatermarkClearData);
        return {
          attempted: true,
          ok: true,
          scope,
          cleared: Boolean(d.cleared),
          watermarks: typeof d.watermarks === "number" ? d.watermarks : 0,
          events: typeof d.events === "number" ? d.events : 0,
          server: typeof d.server === "string" ? d.server : null,
          account: typeof d.account === "string" ? d.account : null,
          scopes: typeof d.scopes === "number" ? d.scopes : 0,
        };
      }
      return {
        attempted: true,
        ok: false,
        scope,
        cleared: false,
        watermarks: 0,
        events: 0,
        server: null,
        account: null,
        scopes: 0,
        code: response.error.code,
        message: response.error.message,
      };
    } catch (error) {
      return {
        attempted: true,
        ok: false,
        scope,
        cleared: false,
        watermarks: 0,
        events: 0,
        server: null,
        account: null,
        scopes: 0,
        code: "INTERNAL",
        message: error instanceof Error ? error.message : String(error),
      };
    }
  }

  /**
   * 调 app.connection.watermark.clear 清“指定账号在所有 server 上”的持久水位（scope:"account"）。
   * 入参 account 必须是切换前仍可读的真实账号 id（调用方保证，绝不发空账号）。
   * 归一化与 current 路径一致：非 number→0、server 非 string→null；account 回执缺失时回退到
   * 本次明确请求的目标账号（不是编造，是我们发出的入参）。失败/异常不抛，返回 ok:false 由调用方降级。
   */
  private async clearAccountWatermark(
    core: CoreHandle,
    account: string,
  ): Promise<WatermarkClearReport> {
    const scope = "account" as const;
    try {
      const response = await core.dispatch<ConnectionWatermarkClearData>(
        newRequest(ACTIONS.connectionWatermarkClear, {
          scope,
          account,
        } satisfies ConnectionWatermarkClearParams),
      );
      if (response.ok) {
        const d = response.data ?? ({} as ConnectionWatermarkClearData);
        return {
          attempted: true,
          ok: true,
          scope,
          cleared: Boolean(d.cleared),
          watermarks: typeof d.watermarks === "number" ? d.watermarks : 0,
          events: typeof d.events === "number" ? d.events : 0,
          server: typeof d.server === "string" ? d.server : null,
          account: typeof d.account === "string" ? d.account : account,
          scopes: typeof d.scopes === "number" ? d.scopes : 0,
        };
      }
      return {
        attempted: true,
        ok: false,
        scope,
        cleared: false,
        watermarks: 0,
        events: 0,
        server: null,
        account,
        scopes: 0,
        code: response.error.code,
        message: response.error.message,
      };
    } catch (error) {
      return {
        attempted: true,
        ok: false,
        scope,
        cleared: false,
        watermarks: 0,
        events: 0,
        server: null,
        account,
        scopes: 0,
        code: "INTERNAL",
        message: error instanceof Error ? error.message : String(error),
      };
    }
  }

  /**
   * 登出/换号边界的账号级水位清理（第七轮 A2）。仅 logout/account-switch 且能拿到切换前账号时
   * 发 scope:"account"；拿不到旧账号绝不发空 account（返回 null，报告保留 watermarkClear=null）。
   * 失败不阻断登出/换号：返回 ok:false 报告 + 一次醒目 error toast（保留 code/message）；
   * 强制冷订阅已由 sessionBoundary 统一置位（forceColdSubscribe），这里不另造状态机。
   */
  private async clearAccountWatermarkForBoundary(
    core: CoreHandle | undefined,
    reason: SessionBoundaryReason,
    prevAccount: string | null,
  ): Promise<WatermarkClearReport | null> {
    if (reason !== "logout" && reason !== "account-switch") return null;
    if (!core) return null;
    if (!prevAccount) {
      console.warn(
        `[watermark] ${reason} 前取不到切换前账号，跳过 scope:"account" 清理（不发空账号）`,
      );
      return null;
    }
    const report = await this.clearAccountWatermark(core, prevAccount);
    if (!report.ok) {
      const action = reason === "logout" ? "登出" : "换号";
      this.toast(
        `${action}时账号水位未显式清理（${report.message ?? report.code ?? "未知原因"}），已按强制冷订阅处理`,
        "error",
      );
    }
    return report;
  }

  /**
   * 事件驱动的 logout/account-switch（applyEvent）没有 await 上下文：边界先同步落报告，
   * 账号级清理异步补发，落地后按 generation 守卫回写同一份 sessionBoundary.watermarkClear。
   */
  private scheduleAccountWatermarkPatch(
    core: CoreHandle | undefined,
    reason: SessionBoundaryReason,
    prevAccount: string | null,
    generation: number,
  ): void {
    if (!core) return;
    void this.clearAccountWatermarkForBoundary(core, reason, prevAccount).then((wm) => {
      if (!wm) return;
      const current = this.state.sessionBoundary;
      if (!current || current.generation !== generation) return;
      this.set({ sessionBoundary: { ...current, watermarkClear: wm } });
    });
  }

  async bootstrap(core: CoreHandle): Promise<void> {
    const generation = coreSessionSnapshot().generation;
    // 服务器地址配置先行：source=="default" 且连不上时要进首启填写引导。
    const serverConfig = await this.loadServerConfig(core);
    let capabilities: CoreCapabilities;
    let projection: ActionResponse<SessionProjection>;
    try {
      [capabilities, projection] = await Promise.all([
        core.capabilities(),
        core.dispatch<SessionProjection>(newRequest(ACTIONS.sessionProjection, {})),
      ]);
    } catch (err) {
      // An unexpected transport/host failure must land on the error screen —
      // an eternal splash (phase "loading") tells the user nothing.
      this.set({
        bootstrapped: true,
        capabilities: null,
        session: {
          phase: "error",
          error: domainError(
            "DEPENDENCY_UNAVAILABLE",
            `会话投影初始化失败：${err instanceof Error ? err.message : String(err)}`,
            "bootstrap",
          ),
        },
      });
      return;
    }
    if (coreSessionSnapshot().generation !== generation) return;
    if (!projection.ok) {
      const connectivity =
        projection.error.code === "OFFLINE" ||
        projection.error.code === "DEPENDENCY_UNAVAILABLE" ||
        projection.error.retryable === true;
      // 只有“默认地址 + 连不上”才进首启引导；桥未实现 config.get（serverConfig=null）
      // 时无法确认 source，走诚实的错误屏，不擅自弹引导。
      if (connectivity && serverConfig?.source === "default") {
        this.set({
          bootstrapped: true,
          capabilities,
          serverSetupRequired: true,
          session: { phase: "loading" },
        });
        return;
      }
      this.set({
        bootstrapped: true,
        capabilities,
        serverSetupRequired: false,
        session: { phase: "error", error: projection.error },
      });
      return;
    }
    this.set({
      capabilities,
      session: projection.data,
      bootstrapped: true,
      serverSetupRequired: false,
    });
    if (projection.data.phase === "authenticated" || projection.data.phase === "locked") {
      await this.loadWorkspace(core);
    }
  }

  async refreshSession(core: CoreHandle): Promise<void> {
    const generation = coreSessionSnapshot().generation;
    const previous = this.currentAccount();
    const projection = await core.dispatch<SessionProjection>(newRequest(ACTIONS.sessionProjection, {}));
    // 刷新期间会话已经切代：这份投影属于上一个会话，不能写进新账号。
    if (coreSessionSnapshot().generation !== generation) return;
    if (!projection.ok) return;

    const next = accountOf(projection.data);
    let boundaryReason: SessionBoundaryReason | null = null;
    if (projection.data.phase === "signed_out") {
      boundaryReason = "logout";
    } else if (projection.data.phase === "locked" && this.state.session.phase === "authenticated") {
      boundaryReason = "lock";
    } else if (previous !== null && next !== null && previous !== next) {
      // 401/407 之后刷新出一个别的账号：先把旧工作区/草稿/事件缓存清掉。
      boundaryReason = "account-switch";
    }
    if (boundaryReason) {
      // 边界先同步落地（报告 watermarkClear 初始为 null），不能 await 清水位派发——
      // H-23 要求 refreshSession 随后立即进入 loadWorkspace 挂四路工作区请求，而清水位
      // 在 DeferredCore/老桥未回执时会一直 pending，await 会把整个刷新卡死（session-race）。
      // 登出/换号的 scope:"account" 清理改走与 applyEvent 事件路径一致的异步补发：
      // 用切换前账号真实发请求、失败不阻断（helper 内 warning toast），落地后按 generation
      // 守卫回写同一份 sessionBoundary.watermarkClear；强制冷订阅由 sessionBoundary 统一置位。
      // lock 不做账号级清理。
      const boundary = this.sessionBoundary(boundaryReason);
      if (boundaryReason === "logout" || boundaryReason === "account-switch") {
        this.scheduleAccountWatermarkPatch(core, boundaryReason, previous, boundary.generation);
      }
    }
    this.set({ session: projection.data });
    if (projection.data.phase === "authenticated" || projection.data.phase === "locked") {
      await this.loadWorkspace(core);
    }
  }

  /** 当前 session 投影里的账号；未登录/锁定时为 null。 */
  private currentAccount(): string | null {
    return this.state.session.phase === "authenticated"
      ? this.state.session.account?.user_id ?? null
      : null;
  }

  /** Account whose workspace projection is currently loaded; login/logout invalidates it. */
  workspaceFor: string | null = null;

  private workspaceFailureNoted = false;

  async loadWorkspace(core: CoreHandle, accountId?: string): Promise<void> {
    const target =
      accountId ??
      (this.state.session.phase === "authenticated" ? this.state.session.account?.user_id ?? null : null);
    // 投影没有经过 session.state（例如刷新后直接恢复成另一个人）时，这里兜第二道：
    // 要加载的工作区属于另一个账号，先把上一个账号的全部缓存与核心在途请求清掉。
    if (this.workspaceFor !== null && target !== null && this.workspaceFor !== target) {
      // workspaceFor 即切换前已加载工作区的账号 id（sessionBoundary 会把它置空，先取快照）。
      const prevAccount = this.workspaceFor;
      const watermarkClear = await this.clearAccountWatermarkForBoundary(
        core,
        "account-switch",
        prevAccount,
      );
      this.sessionBoundary("account-switch", { watermarkClear });
    }
    // H-40：旧账号的本地真相可能还在清，先等它落地，再读工作区。
    if (this.accountPurge) await this.accountPurge;
    // 同服务器+账号刷新页面后，从 sessionStorage 回填游标（边界已清则读不到）。
    this.hydrateCursor(target);
    const generation = coreSessionSnapshot().generation;
    const [preferences, conversations, contacts, requests] = await Promise.all([
      core.dispatch<Preferences>(newRequest(ACTIONS.preferencesGet, {})),
      core.dispatch<Page<Conversation>>(newRequest(ACTIONS.conversationsList, { filter: "all", limit: 100 })),
      core.dispatch<{ items: Contact[] }>(newRequest(ACTIONS.relationsList, {})),
      core.dispatch<FriendRequest[]>(newRequest(ACTIONS.requestsIncoming, {})),
    ]);
    // 四路请求返回时可能早已切号/退出：旧代次的结果一律不落地。
    if (coreSessionSnapshot().generation !== generation) return;
    if (target !== null && this.currentAccount() !== target) return;
    const failed = [preferences, conversations, contacts, requests].filter((item) => !item.ok);
    // Silent data staleness is not acceptable: surface the FIRST failure once
    // per workspace load instead of pretending the projection is complete.
    if (failed.length > 0 && !this.workspaceFailureNoted) {
      this.workspaceFailureNoted = true;
      const first = failed[0]!;
      this.toast(`工作区数据加载不完整：${first.error.message}`, "error");
    }
    if (failed.length === 0) this.workspaceFailureNoted = false;
    const unreadTotal = conversations.ok
      ? conversations.data.items.reduce((sum, conv) => sum + conv.unread, 0)
      : 0;
    this.set({
      preferences: preferences.ok ? preferences.data : this.state.preferences,
      conversations: conversations.ok ? sortedConversations(conversations.data.items) : this.state.conversations,
      contacts: contacts.ok ? contacts.data.items : this.state.contacts,
      requests: requests.ok ? requests.data : this.state.requests,
      unreadTotal,
    });
    this.workspaceFor = target;
  }

  /** Central error policy: expiry re-checks the session, connectivity drives reconnect, rest surfaced. */
  async handleError(
    core: CoreHandle,
    error: DomainError,
    options: { silent?: boolean; actionId?: string } = {},
  ): Promise<void> {
    // FORBIDDEN 显式分支（不靠文案匹配）：锁定错误绝不走通用网络/参数错误 toast。
    if (error.code === "FORBIDDEN") {
      const actionId = options.actionId ?? null;
      if (this.state.session.phase === "locked") {
        // 已锁定：合并早到 pending + 本次，一次锁定提示（含解锁入口）。
        this.presentLockDenials([
          ...this.state.pendingLockDenials,
          { actionId, message: error.message, atMs: Date.now() },
        ]);
      } else {
        // 锁定投影可能晚于错误到达：先入队去重，等 locked 投影合并；
        // 15s 仍未 locked 则由 expirePendingLockDenials 按普通错误兜底一次。
        this.queueLockDenial(actionId, error.message);
      }
      return;
    }
    if (error.code === "UNAUTHENTICATED") {
      await this.refreshSession(core);
      if (!options.silent) this.toast("登录已失效，请重新登录", "error");
      return;
    }
    const connectivity =
      error.code === "OFFLINE" ||
      error.code === "DEPENDENCY_UNAVAILABLE" ||
      error.retryable === true;
    if (connectivity) {
      // 退避重连由 ConnectionManager 负责；状态条 + 专用 toast 已留痕，这里不再重复弹错。
      this.connectionSink?.handleDispatchFailure(error);
      return;
    }
    if (!options.silent) this.toast(error.message, "error");
  }
}

interface AppContextValue {
  store: AppStore;
  core: CoreHandle;
  platform: PlatformPort;
  fixture: FixtureCore | null;
  source: "tauri" | "fixture" | "wasm" | "unavailable";
  note?: string;
}

const AppContext = createContext<AppContextValue | null>(null);

/**
 * 建立 core 事件订阅（AppProvider effect 与单测共用）。
 *
 * 关键：core_subscribe 一律带 store.getLastCursor()（内存里没有才发 null），
 * 断线恢复 bump epoch 重订阅时不会再固定 null；回执经 onResume 交 store.handleResume。
 * 事件按订阅时的核心代次过滤，边界后旧会话晚到事件不写进新账号缓存。
 */
export function subscribeCoreEvents(
  core: CoreHandle,
  store: AppStore,
  generation: number,
): Unsubscribe {
  // 会话边界（尤其换服务器）后第一次订阅强制冷订阅发 null；其余情况带内存游标。
  const cursor = store.consumeColdSubscribe() ? null : store.getLastCursor();
  return core.subscribe(
    cursor,
    (event) => {
      if (coreSessionSnapshot().generation !== generation) return;
      // 传入 core：logout/account-switch 事件路径要补发 scope:"account" 水位清理。
      store.applyEvent(event, core);
    },
    {
      onResume: (result) => {
        if (coreSessionSnapshot().generation !== generation) return;
        void store.handleResume(core, result);
      },
    },
  );
}

export function AppProvider({
  core,
  platform,
  fixture,
  source,
  note,
  children,
}: {
  core: CoreHandle;
  platform: PlatformPort;
  fixture: FixtureCore | null;
  source: "tauri" | "fixture" | "wasm" | "unavailable";
  note?: string;
  children: ReactNode;
}) {
  const [store] = useState(() => new AppStore());
  const coreRef = useRef(core);
  coreRef.current = core;
  /** 已做过“恢复补拉 + notifyResume”的 connectionEpoch，避免 phase 变化重复广播。 */
  const recoveryNotifyEpoch = useRef(0);
  const session = useSyncExternalStore(store.subscribe, () => store.getSnapshot().session);
  const boundaryGeneration = useSyncExternalStore(
    store.subscribe,
    () => store.getSnapshot().sessionBoundary?.generation ?? 0,
  );
  const connectionEpoch = useSyncExternalStore(
    store.subscribe,
    () => store.getSnapshot().connectionEpoch,
  );

  useEffect(() => {
    // 组合根是"核心会话"装进公共 transport 的唯一入口：装了之后，已迁移域
    // （钱包）就只能经 CoreHandle 出去；卸载（宿主没了/测试收尾）就退回遗留出口，
    // 而遗留出口对已迁移域本身就是拒绝的（`http.ts` 的 `isCoreOnlyPath`）。
    installCoreSession(core);
    return () => uninstallCoreSession();
  }, [core]);

  // 断线重连管理器：dispatch 失败与 app.connection 事件都喂给它，退避/状态/toast 由它驱动。
  useEffect(() => {
    const manager = new ConnectionManager(core, store);
    store.attachConnectionSink(manager);
    manager.start();
    return () => {
      manager.stop();
      store.detachConnectionSink(manager);
    };
  }, [core, store]);

  // 桌面平台能力异步探测：core_capabilities.platform 派生后回写 store，
  // 供 WindowControls/状态栏/快捷键与托盘效果响应式重渲染。
  useEffect(() => {
    let alive = true;
    const refresher = platform as PlatformPort & {
      refreshCapabilities?: () => Promise<PlatformCapabilities>;
    };
    if (typeof refresher.refreshCapabilities === "function") {
      void refresher.refreshCapabilities().then((caps) => {
        if (alive) store.setPlatformCapabilities(caps);
      });
    }
    return () => {
      alive = false;
    };
  }, [platform, store]);

  // resume registry 的汇总失败 toast 接到 store（notifyResume 单条失败不静默）。
  useEffect(() => {
    __setResumeToastSink((text, tone) => store.toast(text, tone ?? "error"));
    return () => __setResumeToastSink(null);
  }, [store]);

  // 锁定态来源供平台适配器前置拦截（tauri-platform 调 lockDecision 前查 isSessionLocked）。
  useEffect(() => {
    setLockStateSource(() => store.getSnapshot().session.phase === "locked");
    return () => setLockStateSource(null);
  }, [store]);

  // 事件订阅：会话边界切换与断线恢复（connectionEpoch）都重新订阅。
  // 重订阅一律带 store 记录的 lastCursor（没有才 null），恢复时由桥按游标补发；
  // core_subscribe 回执（gap/不可用）经 onResume 交给 store 处理。
  useEffect(() => {
    const generation = coreSessionSnapshot().generation;
    return subscribeCoreEvents(core, store, generation);
  }, [core, store, boundaryGeneration, connectionEpoch]);

  // 首次挂载与会话边界（退出/切号/服务器切换）后重新 bootstrap；
  // 断线恢复不重跑 bootstrap，避免离线瞬态把界面打成错误屏。
  useEffect(() => {
    void store.bootstrap(core);
  }, [core, store, boundaryGeneration]);

  // 断线恢复后补拉工作区（会话列表/未读/联系人/申请/偏好），不沿用旧缓存；
  // 未登录态没有工作区可补，避免在登录屏发无意义请求。
  // 补拉落地后再 notifyResume，让已挂载页面按各自逻辑重拉（先 loadWorkspace 后 notify）。
  useEffect(() => {
    if (connectionEpoch === 0 || session.phase !== "authenticated") return;
    let cancelled = false;
    void (async () => {
      await store.loadWorkspace(core);
      if (cancelled) return;
      if (recoveryNotifyEpoch.current !== connectionEpoch) {
        recoveryNotifyEpoch.current = connectionEpoch;
        await store.notifyReconnectResume();
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [connectionEpoch, core, store, session.phase]);

  useEffect(() => {
    const accountId = session.phase === "authenticated" ? session.account?.user_id ?? null : null;
    if (!accountId || store.workspaceFor === accountId) return;
    void store.loadWorkspace(core, accountId);
  }, [session, core, store]);

  const value = useMemo<AppContextValue>(
    () => ({ store, core, platform, fixture, source, note }),
    [store, core, platform, fixture, source, note],
  );

  return <AppContext.Provider value={value}>{children}</AppContext.Provider>;
}

export function useApp(): AppContextValue {
  const value = useContext(AppContext);
  if (!value) throw new Error("useApp must be used inside AppProvider");
  return value;
}

export function useAppState(): AppState {
  const { store } = useApp();
  return useSyncExternalStore(store.subscribe, store.getSnapshot);
}

/**
 * 可选读取当前会话身份：组合根之外（独立渲染/测试）没有 AppProvider 时返回
 * null，不抛错。供只需要"当前是谁"的展示逻辑使用（如朋友圈的 own/评论归属）。
 */
export function useOptionalUserId(): string | null {
  const value = useContext(AppContext);
  const snapshot = useSyncExternalStore(
    value ? value.store.subscribe : () => () => undefined,
    value ? value.store.getSnapshot : () => null,
  );
  if (!snapshot || snapshot.session.phase !== "authenticated") return null;
  return snapshot.session.account?.user_id ?? null;
}

/** Dispatch helper used by every screen; errors are reported once, never swallowed. */
export function useCoreAction() {
  const { core, store } = useApp();
  return useCallback(
    async <T,>(actionId: string, params: unknown, options: { idempotencyKey?: string; silent?: boolean } = {}) => {
      const response = await core.dispatch<T>(newRequest(actionId, params, options.idempotencyKey));
      if (!response.ok) {
        await store.handleError(core, response.error, { silent: options.silent, actionId });
      }
      return response;
    },
    [core, store],
  );
}

export function useToast() {
  const { store } = useApp();
  return useCallback((text: string, tone: Toast["tone"] = "info") => store.toast(text, tone), [store]);
}

export function useDismissToast() {
  const { store } = useApp();
  return store.dismissToast.bind(store);
}

export { domainError };
