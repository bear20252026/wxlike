/**
 * WinBridgeApi —— 群 / 桌面平台 / 存储 / app 信息 / 本地文件的桥能力集合。
 *
 * 从旧 app-service.ts 巨石拆出。方法名与 Rust `core_bridge` action 一一对应；
 * 任何"接不了"的能力（群二维码、应用内更新）桥会抛 NOT_IMPLEMENTED，调用方负责展示原因，
 * 绝不本地伪造成功。写操作带确定性幂等键（stableIdempotencyKey），重试复用同一 key。
 *
 * 页面统一经 singleton 的 `getWinBridgeApi()` 取得本对象，禁止在 win/pages 里
 * 直接 `createWinBridgeApi(getWinCoreClient())` 或直连 CoreClient。
 */
import { ACTIONS } from "../../shell/core-contract";
import type { CoreClient } from "./core-client";
import { stableIdempotencyKey } from "./errors";
import {
  closeFile,
  openFile,
  readFileChunk,
  readFileChunked,
  type ReadFileChunkedOptions,
  type WinFileChunk,
  type WinOpenFileResult,
} from "@service/file-chunk";

export interface WinGroupMember {
  user_id: string;
  name: string;
  role: string;
  /** 我在本群的备注（服务端 MemberRow.my_remark）。 */
  my_remark: string;
  joined_at_ms: string;
}

export interface WinGroupAnnouncement {
  group_id: string;
  exists: boolean;
  text: string | null;
  media_id: string | null;
  updated_at_ms: string | null;
}

export interface WinGroupSettings {
  group_id: string;
  name: string;
  owner_uid: string;
  my_role: string;
  visibility: string;
  dissolved: boolean;
  announcement: WinGroupAnnouncement | null;
  all_muted: boolean | null;
  /** 服务端无 GET approval 读接口，恒为 null，join_approval_readable=false。 */
  join_approval: boolean | null;
  join_approval_readable: boolean;
  writable: Record<string, boolean>;
}

export interface WinStorageStatus {
  data_dir?: string;
  cache_dir?: string;
  db_path?: string;
  cache_bytes: number;
  media_bytes: number;
  message_bytes: number;
  total_bytes: number;
  writable: boolean;
  storage: string;
}

export interface WinStorageLocation {
  path?: string;
  exists: boolean;
  writable: boolean;
  cache_dir?: string;
  db_path?: string;
  message_bytes: number;
}

export interface WinAppInfo {
  name: string;
  version: string;
  platform: string;
  arch: string;
  build_profile: string;
  commit: string;
  built_at: string;
}

export interface WinUpdateCheck {
  current: string;
  latest: string;
  available: boolean;
  download_url: string;
}

export interface WinAutostartStatus {
  enabled: boolean;
  supported: boolean;
  mechanism?: string;
  artifact?: string;
}

export class WinBridgeApi {
  constructor(private readonly client: CoreClient) {}

  /** 页面级域助手（media/discover/search/favorites/moments/translate）统一走此方法，不直连传输层。 */
  callAction<T>(
    action: Parameters<CoreClient["call"]>[0],
    params?: Record<string, unknown>,
    opts?: { idempotencyKey?: string },
  ): Promise<T> {
    return this.client.call<T>(action, params ?? {}, opts);
  }

  private call<T>(
    action: Parameters<CoreClient["call"]>[0],
    params?: Record<string, unknown>,
    idemSeed?: string,
  ): Promise<T> {
    return this.client.call<T>(
      action,
      params ?? {},
      idemSeed ? { idempotencyKey: stableIdempotencyKey(action, idemSeed) } : undefined,
    );
  }

  // ---- 群能力 ----

  groupMembers(groupId: string): Promise<{
    group_id: string;
    name: string;
    owner_uid: string;
    visibility: string;
    my_role: string;
    members: WinGroupMember[];
  }> {
    return this.call(ACTIONS.groupMembers, { group_id: groupId });
  }

  /** 拉人入群（POST /api/groups/{id}/members）。 */
  groupMemberAdd(groupId: string, userIds: string[]): Promise<{ group_id: string; added: number }> {
    return this.call(
      ACTIONS.groupMemberAdd,
      { group_id: groupId, user_ids: userIds },
      `member-add:${groupId}:${userIds.join(",")}`,
    );
  }

  /** 移除群成员（DELETE /api/groups/{id}/members/{uid}，与 group.kick 同路由）。 */
  groupMemberRemove(groupId: string, userId: string): Promise<{ group_id: string; removed: string }> {
    return this.call(
      ACTIONS.groupMemberRemove,
      { group_id: groupId, user_id: userId },
      `member-remove:${groupId}:${userId}`,
    );
  }

  groupAnnouncementGet(groupId: string): Promise<WinGroupAnnouncement> {
    return this.call(ACTIONS.groupAnnouncementGet, { group_id: groupId });
  }

  groupAnnouncementSet(
    groupId: string,
    text: string,
    mediaId?: string,
  ): Promise<{ group_id: string; text: string; updated: boolean }> {
    return this.call(
      ACTIONS.groupAnnouncementSet,
      { group_id: groupId, text, media_id: mediaId ?? "" },
      `announcement-set:${groupId}:${text.slice(0, 64)}`,
    );
  }

