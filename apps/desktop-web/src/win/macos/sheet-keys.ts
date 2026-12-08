/**
 * 未迁移到 MacSheet 的既有 Modal（如发现页设置 12）的 sheet 键盘控制（仅 macOS）。
 * MacSheet 组件自带 Esc/Cmd+. / Return 处理；本模块只兜底 CSS 换容器的 .wx-overlay 弹窗。
 *  - Esc / Cmd+.：关闭最上层 sheet（点击其关闭按钮，复用既有 onClose 逻辑）；
 *  - Return：触发 [data-mac-default] 或主按钮；设置类无主按钮时不擅自关闭。
 */
import { isMac } from "../platform";

function topmostCssModal(): HTMLElement | null {
  const modals = Array.from(
    document.querySelectorAll<HTMLElement>(".wx-overlay .wx-modal:not(.wx-c2-preview-modal)"),
  );
  for (let i = modals.length - 1; i >= 0; i--) {
    const m = modals[i];
    if (m.isConnected && m.getBoundingClientRect().height > 0) return m;
  }
  return null;
}

function closeModal(modal: HTMLElement): void {
  const close =
    modal.querySelector<HTMLButtonElement>(".wx-modal__title button") ||
    modal.querySelector<HTMLButtonElement>(".wx-setclose") ||
    modal.querySelector<HTMLButtonElement>(".wx-c2-modal-close");
  close?.click();
}

export function installSheetKeys(): void {
  if (!isMac || typeof window === "undefined") return;

  window.addEventListener("keydown", (e: KeyboardEvent) => {
    const modal = topmostCssModal();
    if (!modal) return;

    if (e.key === "Escape" || ((e.metaKey || e.ctrlKey) && e.key === ".")) {
      e.preventDefault();
      closeModal(modal);
      return;
    }

    if (e.key === "Enter" && !e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey) {
      const target = e.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable='true']")) return;
      const def = modal.querySelector<HTMLElement>("[data-mac-default]");
      const primary = modal.querySelector<HTMLButtonElement>(".wx-btn--primary:not([disabled])");
      if (def) {
        e.preventDefault();
        def.click();
      } else if (primary) {
        e.preventDefault();
        primary.click();
      }
    }
  });
}
