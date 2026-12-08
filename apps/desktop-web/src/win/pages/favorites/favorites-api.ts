/**
 * 收藏域页面级数据访问（Wave 1 二级页）。
 *
 * service 层 Wave 0 只冻结了五域（auth/conversation/message/contact/settings），
 * favorite.* 仅有 typed CoreClient 出口；本文件在「页面目录内」做薄投影，
 * 只允许从 win/service barrel 取 getWinCoreClient / stableIdempotencyKey，
 * 不直接 invoke、不 import shell/core-contract。
 *
 * 桥参数（ui/src-tauri/src/core_bridge/content.inc，以桥为准）：
 * - favorite.list  无参数 → { favorites, next_cursor, has_more }（服务端原样透传）
 * - favorite.remove { id } → DELETE /api/favorites/{id}
 * - favorite.add   { body: <Favorite 快照对象> } → POST /api/favorites
 * - favorite.update { id, snapshot_label }
 * - favorite.one   { id }
 */
import { getWinCoreClient, stableIdempotencyKey } from "../../service";

export interface FavoriteRecord {
  id: string;
  title: string;
  desc?: string;
  source?: string;
  author?: string;
  time: string;
  kind: string;
  /** 关联会话（有则点击后 conversation.select 并跳转）。 */
  convId?: string;
  messageId?: string;
  url?: string;
}

function asRecord(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" ? (value as Record<string, unknown>) : {};
}

function asString(value: unknown, fallback = ""): string {
  return typeof value === "string" && value ? value : fallback;
}

function formatTime(value: unknown): string {
  if (typeof value === "number" && Number.isFinite(value) && value > 0) {
    const ms = value > 1e12 ? value : value * 1000;
    const d = new Date(ms);
    if (!Number.isNaN(d.getTime())) {
      return `${d.getFullYear()}年${d.getMonth() + 1}月${d.getDate()}日`;
    }
  }
  if (typeof value === "string" && value) return value;
  return "";
}

/** 防御性投影：服务端字段名可能为 snake_case 或扁平 detail，逐字段兜底，不臆造。 */
export function normalizeFavorite(raw: unknown): FavoriteRecord {
  const r = asRecord(raw);
  const id = asString(r.id, asString(r.favorite_id, asString(r.fav_id)));
  const title = asString(r.title, asString(r.snapshot_label, asString(r.name, "未命名收藏")));
  const desc = asString(r.desc, asString(r.description, asString(r.summary, asString(r.content))));
  const source = asString(r.source, asString(r.source_name, asString(r.origin)));
  const author = asString(r.author, asString(r.author_name, asString(r.owner_name)));
  const kind = asString(r.kind, asString(r.type, asString(r.category, "link")));
  const convId = asString(r.conv_id, asString(r.conversation_id));
  const messageId = asString(r.message_id, asString(r.msg_id));
  const url = asString(r.url, asString(r.link, asString(r.target_url)));
  const time = formatTime(r.created_at_ms ?? r.created_at ?? r.time ?? r.updated_at);
  return { id, title, desc: desc || undefined, source: source || undefined, author: author || undefined, time, kind, convId: convId || undefined, messageId: messageId || undefined, url: url || undefined };
}

/** favorite.list：桥无分类参数，返回全量收藏；分类过滤在页面侧做。 */
export async function listFavorites(): Promise<FavoriteRecord[]> {
  const data = await getWinCoreClient().call<{ favorites?: unknown[]; items?: unknown[] }>("favorite.list", {});
  const rows = Array.isArray(data?.favorites) ? data.favorites : Array.isArray(data?.items) ? data.items : [];
  return rows.map(normalizeFavorite).filter((f) => f.id);
}

/** favorite.remove：写操作带确定性幂等键；失败由调用方回滚本地乐观态。 */
export async function removeFavorite(id: string): Promise<void> {
  await getWinCoreClient().call(
    "favorite.remove",
    { id },
    { idempotencyKey: stableIdempotencyKey("favorite.remove", id) },
  );
}

/** favorite.add：桥要求 body 为收藏快照对象（原样透传 POST /api/favorites）。 */
export async function addFavoriteNote(input: { title: string; content: string }): Promise<void> {
  const title = input.title.trim();
  const content = input.content.trim();
  await getWinCoreClient().call(
    "favorite.add",
    {
      body: {
        title,
        snapshot_label: title,
        content,
        kind: "note",
      },
    },
    { idempotencyKey: stableIdempotencyKey("favorite.add", title, content) },
  );
}

/** 分类导航 id → 命中的收藏 kind 集合（防御性：识别不到的 kind 归入 all/link）。 */
export function categoryKinds(category: string): string[] | null {
  switch (category) {
    case "link":
      return ["link", "url", "article", "note"];
    case "media":
      return ["image", "video"];
    case "file":
      return ["file"];
    case "chat":
      return ["chat"];
    case "voice":
      return ["voice"];
    case "channels":
      return ["channels", "video"];
    case "mini":
      return ["mini"];
    case "tags":
      return ["tag"];
    default:
      return null; // all / recent 由调用方特殊处理
  }
}

export function filterFavoritesByCategory(items: FavoriteRecord[], category: string): FavoriteRecord[] {
  if (category === "all" || !category) return items;
  if (category === "recent") {
    return [...items].sort((a, b) => b.time.localeCompare(a.time)).slice(0, 3);
  }
  const kinds = categoryKinds(category);
  if (!kinds) return items;
  return items.filter((f) => kinds.includes(f.kind.toLowerCase()));
}
