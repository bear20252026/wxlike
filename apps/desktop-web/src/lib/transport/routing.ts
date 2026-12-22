/** 已迁移域路径归属：阻塞前缀、模板匹配、路由查找与汇总路由表（B3 拆出，issue #527）。 */
import type { Match, WalletRoute } from "./types";
import { CALL_ROUTES } from "./routes-calls";
import { VIDEO_ROUTES } from "./routes-video";
import { CONTENT_ROUTES } from "./routes-content";
import { FILES_ROUTES } from "./routes-files";
import { DISCOVER_ROUTES, MINI_ROUTES } from "./routes-discovery";

/**
 * 已迁移域里**明确没有 provider** 的出口：登记在此，运行时一律 `blocked`（501），
 * 静态检查据此确认"每个已迁移域的每条路径都有归属"——要么进对应域的 ROUTES 走核心，
 * 要么进这张表显式阻塞。两条都不在就是"偷偷回落到旧 HTTP"，判红。
 *
 * 资金域（#684 3B-1c）已统一到 commerce.* 动作面（win/service/commerce.ts），
 * 旧 /api/wallet/* 路由表已删除；下列 G06 契约面（payment-intents/payments/
 * withdrawals/topups/cards/entitlements）服务端与桥仍无对应 action，故显式阻塞，
 * 不猜、不代打、不返回空数组。
 */
export const BLOCKED_CORE_PREFIXES: readonly string[] = [
  "/api/payment-intents",
  "/api/payments",
  "/api/withdrawals",
  "/api/topups",
  "/api/cards",
  "/api/entitlements",
  // 视频上传（multipart 二进制）：无流式提供者，显式阻塞，不回落旧会话。
  "/api/video",
  // 内容/收藏域 #682 PR2.3（Stage 2）：客户端已迁到动作面
  // /api/v1/content/actions/* 与 /api/v1/favorites/actions/*（见 CONTENT_ROUTES、
  // VIDEO_ROUTES）。下列旧 REST 前缀在客户端已无 provider，登记为显式阻塞，防止
  // 残留旧代码回落 legacy fetch；服务端旧路由在 PR2.4 删除。
  "/api/moments",
  "/api/favorites",
  "/api/stickers",
  "/api/videos/feed",
  // 内容域 G05 契约面：articles/publishers 旧 REST 尚未在本 PR 扩到动作路由表
  // （服务端 official.* 动作已存在，后续 PR 接线），显式阻塞，不回落旧会话、不伪造成功。
  "/api/articles",
  "/api/publishers",
  // 文件域二进制面（v1 会话分片上传 / 签名下载）：web 传输层无 JSON 流式核心
  // 提供者，显式阻塞（同视频上传口径）。媒体签名 URL（POST /api/v1/objects/:id/access）
  // 是内容域认证读面，由 CONTENT_ROUTES 精确路由先命中，不受这条粗前缀影响。
  "/api/v1/uploads",
  // 文件域备份/清理计划：服务端导出包计划与前端清理契约未对齐，显式阻塞。
  "/api/backups",
  // 发现域识图/翻译（multipart + 外部 AI）：无核心提供者，显式阻塞。
  "/api/vision",
  // 小程序 install（依赖包体二进制下载 + sha256 校验）：无流式核心提供者，显式阻塞。
  "/api/mini-installs",
  // 小程序包体下载（二进制流）：无流式核心提供者，显式阻塞。
  "/api/miniapps/:id/releases/:version/package",
];

/** 路径是否落在某条路由模板上（`:x` 段通配；模板末尾可再带子段）。 */
function matchesPattern(bare: string, pattern: string): boolean {
  const parts = bare.split("/").filter(Boolean);
  const template = pattern.split("/").filter(Boolean);
  if (parts.length < template.length) return false;
  return template.every((token, i) => token.startsWith(":") || token === parts[i]);
}

/** 这个已迁移域路径是否有明确归属（路由 or 显式阻塞）。
 *
 * 先查精确路由模板、再查阻塞前缀：媒体签名 URL（`POST /api/v1/objects/:id/access`，
 * 内容域路由）必须先于 `/api/v1/uploads` 阻塞前缀命中，否则会被粗前缀误判成阻塞。 */
export function isRoutedOrBlocked(path: string): boolean {
  const bare = path.split("?")[0] ?? path;
  if (
    [...CALL_ROUTES, ...VIDEO_ROUTES, ...CONTENT_ROUTES, ...FILES_ROUTES, ...DISCOVER_ROUTES, ...MINI_ROUTES].some((route) =>
      matchesPattern(bare, route.pattern),
    )
  ) {
    return true;
  }
  return BLOCKED_CORE_PREFIXES.some((prefix) => bare === prefix || bare.startsWith(`${prefix}/`));
}

/** 路径（去掉 query）+ 方法 → 指定路由表里的条目；不匹配返回 null。 */
export function matchRoute(
  routes: readonly WalletRoute[],
  method: string,
  path: string,
): { route: WalletRoute; match: Match } | null {
  const [bare = "", text = ""] = path.split("?");
  const parts = bare.split("/").filter(Boolean);
  for (const route of routes) {
    if (route.method !== method) continue;
    const template = route.pattern.split("/").filter(Boolean);
    if (template.length !== parts.length) continue;
    const params: Record<string, string> = {};
    let ok = true;
    for (let i = 0; i < template.length; i += 1) {
      const token = template[i] as string;
      const actual = parts[i] as string;
      if (token.startsWith(":")) params[token.slice(1)] = decodeURIComponent(actual);
      else if (token !== actual) {
        ok = false;
        break;
      }
    }
    if (ok) return { route, match: { params, query: new URLSearchParams(text) } };
  }
  return null;
}

/** 已迁移域的路由表（按域顺序匹配；各域控制面 URL 模板互不重叠）。 */
export const CORE_ROUTES: readonly WalletRoute[] = [...CALL_ROUTES, ...VIDEO_ROUTES, ...CONTENT_ROUTES, ...FILES_ROUTES, ...DISCOVER_ROUTES, ...MINI_ROUTES];
