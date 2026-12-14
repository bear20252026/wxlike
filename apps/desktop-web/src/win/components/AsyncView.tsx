/**
 * AsyncView —— win 桌面端统一异步视图（P3-S2 Task4）。
 *
 * 覆盖 8 个互斥状态：
 *   loading / empty / ready / offline / unauthorized /
 *   unsupported-unavailable / error(retryable) / error(fatal)
 *
 * 错误码只消费既有 `ServiceError`（其 code 与 contracts ErrorCode 对齐，由 Task1 统一契约），
 * 本组件**不另立错误码**；`AsyncViewState` 只是 UI 视图状态联合，不是错误模型。
 *
 * 设计原则：
 * - 真实错误码 + 可读文案同时上屏（`data-error-code` 供 E2E/测试断言），不吞错、不造假成功；
 * - unsupported 态明确「当前版本不可用」，不给可点的假成功按钮；
 * - offline / error-retryable 才给重试；fatal 不伪装成可重试；
 * - ready 时渲染 children，其余状态渲染对应占位面板。
 */
import type { CSSProperties, ReactNode } from "react";
import { Icon } from "../icons";
import { ServiceError } from "../service";

export type AsyncViewState =
  | "loading"
  | "empty"
  | "ready"
  | "offline"
  | "unauthorized"
  | "unsupported"
  | "error-retryable"
  | "error-fatal";

export interface AsyncViewProps {
  /** 显式指定状态；缺省时由 loading/error/isEmpty/unsupported 推导。 */
  state?: AsyncViewState;
  loading?: boolean;
  /** 任意抛出值；ServiceError / Error / string 均可。 */
  error?: unknown;
  /** 成功但无数据（ready 下的空集合）。 */
  isEmpty?: boolean;
  /** 显式能力不可用：true 用默认文案，string 作为中性技术说明。 */
  unsupported?: boolean | string;
  onRetry?: () => void;
  onReauth?: () => void;
  loadingText?: string;
  emptyText?: string;
  emptyIcon?: string;
  unsupportedTitle?: string;
  unsupportedDetail?: string;
  errorTitle?: string;
  retryText?: string;
  reauthText?: string;
  children?: ReactNode;
  className?: string;
  testId?: string;
}

/** 把 ServiceError / 任意异常映射到 8 态中的错误类状态（不新增错误码）。 */
export function classifyAsyncError(error: unknown): AsyncViewState {
  if (error instanceof ServiceError) {
    switch (error.code) {
      case "UNAUTHENTICATED":
      case "FORBIDDEN":
        return "unauthorized";
      case "NOT_IMPLEMENTED":
        return "unsupported";
      case "OFFLINE":
        return "offline";
      default:
        return error.retryable ? "error-retryable" : "error-fatal";
    }
  }
  // 非 ServiceError（渲染异常、原生 Error 等）按致命错误呈现，不假装可重试。
  return "error-fatal";
}

function resolveState(props: AsyncViewProps): AsyncViewState {
  if (props.state) return props.state;
  if (props.unsupported) return "unsupported";
  if (props.loading) return "loading";
  if (props.error) return classifyAsyncError(props.error);
  if (props.isEmpty) return "empty";
  return "ready";
}

function extractError(error: unknown): { code?: string; message: string; rawCode?: string } {
  if (error instanceof ServiceError) {
    return {
      code: error.code,
      message: error.message || `操作失败（${error.code}）`,
      rawCode: error.rawCode,
    };
  }
  if (error instanceof Error) return { message: error.message };
  if (typeof error === "string" && error) return { message: error };
  return { message: "加载失败，请稍后重试" };
}

const panelStyle: CSSProperties = {
  display: "flex",
  flexDirection: "column",
  alignItems: "center",
  justifyContent: "center",
  textAlign: "center",
  gap: 10,
  padding: "40px 24px",
  color: "var(--wx-text-tertiary)",
};

