import {
  ACTIONS,
  newRequest,
  type CoreCapabilities,
  type CoreHandle,
  type EventEnvelope,
  type Unsubscribe,
} from "../core-contract";
import {
  platformFailure,
  type PickedFile,
  type PlatformCapabilities,
  type PlatformCapability,
  type PlatformPort,
  type PlatformResult,
  type PermissionState,
} from "./port";
import { isSessionLocked, lockDecision, lockDenyReason } from "../lock-policy";

/**
 * 桌面端 PlatformPort 实现：**所有 OS 能力都经核心桥的 `core_dispatch`
 * （`platform.*` action）完成，不允许任何 raw IPC 命令**。
 *
 * 错误映射（契约 §3）：
 * - NOT_IMPLEMENTED / DEPENDENCY_UNAVAILABLE → UNSUPPORTED（带上桥返回的 message）；
 * - CANCELLED → CANCELLED；
 * - FORBIDDEN → DENIED；
 * - 其余 → FAILED。
 *
 * 能力清单来自 `core_capabilities` 的 `platform` 段；探测完成前一律
 * `supported: false` + “尚未探测核心能力”，绝不乐观默认 true。
 */

const PROBE_PENDING_REASON = "尚未探测核心能力";
/** 契约单块读取上限 8MiB（与 media.blob.get 一致的保守分块）。 */
const READ_CHUNK_BYTES = 8 * 1024 * 1024;

function base64ToBytes(base64: string): Uint8Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const step = 0x8000;
  for (let i = 0; i < bytes.length; i += step) {
    binary += String.fromCharCode(...bytes.subarray(i, i + step));
  }
  return btoa(binary);
}

function concatBytes(chunks: Uint8Array[]): Uint8Array {
  const total = chunks.reduce((sum, chunk) => sum + chunk.byteLength, 0);
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
}

interface PickedFileDto {
  name: string;
  size: number;
  type?: string;
  last_modified?: number;
  path: string;
}

interface FilePickData {
  files?: PickedFileDto[];
}

interface FileReadChunkData {
  base64?: string;
  eof?: boolean;
}

interface FileSaveData {
  path?: string;
}

interface PermissionData {
  state?: string;
}

interface AutostartData {
  enabled?: boolean;
  supported?: boolean;
}

interface ToggleMaximizeData {
  maximized?: boolean;
}

interface SecretGetData {
  value?: string | null;
  storage?: string;
}

/** 桥错误码 → 平台层结果码；失败永远带桥返回的 message，不吞错。 */
function mapDispatchError(code: string, message: string): PlatformFailure {
  switch (code) {
    case "NOT_IMPLEMENTED":
    case "DEPENDENCY_UNAVAILABLE":
      return platformFailure("UNSUPPORTED", message || "核心桥未实现该平台能力");
    case "CANCELLED":
      return platformFailure("CANCELLED", message || "操作已取消");
    case "FORBIDDEN":
      return platformFailure("DENIED", message || "系统拒绝了该操作");
    default:
      return platformFailure("FAILED", message || `平台调用失败（${code}）`);
  }
}

type PlatformFailure = ReturnType<typeof platformFailure>;

/** 统一的 platform.* dispatch 入口：包 request_id、归一化 ok/error。 */
async function dispatchPlatform<T>(
  core: CoreHandle,
  actionId: string,
  params: Record<string, unknown>,
): Promise<PlatformResult<T>> {
  // 锁定态前端策略前置：deny 直接返回 DENIED，不发 dispatch（省一次往返），
  // 也不显示成网络/参数错误；allow（窗口 4 个/托盘角标/通知权限/自启/快捷键等）照常放行。
  if (isSessionLocked() && lockDecision(actionId) === "deny") {
    const reason = lockDenyReason(actionId) ?? "该操作在锁定状态下不可用";
    return platformFailure("DENIED", `锁定状态下不可用：${reason}，请先解锁`);
  }
  try {
    const response = await core.dispatch<T>(newRequest(actionId, params));
    if (response.ok) return { ok: true, value: response.data };
    if (response.error.code === "FORBIDDEN") {
      // 前端策略判 allow 但桥回 FORBIDDEN：前后端 LockPolicy 漂移，按 DENIED + 原文案返回并 console.warn。
      console.warn(
        `[lock-policy] 前端策略允许 ${actionId}，但桥返回 FORBIDDEN（前后端 LockPolicy 漂移）：${response.error.message}`,
      );
    }
    return mapDispatchError(response.error.code, response.error.message);
  } catch (error) {
    // 适配器自身抛错（宿主缺失/序列化异常）也不能伪装成成功。
    return platformFailure(
      "FAILED",
      error instanceof Error ? error.message.slice(0, 300) : String(error).slice(0, 300),
    );
  }
}

function voidResult(result: PlatformResult<unknown>): PlatformResult<void> {
  return result.ok ? { ok: true, value: undefined } : result;
}

function isPermission(value: unknown): value is PermissionState {
  return value === "granted" || value === "denied" || value === "prompt" || value === "unsupported";
}

