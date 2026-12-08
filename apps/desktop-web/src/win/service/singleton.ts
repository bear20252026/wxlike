/**
 * win 桌面壳的进程级单例入口（生产 / 浏览器）。
 *
 * 测试不要用这里：vitest 直接 `createAppService({ client: createCoreClient({ core: fake }) })`
 * 注入替身，避免单例跨用例串味。`__resetDesktopAppServiceForTests` 仅供测试重置模块状态。
 */
import { createCoreClient, type CoreClient } from "./core-client";
import { createAppService, type DesktopAppService } from "./app-service";

let clientSingleton: CoreClient | null = null;
let serviceSingleton: DesktopAppService | null = null;

/** 懒加载 typed CoreClient：首次 call/subscribe 时经 shell selectCore 选适配器。 */
export function getWinCoreClient(): CoreClient {
  if (!clientSingleton) {
    clientSingleton = createCoreClient();
  }
  return clientSingleton;
}

/** 懒加载 DesktopAppService 单例（React Provider 与 deprecated bridge 共用）。 */
export function getDesktopAppService(): DesktopAppService {
  if (!serviceSingleton) {
    serviceSingleton = createAppService({ client: getWinCoreClient() });
  }
  return serviceSingleton;
}

/** 测试/热重置：清空单例，下一次 get 重新构造。 */
export function __resetDesktopAppServiceForTests(): void {
  serviceSingleton = null;
  clientSingleton = null;
}
