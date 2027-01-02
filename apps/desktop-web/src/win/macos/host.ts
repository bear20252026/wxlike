/**
 * macOS 宿主能力封装（M2）。
 * 全部走 platform.ts 的 invokeHost / onHostEvent：宿主不存在或命令缺失时
 * invokeHost 返回 null，调用方必须优雅降级，绝不伪造成功。
 */
import { invokeHost, onHostEvent } from "../platform";
import { callPlatformAction, winControl } from "../bridge";

export interface DragDropPayload {
  type?: "enter" | "over" | "drop" | "leave" | string;
  paths?: string[];
  position?: { x: number; y: number };
}

/** 原生打开文件对话框；宿主不可用返回 null（调用方 toast「仅在桌面端可用」）。 */
export async function hostOpenFiles(): Promise<string[] | null> {
  const res = await invokeHost<unknown>("plugin:dialog|open", {
    options: {
      multiple: true,
      filters: [{ name: "附件", extensions: ["*"] }],
    },
  });
  if (res == null) return null;
  if (Array.isArray(res)) {
    return res.filter((p): p is string => typeof p === "string");
  }
  const r = res as { paths?: unknown };
  return Array.isArray(r.paths)
    ? r.paths.filter((p): p is string => typeof p === "string")
    : [];
}

/** 原生保存文件对话框；取消或宿主不可用返回 null。 */
export async function hostSaveFile(defaultName: string): Promise<string | null> {
  const res = await invokeHost<unknown>("plugin:dialog|save", {
    options: {
      defaultPath: defaultName,
      filters: [{ name: "文件", extensions: ["*"] }],
    },
  });
  if (res == null) return null;
  if (typeof res === "string") return res;
  const r = res as { path?: unknown };
  return typeof r.path === "string" ? r.path : null;
}

/** 通知中心通知（Tauri notification 插件）；宿主不可用返回 false。 */
export async function hostNotify(title: string, body: string): Promise<boolean> {
  const res = await invokeHost<unknown>("plugin:notification|notify", { title, body });
  return res != null;
}

/** Dock badge：走 core_dispatch 的 platform.mac.set_badge；宿主不可用时静默跳过。 */
export async function hostSetBadge(count: number): Promise<void> {
  await callPlatformAction("platform.mac.set_badge", { count });
}

/** 通知点击后聚焦主窗（platform.mac.focus_window）。 */
export async function hostFocusWindow(): Promise<void> {
  await callPlatformAction("platform.mac.focus_window", {});
}

/**
 * Cmd+W 关窗不退出：走 platform.window.control 的 close，经 CloseRequested
 * 拦截为隐藏（双保险）。失败时静默降级，不伪造关闭成功。
 */
export async function hostCloseWindow(): Promise<void> {
  await winControl("close");
}

/** 拖拽附件事件（tauri://drag-drop），返回解绑函数。 */
export function onDragDrop(cb: (payload: DragDropPayload) => void): () => void {
  let un: (() => void) | undefined;
  void onHostEvent("tauri://drag-drop", (p) => cb(p as DragDropPayload)).then((u) => {
    un = u;
  });
  return () => un?.();
}

/**
 * 通知点击：兼容 notification 插件不同版本的事件名，
 * 以及 M1 可能广播的 mac:notification-click。任一触发即回调，
 * 并把宿主事件 payload 原样透传（调用方从中提取真实会话 id，禁止硬编码）。
 */
export function onNotificationClick(cb: (payload: unknown) => void): () => void {
  const names = [
    "notification://click",
    "notification://action",
    "mac:notification-click",
    "plugin:notification|click",
  ];
  const uns: (() => void)[] = [];
  names.forEach((n) => {
    void onHostEvent(n, (p) => cb(p)).then((u) => uns.push(u));
  });
  return () => uns.forEach((u) => u());
}

/** 原生菜单事件（契约 §2.4：mac:menu { id }）。 */
export function onMacMenu(cb: (id: string) => void): () => void {
  let un: (() => void) | undefined;
  void onHostEvent("mac:menu", (p) => {
    const id = (p as { id?: string } | null)?.id;
    if (id) cb(id);
  }).then((u) => {
    un = u;
  });
  return () => un?.();
}
