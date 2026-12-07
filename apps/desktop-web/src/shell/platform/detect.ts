import { createTauriPlatform } from "./tauri-platform";
import type { PlatformPort } from "./port";
import { createWebPlatform } from "./web-platform";
import { tauriBridge } from "./port";
import type { CoreHandle } from "../core-contract";

/**
 * 选择平台端口。Tauri 宿主存在且核心句柄已就绪时，平台能力全部经
 * `core_dispatch`（platform.*）走桥；其余环境退回浏览器实现。
 * 核心句柄未就绪（首启加载中）时不伪造桌面能力。
 */
export function detectPlatform(core?: CoreHandle): PlatformPort {
  const bridge = tauriBridge();
  if (bridge?.core?.invoke && core) return createTauriPlatform(core);
  return createWebPlatform();
}
