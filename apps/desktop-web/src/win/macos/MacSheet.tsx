/**
 * macOS 窗口顶部 sheet 容器（M2）。
 * 仅在 isMac 分支使用；Windows/Web 继续走 ui.tsx 的居中 Modal。
 * 视觉数值冻结在 macos.css（宽 min(720px,100%-32px)、贴顶、0 0 12px 12px 圆角、
 * 0 24px 60px rgba(0,0,0,.28) 阴影、180ms translateY(-16px)+opacity 滑入）。
 * 键盘：Esc / Cmd+. 取消；Return 触发 defaultAction（设置=完成/保存，登录确认=确认）。
 * 内容布局与尺寸由调用方既有类名决定，本组件只换外层容器与动效。
 */
import { useEffect, useRef, type CSSProperties, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { IconButton } from "../ui";
import { isMac } from "../platform";
import "./macos.css";

export interface MacSheetProps {
  open: boolean;
  onClose?: () => void;
  title?: ReactNode;
  children: ReactNode;
  width?: number | string;
  height?: number | string;
  className?: string;
  closeLabel?: string;
  /** Return 触发的默认动作（设置=保存/完成，登录确认=确认，二维码=继续）。 */
  defaultAction?: () => void;
  ariaLabel?: string;
}

function toSize(v: number | string | undefined, axis: "w" | "h"): string | undefined {
  if (v == null) return undefined;
  if (typeof v === "number") {
    return axis === "w" ? `min(${v}px, 100% - 32px)` : `min(${v}px, calc(100vh - 24px))`;
  }
  return v;
}

export function MacSheet({
  open,
  onClose,
  title,
  children,
  width,
  height,
  className,
  closeLabel = "关闭",
  defaultAction,
  ariaLabel,
}: MacSheetProps) {
  const sheetRef = useRef<HTMLDivElement | null>(null);
  const previousFocus = useRef<HTMLElement | null>(null);

  // 打开时聚焦默认按钮/关闭按钮；关闭后还原焦点。
  useEffect(() => {
    if (!open || !isMac) return;
    previousFocus.current = document.activeElement as HTMLElement | null;
    const t = window.setTimeout(() => {
      const root = sheetRef.current;
      if (!root) return;
      const def = root.querySelector<HTMLElement>("[data-mac-default]");
      const first =
        def ||
        root.querySelector<HTMLElement>(".wx-btn--primary:not([disabled])") ||
        root.querySelector<HTMLElement>("button:not([disabled])");
      first?.focus();
    }, 30);
    return () => {
      window.clearTimeout(t);
      previousFocus.current?.focus?.();
    };
  }, [open]);

  // Esc / Cmd+. 取消；Return 默认动作；Tab 在 sheet 内循环。
  useEffect(() => {
    if (!open || !isMac) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" || ((e.metaKey || e.ctrlKey) && e.key === ".")) {
        e.preventDefault();
        e.stopPropagation();
        onClose?.();
        return;
      }
      if (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
        const target = e.target as HTMLElement | null;
        // 输入控件内的 Enter 保留原生行为（如多行输入）；其余情况 Return 触发默认动作。
        if (target?.closest("input, textarea, select, [contenteditable='true']")) return;
        if (defaultAction) {
          e.preventDefault();
          defaultAction();
        }
        return;
      }
      if (e.key === "Tab" && sheetRef.current) {
        const focusables = Array.from(
          sheetRef.current.querySelectorAll<HTMLElement>(
            "button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex='-1'])",
          ),
        ).filter((el) => el.offsetParent !== null);
        if (!focusables.length) return;
        const first = focusables[0];
        const last = focusables[focusables.length - 1];
        const active = document.activeElement as HTMLElement | null;
        if (e.shiftKey && (active === first || !sheetRef.current.contains(active))) {
          e.preventDefault();
          last.focus();
        } else if (!e.shiftKey && active === last) {
          e.preventDefault();
          first.focus();
        }
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [open, onClose, defaultAction]);

  if (!open || !isMac) return null;

  const style: CSSProperties = {
    width: toSize(width, "w") ?? "min(720px, 100% - 32px)",
    ...(height != null ? { height: toSize(height, "h") } : {}),
  };

  return createPortal(
    <>
      <div
        className="wx-mac-sheet__backdrop"
        onMouseDown={(e) => {
          if (e.target === e.currentTarget) onClose?.();
        }}
      />
      <div
        ref={sheetRef}
        className={"wx-mac-sheet" + (className ? ` ${className}` : "")}
        role="dialog"
        aria-modal="true"
        aria-label={ariaLabel ?? (typeof title === "string" ? title : "对话框")}
        style={style}
      >
        {title != null && (
          <div className="wx-modal__title">
            <span style={{ flex: 1 }}>{title}</span>
            <IconButton icon="close" label={closeLabel} size={16} onClick={() => onClose?.()} />
          </div>
        )}
        {children}
      </div>
    </>,
    document.body,
  );
}
