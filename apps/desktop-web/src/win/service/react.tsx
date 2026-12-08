/**
 * DesktopAppService 的 React 绑定（仅这一层依赖 React）。
 *
 * 页面取数唯一姿势：
 *   const auth = useAuth();                 // 域快照，useSyncExternalStore 订阅
 *   const svc = useDesktopAppService();     // 拿动作：svc.message.send(...)
 * 不许在页面里直接 import CoreHandle / invoke("core_dispatch")，也不许自建 store。
 *
 * 服务本身 React 无关（app-service.ts），Wave 2 E2E 可在 Node 直接驱动。
 */
import {
  createContext,
  useContext,
  useMemo,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import type {
  AuthState,
  ContactState,
  ConversationState,
  Domain,
  MessageState,
  ResumeState,
  SettingsState,
  DesktopAppService,
} from "./app-service";
import { getDesktopAppService } from "./singleton";

const DesktopAppServiceContext = createContext<DesktopAppService | null>(null);

/** 根 Provider：默认挂进程单例；测试可经 `service` 注入 fake 驱动的实例。 */
export function DesktopAppServiceProvider({
  children,
  service,
}: {
  children: ReactNode;
  service?: DesktopAppService;
}) {
  const value = useMemo(() => service ?? getDesktopAppService(), [service]);
  return (
    <DesktopAppServiceContext.Provider value={value}>
      {children}
    </DesktopAppServiceContext.Provider>
  );
}

/** 取服务实例（动作 + 域门面）；未挂 Provider 直接抛错，避免静默拿到 undefined。 */
export function useDesktopAppService(): DesktopAppService {
  const service = useContext(DesktopAppServiceContext);
  if (!service) {
    throw new Error("DesktopAppServiceProvider 未挂载：请在 win/main.tsx 根部包裹 Provider");
  }
  return service;
}

/** 通用域快照订阅：domain.snapshot 引用稳定，useSyncExternalStore 不会无限重渲染。 */
export function useDomainSnapshot<T>(domain: Domain<T>): T {
  return useSyncExternalStore(domain.subscribe, domain.snapshot);
}

export function useAuth(): AuthState {
  return useDomainSnapshot(useDesktopAppService().auth);
}

export function useConversation(): ConversationState {
  return useDomainSnapshot(useDesktopAppService().conversation);
}

export function useMessage(): MessageState {
  return useDomainSnapshot(useDesktopAppService().message);
}

export function useContact(): ContactState {
  return useDomainSnapshot(useDesktopAppService().contact);
}

export function useSettings(): SettingsState {
  return useDomainSnapshot(useDesktopAppService().settings);
}

export function useResume(): ResumeState {
  return useDomainSnapshot(useDesktopAppService().resume);
}
