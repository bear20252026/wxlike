/**
 * 通话信令事件总线：core 事件 `call.signal`（服务端 1v1 状态机变更经 MqHub
 * 瞬态直投）转发给打开中的通话面板，替代 4s 轮询 `/api/call/session/{id}`。
 */
export interface CallSignalEvent {
  convId: string;
  sender: string;
  kind: string;
  call: unknown;
}

type Listener = (event: CallSignalEvent) => void;

const listeners = new Set<Listener>();

export function subscribeCallSignal(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function emitCallSignal(event: CallSignalEvent): void {
  for (const listener of [...listeners]) {
    try {
      listener(event);
    } catch (err) {
      console.warn("[call-events] listener failed:", err);
    }
  }
}
