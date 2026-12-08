/**
 * macOS 平台层轻提示（独立于 React ToastProvider，供全局事件委托/宿主降级使用）。
 * 仅在 isMac 下创建 DOM；样式见 macos.css 的 .wx-mac-toast。
 */
import { isMac } from "../platform";

let timer: number | undefined;
let el: HTMLDivElement | null = null;

export function showMacToast(text: string): void {
  if (!isMac || typeof document === "undefined") return;
  if (!el) {
    el = document.createElement("div");
    el.className = "wx-mac-toast";
    el.setAttribute("role", "status");
    el.setAttribute("aria-live", "polite");
    document.body.appendChild(el);
  }
  el.textContent = text;
  requestAnimationFrame(() => el?.classList.add("is-show"));
  if (timer) window.clearTimeout(timer);
  timer = window.setTimeout(() => {
    el?.classList.remove("is-show");
  }, 1800);
}