/** 通知权限查询/请求的结果归一化：桥不可用 → unsupported，拒绝 → denied，取消 → prompt。 */
function permissionFromResult(result: PlatformResult<PermissionData>): PermissionState {
  if (result.ok) return isPermission(result.value.state) ? result.value.state : "unsupported";
  if (result.code === "DENIED") return "denied";
  if (result.code === "CANCELLED") return "prompt";
  return "unsupported";
}

function pendingCapability(reason: string = PROBE_PENDING_REASON): PlatformCapability {
  return { supported: false, reason };
}

/** 探测完成前的诚实默认：全部未知（不允许乐观 true）。 */
function pendingCapabilities(reason: string = PROBE_PENDING_REASON): PlatformCapabilities {
  return {
    kind: "tauri",
    window_controls: pendingCapability(reason),
    tray: pendingCapability(reason),
    autostart: pendingCapability(reason),
    global_shortcuts: pendingCapability(reason),
    notifications: pendingCapability(reason),
    clipboard: pendingCapability(reason),
    screenshot: pendingCapability(reason),
    files: pendingCapability(reason),
    secrets: { supported: false, storage: "none", reason },
  };
}

function flagFromPlatform(value: boolean | undefined, label: string): PlatformCapability {
  if (value === true) return { supported: true };
  if (value === false) return { supported: false, reason: `核心能力清单报告${label}不可用` };
  return { supported: false, reason: `核心能力清单未报告${label}` };
}

/** 从 core_capabilities.platform 段派生平台能力；secrets 只认 secrets_os_backed。 */
function deriveCapabilities(raw: CoreCapabilities): PlatformCapabilities {
  const platform = raw.platform ?? {};
  const secretsBacked = platform.secrets_os_backed === true;
  return {
    kind: "tauri",
    window_controls: flagFromPlatform(platform.window_controls, "窗口控制"),
    tray: flagFromPlatform(platform.tray, "托盘"),
    autostart: flagFromPlatform(platform.autostart, "开机自启"),
    global_shortcuts: flagFromPlatform(platform.global_shortcuts, "全局快捷键"),
    notifications: flagFromPlatform(platform.notifications, "系统通知"),
    clipboard: flagFromPlatform(platform.clipboard, "剪贴板"),
    screenshot: flagFromPlatform(platform.screenshot, "截图"),
    files: flagFromPlatform(platform.file_picker, "文件选择"),
    secrets: secretsBacked
      ? { supported: true, storage: "os_keychain" }
      : {
          supported: false,
          storage: "none",
          reason: "核心未报告 OS 密钥库（secrets_os_backed=false），不使用系统钥匙串",
        },
  };
}

export interface TauriPlatformPort extends PlatformPort {
  /** 异步探测 core_capabilities.platform 并刷新同步 capabilities() 缓存。 */
  refreshCapabilities(): Promise<PlatformCapabilities>;
}

