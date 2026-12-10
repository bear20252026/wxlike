/**
 * 登录态窗口尺寸架构（r43/win）。
 *
 * 两档：未认证（登录页 / 锁屏）紧凑 440×620；已认证主窗 1180×760。
 * 启动时主窗 `visible:false`，等 auth restore 判定后**先 resize/restore 再 show**，
 * 杜绝"先闪一个大窗再缩"；登录成功 / 锁屏 / 登出走状态迁移，跨档先 resize 再 show。
 *
 * 本模块不依赖 Tauri / React / DOM：档位选择与调用顺序是纯函数 + 可注入 host 的
 * 异步编排，vitest 可直接驱动；Tauri 适配在 main.tsx 经 bridge 注入。
 * Rust 侧对应 `ui/src-tauri/src/win_size.rs`（常量与策略保持一致）。
 */

export const COMPACT_WINDOW = { width: 440, height: 620 } as const;
export const MAIN_WINDOW = { width: 1180, height: 760 } as const;

export type WindowTier = "compact" | "main";

/**
 * auth 相位 → 窗口档位。
 * - authenticated 且未锁定 → main；
 * - locked / signed_out / waiting / confirm / error → compact；
 * - loading（restore 未判定）→ null：窗口保持隐藏，不做任何尺寸动作。
 */
export function tierForAuthPhase(phase: string, locked: boolean): WindowTier | null {
  // 锁屏优先：locked 布尔为真时即使 phase 仍为 authenticated 也缩回紧凑档。
  if (locked) return "compact";
  if (phase === "authenticated") return "main";
  if (phase === "locked") return "compact";
  if (
    phase === "signed_out" ||
    phase === "waiting" ||
    phase === "confirm" ||
    phase === "error"
  ) {
    return "compact";
  }
  return null;
}

export function sizeForTier(tier: WindowTier): { width: number; height: number } {
  return tier === "main" ? MAIN_WINDOW : COMPACT_WINDOW;
}

/** Rust `win_control` resize / restore 回包（只声明前端用到的字段）。 */
export interface WindowResizeOutcome {
  ok: boolean;
  rejected?: boolean;
  reason?: string;
  changed?: boolean;
  logical?: { width: number; height: number };
  physical?: { width: number; height: number };
  scale_factor?: number;
  pinned?: boolean;
  maximized?: boolean;
  fullscreen?: boolean;
  restored_from?: string | null;
}

/** 宿主窗口操作面；生产由 bridge 适配，测试用 fake 记录调用顺序。 */
export interface WindowHost {
  resize(width: number, height: number): Promise<WindowResizeOutcome>;
  show(): Promise<unknown>;
  /** 已登录冷启动恢复：Rust 尊重上次主窗尺寸（无存档 / 紧凑存档回落 1180×760）。 */
  restoreStartup(): Promise<WindowResizeOutcome>;
}

export interface SyncOptions {
  /** 冷启动首次判定：restore/resize 后 show；之后的状态迁移窗口已可见，只 resize。 */
  startup: boolean;
  /** 上一次已应用档位；同档不重复发 IPC。 */
  lastTier: WindowTier | null;
  /** 演示态 / 悬浮窗等无 auth restore 场景的强制档位。 */
  forceTier?: WindowTier;
}

export interface SyncResult {
  tier: WindowTier | null;
  /** 实际发出的动作序列（测试据此断言"先 resize 再 show"）。 */
  calls: string[];
}

/**
 * 按 auth 状态把窗口同步到目标档位。
 *
 * 启动（startup=true）：main 走 `restoreStartup`（Rust 恢复上次主窗尺寸），
 * compact 走 `resize`；两者都在 `show` 之前完成。
 * 迁移（startup=false）：与 lastTier 相同则跳过；跨档先 `resize` 再 `show`
 * （show 幂等，保证登录成功后窗口一定可见；resize 被 pin 拒绝时也不抛错，
 * 由 Rust 回包 reason 记录，前端不伪造成功）。
 */
export async function syncWindowToAuth(
  phase: string,
  locked: boolean,
  host: WindowHost,
  opts: SyncOptions,
): Promise<SyncResult> {
  const tier = opts.forceTier ?? tierForAuthPhase(phase, locked);
  if (!tier) return { tier: null, calls: [] };

  if (opts.startup) {
    if (tier === "main") {
      await host.restoreStartup();
      await host.show();
      return { tier, calls: ["restoreStartup", "show"] };
    }
    const size = sizeForTier(tier);
    await host.resize(size.width, size.height);
    await host.show();
    return { tier, calls: ["resize", "show"] };
  }

  if (opts.lastTier === tier) return { tier, calls: [] };

  const size = sizeForTier(tier);
  await host.resize(size.width, size.height);
  await host.show();
  return { tier, calls: ["resize", "show"] };
}
