/**
 * 发现页搜索数据访问（R42-A4）。
 *
 * 桥真实形状（ui/src-tauri/src/core_bridge/search.inc，开工前 Read 核实）：
 * - search.query { query, category? } → { category, hits: SearchHit[] }
 *   hit.kind：contact（联系人）/ group（群）/ content（消息全文）；
 *   消息 hit 带 conv_id/snippet，联系人带 user_id，群带 group_id。
 * category 透传：all / contacts / groups / content（桥内 content 与 chats 同义）。
 *
 * 本文件只做防御性投影与分组，不臆造结果；空 query 不发请求。
 */
import { getWinBridgeApi } from "../../service";

export type SearchHitKind = "contact" | "group" | "content";

export interface SearchHit {
  id: string;
  kind: SearchHitKind;
  title: string;
  subtitle: string;
  snippet?: string;
  convId?: string;
  userId?: string;
  groupId?: string;
}

export interface SearchResultGroups {
  contacts: SearchHit[];
  groups: SearchHit[];
  messages: SearchHit[];
}

function asRecord(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" ? (value as Record<string, unknown>) : {};
}

function asString(value: unknown, fallback = ""): string {
  return typeof value === "string" && value ? value : fallback;
}

function emptyGroups(): SearchResultGroups {
  return { contacts: [], groups: [], messages: [] };
}

/** 调 search.query 并按 用户/群/消息 分组；query 为空时直接返回空组（不发桥请求）。 */
export async function searchQuery(query: string, category = "all"): Promise<SearchResultGroups> {
  const trimmed = query.trim();
  if (!trimmed) return emptyGroups();

  const data = await getWinBridgeApi().callAction<{ hits?: unknown[] }>("search.query", {
    query: trimmed,
    category,
  });
  const rows = Array.isArray(data?.hits) ? data.hits : [];
  const groups = emptyGroups();

  for (const raw of rows) {
    const r = asRecord(raw);
    const kind = asString(r.kind);
    const hit: SearchHit = {
      id: asString(r.id),
      kind: kind === "contact" || kind === "group" ? kind : "content",
      title: asString(r.title, "未命名"),
      subtitle: asString(r.subtitle),
      snippet: asString(r.snippet) || undefined,
      convId: asString(r.conv_id) || undefined,
      userId: asString(r.user_id) || undefined,
      groupId: asString(r.group_id) || undefined,
    };
    if (hit.kind === "contact") groups.contacts.push(hit);
    else if (hit.kind === "group") groups.groups.push(hit);
    else groups.messages.push(hit);
  }
  return groups;
}
