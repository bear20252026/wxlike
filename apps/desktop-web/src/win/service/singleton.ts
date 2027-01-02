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
import { createSecretClient, type SecretClient } from "@service/secret";
import { createCallClient, type CallClient } from "@service/call";
import { createHistoryClient, type HistoryClient } from "@service/history";
import { createChannelClient, type ChannelClient } from "@service/channel";
import { createSecurityClient, type SecurityClient } from "@service/security";

let clientSingleton: CoreClient | null = null;
let serviceSingleton: DesktopAppService | null = null;
let bridgeSingleton: WinBridgeApi | null = null;
let commerceSingleton: CommerceClient | null = null;
let secretSingleton: SecretClient | null = null;
let callSingleton: CallClient | null = null;
let historySingleton: HistoryClient | null = null;
let channelSingleton: ChannelClient | null = null;
let securitySingleton: SecurityClient | null = null;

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

/** 懒加载 SecretClient 单例：秘密聊天状态/开关/计时/策略的唯一出口。 */
export function getSecretClient(): SecretClient {
  if (!secretSingleton) {
    secretSingleton = createSecretClient(getWinCoreClient());
  }
  return secretSingleton;
}

/** 懒加载 CallClient 单例：通话房间控制面与 LiveKit 签发的唯一出口。 */
export function getCallClient(): CallClient {
  if (!callSingleton) {
    callSingleton = createCallClient(getWinCoreClient());
  }
  return callSingleton;
}

/** 懒加载 HistoryClient 单例：会话内搜索/本地历史/保留策略的唯一出口。 */
export function getHistoryClient(): HistoryClient {
  if (!historySingleton) {
    historySingleton = createHistoryClient(getWinCoreClient());
  }
  return historySingleton;
}

/** 懒加载 ChannelClient 单例：视频号 feed/详情/互动/评论的唯一出口。 */
export function getChannelClient(): ChannelClient {
  if (!channelSingleton) {
    channelSingleton = createChannelClient(getWinCoreClient());
  }
  return channelSingleton;
}

/** 懒加载 SecurityClient 单例：会话/设备列表与撤销的唯一出口。 */
export function getSecurityClient(): SecurityClient {
  if (!securitySingleton) {
    securitySingleton = createSecurityClient(getWinCoreClient());
  }
  return securitySingleton;
}

/** 测试/热重置：清空单例，下一次 get 重新构造。 */
export function __resetDesktopAppServiceForTests(): void {
  serviceSingleton = null;
  clientSingleton = null;
  bridgeSingleton = null;
  commerceSingleton = null;
  secretSingleton = null;
  callSingleton = null;
  historySingleton = null;
  channelSingleton = null;
  securitySingleton = null;
}