  /** 我在本群的备注（PUT /api/groups/{id}/remark-mine）；空串表示清空。 */
  groupRemarkSet(groupId: string, remark: string): Promise<{ group_id: string; remark: string }> {
    return this.call(
      ACTIONS.groupRemarkSet,
      { group_id: groupId, remark },
      `remark-set:${groupId}`,
    );
  }

  /** 群二维码：服务端无来源，桥抛 NOT_IMPLEMENTED（UI 应直接渲染禁用态，不必调用）。 */
  groupQrGet(groupId: string): Promise<never> {
    return this.call(ACTIONS.groupQrGet, { group_id: groupId });
  }

  groupSettingsGet(groupId: string): Promise<WinGroupSettings> {
    return this.call(ACTIONS.groupSettingsGet, { group_id: groupId });
  }

  /**
   * 群设置写：仅服务端真支持的字段可点 —— join_approval / all_muted / visibility。
   * 传 `name` 会被桥以 NOT_IMPLEMENTED 拒绝（服务端无群改名路由）。
   */
  groupSettingsSet(
    groupId: string,
    patch: { join_approval?: boolean; all_muted?: boolean; visibility?: string },
  ): Promise<{ group_id: string; updated: string[] }> {
    return this.call(
      ACTIONS.groupSettings,
      { group_id: groupId, ...patch },
      `settings-set:${groupId}:${JSON.stringify(patch)}`,
    );
  }

  // ---- 存储 ----

  storageStatus(): Promise<WinStorageStatus> {
    return this.call(ACTIONS.storageStatus);
  }

  storageLocation(): Promise<WinStorageLocation> {
    return this.call(ACTIONS.storageLocation);
  }

  storageCacheClear(): Promise<{
    freed_bytes: number;
    cleared: string[];
    cache_dir: string;
    kept: string[];
    note: string;
  }> {
    return this.call(ACTIONS.cacheClear, {}, "cache-clear");
  }

  // ---- app ----

  appInfo(): Promise<WinAppInfo> {
    return this.call(ACTIONS.appInfo);
  }

  /** 应用内更新：无 updater 插件/发布源时桥抛 NOT_IMPLEMENTED，不做静默下载安装。 */
  appUpdateCheck(): Promise<WinUpdateCheck> {
    return this.call(ACTIONS.appUpdateCheck);
  }

  // ---- 桌面平台 ----

  autostartGet(): Promise<WinAutostartStatus> {
    return this.call(ACTIONS.platformAutostartGet);
  }

  autostartSet(enabled: boolean): Promise<{ enabled: boolean }> {
    return this.call(
      ACTIONS.platformAutostartSet,
      { enabled },
      `autostart-set:${enabled}`,
    );
  }

  notificationShow(title: string, body = ""): Promise<{ shown: boolean }> {
    return this.call(ACTIONS.platformNotificationShow, { title, body });
  }

  /**
   * 注册系统级全局快捷键（tauri-plugin-global-shortcut）。
   * accelerator 形如 "CmdOrCtrl+Shift+K"；冲突/非法时桥返回错误（ServiceError），
   * 调用方必须回显错误，不得在失败时把 UI 标成"已注册"。
   */
  shortcutRegister(accelerator: string): Promise<{ registered: boolean }> {
    return this.call(
      ACTIONS.platformShortcutRegister,
      { accelerator },
      `shortcut-register:${accelerator}`,
    );
  }

  /** 注销系统级全局快捷键；未注册时桥可能返回错误，调用方按失败回显。 */
  shortcutUnregister(accelerator: string): Promise<{ registered: boolean }> {
    return this.call(
      ACTIONS.platformShortcutUnregister,
      { accelerator },
      `shortcut-unregister:${accelerator}`,
    );
  }

  // ---- 本地文件（P0：句柄令牌 open→read_chunk→close；Rust 侧授权，前端不拦路径）----

  /** 打开允许根内/对话框授权的文件，返回不透明句柄。 */
  fileOpen(path: string): Promise<WinOpenFileResult> {
    return openFile(this.client, path);
  }

  /** 按句柄分块读取（不再接受 path）。 */
  fileReadChunk(handle: number, offset: number, length: number): Promise<WinFileChunk> {
    return readFileChunk(this.client, handle, offset, length);
  }

  /** 关闭句柄（幂等）。 */
  fileClose(handle: number): Promise<{ handle: number; closed: boolean }> {
    return closeFile(this.client, handle);
  }

  /**
   * 分块读完整个本地文件：内部 open → 循环 read_chunk → close（finally 保证释放）。
   * 调用方不要再直接拼 `platform.file.read_chunk` 的 path 入参。
   */
  readFileChunked(path: string, options?: ReadFileChunkedOptions): Promise<Uint8Array> {
    return readFileChunked(this.client, path, options);
  }
}

/** 工厂入口：测试可注入 client；生产由 singleton.getWinBridgeApi() 懒加载。 */
export function createWinBridgeApi(client: CoreClient): WinBridgeApi {
  return new WinBridgeApi(client);
}
