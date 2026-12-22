/**
 * win 桌面壳的进程级单例入口（生产 / 浏览器）。
 *
 * 测试不要用这里：vitest 直接 `createAppService({ client: createCoreClient({ core: fake }) })`
 * 注入替身，避免单例跨用例串味。`__resetDesktopAppServiceForTests` 仅供测试重置模块状态。
 *
 * 页面唯一装配出口：
 * - `getDesktopAppService()`：五域领域服务（auth/conversation/message/contact/settings）；
 * - `getWinBridgeApi()`：群/平台/存储/app/文件等桥能力（WinBridgeApi）；
 * - `getCommerceClient()`：钱包/账单/红包/转账等商务域客户端。
 * 页面禁止再直接 `getWinCoreClient()` / `createWinBridgeApi()` / import `service/singleton`。
 */
import { createCoreClient, type CoreClient } from "./core-client";
import { createAppService, type DesktopAppService } from "./app-service";
import { createWinBridgeApi, type WinBridgeApi } from "./win-bridge";
import { createCommerceClient, type CommerceClient } from "@service/commerce";

let clientSingleton: CoreClient | null = null;
let serviceSingleton: DesktopAppService | null = null;
let bridgeSingleton: WinBridgeApi | null = null;
let commerceSingleton: CommerceClient | null = null;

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

/** 懒加载 WinBridgeApi 单例：页面取群/平台/存储/app/文件能力的统一出口。 */
export function getWinBridgeApi(): WinBridgeApi {
  if (!bridgeSingleton) {
    bridgeSingleton = createWinBridgeApi(getWinCoreClient());
  }
  return bridgeSingleton;
}

/** 懒加载 CommerceClient 单例：钱包/账单/红包/转账页面的统一出口。 */
export function getCommerceClient(): CommerceClient {
  if (!commerceSingleton) {
    commerceSingleton = createCommerceClient(getWinCoreClient());
  }
  return commerceSingleton;
}

/** 测试/热重置：清空单例，下一次 get 重新构造。 */
export function __resetDesktopAppServiceForTests(): void {
  serviceSingleton = null;
  clientSingleton = null;
  bridgeSingleton = null;
  commerceSingleton = null;
}
