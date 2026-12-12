/**
 * 两指左右滑返回（仅 macOS）。
 * 监听 wheel 的 deltaX（触控板双指横向滑动），累积超过阈值后返回列表：
 *   - compact/mini 档：路由回到基路径，shell 由「内容」切回「列表」；
 *   - wide 档：基路径无选中 id，内容区清空选中。
 * 纵向滚动（|deltaY| 主导）不参与累积，避免影响正常滚动；
 * 滚动容器的 overscroll-behavior: contain 由 macos.css 保证不回弹穿透。
 */
import { isMac } from "../platform";
import { go } from "../router";

const THRESHOLD = 72;
const RESET_MS = 180;

/** 仅在内容态（#/chats/c1、#/contacts/p1、#/favorites/link 等）返回基路径。 */
function contentBaseRoute(): string | null {
  const raw = window.location.hash.replace(/^#/, "") || "/chats";
  const path = raw.split("?")[0];
  const seg = path.split("/").filter(Boolean);
  if (seg[0] === "chats" && seg[1]) return "/chats";
  if (seg[0] === "contacts" && seg[1]) return "/contacts";
  if (seg[0] === "favorites" && seg[1] && seg[1] !== "all") return "/favorites";
  return null;
}

export function installSwipeBack(): void {
  if (!isMac || typeof window === "undefined") return;

  let accX = 0;
  let resetTimer: number | undefined;

  const onWheel = (e: WheelEvent): void => {
    // 捏合缩放（ctrlKey）不视为滑动返回。
    if (e.ctrlKey) {
      accX = 0;
      return;
    }
    const dx = e.deltaX;
    const dy = e.deltaY;
    // 纵向主导：不累积，保证纵向滚动不受影响。
    if (Math.abs(dx) <= Math.abs(dy)) {
      accX = 0;
      return;
    }
    // 横向滚动条/缩略图条等内部横滑区域不触发返回。
    // 注意：紧凑档左侧 .wx-rail 导航栏【不得】加入此排除列表——本监听挂在 window 上，
    // Rail 是普通 flex 子项、不拦截 wheel 冒泡；若把 .wx-rail 加进来会导致在导航栏上
    // 双指横滑无法返回（P0 回归防护，见 rail-compact.test.tsx）。
    const target = e.target as HTMLElement | null;
    if (typeof target?.closest === "function" && target.closest(".wx-c2-preview-strip, .wx-mac-menu, .wx-mac-attach-bar")) {
      return;
    }
    const base = contentBaseRoute();
    if (!base) {
      accX = 0;
      return;
    }
    // 双指右滑（deltaX > 0，内容跟随手指向右）= 返回。
    if (dx > 0) {
      accX += dx;
    } else {
      accX = 0;
    }
    if (accX >= THRESHOLD) {
      accX = 0;
      go(base);
    }
    if (resetTimer) window.clearTimeout(resetTimer);
    resetTimer = window.setTimeout(() => {
      accX = 0;
    }, RESET_MS);
  };

  window.addEventListener("wheel", onWheel, { passive: true });
}
