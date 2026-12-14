/**
 * 发现 / 小程序域页面级数据访问（Wave 1 二级页 D 路 / R42-A4 补完）。
 *
 * 仅经 win/service barrel 的 CoreClient 调桥；参数以桥为准：
 * - discover.services 无参数 → { items: ServiceEntry[] }（G07 服务目录，空目录即空数组）
 * - mini.list 无参数 → { items: MiniAppRecord[] }（含当前用户 installed_version）
 * - mini.uninstall { app_id } → DELETE /api/mini-installs/{app_id}（mini.inc 已实现，服务端真实卸载）
 * - mini.install 桥【不存在】：本文件刻意不提供 install 方法，页面渲染禁用 + 未实现说明。
 *   核实结论（R42-A4）：core_bridge/mini.inc 仅注册 mini.list/releases/grants/grant/revoke/uninstall，
 *   无 mini.install；服务端 server/src/mini_mount.rs 的 POST /api/mini-installs 诚实返回 501
 *   （安装包二进制下载 + sha256 校验通道缺失）。缺的是「桥 action + 包体下载/校验提供者」这一层，
 *   不是页面入口；UI 不得造 action。
 */
import { getWinBridgeApi, stableIdempotencyKey } from "../../service";

export interface DiscoverServiceEntry {
  id: string;
  name: string;
  description?: string;
  icon?: string;
}

export interface MiniAppRecord {
  appId: string;
  name: string;
  icon?: string;
  installedVersion?: string;
  description?: string;
}

function asRecord(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" ? (value as Record<string, unknown>) : {};
}

function asString(value: unknown, fallback = ""): string {
  return typeof value === "string" && value ? value : fallback;
}

/** discover.services → 服务目录投影（防御性，不臆造字段）。 */
export async function listDiscoverServices(): Promise<DiscoverServiceEntry[]> {
  const data = await getWinBridgeApi().callAction<{ items?: unknown[] }>("discover.services", {});
  const rows = Array.isArray(data?.items) ? data.items : [];
  return rows
    .map((raw) => {
      const r = asRecord(raw);
      const id = asString(r.service_id, asString(r.id));
      return {
        id,
        name: asString(r.name, asString(r.title, "服务")),
        description: asString(r.description, asString(r.desc)) || undefined,
        icon: asString(r.icon) || undefined,
      };
    })
    .filter((s) => s.id);
}

/** mini.list → 小程序目录投影。 */
export async function listMiniApps(): Promise<MiniAppRecord[]> {
  const data = await getWinBridgeApi().callAction<{ items?: unknown[] }>("mini.list", {});
  const rows = Array.isArray(data?.items) ? data.items : [];
  return rows
    .map((raw) => {
      const r = asRecord(raw);
      const appId = asString(r.app_id, asString(r.id));
      const installed = asRecord(r.installed_version);
      return {
        appId,
        name: asString(r.name, asString(r.app_name, "小程序")),
        icon: asString(r.icon, asString(r.icon_url)) || undefined,
        installedVersion: asString(r.installed_version, asString(installed.version)) || undefined,
        description: asString(r.description, asString(r.desc)) || undefined,
      };
    })
    .filter((a) => a.appId);
}

/**
 * mini.uninstall → 卸载已安装小程序（桥 mini.inc 已实现，服务端 DELETE /api/mini-installs/{app_id}）。
 * 仅对 mini.list 中带 installedVersion 的应用开放；失败由调用方如实展示，不做本地假移除。
 */
export async function uninstallMiniApp(appId: string): Promise<void> {
  await getWinBridgeApi().callAction(
    "mini.uninstall",
    { app_id: appId },
    { idempotencyKey: stableIdempotencyKey("mini.uninstall", appId) },
  );
}
