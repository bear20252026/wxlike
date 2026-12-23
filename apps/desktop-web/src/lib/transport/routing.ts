/**
 * 显式阻塞路径登记（#686 旧 HTTP 路由表删除后保留的策略数据）。
 *
 * 旧 `lib/http.ts` 的 CORE_ONLY_PREFIXES 拒绝面与 `routes-*` 路由表已随 #686 删除；
 * 这里保留"哪些路径连核心 action 都没有"的机器可读清单，供 dispatch 对通用
 * HTTP 形状请求一律显式 blocked（501），绝不回落已删除的旧 fetchTransport。
 */

/**
 * 已迁移域里明确没有 provider 的出口（流式上传/下载、二进制备份、外部 AI 识图、
 * 小程序包体下载、资金 G06 非核心动作等）。命中即 blocked，不允许回落到旧 HTTP。
 */
export const BLOCKED_CORE_PREFIXES: readonly string[] = [
  // 资金域 G06 契约面：支付意图/支付/提现/充值/绑卡/权益——服务端与桥都还没有
  // 对应 action，显式阻塞，不回落旧会话、不伪造成功。
  "/api/payment-intents",
  "/api/payments",
  "/api/withdrawals",
  "/api/topups",
  "/api/cards",
  "/api/entitlements",
  // 视频上传（multipart 二进制）：无流式提供者，显式阻塞，不回落旧会话。
  "/api/video",
  // 内容/收藏域旧 REST 前缀在客户端已无 provider，登记为显式阻塞，防止残留旧代码
  // 回落 legacy fetch；服务端旧路由在后续 PR 删除。
  "/api/moments",
  "/api/favorites",
  "/api/stickers",
  "/api/videos/feed",
  // 内容域 G05 契约面：articles/publishers 旧 REST 尚未扩到动作路由表，显式阻塞。
  "/api/articles",
  "/api/publishers",
  // 文件域二进制面（v1 会话分片上传 / 签名下载）：web 传输层无 JSON 流式核心提供者。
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

/** 段级通配匹配：模板里的 `:x` 匹配任意单段（与旧路由匹配器同语义）。 */
function matchesTemplate(bare: string, template: string): boolean {
  const a = bare.split("/").filter((seg) => seg.length > 0);
  const b = template.split("/").filter((seg) => seg.length > 0);
  if (a.length !== b.length) return false;
  return b.every((seg, i) => seg.startsWith(":") || seg === a[i]);
}

/** 路径（去 query）是否落在显式阻塞清单上。 */
export function isBlockedPath(path: string): boolean {
  const bare = path.split("?")[0] ?? path;
  return BLOCKED_CORE_PREFIXES.some(
    (prefix) => bare === prefix || bare.startsWith(`${prefix}/`) || matchesTemplate(bare, prefix),
  );
}
