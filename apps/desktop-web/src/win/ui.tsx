import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Icon } from "./icons";

/* ---------------- avatar (neutral placeholder, exact geometry) ---------------- */
export function Avatar({
  name,
  size = 40,
  radius,
  round,
  badge,
  onClick,
}: {
  name: string;
  size?: number;
  radius?: number;
  round?: boolean;
  badge?: string | number;
  onClick?: () => void;
}) {
  const initial = name.trim().slice(0, 1);
  const cls = `wx-avatar wx-avatar--${[32, 36, 40, 48, 56].includes(size) ? size : 40}`;
  return (
    <span
      className={cls + (round ? " wx-avatar--round" : "")}
      style={{
        width: size,
        height: size,
        borderRadius: round ? "50%" : radius ?? "var(--wx-radius-sm)",
        position: "relative",
        cursor: onClick ? "default" : undefined,
      }}
      onClick={onClick}
      title={name}
    >
      <span style={{ fontSize: Math.max(11, Math.round(size / 3)), opacity: 0.6 }}>{initial}</span>
      {badge != null && (
        <span className="wx-badge" style={{ position: "absolute", top: -4, right: -4 }}>
          {badge}
        </span>
      )}
    </span>
  );
}

export function Badge({ value, dot }: { value?: string | number; dot?: boolean }) {
  if (dot) return <span className="wx-badge wx-badge--dot" />;
  return <span className="wx-badge">{value}</span>;
}

/* ---------------- buttons ---------------- */
export function IconButton({
  icon,
  label,
  onClick,
  active,
  disabled,
  size = 20,
  lg,
  title,
}: {
  icon: string;
  label: string;
  onClick?: () => void;
  active?: boolean;
  disabled?: boolean;
  size?: number;
  lg?: boolean;
  title?: string;
}) {
  return (
    <button
      type="button"
      className={"wx-iconbtn" + (lg ? " wx-iconbtn--lg" : "")}
      aria-label={label}
      aria-pressed={active}
      disabled={disabled}
      onClick={onClick}
      title={title ?? label}
    >
      <Icon name={icon} size={size} />
    </button>
  );
}

export function Btn({
  children,
  variant = "default",
  size,
  onClick,
  disabled,
  style,
}: {
  children: ReactNode;
  variant?: "default" | "primary" | "ghost" | "danger";
  size?: "sm";
  onClick?: () => void;
  disabled?: boolean;
  style?: React.CSSProperties;
}) {
  const v = variant === "default" ? "" : ` wx-btn--${variant}`;
  return (
    <button
      type="button"
      className={`wx-btn${v}${size === "sm" ? " wx-btn--sm" : ""}`}
      onClick={onClick}
      disabled={disabled}
      aria-disabled={disabled}
      style={style}
    >
      {children}
    </button>
  );
}

export function Switch({ checked, onChange, label, disabled }: { checked: boolean; onChange?: (v: boolean) => void; label: string; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      className="wx-switch"
      disabled={disabled}
      onClick={() => onChange?.(!checked)}
    />
  );
}

export function Search({ placeholder = "搜索", value, onChange, width }: { placeholder?: string; value?: string; onChange?: (v: string) => void; width?: number }) {
  const [inner, setInner] = useState(value ?? "");
  return (
    <div className="wx-search" style={width ? { width, flex: "0 0 auto" } : undefined}>
      <Icon name="search" size={14} />
      <input
        value={value ?? inner}
        placeholder={placeholder}
        onChange={(e) => {
          setInner(e.target.value);
          onChange?.(e.target.value);
        }}
      />
    </div>
  );
}

/* ---------------- rows & settings ---------------- */
export function Row({
  avatar,
  name,
  sub,
  time,
  selected,
  brand,
  badge,
  right,
  onClick,
  mutedIcon,
}: {
  avatar?: ReactNode;
  name: ReactNode;
  sub?: ReactNode;
  time?: ReactNode;
  selected?: boolean;
  brand?: boolean;
  badge?: string | number;
  right?: ReactNode;
  onClick?: () => void;
  mutedIcon?: string;
}) {
  return (
    <div
      className={"wx-row" + (brand ? " wx-row--brand" : "")}
      aria-selected={selected}
      onClick={onClick}
      role="button"
      tabIndex={0}
    >
      {avatar}
      <div className="wx-row__main">
        <div className="wx-row__top">
          <span className="wx-row__name">{name}</span>
          {mutedIcon && <Icon name={mutedIcon} size={13} />}
          {time && <span className="wx-row__time">{time}</span>}
        </div>
        {sub != null && <div className="wx-row__sub">{sub}</div>}
      </div>
      {badge != null && <span className="wx-badge">{badge}</span>}
      {right}
    </div>
  );
}

export function SectionTitle({ children }: { children: ReactNode }) {
  return <div className="wx-section-title">{children}</div>;
}

