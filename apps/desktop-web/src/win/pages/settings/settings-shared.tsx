/**
 * 设置页真实态/演示态共用的小部件：迷你下拉、快捷键键帽、平台键位转换、
 * 错误信息归一化，以及「当前版本未实现」的显式禁用控件。
 *
 * 注意：本文件只放纯展示/工具件；数据读写一律走 win/service barrel。
 */
import { useEffect, type ReactNode } from "react";
import { Icon } from "../../icons";
import { useToast } from "../../ui";
import { ServiceError } from "../../service";
import { isMac, modKey, modKeyAlt, MENU_LABELS } from "../../platform";
import { useTheme, THEME_PERSIST_ERROR_EVENT, type ThemeMode } from "../../theme";
import { isDemoMode } from "../../demo";

/* ---------------- 外观三态 pill（演示/真实共用） ---------------- */
export function AppearanceControl() {
  const { mode, setMode } = useTheme();
  const toast = useToast();

  // 真实态主题写失败：ThemeProvider 已回滚 DOM 主题与本地值，这里提示。
  useEffect(() => {
    const onError = (e: Event) => {
      const message = (e as CustomEvent<{ message?: string }>).detail?.message;
      toast(`主题保存失败，已回滚：${message ?? "未知错误"}`);
    };
    window.addEventListener(THEME_PERSIST_ERROR_EVENT, onError);
    return () => window.removeEventListener(THEME_PERSIST_ERROR_EVENT, onError);
  }, [toast]);

  const opts: { id: ThemeMode; label: string; icon: string }[] = [
    { id: "system", label: "跟随系统", icon: "monitor" },
    { id: "light", label: "浅色", icon: "sun" },
    { id: "dark", label: "深色", icon: "moon" },
  ];
  return (
    <div className="wx-theme-seg" role="group" aria-label="外观主题">
      {opts.map((o) => (
        <button
          key={o.id}
          type="button"
          className={"wx-theme-seg__item" + (mode === o.id ? " is-on" : "")}
          aria-pressed={mode === o.id}
          onClick={() => {
            setMode(o.id);
            if (isDemoMode()) {
              toast("演示态不可保存：主题仅在演示预览中临时生效");
            }
          }}
        >
          <Icon name={o.icon} size={13} />
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** 把任意抛出值归一为可展示的错误文案（ServiceError 优先取 message/code）。 */
export function errMessage(e: unknown): string {
  if (e instanceof ServiceError) return e.message || e.code;
  if (e instanceof Error) return e.message;
  return String(e);
}

/* ---------------- 迷你下拉（绿色箭头块） ---------------- */
export function MiniSelect({
  value,
  options,
  onChange,
  width = 150,
  ariaLabel,
  disabled,
}: {
  value: string;
  options: { value: string; label: string }[];
  onChange?: (v: string) => void;
  width?: number;
  ariaLabel?: string;
  disabled?: boolean;
}) {
  return (
    <span className="wx-miniselect" style={{ width }}>
      <select
        value={value}
        aria-label={ariaLabel}
        disabled={disabled}
        onChange={(e) => onChange?.(e.target.value)}
      >
        {options.map((o) => (
          <option key={o.value} value={o.value}>
            {o.label}
          </option>
        ))}
      </select>
      <span className="wx-miniselect__chev">
        <Icon name="chevronDown" size={12} strokeWidth={2.2} />
      </span>
    </span>
  );
}

/* ---------------- 快捷键键帽 ---------------- */
export function KeyCap({
  children,
  accent = false,
  clearable = false,
  onClear,
  readOnly = false,
  title,
  onClick,
}: {
  children: ReactNode;
  accent?: boolean;
  clearable?: boolean;
  onClear?: () => void;
  readOnly?: boolean;
  title?: string;
  onClick?: () => void;
}) {
  return (
    <span
      className={
        "wx-keycap" +
        (readOnly ? " wx-keycap--readonly" : "") +
        (onClick ? " wx-keycap--clickable" : "")
      }
      title={title}
      onClick={onClick}
      role={onClick ? "button" : undefined}
      tabIndex={onClick ? 0 : undefined}
      onKeyDown={
        onClick
          ? (e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                onClick();
              }
            }
          : undefined
      }
    >
      <kbd>{children}</kbd>
      {clearable && (
        <button type="button" className="wx-keycap__x" aria-label="清除快捷键" onClick={onClear}>
          <Icon name="close" size={11} strokeWidth={2.2} />
        </button>
      )}
      {accent && (
        <span className="wx-keycap__chev">
          <Icon name="chevronDown" size={12} strokeWidth={2.4} />
        </span>
      )}
    </span>
  );
}

/** Windows 键位串 → macOS 展示符号（仅 isMac 时调用；键位排布/行高不变，只换文本）。 */
export function macCombo(win: string): string {
  return win
    .replace(/Ctrl\+Win\+Shift/g, `${modKey}⌃⇧`)
    .replace(/Ctrl\+Win/g, `${modKey}⌃`)
    .replace(/Ctrl\+Alt\+W/g, `${modKey}${modKeyAlt}W`)
    .replace(/Ctrl\+L/g, `${modKey}L`)
    .replace(/Alt\+A/g, `${modKeyAlt}A`)
    .replace(/Ctrl/g, modKey)
    .replace(/Alt/g, modKeyAlt)
    .replace(/Win/g, "⌃")
    .replace(/Shift/g, "⇧")
    .replace(/Enter/g, MENU_LABELS.send);
}

/**
 * 「当前版本未实现」按钮：视觉禁用（aria-disabled + 置灰 class），
 * 但点击仍给出明确说明 toast —— 不静默无反应，也绝不返回假成功。
 */
export function UnavailableButton({ label, reason }: { label: string; reason: string }) {
  const toast = useToast();
  return (
    <button
      type="button"
      className="wx-btn wx-btn--sm wx-btn--unavailable"
      aria-disabled="true"
      title={`当前版本未实现：${reason}`}
      onClick={() => toast(`当前版本未实现：${reason}`)}
    >
      {label}
    </button>
  );
}

/** 未实现项的一行说明（与禁用控件配套渲染）。 */
export function UnavailableNote({ reason }: { reason: string }) {
  return <span className="wx-unavailable__note">当前版本未实现 · {reason}</span>;
}

/** 真实态快捷键展示：Windows 键位串在 macOS 下转符号。 */
export function displayCombo(win: string): string {
  return isMac ? macCombo(win) : win;
}
