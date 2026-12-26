/**
 * 域注册表（issue #294 / G10）：七域各自的会话来源，一处说清，不许各画一张。
 *
 * 卡面要的是"七域逐项迁移为 CoreHandle/action 适配"，而 #293 只交付了钱包这一格
 * 的 Rust 提供者。所以本表把**事实**写下来，而不是把愿望写下来：
 *
 * - `state: "core"`  —— 有已合入 main 的提供者，请求一律经 `CoreHandle.dispatch`；
 * - `state: "blocked"` —— 没有提供者，界面必须显示"阻塞/未接入"，**不能**因为
 *   页面能点开、能导航就算完成，更不能返回假成功。
 *
 * 三处消费这份表，保证不会漂移：
 *   1. `app.tsx` 的组合根横幅（用户看得见的阻塞状态）；
 *   2. `lib/core-transport.ts` 的路由与拒绝；
 *   3. `scripts/check-core-transport.mjs` 的静态允许名单（只放 `state === "core"`）。
 */

export type DomainState = "core" | "blocked";

export interface DomainStatus {
  /** 路由 id（钱包页所在域的路由标识；旧壳路由文件已随旧 UI 退役）。 */
  id: string;
  /** 对应的业务域目录名（守卫台账键，如 commerce/mini；旧 Web UI 时期的目录已删除）。 */
  featureDir: string;
  /** 中文界面名，直接进横幅文案。 */
  label: string;
  state: DomainState;
  /** 提供者出处：#293 合入 main 的 SHA；没有提供者就是 null（如实标空，不编）。 */
  providerSha: string | null;
  /** 阻塞原因/依据，写给人看，也写给断言比对。 */
  reason: string;
  /** 该域已注册的桥 action（`state === "core"` 才有意义）。 */
  actions: readonly string[];
}

import { ACTIONS } from "../shell/core-contract";

/** #293 的钱包竖切片：`origin/main` 上的提交。消费者（本卡）按卡面要求记录此 SHA。 */
export const COMMERCE_PROVIDER_SHA = "230a187e";

/** D6 通话域竖切片：Rust 提供者（call.* 桥 action）合入的提交短 SHA。 */
export const CALLS_PROVIDER_SHA = "b3fbb40";

/** D6 视频域竖切片：Rust 提供者（video.* 与 live.* 控制面桥 action）合入的提交短 SHA。 */
export const VIDEO_PROVIDER_SHA = "7051522";

/** D6 内容域竖切片：Rust 提供者（moment/favorite/report/sticker 桥 action）合入的提交短 SHA。 */
export const CONTENT_PROVIDER_SHA = "3e9d13c";

/** D6 文件域竖切片：Rust 提供者（file.* 桥 action 打到 G04）合入的提交短 SHA。 */
export const FILES_PROVIDER_SHA = "e224705";

/** G07 发现域竖切片：Rust 提供者（discover.* 桥 action 打到服务目录）合入的提交短 SHA。 */
export const DISCOVER_PROVIDER_SHA = "65d14fd";

/** G08 小程序域竖切片：Rust 提供者（mini.* 桥 action）合入的提交短 SHA。 */
export const MINI_PROVIDER_SHA = "9a8715e";

/** id 字符串只在 `shell/core-contract.ts` 的 `ACTIONS` 里有一份，这里只做聚合。 */
// 资金域动作统一为 commerce.* 字面量（与 win/service/commerce.ts 的 COMMERCE_ACTION
// 同源）；旧 ACTIONS.wallet* 别名已随契约生成器退场删除。
const COMMERCE_ACTIONS = [
  "commerce.balance.get",
  "commerce.statement.page",
  "commerce.transfer.prepare",
  "commerce.transfer.create",
  "commerce.transfer.accept",
  "commerce.transfer.reject",
  "commerce.transfer.get",
  "commerce.redpacket.create",
  "commerce.redpacket.get",
  "commerce.redpacket.claim",
] as const;

const CALL_ACTIONS = [
  ACTIONS.callState,
  ACTIONS.callStart,
  ACTIONS.callLivekitToken,
  ACTIONS.callJoin,
  ACTIONS.callLeave,
  ACTIONS.callMute,
  ACTIONS.callMuteAll,
  ACTIONS.callLock,
  ACTIONS.callRecord,
  ACTIONS.callHand,
  ACTIONS.callKick,
  ACTIONS.callSignalPost,
  ACTIONS.callSignalTake,
] as const;

const VIDEO_ACTIONS = [
  ACTIONS.videoMeta,
  ACTIONS.videoStats,
  ACTIONS.videoView,
  ACTIONS.videoFeed,
  ACTIONS.liveState,
  ACTIONS.liveStart,
  ACTIONS.liveStop,
  ACTIONS.liveJoin,
  ACTIONS.liveLeave,
  ACTIONS.liveDanmaku,
] as const;

const CONTENT_ACTIONS = [
  ACTIONS.momentPublish,
  ACTIONS.momentFeed,
  ACTIONS.momentDetail,
  ACTIONS.momentRemove,
  ACTIONS.momentLike,
  ACTIONS.momentUnlike,
  ACTIONS.momentComment,
  ACTIONS.momentCommentRemove,
  ACTIONS.reportCreate,
  ACTIONS.favoriteList,
  ACTIONS.favoriteOne,
  ACTIONS.favoriteRemove,
  ACTIONS.favoriteAdd,
  ACTIONS.favoriteUpdate,
  ACTIONS.stickerPacks,
  ACTIONS.momentMediaUrl,
] as const;