export function createTauriPlatform(core: CoreHandle): TauriPlatformPort {
  let capabilitiesCache: PlatformCapabilities = pendingCapabilities();
  let probe: Promise<PlatformCapabilities> | null = null;

  const shortcutHandlers = new Map<string, () => void>();
  let shortcutSubscription: Unsubscribe | null = null;

  function refreshCapabilities(): Promise<PlatformCapabilities> {
    if (probe) return probe;
    probe = (async () => {
      try {
        const raw = await core.capabilities();
        capabilitiesCache = deriveCapabilities(raw);
      } catch (error) {
        capabilitiesCache = pendingCapabilities(
          `核心能力探测异常：${error instanceof Error ? error.message : String(error)}`,
        );
      } finally {
        probe = null;
      }
      return capabilitiesCache;
    })();
    return probe;
  }

  // 构造即探测（不阻塞 UI）；界面在 store.platformCapabilities 落地后重渲染。
  void refreshCapabilities();

  /** 全局快捷键事件走 core_subscribe 的 platform.shortcut 事件，不再用 Tauri event listen。 */
  function ensureShortcutSubscription(): void {
    if (shortcutSubscription) return;
    try {
      shortcutSubscription = core.subscribe(null, (event: EventEnvelope) => {
        if (event.event_type !== "platform.shortcut") return;
        const accelerator = (event.payload as { accelerator?: unknown } | null)?.accelerator;
        if (typeof accelerator === "string") shortcutHandlers.get(accelerator)?.();
      });
    } catch {
      shortcutSubscription = null;
    }
  }

  async function readChunk(
    path: string,
    offset: number,
    length: number,
  ): Promise<{ bytes: Uint8Array; eof: boolean }> {
    const result = await dispatchPlatform<FileReadChunkData>(core, ACTIONS.platformFileReadChunk, {
      path,
      offset,
      length,
    });
    if (!result.ok) throw new Error(result.message);
    if (!result.value.base64) throw new Error("文件分块读取返回为空");
    return { bytes: base64ToBytes(result.value.base64), eof: Boolean(result.value.eof) };
  }

  function toDesktopFile(dto: PickedFileDto): PickedFile {
    return {
      name: dto.name,
      size: dto.size,
      type: dto.type ?? "application/octet-stream",
      lastModified: dto.last_modified ?? Date.now(),
      path: dto.path,
      bytes: async () => {
        const chunks: Uint8Array[] = [];
        let offset = 0;
        while (offset < dto.size) {
          const length = Math.min(READ_CHUNK_BYTES, dto.size - offset);
          const chunk = await readChunk(dto.path, offset, length);
          if (chunk.bytes.byteLength === 0) break;
          chunks.push(chunk.bytes);
          offset += chunk.bytes.byteLength;
          if (chunk.eof) break;
        }
        return concatBytes(chunks);
      },
      read: async (offset: number, length: number) => (await readChunk(dto.path, offset, length)).bytes,
    };
  }

  return {
    capabilities: () => capabilitiesCache,
    refreshCapabilities,

    window: {
      minimize: () =>
        dispatchPlatform(core, ACTIONS.platformWindowMinimize, {}).then(voidResult),
      toggleMaximize: async () => {
        const result = await dispatchPlatform<ToggleMaximizeData>(
          core,
          ACTIONS.platformWindowToggleMaximize,
          {},
        );
        return result.ok ? { ok: true as const, value: Boolean(result.value.maximized) } : result;
      },
      close: () => dispatchPlatform(core, ACTIONS.platformWindowClose, {}).then(voidResult),
    },

    notifications: {
      permission: async () =>
        permissionFromResult(
          await dispatchPlatform<PermissionData>(core, ACTIONS.platformNotificationPermission, {}),
        ),
      request: async () =>
        permissionFromResult(
          await dispatchPlatform<PermissionData>(core, ACTIONS.platformNotificationRequest, {}),
        ),
      show: ({ title, body, silent }) =>
        dispatchPlatform(core, ACTIONS.platformNotificationShow, {
          title,
          body,
          silent: Boolean(silent),
        }).then(voidResult),
    },

    clipboard: {
      writeText: (text) =>
        dispatchPlatform(core, ACTIONS.platformClipboardWrite, { text }).then(voidResult),
    },

    files: {
      open: async ({ accept, multiple } = {}) => {
        const result = await dispatchPlatform<FilePickData>(core, ACTIONS.platformFilePick, {
          accept: accept ?? null,
          multiple: Boolean(multiple),
        });
        if (!result.ok) return result;
        const files = result.value.files ?? [];
        if (files.length === 0) return platformFailure("CANCELLED", "未选择文件");
        return { ok: true as const, value: files.map(toDesktopFile) };
      },
      save: async ({ suggestedName, mime, bytes }) => {
        const result = await dispatchPlatform<FileSaveData>(core, ACTIONS.platformFileSave, {
          suggested_name: suggestedName,
          mime,
          base64: bytesToBase64(bytes),
        });
        if (!result.ok) return result;
        return { ok: true as const, value: { path: result.value.path, via: "dialog" as const } };
      },
    },

    screenshot: {
      // 契约 platform 域没有 screenshot action：如实报 UNSUPPORTED，绝不 raw invoke 兜底。
      capture: async () =>
        platformFailure("UNSUPPORTED", "核心契约未提供 platform.screenshot action，桌面截图不可用"),
    },

    autostart: {
      get: async () => {
        const result = await dispatchPlatform<AutostartData>(core, ACTIONS.platformAutostartGet, {});
        return result.ok ? { ok: true as const, value: Boolean(result.value.enabled) } : result;
      },
      set: async (enabled) => {
        const result = await dispatchPlatform<AutostartData>(core, ACTIONS.platformAutostartSet, {
          enabled,
        });
        return result.ok ? { ok: true as const, value: Boolean(result.value.enabled) } : result;
      },
    },

    shortcuts: {
      register: async (accelerator, handler) => {
        const result = await dispatchPlatform(core, ACTIONS.platformShortcutRegister, { accelerator });
        if (result.ok) {
          shortcutHandlers.set(accelerator, handler);
          ensureShortcutSubscription();
        }
        return voidResult(result);
      },
      unregister: async (accelerator) => {
        const result = await dispatchPlatform(core, ACTIONS.platformShortcutUnregister, { accelerator });
        if (result.ok) shortcutHandlers.delete(accelerator);
        return voidResult(result);
      },
    },

    tray: {
      setBadge: (count) =>
        dispatchPlatform(core, ACTIONS.platformTrayBadge, { count }).then(voidResult),
    },

    secrets: {
      get: async (key) => {
        const result = await dispatchPlatform<SecretGetData>(core, ACTIONS.platformSecretGet, { key });
        return result.ok ? { ok: true as const, value: result.value.value ?? null } : result;
      },
      set: (key, value) =>
        dispatchPlatform(core, ACTIONS.platformSecretSet, { key, value }).then(voidResult),
      delete: (key) =>
        dispatchPlatform(core, ACTIONS.platformSecretDelete, { key }).then(voidResult),
    },
  };
}
