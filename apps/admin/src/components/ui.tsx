import type { ButtonHTMLAttributes, InputHTMLAttributes, ReactNode, SelectHTMLAttributes, TextareaHTMLAttributes } from "react";
import { ApiError } from "../api/client";

// 轻量组件库：不引入第三方 UI 框架，避免版本/构建风险；样式集中在 styles.css。

export function Card({ title, extra, children, className = "" }: {
  title?: ReactNode;
  extra?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={`card ${className}`}>
      {title !== undefined && (
        <header className="card-head">
          <h2>{title}</h2>
          {extra}
        </header>
      )}
      <div className="card-body">{children}</div>
    </section>
  );
}

type BtnVariant = "primary" | "danger" | "ghost" | "success";

export function Button({ variant = "ghost", className = "", busy = false, disabled, children, ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: BtnVariant;
  busy?: boolean;
}) {
  return (
    <button className={`btn btn-${variant} ${className}`} disabled={disabled || busy} {...rest}>
      {busy ? "处理中…" : children}
    </button>
  );
}

export function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label className="field">
      <span className="field-label">{label}</span>
      {children}
      {hint && <span className="field-hint">{hint}</span>}
    </label>
  );
}

export function TextInput(props: InputHTMLAttributes<HTMLInputElement>) {
  return <input className="input" {...props} />;
}

export function TextArea(props: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return <textarea className="input textarea" {...props} />;
}

export function Select(props: SelectHTMLAttributes<HTMLSelectElement>) {
  return <select className="input" {...props} />;
}

export function Badge({ tone = "muted", children }: { tone?: "ok" | "warn" | "bad" | "muted" | "info"; children: ReactNode }) {
  return <span className={`badge badge-${tone}`}>{children}</span>;
}

export function Spinner({ label = "加载中…" }: { label?: string }) {
  return <div className="spinner" role="status">{label}</div>;
}

export function ErrorBox({ error, onRetry }: { error: unknown; onRetry?: () => void }) {
  const message = error instanceof ApiError ? error.message : error instanceof Error ? error.message : String(error);
  const status = error instanceof ApiError ? error.status : 0;
  return (
    <div className="error-box" role="alert">
      <div className="error-title">请求失败{status > 0 ? `（HTTP ${status}）` : ""}</div>
      <div className="error-message">{message}</div>
      {onRetry && <Button onClick={onRetry}>重试</Button>}
    </div>
  );
}

export function Notice({ tone = "info", children }: { tone?: "info" | "warn" | "bad" | "ok"; children: ReactNode }) {
  return <div className={`notice notice-${tone}`}>{children}</div>;
}

export interface Column<T> {
  key: string;
  title: ReactNode;
  render?: (row: T) => ReactNode;
  className?: string;
}

export function DataTable<T>({
  columns,
  rows,
  emptyText = "暂无数据（真实空结果，非假数据）",
  rowKey,
}: {
  columns: Array<Column<T>>;
  rows: T[];
  emptyText?: string;
  rowKey?: (row: T, index: number) => string;
}) {
  if (rows.length === 0) return <div className="empty">{emptyText}</div>;
  return (
    <div className="table-wrap">
      <table className="data-table">
        <thead>
          <tr>
            {columns.map((c) => (
              <th key={c.key} className={c.className}>{c.title}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, i) => (
            <tr key={rowKey ? rowKey(row, i) : String(i)}>
              {columns.map((c) => (
                <td key={c.key} className={c.className}>
                  {c.render
                    ? c.render(row)
                    : String((row as Record<string, unknown>)[c.key] ?? "")}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function Pagination({ total, limit, offset, onPage, onPageSizeChange, pageSizeOptions }: {
  total: number;
  limit: number;
  offset: number;
  onPage: (offset: number) => void;
  /** 可选：提供后渲染每页条数选择器；不传则保持固定 page size 的旧行为。 */
  onPageSizeChange?: (size: number) => void;
  pageSizeOptions?: number[];
}) {
  const page = Math.floor(offset / limit) + 1;
  const pages = Math.max(1, Math.ceil(total / limit));
  return (
    <div className="pagination">
      <span>共 {total} 条 · 第 {page}/{pages} 页 · 每页 {limit} 条</span>
      {onPageSizeChange && pageSizeOptions && pageSizeOptions.length > 0 && (
        <Select
          value={String(limit)}
          onChange={(e) => onPageSizeChange(Number(e.target.value))}
          aria-label="每页条数"
        >
          {pageSizeOptions.map((n) => <option key={n} value={n}>{n} 条/页</option>)}
        </Select>
      )}
      <Button disabled={offset <= 0} onClick={() => onPage(Math.max(0, offset - limit))}>上一页</Button>
      <Button disabled={offset + limit >= total} onClick={() => onPage(offset + limit)}>下一页</Button>
    </div>
  );
}

export function JsonView({ value, maxHeight = 320 }: { value: unknown; maxHeight?: number }) {
  return (
    <pre className="json-view" style={{ maxHeight }}>
      {JSON.stringify(value, null, 2)}
    </pre>
  );
}

export function fmtTime(ms: unknown): string {
  const n = typeof ms === "number" ? ms : Number(ms);
  if (!Number.isFinite(n) || n <= 0) return "—";
  return new Date(n).toLocaleString("zh-CN", { hour12: false });
}

export function fmtCents(cents: unknown): string {
  const n = typeof cents === "number" ? cents : Number(cents);
  if (!Number.isFinite(n)) return "—";
  return `¥${(n / 100).toFixed(2)}`;
}
