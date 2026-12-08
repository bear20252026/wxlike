/**
 * 二级页（收藏 / 发现 / 朋友圈 / 小程序 / 文章）共享的真实态 UI 小件。
 *
 * 约束（见 docs/win-action-matrix.md §三）：
 * - 凡桥里没有对应 action 的能力，统一用 <NotImplemented/>，文案固定「当前版本未实现」，
 *   另起一行中性技术说明（不暴露 action id / Rust 细节），禁止「敬请期待」式含糊话；
 * - 失败态必须如实展示 ServiceError.message，禁止把失败渲染成通用「操作成功」；
 * - 本文件只放视图小件，不直接 invoke，数据访问走 win/service barrel。
 */
import type { ReactNode } from "react";
import { Icon } from "../../icons";
import { EmptyState } from "../../ui";
import { ServiceError } from "../../service";

/** 统一的「当前版本未实现」占位。detail 为一行中性技术说明。 */
export function NotImplemented({
  detail,
  icon = "box",
  compact = false,
  className,
}: {
  detail?: string;
  icon?: string;
  compact?: boolean;
  className?: string;
}) {
  return (
    <div
      className={"wx-ni" + (className ? " " + className : "")}
      role="status"
      data-not-implemented="true"
      style={{
        display: "flex",
        flexDirection: "column",
        alignItems: "center",
        justifyContent: "center",
        textAlign: "center",
        gap: compact ? 6 : 10,
        padding: compact ? "18px 16px" : "48px 24px",
        color: "var(--wx-text-tertiary)",
      }}
    >
      <Icon name={icon} size={compact ? 28 : 42} strokeWidth={1.2} />
      <div style={{ fontSize: compact ? 13 : 14, fontWeight: 600, color: "var(--wx-text-secondary)" }}>
        当前版本未实现
      </div>
      <div style={{ fontSize: 12, lineHeight: "18px", maxWidth: 360 }}>
        {detail ?? "当前桌面端尚未接入该服务通道，此操作暂不可用。"}
      </div>
    </div>
  );
}

/** 加载态（真实链路 in-flight）。 */
export function SecondaryLoading({ text = "加载中…" }: { text?: string }) {
  return (
    <div className="wx-content__empty" role="status" aria-live="polite">
      <div style={{ textAlign: "center", color: "var(--wx-text-tertiary)" }}>
        <Icon name="restore" size={40} strokeWidth={1.3} />
        <div style={{ marginTop: 8, fontSize: 13 }}>{text}</div>
      </div>
    </div>
  );
}

/** 空态（真实链路成功但无数据）。 */
export function SecondaryEmpty({ text = "暂无内容" }: { text?: string }) {
  return <EmptyState icon="box" text={text} />;
}

/** 错误态：如实展示 ServiceError 信息；retryable 时给重试入口。 */
export function SecondaryError({
  error,
  onRetry,
  retryText = "重试",
}: {
  error: unknown;
  onRetry?: () => void;
  retryText?: string;
}) {
  const message =
    error instanceof ServiceError
      ? error.message || `操作失败（${error.code}）`
      : error instanceof Error
        ? error.message
        : "加载失败，请稍后重试";
  const retryable = error instanceof ServiceError ? error.retryable : false;
  return (
    <div
      role="alert"
      style={{
        margin: "16px",
        padding: "14px 16px",
        borderRadius: 8,
        border: "1px solid var(--wx-border-divider)",
        background: "var(--wx-bg-card)",
        display: "flex",
        flexDirection: "column",
        gap: 10,
        alignItems: "flex-start",
      }}
    >
      <div style={{ display: "flex", alignItems: "center", gap: 8, color: "var(--wx-danger)", fontSize: 13, fontWeight: 600 }}>
        <Icon name="info" size={16} />
        操作失败
      </div>
      <div style={{ fontSize: 12, color: "var(--wx-text-secondary)", lineHeight: "18px", wordBreak: "break-word" }}>
        {message}
      </div>
      {onRetry && retryable && (
        <button type="button" className="wx-btn wx-btn--sm" onClick={onRetry}>
          {retryText}
        </button>
      )}
      {onRetry && !retryable && (
        <button type="button" className="wx-btn wx-btn--sm" onClick={onRetry}>
          {retryText}
        </button>
      )}
    </div>
  );
}

/** 行内错误条（写操作失败回滚后展示，不吞错）。 */
export function InlineError({ error, children }: { error: unknown; children?: ReactNode }) {
  if (!error) return null;
  const message =
    error instanceof ServiceError
      ? error.message || `操作失败（${error.code}）`
      : error instanceof Error
        ? error.message
        : "操作失败，请稍后重试";
  return (
    <div
      role="alert"
      data-testid="inline-error"
      style={{
        display: "flex",
        alignItems: "center",
        gap: 8,
        padding: "8px 12px",
        margin: "8px 12px",
        borderRadius: 6,
        fontSize: 12,
        color: "var(--wx-danger)",
        background: "var(--wx-bg-card)",
        border: "1px solid var(--wx-border-divider)",
      }}
    >
      <Icon name="info" size={14} />
      <span style={{ flex: 1, minWidth: 0 }}>{message}</span>
      {children}
    </div>
  );
}