export function SettingRow({
  name,
  desc,
  control,
  onClick,
}: {
  name: ReactNode;
  desc?: ReactNode;
  control?: ReactNode;
  onClick?: () => void;
}) {
  return (
    <div className="wx-setting" onClick={onClick}>
      <div className="wx-setting__label">
        <div className="wx-setting__name">{name}</div>
        {desc && <div className="wx-setting__desc">{desc}</div>}
      </div>
      {control}
    </div>
  );
}

export function Pill({ text, icon = "checkCircle", onClick }: { text: string; icon?: string; onClick?: () => void }) {
  return (
    <button type="button" className="wx-pill" onClick={onClick}>
      {text}
      <span className="wx-pill__ico">
        <Icon name={icon} size={14} strokeWidth={2} />
      </span>
    </button>
  );
}

export function Divider({ inset = 0 }: { inset?: number }) {
  return <div className="wx-divider" style={{ marginLeft: inset }} />;
}

/* ---------------- modal / menu ---------------- */
export function Modal({
  open,
  onClose,
  title,
  children,
  footer,
  width = 420,
  height,
  className,
  closeIcon = true,
}: {
  open: boolean;
  onClose?: () => void;
  title?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  width?: number | string;
  height?: number | string;
  className?: string;
  closeIcon?: boolean;
}) {
  if (!open) return null;
  return (
    <div className="wx-overlay" onMouseDown={(e) => e.target === e.currentTarget && onClose?.()}>
      <div className={"wx-modal " + (className ?? "")} style={{ width, height }}>
        {title != null && (
          <div className="wx-modal__title">
            <span style={{ flex: 1 }}>{title}</span>
            {closeIcon && <IconButton icon="close" label="关闭" size={16} onClick={onClose} />}
          </div>
        )}
        <div className="wx-modal__body">{children}</div>
        {footer && <div className="wx-modal__footer">{footer}</div>}
      </div>
    </div>
  );
}

export function Menu({ open, items, onClose, x, y }: { open: boolean; items: { label: string; icon?: string; danger?: boolean; onClick?: () => void }[]; onClose: () => void; x?: number; y?: number }) {
  if (!open) return null;
  return (
    <>
      <div style={{ position: "fixed", inset: 0, zIndex: 65 }} onMouseDown={onClose} />
      <div className="wx-menu" style={{ left: x, top: y }}>
        {items.map((it, i) => (
          <div key={i} className="wx-menu__item" style={it.danger ? { color: "var(--wx-danger)" } : undefined} onClick={() => { it.onClick?.(); onClose(); }}>
            {it.icon && <Icon name={it.icon} size={15} />}
            {it.label}
          </div>
        ))}
      </div>
    </>
  );
}

export function EmptyState({ icon = "chat", text }: { icon?: string; text: string }) {
  return (
    <div className="wx-content__empty">
      <div style={{ textAlign: "center", color: "var(--wx-text-tertiary)" }}>
        <Icon name={icon} size={48} strokeWidth={1.2} />
        <div style={{ marginTop: 8, fontSize: 13 }}>{text}</div>
      </div>
    </div>
  );
}

export function Kbd({ children }: { children: ReactNode }) {
  return (
    <span
      style={{
        display: "inline-flex",
        minWidth: 22,
        height: 20,
        padding: "0 5px",
        alignItems: "center",
        justifyContent: "center",
        borderRadius: 4,
        border: "1px solid var(--wx-border-strong)",
        background: "var(--wx-bg-input-plain)",
        fontSize: 11,
        color: "var(--wx-text-secondary)",
      }}
    >
      {children}
    </span>
  );
}

/* ---------------- toast ---------------- */
type ToastCtx = (text: string) => void;
const ToastContext = createContext<ToastCtx>(() => {});
export const useToast = () => useContext(ToastContext);

export function ToastProvider({ children }: { children: ReactNode }) {
  const [msg, setMsg] = useState<string | null>(null);
  const timer = useRef<number | null>(null);
  const push = useCallback((text: string) => {
    setMsg(text);
    if (timer.current) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setMsg(null), 1800);
  }, []);
  const value = useMemo(() => push, [push]);
  useEffect(() => () => { if (timer.current) window.clearTimeout(timer.current); }, []);
  return (
    <ToastContext.Provider value={value}>
      {children}
      {msg && (
        <div
          style={{
            position: "fixed",
            left: "50%",
            bottom: 40,
            transform: "translateX(-50%)",
            background: "var(--wx-bg-toast)",
            color: "#fff",
            fontSize: 13,
            padding: "8px 14px",
            borderRadius: 6,
            zIndex: 200,
            pointerEvents: "none",
            boxShadow: "var(--wx-shadow-modal)",
          }}
        >
          {msg}
        </div>
      )}
    </ToastContext.Provider>
  );
}