const FILES_ACTIONS = [
  ACTIONS.fileList,
  ACTIONS.fileRename,
  ACTIONS.fileShare,
  ACTIONS.fileRemove,
] as const;

const DISCOVER_ACTIONS = [
  ACTIONS.discoverServices,
  ACTIONS.discoverQuote,
  ACTIONS.discoverOrderCreate,
  ACTIONS.discoverOrderGet,
  ACTIONS.discoverOrders,
  ACTIONS.discoverOrderRefund,
] as const;
const MINI_ACTIONS = [
  ACTIONS.miniList,
  ACTIONS.miniReleases,
  ACTIONS.miniGrants,
  ACTIONS.miniGrant,
  ACTIONS.miniRevoke,
  ACTIONS.miniUninstall,
] as const;

/**
 * 六域阻塞名单。**这张表就是"不许用页面能点当验收"的机器可读版本**：
 * 谁给某个域补上提供者，就把那条改成 `state: "core"` + 记录 SHA，静态检查与
 * 组合根横幅会跟着一起换；反过来，没提供者却把域标成 core，静态检查直接红。
 */
export const DOMAIN_REGISTRY: readonly DomainStatus[] = [
  {
    id: "commerce",
    featureDir: "commerce",
    label: "资金（余额/流水/转账/红包）",
    state: "core",
    providerSha: COMMERCE_PROVIDER_SHA,
    reason: `余额/流水/转账/红包全部经 commerce.* 认证桥动作（${COMMERCE_ACTIONS.length} 条）打到 /api/v1/commerce/actions/*，Bearer 不进 webview；旧 wallet.* 粗粒度动作已退场`,
    actions: COMMERCE_ACTIONS,
  },
  {
    id: "moments",
    featureDir: "content",
    label: "内容（朋友圈/公众号/收藏/表情）",
    state: "core",
    providerSha: CONTENT_PROVIDER_SHA,
    reason: `朋友圈/收藏/举报/表情控制面经 D6 认证桥 action（${CONTENT_ACTIONS.length} 条）；G05 未对齐面（文章/订阅号）显式阻塞`,
    actions: CONTENT_ACTIONS,
  },
  {
    id: "video",
    featureDir: "video",
    label: "视频号",
    state: "core",
    providerSha: VIDEO_PROVIDER_SHA,
    reason: `控制面（meta/stats/view/feed 与 live 六条）经 D6 认证桥 action（${VIDEO_ACTIONS.length} 条）；播放面按设计匿名、上传显式阻塞`,
    actions: VIDEO_ACTIONS,
  },
  {
    id: "calls",
    featureDir: "calls",
    label: "通话",
    state: "core",
    providerSha: CALLS_PROVIDER_SHA,
    reason: `房间控制与信令的读写全部经 D6 的认证桥 action（${CALL_ACTIONS.length} 条），Bearer 不进 webview`,
    actions: CALL_ACTIONS,
  },
  {
    id: "files",
    featureDir: "files",
    label: "文件",
    state: "core",
    providerSha: FILES_PROVIDER_SHA,
    reason: `文件中心控制面（列表/改名/分享/删除）经 D6 认证桥 action（${FILES_ACTIONS.length} 条）打到 G04；二进制上传/下载与备份清理计划无流式提供者，显式阻塞`,
    actions: FILES_ACTIONS,
  },
  {
    id: "mini",
    featureDir: "mini",
    label: "小程序",
    state: "core",
    providerSha: MINI_PROVIDER_SHA,
    reason: `目录/授权/卸载控制面经 G08 认证桥 action（${MINI_ACTIONS.length} 条）；install 与包体下载（二进制 + sha256 校验）无流式提供者，显式阻塞`,
    actions: MINI_ACTIONS,
  },
  {
    id: "discover",
    featureDir: "discover",
    label: "发现",
    state: "core",
    providerSha: DISCOVER_PROVIDER_SHA,
    reason: `服务目录控制面（目录/报价/下单/查单/列举/退款）经 G07 认证桥 action（${DISCOVER_ACTIONS.length} 条）；识图/翻译（multipart + 外部 AI）无核心提供者，显式阻塞`,
    actions: DISCOVER_ACTIONS,
  },
];

/** 路由 id → 域状态（`app.tsx` 按当前路由查这份表画横幅）。 */
export const DOMAIN_BY_ROUTE: Record<string, DomainStatus> = Object.fromEntries(
  DOMAIN_REGISTRY.flatMap((domain) => routeIdsFor(domain).map((route) => [route, domain] as const)),
);

/**
 * 一个域可能占多个路由（内容域占朋友圈/公众号/收藏/表情）。
 * 这份映射是旧 Web UI 路由 id 的台账；保留给 scripts/check-core-transport.mjs
 * 做四份名单同源对账，不再对应已删除的旧壳路由文件。
 */
function routeIdsFor(domain: DomainStatus): readonly string[] {
  switch (domain.featureDir) {
    case "content":
      return ["moments", "articles", "favorites", "stickers"];
    case "commerce":
      return ["commerce"];
    default:
      return [domain.id];
  }
}

export function domainsInState(state: DomainState): DomainStatus[] {
  return DOMAIN_REGISTRY.filter((domain) => domain.state === state);
}

/** 已迁移域的 action 全集：静态检查据此核对路由表与 capabilities 口径。 */
export function coreActionCensus(): string[] {
  return domainsInState("core").flatMap((domain) => [...domain.actions]);
}

export function blockedDomainCensus(): string[] {
  return domainsInState("blocked").map((domain) => `${domain.featureDir}:${domain.label}`);
}
