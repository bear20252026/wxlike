/**
 * 收藏域页面级数据访问（Wave 1 二级页）。
 *
 * service 层 Wave 0 只冻结了五域（auth/conversation/message/contact/settings），
 * favorite.* 仅有 typed CoreClient 出口；本文件在「页面目录内」做薄投影，
 * 只允许从 win/service barrel 取 getWinBridgeApi / stableIdempotencyKey，
 * 不直接 invoke、不 import shell/core-contract。
 *
 * 桥参数（ui/src-tauri/src/core_bridge/content.rs，以桥为准；#682 PR2.3 起桥适配层
 * 统一打到 favorites 动作面 POST /api/v1/favorites/actions/<action>）：
 * - favorite.list    无参数 → 服务端 { items }，桥补 favorites 旧键别名（本文件两者都读）
 * - favorite.remove  { id } → favorite.delete（POST body {id}）
 * - favorite.add     { body: <Favorite 快照对象> } → 桥按形态分流：
 *                    favorite.message.add / favorite.object.add / note.create
 * - favorite.update  { id, snapshot_label } → favorite.update（POST body）
 * - favorite.one     { id } → favorite.get
 */
import { getWinBridgeApi, stableIdempotencyKey } from "../../service";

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
  /** favorite.one 详情：服务端快照正文（消息收藏的 text）。 */
  text?: string;
  /** 收藏来源发送者（服务端 sender 字段）。 */
  sender?: string;
  /** 来源类型：message / moment / article / video / status。 */
  sourceKind?: string;
  /** 来源会话 id（消息收藏的 source_conv，可直接跳会话）。 */
  sourceConv?: string;
  /** 来源消息 id。 */
  sourceMsgId?: string;
  /** 源对象已撤权/删除：服务端清空正文，UI 只展示撤权状态。 */
  revoked?: boolean;
  /** 服务端创建时间（原始数值，秒或毫秒由 normalize 归一）。 */
  createdAtMs?: number;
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
  const text = asString(r.text, asString(r.snapshot_text));
  const sender = asString(r.sender, asString(r.sender_name));
  const sourceKind = asString(r.source_kind, asString(r.sourceType));
  const sourceConv = asString(r.source_conv, asString(r.source_conversation_id));
  const sourceMsgId = asString(r.source_msg_id, asString(r.source_message_id));
  const revoked = r.revoked === true;
  const createdAtRaw = r.created_at_ms ?? r.created_at ?? r.time ?? r.updated_at;
  const createdAtMs = typeof createdAtRaw === "number" && Number.isFinite(createdAtRaw) ? createdAtRaw : undefined;
  const time = formatTime(createdAtRaw);
  return {
    id,
    title,
    desc: desc || undefined,
    source: source || undefined,
    author: author || undefined,
    time,
    kind,
    convId: convId || undefined,
    messageId: messageId || undefined,
    url: url || undefined,
    text: text || undefined,
    sender: sender || undefined,
    sourceKind: sourceKind || undefined,
    sourceConv: sourceConv || undefined,
    sourceMsgId: sourceMsgId || undefined,
    revoked,
    createdAtMs,
  };
}

/** favorite.one（服务端 favorite.get 动作）：打开真实详情，不使用列表快照拼假数据。 */
export async function getFavorite(id: string): Promise<FavoriteRecord> {
  const data = await getWinBridgeApi().callAction<unknown>("favorite.one", { id });
  const record = normalizeFavorite(data);
  if (!record.id) throw new Error("收藏详情返回缺少 id");
  return record;
}

/**
 * favorite.update（服务端 favorite.update 动作）：更新 snapshot_label（收藏夹展示名/笔记标题）。
 * 服务端 favorite.update 仅接受 snapshot_label/sort_order，正文 text 不可经此通道修改。
 */
export async function updateFavoriteLabel(id: string, label: string): Promise<FavoriteRecord> {
  const trimmed = label.trim();
  const data = await getWinBridgeApi().callAction<unknown>(
    "favorite.update",
    { id, snapshot_label: trimmed },
    { idempotencyKey: stableIdempotencyKey("favorite.update", id, trimmed) },
  );
  return normalizeFavorite(data);
}

/** favorite.list：桥无分类参数，返回全量收藏；分类过滤在页面侧做。 */
export async function listFavorites(): Promise<FavoriteRecord[]> {
  const data = await getWinBridgeApi().callAction<{ favorites?: unknown[]; items?: unknown[] }>("favorite.list", {});
  const rows = Array.isArray(data?.favorites) ? data.favorites : Array.isArray(data?.items) ? data.items : [];
  return rows.map(normalizeFavorite).filter((f) => f.id);
}

/** favorite.remove：写操作带确定性幂等键；失败由调用方回滚本地乐观态。 */
export async function removeFavorite(id: string): Promise<void> {
  await getWinBridgeApi().callAction(
    "favorite.remove",
    { id },
    { idempotencyKey: stableIdempotencyKey("favorite.remove", id) },
  );
}

/** favorite.add：桥要求 body 为收藏快照对象；Rust 适配层按形态选 favorite.message.add / favorite.object.add / note.create。 */
export async function addFavoriteNote(input: { title: string; content: string }): Promise<void> {
  const title = input.title.trim();
  const content = input.content.trim();
  await getWinBridgeApi().callAction(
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
