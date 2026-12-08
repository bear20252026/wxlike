/**
 * 发现 / 小程序域页面级数据访问（Wave 1 二级页 D 路）。
 *
 * 仅经 win/service barrel 的 CoreClient 调桥；参数以桥为准：
 * - discover.services 无参数 → { items: ServiceEntry[] }（G07 服务目录，空目录即空数组）
 * - mini.list 无参数 → { items: MiniAppRecord[] }（含当前用户 installed_version）
 * - mini.install 桥【不存在】：本文件刻意不提供 install 方法，页面渲染禁用 + 未实现说明。
 */
import { getWinCoreClient } from "../../service";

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
  const data = await getWinCoreClient().call<{ items?: unknown[] }>("discover.services", {});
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
  const data = await getWinCoreClient().call<{ items?: unknown[] }>("mini.list", {});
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
