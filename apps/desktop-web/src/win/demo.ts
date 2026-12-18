/**
 * 演示态开关（Wave 1 专用，唯一实现）。
 *
 * ## 为什么需要它
 *
 * Wave 1 把 `win/pages/**` 的主数据源从 `data.ts` fixture 换成 `DesktopAppService`。
 * 但 35 张 Windows 视觉基线是对着 fixture 渲染出来的，且 CI/截图台没有真服务端，
 * 换源之后所有列表都会变空态 —— 视觉回归会全红，而那是**正确行为**，不是缺陷。
 *
 * 所以把"演示数据"收进一个**显式开关**，而不是散落在页面里：
 *
 * - 默认（Tauri 宿主 / 真服务端 E2E）：`isDemoMode() === false`，页面只读 service，
 *   空态就画空态，失败就抛 `ServiceError`。
 * - 截图台 / 设计走查：URL 带 `?demo=1`（或宿主注入 `window.__WXLIKE_DEMO='1'`、
 *   或 localStorage `win.demo='1'`）→ `isDemoMode() === true`，页面允许把 fixture
 *   当作**预览占位**渲染，并在 `<html data-wx-demo="1">` 上打标，便于截图时识别。
 *
 * ## 铁律
 *
 * 1. 演示态**不是**数据源回退：任何写操作走不出去时不许"假装成功"，仍要抛错。
 * 2. 演示态下页面渲染的是 `data.ts` 的只读常量，**禁止**写回、禁止把它当缓存。
 * 3. 生产构建默认关闭；`?demo=1` 需要显式传入，不会误开。
 */

const STORAGE_KEY = "win.demo";

function fromQuery(): boolean {
  if (typeof window === "undefined") return false;
  try {
    const v = new URLSearchParams(window.location.search).get("demo");
    if (v === "1" || v === "true") return true;
    if (v === "0" || v === "false") return false;
  } catch {
    /* URL 解析失败按未开处理 */
  }
  return false;
}

function fromInjection(): boolean {
  if (typeof window === "undefined") return false;
  const injected = (window as unknown as { __WXLIKE_DEMO?: unknown }).__WXLIKE_DEMO;
  return injected === "1" || injected === 1 || injected === true;
}

function fromStorage(): boolean {
  if (typeof window === "undefined") return false;
  try {
    return window.localStorage.getItem(STORAGE_KEY) === "1";
  } catch {
    return false;
  }
}

let cached: boolean | null = null;

/** 当前是否处于演示态。首次调用后缓存，避免每帧重算。 */
export function isDemoMode(): boolean {
  // 生产构建（vite build 下 import.meta.env.DEV === false）强制关闭演示态：
  // URL 参数 / localStorage / 宿主注入都不得在生产激活，否则可绕过应用锁屏
  // （issue #637 P1-5）。仅 DEV 与测试构建（vitest 下 DEV=true）允许显式开启；
  // 测试 setter 也只在 DEV 下生效，生产包即使被注入也会在此被压回 false。
  if (import.meta.env.DEV !== true) {
    if (cached !== false) cached = false;
    if (typeof document !== "undefined") delete document.documentElement.dataset.wxDemo;
    return false;
  }
  if (cached === null) {
    cached = fromInjection() || fromQuery() || fromStorage();
    if (cached && typeof document !== "undefined") {
      document.documentElement.dataset.wxDemo = "1";
    }
  }
  return cached;
}

/** 测试用：重置缓存并显式指定演示态。 */
export function __setDemoModeForTest(value: boolean | null): void {
  cached = value;
  if (typeof document !== "undefined") {
    if (value) document.documentElement.dataset.wxDemo = "1";
    else delete document.documentElement.dataset.wxDemo;
  }
}