function Panel({
  state,
  testId,
  children,
}: {
  state: AsyncViewState;
  testId?: string;
  children: ReactNode;
}) {
  return (
    <div
      className={"wx-async-view" + (testId ? ` ${testId}` : "")}
      data-async-state={state}
      data-testid={testId}
      role={state === "loading" ? "status" : "alert"}
      aria-live={state === "loading" ? "polite" : "assertive"}
      style={panelStyle}
    >
      {children}
    </div>
  );
}

function RetryButton({ onClick, text }: { onClick?: () => void; text: string }) {
  if (!onClick) return null;
  return (
    <button type="button" className="wx-btn wx-btn--sm" onClick={onClick}>
      {text}
    </button>
  );
}

export function AsyncView(props: AsyncViewProps) {
  const state = resolveState(props);
  const retryText = props.retryText ?? "重试";
  const reauthText = props.reauthText ?? "重新登录";

  if (state === "ready") {
    return <>{props.children}</>;
  }

  if (state === "loading") {
    return (
      <Panel state={state} testId={props.testId}>
        <Icon name="restore" size={38} strokeWidth={1.3} />
        <div style={{ fontSize: 13 }}>{props.loadingText ?? "加载中…"}</div>
      </Panel>
    );
  }

  if (state === "empty") {
    return (
      <Panel state={state} testId={props.testId}>
        <Icon name={props.emptyIcon ?? "box"} size={40} strokeWidth={1.2} />
        <div style={{ fontSize: 13, color: "var(--wx-text-secondary)" }}>
          {props.emptyText ?? "暂无内容"}
        </div>
      </Panel>
    );
  }

  if (state === "unsupported") {
    const detail =
      typeof props.unsupported === "string" && props.unsupported
        ? props.unsupported
        : props.unsupportedDetail ??
          (props.error instanceof ServiceError
            ? props.error.message
            : "当前桌面端尚未接入该服务通道，此操作暂不可用。");
    return (
      <Panel state={state} testId={props.testId}>
        <Icon name="box" size={40} strokeWidth={1.2} />
        <div style={{ fontSize: 14, fontWeight: 600, color: "var(--wx-text-secondary)" }}>
          {props.unsupportedTitle ?? "当前版本暂不支持"}
        </div>
        <div style={{ fontSize: 12, lineHeight: "18px", maxWidth: 380 }}>{detail}</div>
      </Panel>
    );
  }

  if (state === "unauthorized") {
    const e = extractError(props.error);
    return (
      <Panel state={state} testId={props.testId}>
        <Icon name="info" size={38} strokeWidth={1.3} />
        <div style={{ fontSize: 14, fontWeight: 600, color: "var(--wx-text-secondary)" }}>
          需要登录或无访问权限
        </div>
        <div style={{ fontSize: 12, lineHeight: "18px", maxWidth: 380 }}>
          {e.message}
          {e.code ? <code data-error-code={e.code}>（{e.code}）</code> : null}
        </div>
        <RetryButton onClick={props.onReauth} text={reauthText} />
      </Panel>
    );
  }

  // offline / error-retryable / error-fatal 共用错误面板，差异在标题、错误码与重试策略。
  const e = extractError(props.error);
  const isOffline = state === "offline";
  const isRetryable = state === "error-retryable" || isOffline;
  const title =
    props.errorTitle ??
    (isOffline ? "网络连接不可用" : isRetryable ? "加载失败，可重试" : "加载失败");
  return (
    <Panel state={state} testId={props.testId}>
      <Icon name="info" size={38} strokeWidth={1.3} />
      <div style={{ fontSize: 14, fontWeight: 600, color: "var(--wx-danger)" }}>{title}</div>
      <div
        style={{ fontSize: 12, lineHeight: "18px", maxWidth: 420, wordBreak: "break-word", color: "var(--wx-text-secondary)" }}
      >
        {e.message}
        {e.code ? (
          <>
            {" "}
            <code data-error-code={e.code} style={{ fontSize: 11 }}>
              {e.code}
            </code>
          </>
        ) : null}
      </div>
      {isRetryable ? <RetryButton onClick={props.onRetry} text={retryText} /> : null}
      {!isRetryable && props.onRetry ? <RetryButton onClick={props.onRetry} text={retryText} /> : null}
    </Panel>
  );
}

export default AsyncView;
