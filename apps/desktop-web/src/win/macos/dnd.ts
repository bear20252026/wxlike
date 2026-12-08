/**
 * 拖拽附件条目 store（模块级外部 store，Composer 用 useSyncExternalStore 订阅）。
 * 只保存条目元信息（名称/路径），不改变输入区既有尺寸，仅在输入区上方追加条目。
 */
export interface MacAttachment {
  id: string;
  name: string;
  path?: string;
}

let items: MacAttachment[] = [];
const listeners = new Set<() => void>();

function emit(): void {
  listeners.forEach((l) => l());
}

export function getAttachments(): MacAttachment[] {
  return items;
}

export function subscribeAttachments(cb: () => void): () => void {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}

export function addAttachments(paths: string[]): void {
  if (!paths.length) return;
  const next: MacAttachment[] = paths.map((p) => ({
    id: `att-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
    name: p.split(/[\\/]/).pop() || p,
    path: p,
  }));
  items = [...items, ...next];
  emit();
}

export function removeAttachment(id: string): void {
  items = items.filter((a) => a.id !== id);
  emit();
}

export function clearAttachments(): void {
  if (!items.length) return;
  items = [];
  emit();
}
