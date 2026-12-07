import { ACTIONS, newRequest, type CoreHandle, type DomainError } from "./core-contract";
import type { ConnectionEventPayload, ConnectionState } from "./store";

/**
 * 断线重连管理器（shell 层，不碰 React）。
 *
 * 触发面：
 * 1. `store.handleError` 在 core dispatch 收到 OFFLINE / DEPENDENCY_UNAVAILABLE /
 *    retryable 错误时调 `handleDispatchFailure`；
 * 2. 主事件订阅收到 `app.connection` 事件时调 `handleConnectionEvent`。
 *
 * 行为：指数退避（500ms 起、2 倍、上限 30s、±20% 抖动），期间 store.connection
 * 真实反映 connecting/offline；恢复（事件或 reconnect 响应报告 online）后
 * 由 store  bump connectionEpoch，AppProvider 重新 core_subscribe 并补拉工作区。
 * 成功/失败都写 store 状态并由 store 发 toast，不允许“什么都没发生但显示正常”。
 */

const BASE_DELAY_MS = 500;
const MAX_DELAY_MS = 30_000;

/** store 暴露给管理器的最小写接口（避免运行时循环依赖）。 */
export interface ConnectionStore {
  updateConnection(patch: Partial<ConnectionState>): void;
  noteConnectionRecovered(baseUrl?: string | null): void;
  noteConnectionOffline(message: string, attempts: number): void;
}

export class ConnectionManager {
  private timer: ReturnType<typeof setTimeout> | null = null;
  private attempts = 0;
  private wasDown = false;
  private started = false;

  constructor(
    private readonly core: CoreHandle,
    private readonly store: ConnectionStore,
  ) {}

  start(): void {
    if (this.started) return;
    this.started = true;
    // 启动时先问一次真实状态；桥未实现（NOT_IMPLEMENTED）时保持 unknown，不伪造在线。
    void this.refreshStatus();
  }

  stop(): void {
    this.started = false;
    this.clearTimer();
  }

  /** dispatch 失败入口：只对可重试的连接类错误退避。 */
  handleDispatchFailure(error: DomainError): void {
    if (!this.isConnectivityError(error)) return;
    this.wasDown = true;
    this.store.noteConnectionOffline(error.message, this.attempts + 1);
    this.scheduleReconnect(error.message);
  }

  /** app.connection 事件入口（payload 形状以契约为准，字段全部防御性读取）。 */
  handleConnectionEvent(payload: ConnectionEventPayload): void {
    const phase = normalizePhase(payload.state);
    const baseUrl = typeof payload.base_url === "string" ? payload.base_url : undefined;
    const attempts = typeof payload.attempts === "number" ? payload.attempts : this.attempts;
    const lastError = typeof payload.last_error === "string" ? payload.last_error : null;
    const lastEventAtMs =
      typeof payload.last_event_at_ms === "number" ? payload.last_event_at_ms : Date.now();

    this.store.updateConnection({ baseUrl: baseUrl ?? null, attempts, lastError, lastEventAtMs });

    if (phase === "online") {
      this.clearTimer();
      this.attempts = 0;
      if (this.wasDown) {
        this.wasDown = false;
        this.store.noteConnectionRecovered(baseUrl ?? null);
      } else {
        this.store.updateConnection({ phase: "online" });
      }
      return;
    }
    if (phase === "connecting") {
      this.store.updateConnection({ phase: "connecting" });
      this.scheduleReconnect("连接中");
      return;
    }
    // offline / unknown：进入退避。
    this.wasDown = true;
    this.store.noteConnectionOffline(lastError ?? "连接已断开", attempts);
    this.scheduleReconnect(lastError ?? "app.connection 报告离线");
  }

  private isConnectivityError(error: DomainError): boolean {
    return (
      error.code === "OFFLINE" ||
      error.code === "DEPENDENCY_UNAVAILABLE" ||
      error.retryable === true
    );
  }

  private scheduleReconnect(reason: string): void {
    if (this.timer) return; // 已有退避定时器：不重置节奏、不叠加定时器。
    this.attempts += 1;
    const exponent = Math.min(this.attempts - 1, 6);
    const delay = Math.min(MAX_DELAY_MS, BASE_DELAY_MS * 2 ** exponent);
    const jitter = delay * 0.2 * (Math.random() * 2 - 1);
    const wait = Math.max(200, Math.round(delay + jitter));
    this.store.updateConnection({ phase: "connecting", attempts: this.attempts, lastError: reason });
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.attemptReconnect();
    }, wait);
  }

  private async attemptReconnect(): Promise<void> {
    if (!this.started) return;
    this.store.updateConnection({ phase: "connecting", attempts: this.attempts });
    const response = await this.core.dispatch<{ state?: string; base_url?: string }>(
      newRequest(ACTIONS.connectionReconnect, {}),
    );
    if (!this.started) return;
    if (response.ok) {
      const phase = normalizePhase(response.data.state);
      if (phase === "online") {
        this.clearTimer();
        this.attempts = 0;
        if (this.wasDown) {
          this.wasDown = false;
          this.store.noteConnectionRecovered(response.data.base_url ?? null);
        } else {
          this.store.updateConnection({ phase: "online" });
        }
      } else {
        // 桥接受了重连但尚未报告在线：继续退避，等待 app.connection 事件。
        this.scheduleReconnect("重连已发起，等待连接状态事件");
      }
      return;
    }
    this.scheduleReconnect(response.error.message);
  }

  private async refreshStatus(): Promise<void> {
    const response = await this.core.dispatch<{
      state?: string;
      base_url?: string;
      attempts?: number;
      last_error?: string;
    }>(newRequest(ACTIONS.connectionStatus, {}));
    if (!this.started || !response.ok) return; // NOT_IMPLEMENTED/失败：保持 unknown。
    this.handleConnectionEvent(response.data);
  }

  private clearTimer(): void {
    if (this.timer) {
      clearTimeout(this.timer);
      this.timer = null;
    }
  }
}

function normalizePhase(state: unknown): ConnectionState["phase"] {
  switch (typeof state === "string" ? state.toLowerCase() : "") {
    case "online":
    case "connected":
    case "reconnected":
    case "up":
      return "online";
    case "connecting":
    case "reconnecting":
      return "connecting";
    case "offline":
    case "disconnected":
    case "down":
      return "offline";
    default:
      return "unknown";
  }
}
