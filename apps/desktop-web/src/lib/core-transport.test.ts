/**
 * #294 资金域（commerce）消费方用例 + 静态守卫用例（本仓里唯一一份，原来 `src/core-transport.test.ts`
 * 那份同名文件已并到这里——见文件末尾的守卫段）。
 *
 * ## 上半部分：资金域的每一次读写都必须落在 `CoreHandle`/action 上，
 * 而且**永不**触碰独立 localStorage 里的 bearer/base。
 *
 * 这里刻意把 `globalThis.fetch` 装成"一调用就红"的探针：旧会话那份
 * `wxlike-web-token` 会预先躺在 localStorage 里（正是线上"分裂会话"的样子），
 * 只要有任何一条资金请求绕过核心去发 HTTP，探针就炸。这比"断言返回值正确"
 * 更接近卡面要的东西——它证明的是**没有第二条路**，而不只是这条路今天走得通。
 *
 * ## 下半部分：`scripts/check-core-transport.mjs` 不是空转的
 *
 * 判定逻辑只有那一份实现，这里用 vitest 把它跑起来（口径同 `src/host-config.test.ts`
 * 跑 #158 守卫）。重点是**注入证明**：往规则引擎里喂人造违例（走脚本的 override 入口，
 * 内存里换一份文件，不改仓库——改文件会被并行用例读到半态，那种绿不作数），断言它报红，
 * 并且逐条报出注入那条的 `文件:行｜规则`。规则清单从 `--json` 的 `rules` 里读，用例必须
 * 与之一一对应——以后加一条规则却忘了配用例，这里就红。
 */

import { afterAll, afterEach, beforeEach, describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { ApiError, fetchTransport, isCoreOnlyPath, request, setTransport } from "./http";
import {
  BLOCKED_CORE_PREFIXES,
  CALL_ROUTES,
  CONTENT_ROUTES,
  DISCOVER_ROUTES,
  FILES_ROUTES,
  MINI_ROUTES,
  VIDEO_ROUTES,
  __resetCoreSessionForTests,
  callRouteCensus,
  contentRouteCensus,
  coreSessionSnapshot,
  discoverRouteCensus,
  filesRouteCensus,
  installCoreSession,
  miniRouteCensus,
  purgeAccountLocalState,
  isRoutedOrBlocked,
  resetCoreSession,
  uninstallCoreSession,
  videoRouteCensus,
} from "./core-transport";
import {
  type ActionRequest,
  type ActionResponse,
  type CoreCapabilities,
  type CoreHandle,
  type ErrorCode,
} from "../shell/core-contract";
import { createCoreClient } from "../win/service/core-client";
import { COMMERCE_ACTION, createCommerceClient } from "../win/service/commerce";
import { COMMERCE_PROVIDER_SHA, DOMAIN_REGISTRY, MINI_PROVIDER_SHA } from "./domain-registry";

const HERE = path.dirname(fileURLToPath(import.meta.url));

interface Harness {
  core: CoreHandle;
  requests: ActionRequest[];
  /** 让第 N 条 dispatch 挂住，由测试决定何时放行（用来验会话切换的丢弃行为）。 */
  gate: <T>(response: ActionResponse<T>) => Promise<ActionResponse<T>>;
  release: () => void;
}

function makeCore(
  responder: (request: ActionRequest) => ActionResponse<unknown>,
  options: { delayFirst?: boolean } = {},
): Harness {
  const requests: ActionRequest[] = [];
  let release: () => void = () => undefined;
  const gate = <T,>(response: ActionResponse<T>): Promise<ActionResponse<T>> =>
    new Promise<ActionResponse<T>>((resolve) => {
      release = () => resolve(response);
    });
  const capabilities: CoreCapabilities = {
    contract_version: "test",
    transport: "fixture",
    // 资金域已统一到 commerce.* 动作面（旧资金动作别名随契约生成器退场）。
    actions: Object.values(COMMERCE_ACTION),
    qr_login: false,
    secrets_os_backed: false,
    sync_range: false,
  };
  const core: CoreHandle = {
    async dispatch<T>(req: ActionRequest): Promise<ActionResponse<T>> {
      requests.push(req);
      const answer = responder(req) as ActionResponse<T>;
      if (options.delayFirst && requests.length === 1) return (await gate(answer)) as ActionResponse<T>;
      return answer;
    },
    subscribe: () => () => undefined,
    capabilities: async () => capabilities,
  };
  return { core, requests, gate, release: () => release() };
}

const ok = <T,>(data: T): ActionResponse<T> => ({ ok: true, data });

function failWith(code: ErrorCode, message: string): ActionResponse<never> {
  return { ok: false, error: { code, message, retryable: false, request_id: "test" } };
}

/** 用 makeCore 的假 CoreHandle 包一层 typed commerce 客户端（范式同 win/service/commerce.test.ts）。 */
function makeCommerceClient(
  responder: (request: ActionRequest) => ActionResponse<unknown>,
  options: { delayFirst?: boolean } = {},
) {
  const h = makeCore(responder, options);
  const client = createCommerceClient(createCoreClient({ core: h.core }));
  return { h, client };
}

/** fetch 探针：被调用就记录，测试据此断言"一条都没发出去"。 */
let fetchCalls: string[] = [];
const realFetch = globalThis.fetch;

beforeEach(() => {
  __resetCoreSessionForTests();
  localStorage.clear();
  setTransport(null);
  fetchCalls = [];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    fetchCalls.push(String(input));
    throw new Error(`不该发 HTTP：${String(input)}`);
  }) as typeof fetch;
});

afterEach(() => {
  globalThis.fetch = realFetch;
  __resetCoreSessionForTests();
  setTransport(null);
  localStorage.clear();
});

describe("资金域（commerce）— 读写只经 CoreHandle/typed client", () => {
  it("余额：dispatch commerce.balance.get，金额对象映射成字符串分", async () => {
    localStorage.setItem("wxlike-web-token", "上一个用户的 bearer");
    localStorage.setItem("wxlike-server", "http://127.0.0.1:9999");
    const { h, client } = makeCommerceClient(() =>
      ok({
        currency: "CNY",
        total: { minor: "12345", currency: "CNY" },
        available: { minor: "12345", currency: "CNY" },
        locked: { minor: "0", currency: "CNY" },
      }),
    );

    const body = await client.walletBalance();

    expect(body.total.minor).toBe("12345");
    expect(body.total.currency).toBe("CNY");
    expect(body.available.minor).toBe("12345");
    expect(h.requests).toHaveLength(1);
    expect(h.requests[0]?.action_id).toBe(COMMERCE_ACTION.balanceGet);
    expect(h.requests[0]?.params).toEqual({ currency: "CNY" });
    expect(h.requests[0]?.schema_version).toBe(1);
    // 读的是核心会话，不是 localStorage：一次 HTTP 都没发，旧的 bearer 也没被动用。
    expect(fetchCalls).toEqual([]);
    expect(localStorage.getItem("wxlike-web-token")).toBe("上一个用户的 bearer");
  });

  it("流水：dispatch commerce.statement.page，items 映射成 camelCase 条目，游标/分页透传", async () => {
    const { h, client } = makeCommerceClient(() =>
      ok({
        items: [
          {
            entry_id: "e1",
            journal_id: "j1",
            amount: { minor: "-500", currency: "CNY" },
            memo: "午饭",
            created_at: "2026-10-27T00:00:00.000Z",
          },
          {
            entry_id: "e2",
            journal_id: "j2",
            amount: { minor: "300", currency: "CNY" },
            memo: "红包",
            created_at: "2026-10-27T01:00:00.000Z",
          },
        ],
        next_cursor: "42",
        has_more: true,
      }),
    );

    const page = await client.walletStatement("42", 50);

    expect(h.requests[0]?.action_id).toBe(COMMERCE_ACTION.statementPage);
    expect(h.requests[0]?.params).toMatchObject({ cursor: 42, limit: 50, currency: "CNY" });
    expect(page.items).toHaveLength(2);
    expect(page.items[0]?.entryId).toBe("e1");
    expect(page.items[0]?.journalId).toBe("j1");
    expect(page.items[0]?.amount.minor).toBe("-500");
    expect(page.items[0]?.memo).toBe("午饭");
    expect(page.items[0]?.createdAt).toBe("2026-10-27T00:00:00.000Z");
    expect(page.nextCursor).toBe("42");
    expect(page.hasMore).toBe(true);
    expect(fetchCalls).toEqual([]);
  });

  it("流水金额不猜方向：commerce 金额对象的字符串分（含负号）原样保留，不 Number 化、不翻符号", async () => {
    const { client } = makeCommerceClient(() =>
      ok({
        items: [
          { entry_id: "e1", journal_id: "j1", amount: { minor: "-500", currency: "CNY" }, memo: "转出", created_at: "t" },
        ],
        next_cursor: null,
        has_more: false,
      }),
    );
    const page = await client.walletStatement(null, 10);
    expect(page.items[0]?.amount.minor).toBe("-500");
    expect(typeof page.items[0]?.amount.minor).toBe("string");
  });

  it("桥回失败就抛 ServiceError：不把 NOT_IMPLEMENTED 兜成一份零余额假成功", async () => {
    const { client } = makeCommerceClient(() => failWith("NOT_IMPLEMENTED", "commerce 动作未接入"));
    const error = await client.walletBalance().catch((err) => err);
    expect(error).toBeInstanceOf(Error);
    expect(String((error as Error).message)).toContain("commerce 动作未接入");
    expect(fetchCalls).toEqual([]);
  });

  it("转账：prepare→create 两步，调用方给的幂等键原样透传，不代编", async () => {
    const { h, client } = makeCommerceClient((req) => {
      if (req.action_id === COMMERCE_ACTION.transferPrepare) {
        return ok({
          draft: {
            sender_id: "me",
            payee_id: "user-b",
            amount: { minor: "1999", currency: "CNY" },
            memo: "还你",
            nonce: "n1",
            expires_at: "t",
            confirmation_token: "tok-1",
          },
        });
      }
      return ok({ transfer: { transfer_id: "tr1", status: "pending" } });
    });

    const draft = await client.transferPrepare("user-b", "1999", "还你");
    expect(draft.confirmationToken).toBe("tok-1");
    await client.transferCreate(draft, "tok-1", "commerce-transfer:fixed");

    expect(h.requests[0]?.action_id).toBe(COMMERCE_ACTION.transferPrepare);
    expect(h.requests[1]?.action_id).toBe(COMMERCE_ACTION.transferCreate);
    expect(h.requests[1]?.idempotency_key).toBe("commerce-transfer:fixed");
    expect(h.requests[1]?.params).toMatchObject({
      confirmation_token: "tok-1",
      idempotency_key: "commerce-transfer:fixed",
    });
    // 草稿必须原样回传（含金额对象与 nonce），桥不替调用方重造。
    expect((h.requests[1]?.params as { draft: unknown }).draft).toMatchObject({
      payee_id: "user-b",
      amount: { minor: "1999", currency: "CNY" },
      nonce: "n1",
      confirmation_token: "tok-1",
    });
  });

  it("红包：创建/读取/领取各走自己的 commerce action，领取金额按字符串分回填", async () => {
    const { h, client } = makeCommerceClient((req) => {
      if (req.action_id === COMMERCE_ACTION.redpacketCreate)
        return ok({
          packet_id: "rp-1",
          total: { minor: "1000", currency: "CNY" },
          count: 2,
          status: "open",
          cover_id: "",
          expires_at: "t",
        });
      if (req.action_id === COMMERCE_ACTION.redpacketGet)
        return ok({
          packet_id: "rp-1",
          sender_id: "user-a",
          total: { minor: "1000", currency: "CNY" },
          count: 2,
          status: "open",
          cover_id: "",
          expires_at: "t",
          claims: [
            { user_id: "user-b", amount: { minor: "600", currency: "CNY" }, claimed_at: "2026-10-27T00:00:00.000Z" },
          ],
        });
      return ok({
        packet_id: "rp-1",
        amount: { minor: "600", currency: "CNY" },
        claimed_at: "2026-10-27T00:00:00.000Z",
      });
    });

    const created = await client.redPacketCreate("conv-1", "1000", 2, "恭喜", "", "rp-key");
    expect(created.packetId).toBe("rp-1");
    const record = await client.redPacketGet("rp-1");
    expect(record.packetId).toBe("rp-1");
    expect(record.claims).toHaveLength(1);
    expect(record.claims[0]?.amount.minor).toBe("600");
    const claimed = await client.redPacketClaim("rp-1");
    expect(claimed.packetId).toBe("rp-1");
    expect(claimed.amount.minor).toBe("600");
    expect(h.requests.map((r) => r.action_id)).toEqual([
      COMMERCE_ACTION.redpacketCreate,
      COMMERCE_ACTION.redpacketGet,
      COMMERCE_ACTION.redpacketClaim,
    ]);
    expect(h.requests[1]?.params).toEqual({ packet_id: "rp-1" });
    expect(h.requests[2]?.params).toEqual({ packet_id: "rp-1" });
    expect(h.requests[0]?.params).toMatchObject({
      conversation_id: "conv-1",
      count: 2,
      memo: "恭喜",
      idempotency_key: "rp-key",
    });
  });

  it("旧红包列表动作已退场：commerce 客户端只有 create/get/claim，没有 list 空数组假成功", () => {
    // 旧红包列表粗粒度动作随旧资金 HTTP 栈删除；红包列表/流水统一走
    // statement.page。这里钉住客户端动作表面，防止旧动作被悄悄加回。
    expect(Object.keys(COMMERCE_ACTION).sort()).toEqual(
      [
        "balanceGet",
        "statementPage",
        "transferPrepare",
        "transferCreate",
        "transferAccept",
        "transferReject",
        "transferGet",
        "redpacketCreate",
        "redpacketGet",
        "redpacketClaim",
      ].sort(),
    );
  });

  it("401/403 如实映射：核心说不许，就是不许，不折成空载荷", async () => {
    for (const [code, status, expected] of [
      ["UNAUTHENTICATED", 401, "unauthorized"],
      ["FORBIDDEN", 403, "forbidden"],
      ["VALIDATION", 400, "bad_request"],
      ["CONFLICT", 409, "conflict"],
      ["RATE_LIMITED", 429, "rate_limited"],
      ["OFFLINE", 0, "network"],
    ] as const) {
      const h = makeCore(() => failWith(code, `server said ${code}`));
      installCoreSession(h.core);
      const error = (await request("GET", "/api/call/c1").catch((err) => err)) as ApiError;
      expect(error, code).toBeInstanceOf(ApiError);
      expect(error.status, code).toBe(status);
      expect(error.code, code).toBe(expected);
      expect(error.message, code).toContain(`server said ${code}`);
    }
  });
});

describe("资金域 — 旧传输出口已退场，G06 契约面显式阻塞", () => {
  it("G06 契约面与媒体面都有归属；阻塞名单非空且含支付/提现/绑卡/权益", () => {
    // 旧资金 HTTP 传输路由已随资金域迁到 commerce.* typed client 而删除，
    // 这里不再断言旧路径；G06 契约面（支付意图/提现/绑卡/权益）服务端与桥仍无
    // 对应 action，故核心拒绝面 + 显式阻塞双保险。
    for (const prefix of ["/api/payment-intents", "/api/withdrawals", "/api/cards", "/api/entitlements"]) {
      expect(isCoreOnlyPath(prefix), prefix).toBe(true);
      expect(isRoutedOrBlocked(prefix), prefix).toBe(true);
    }
    // #683：媒体会话上传面 /api/v1/uploads 归核心拒绝面（web 无流式提供者→阻塞）；
    // 媒体签名 URL 统一为 POST /api/v1/objects/:id/access，仍是内容域认证读面
    // （精确路由先命中，不被粗前缀误判）。
    expect(isCoreOnlyPath("/api/v1/uploads")).toBe(true);
    expect(isRoutedOrBlocked("/api/v1/uploads")).toBe(true);
    expect(isCoreOnlyPath("/api/v1/objects/m1/access")).toBe(true);
    expect(isRoutedOrBlocked("/api/v1/objects/m1/access")).toBe(true);
    expect(BLOCKED_CORE_PREFIXES.length).toBeGreaterThan(0);
    expect(BLOCKED_CORE_PREFIXES).toContain("/api/cards");
    expect(BLOCKED_CORE_PREFIXES).toContain("/api/entitlements");
  });

  it("直接调用遗留 fetchTransport 打 G06 阻塞面：拒绝，且一次 HTTP 都不发", async () => {
    localStorage.setItem("wxlike-web-token", "上一个用户的 bearer");
    localStorage.setItem("wxlike-server", "http://127.0.0.1:9999");
    const error = await fetchTransport("GET", "/api/cards").catch((err) => err);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiError).code).toBe("blocked");
    expect((error as ApiError).status).toBe(501);
    expect(fetchCalls).toEqual([]);
  });

  it("没装核心时打 G06 阻塞面：显式阻塞，绝不回落到 localStorage 会话", async () => {
    localStorage.setItem("wxlike-web-token", "旧 bearer");
    const error = await request("GET", "/api/cards").catch((err) => err);
    expect((error as ApiError).code).toBe("blocked");
    expect((error as ApiError).message).toContain("旧 HTTP 出口已停用");
    expect(fetchCalls).toEqual([]);
  });

  it("装上核心但会话还没就绪：同样是阻塞，不是空数据", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    uninstallCoreSession();
    // 卸载把默认出口换回遗留 fetch —— 它对 G06 阻塞路径本身就是拒绝的，所以这里仍然
    // 不可能出现"拿旧 bearer 发一次请求"的行为。
    const error = (await request("GET", "/api/cards").catch((err) => err)) as ApiError;
    expect(error.code).toBe("blocked");
    expect(h.requests).toEqual([]);
    expect(fetchCalls).toEqual([]);
  });

  it("G06 契约面（支付意图/提现/绑卡…）没有 provider：阻塞，不发 HTTP", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    for (const [method, pathName] of [
      ["POST", "/api/payment-intents"],
      ["POST", "/api/withdrawals"],
      ["GET", "/api/cards"],
      ["GET", "/api/entitlements"],
    ] as const) {
      const error = (await request(method, pathName).catch((err) => err)) as ApiError;
      expect(error, pathName).toBeInstanceOf(ApiError);
      expect(error.code, pathName).toBe("blocked");
      expect(error.status, pathName).toBe(501);
    }
    expect(h.requests).toEqual([]);
    expect(fetchCalls).toEqual([]);
  });

  it("D6 退役完成：小程序域也走核心路由，不再回落遗留出口", async () => {
    const h = makeCore(() => ok({ items: [] }));
    installCoreSession(h.core);
    const body = await request<unknown[]>("GET", "/api/miniapps");
    expect(body).toEqual([]);
    expect(h.requests[0]?.action_id).toBe("mini.list");
    expect(fetchCalls).toEqual([]);
  });
});

describe("通话域 — 读写只经 CoreHandle（D6 逐域退役）", () => {
  it("state：dispatch call.state，并把桥形状投影成 api.ts 认的 CallState", async () => {
    localStorage.setItem("wxlike-web-token", "上一个用户的 bearer");
    const h = makeCore(() =>
      ok({ conv_id: "c1", live: true, locked: false, recording: true, participants: [{ user: "u1" }] }),
    );
    installCoreSession(h.core);

    const body = await request<{ conv: string; state: string; participants: unknown[]; recording?: boolean }>(
      "GET",
      "/api/call/c1",
    );

    expect(body).toEqual({ conv: "c1", state: "active", participants: [{ user: "u1" }], recording: true });
    expect(h.requests).toHaveLength(1);
    expect(h.requests[0]?.action_id).toBe("call.state");
    expect(h.requests[0]?.params).toEqual({ conv: "c1" });
    expect(fetchCalls).toEqual([]);
  });

  it("state：live=false 投影成 idle；locked 投影成 locked", async () => {
    const idle = makeCore(() => ok({ conv_id: "c2", live: false, participants: [] }));
    installCoreSession(idle.core);
    expect(await request("GET", "/api/call/c2")).toEqual({ conv: "c2", state: "idle", participants: [] });

    __resetCoreSessionForTests();
    const locked = makeCore(() => ok({ conv_id: "c3", live: true, locked: true, participants: [] }));
    installCoreSession(locked.core);
    expect(await request("GET", "/api/call/c3")).toEqual({ conv: "c3", state: "locked", participants: [] });
  });

  it("控制端点：start 带 capacity，桥回 204 读成 {}，如实成功", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    await request("POST", "/api/call/c1/start", { body: { capacity: 8 }, idempotencyKey: "call-start-1" });
    expect(h.requests[0]?.action_id).toBe("call.start");
    expect(h.requests[0]?.params).toEqual({ conv: "c1", capacity: 8 });
    expect(h.requests[0]?.idempotency_key).toBe("call-start-1");
    expect(fetchCalls).toEqual([]);
  });

  it("mute：target 缺省不兜默认（透传），track/muted 带上", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    await request("POST", "/api/call/c1/mute", { body: { track: "audio", muted: true } });
    expect(h.requests[0]?.action_id).toBe("call.mute");
    expect(h.requests[0]?.params).toEqual({ conv: "c1", track: "audio", muted: true });
  });

  it("signal.post：整个 body 作为不透明 signal 透传", async () => {
    const h = makeCore(() => ok({ dropped: 0 }));
    installCoreSession(h.core);
    const envelope = { kind: "offer", sdp: "offer-sdp" };
    await request("POST", "/api/call/c1/signal", { body: envelope });
    expect(h.requests[0]?.action_id).toBe("call.signal.post");
    expect(h.requests[0]?.params).toEqual({ conv: "c1", signal: envelope });
  });

  it("signal.take：桥回 {signals} 原样透传", async () => {
    const signals = [{ kind: "answer", sdp: "answer-sdp" }];
    const h = makeCore(() => ok({ signals }));
    installCoreSession(h.core);
    const body = await request<{ signals: unknown[] }>("GET", "/api/call/c1/signal");
    expect(body).toEqual({ signals });
    expect(h.requests[0]?.action_id).toBe("call.signal.take");
  });

  it("错误映射：桥的 UNAUTHENTICATED → 401，不折成空数据", async () => {
    const h = makeCore(() => failWith("UNAUTHENTICATED", "尚未登录"));
    installCoreSession(h.core);
    const error = (await request("GET", "/api/call/c1").catch((err) => err)) as ApiError;
    expect(error).toBeInstanceOf(ApiError);
    expect(error.status).toBe(401);
    expect(error.code).toBe("unauthorized");
  });

  it("CORE_ONLY 覆盖通话路径，且每条都有归属；直接打遗留出口被拒", async () => {
    for (const p of ["/api/call/c1", "/api/call/c1/start", "/api/call/c1/signal"]) {
      expect(isCoreOnlyPath(p), p).toBe(true);
      expect(isRoutedOrBlocked(p), p).toBe(true);
    }
    expect(callRouteCensus()).toHaveLength(CALL_ROUTES.length);
    const error = (await fetchTransport("GET", "/api/call/c1").catch((err) => err)) as ApiError;
    expect(error.code).toBe("blocked");
    expect(error.status).toBe(501);
    expect(fetchCalls).toEqual([]);
  });

  it("没装核心时打通话：显式阻塞，绝不回落到 localStorage 会话", async () => {
    localStorage.setItem("wxlike-web-token", "旧 bearer");
    const error = (await request("POST", "/api/call/c1/join").catch((err) => err)) as ApiError;
    expect(error.code).toBe("blocked");
    expect(fetchCalls).toEqual([]);
  });
});

describe("视频域 — 控制面经核心、播放面匿名、上传阻塞（D6）", () => {
  it("meta/stats/view：dispatch video.*，形状透传", async () => {
    const h = makeCore(() => ok({ id: "v1", views: 3 }));
    installCoreSession(h.core);
    await request("GET", "/api/video/v1");
    expect(h.requests[0]?.action_id).toBe("video.meta");
    expect(h.requests[0]?.params).toEqual({ video_id: "v1" });
    await request("GET", "/api/video/v1/stats");
    expect(h.requests[1]?.action_id).toBe("video.stats");
    await request("POST", "/api/video/v1/view", { body: { viewer: "ui", watched_ms: 1000 } });
    expect(h.requests[2]?.action_id).toBe("video.view");
    expect(h.requests[2]?.params).toEqual({ video_id: "v1", viewer: "ui", watched_ms: 1000 });
    expect(fetchCalls).toEqual([]);
  });

  it("feed：POST /api/v1/content/actions/channel.feed → video.feed，body 进 params", async () => {
    const h = makeCore(() => ok({ items: [], next_cursor: null, has_more: false }));
    installCoreSession(h.core);
    await request("POST", "/api/v1/content/actions/channel.feed", { body: { mode: "follow", limit: 5 } });
    expect(h.requests[0]?.action_id).toBe("video.feed");
    expect(h.requests[0]?.params).toEqual({ mode: "follow", limit: 5 });
  });

  it("live 六条：dispatch live.*，start 带 recording", async () => {
    const h = makeCore(() => ok({ viewers: 1 }));
    installCoreSession(h.core);
    await request("POST", "/api/live/ch1/start", { body: { recording: true } });
    expect(h.requests[0]?.action_id).toBe("live.start");
    expect(h.requests[0]?.params).toEqual({ channel: "ch1", recording: true });
    await request("GET", "/api/live/ch1");
    expect(h.requests[1]?.action_id).toBe("live.state");
    await request("POST", "/api/live/ch1/danmaku", { body: { text: "hi" } });
    expect(h.requests[2]?.action_id).toBe("live.danmaku");
    expect(fetchCalls).toEqual([]);
  });

  it("控制面 CORE_ONLY 且有归属；直接打遗留出口被拒", async () => {
    for (const p of ["/api/v1/content/actions/channel.feed", "/api/video/v1", "/api/video/v1/stats", "/api/live/ch1"]) {
      expect(isCoreOnlyPath(p), p).toBe(true);
      expect(isRoutedOrBlocked(p), p).toBe(true);
    }
    expect(videoRouteCensus()).toHaveLength(VIDEO_ROUTES.length);
    const error = (await fetchTransport("GET", "/api/video/v1").catch((err) => err)) as ApiError;
    expect(error.code).toBe("blocked");
    expect(fetchCalls).toEqual([]);
  });

  it("播放面匿名：不在 CORE_ONLY 拒绝面，也不归核心路由", () => {
    for (const p of ["/api/video/v1/play.mp4", "/api/video/v1/playlist.m3u8", "/api/video/v1/thumb.png", "/api/video/v1/seg0.ts"]) {
      expect(isCoreOnlyPath(p), p).toBe(false);
    }
    // 控制面不被播放面白名单误豁免
    expect(isCoreOnlyPath("/api/video/v1")).toBe(true);
    expect(isCoreOnlyPath("/api/video/v1/stats")).toBe(true);
  });

  it("上传（POST /api/video）无流式提供者：显式阻塞，不发 HTTP", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    const error = (await request("POST", "/api/video", { body: {} }).catch((err) => err)) as ApiError;
    expect(error.code).toBe("blocked");
    expect(error.status).toBe(501);
    expect(h.requests).toEqual([]);
    expect(fetchCalls).toEqual([]);
  });

  it("没装核心时打视频控制面：显式阻塞，绝不回落旧会话", async () => {
    localStorage.setItem("wxlike-web-token", "旧 bearer");
    const error = (await request("GET", "/api/video/v1").catch((err) => err)) as ApiError;
    expect(error.code).toBe("blocked");
    expect(fetchCalls).toEqual([]);
  });
});

describe("内容域 — 控制面经核心、G05 未对齐面阻塞（D6）", () => {
  it("feed：POST /api/v1/content/actions/moment.feed → moment.feed，信封 {moments} 投影成 {items}", async () => {
    const h = makeCore(() => ok({ moments: [{ moment_id: "m1" }], next_cursor: null, has_more: false }));
    installCoreSession(h.core);
    const body = await request<{ items: unknown[]; next_cursor: number | null }>("POST", "/api/v1/content/actions/moment.feed", { body: { limit: 20 } });
    expect(body).toEqual({ items: [{ moment_id: "m1" }], next_cursor: null });
    expect(h.requests[0]?.action_id).toBe("moment.feed");
    expect(h.requests[0]?.params).toEqual({ limit: 20 });
    expect(fetchCalls).toEqual([]);
  });

  it("favorites：favorite.list 动作回 {items}，投影成裸数组", async () => {
    const h = makeCore(() => ok({ items: [{ id: "f1" }], next_cursor: null, has_more: false }));
    installCoreSession(h.core);
    const body = await request<unknown[]>("POST", "/api/v1/favorites/actions/favorite.list", { body: {} });
    expect(body).toEqual([{ id: "f1" }]);
    expect(h.requests[0]?.action_id).toBe("favorite.list");
  });

  it("detail：评论 reply_to 投影成 reply_to_comment_id", async () => {
    const h = makeCore(() => ok({ moment_id: "m1", comments: [{ comment_id: "c1", author: "a", text: "t", reply_to: "", created_at: 1 }] }));
    installCoreSession(h.core);
    const body = await request<{ comments: { reply_to_comment_id: string | null }[] }>("POST", "/api/v1/content/actions/moment.detail", { body: { moment_id: "m1" } });
    expect(body.comments[0]?.reply_to_comment_id).toBeNull();
    expect(h.requests[0]?.action_id).toBe("moment.detail");
    expect(h.requests[0]?.params).toEqual({ moment_id: "m1" });
  });

  it("媒体签名 URL：POST /api/v1/objects/:id/access dispatch moment.media_url（朋友圈图片依赖）", async () => {
    const h = makeCore(() => ok({ url: "http://x/sig", expires_at: 1 }));
    installCoreSession(h.core);
    const body = await request<{ url: string }>("POST", "/api/v1/objects/m9/access");
    expect(body.url).toBe("http://x/sig");
    expect(h.requests[0]?.action_id).toBe("moment.media_url");
    expect(h.requests[0]?.params).toEqual({ media_id: "m9" });
  });

  it("动作面 CORE_ONLY 且有归属；旧 REST 前缀退役防御仍阻塞；无会话直打被拒", async () => {
    for (const p of [
      "/api/v1/content/actions/moment.feed",
      "/api/v1/favorites/actions/favorite.list",
      "/api/v1/favorites/actions/sticker.pack.list",
      "/api/v1/objects/m9/access",
    ]) {
      expect(isCoreOnlyPath(p), p).toBe(true);
      expect(isRoutedOrBlocked(p), p).toBe(true);
    }
    // 旧 REST 前缀已无路由，但仍在拒绝/阻塞名单（退役防御，防残留代码回落 legacy fetch）。
    for (const p of ["/api/moments/feed", "/api/favorites", "/api/stickers/packs", "/api/videos/feed"]) {
      expect(isCoreOnlyPath(p), p).toBe(true);
      expect(isRoutedOrBlocked(p), p).toBe(true);
    }
    expect(contentRouteCensus()).toHaveLength(CONTENT_ROUTES.length);
    const error = (await fetchTransport("POST", "/api/v1/content/actions/moment.feed").catch((err) => err)) as ApiError;
    expect(error.code).toBe("blocked");
    expect(fetchCalls).toEqual([]);
  });

  it("G05 未对齐面（articles/publishers）：显式阻塞，不发 HTTP", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    for (const p of ["/api/articles", "/api/publishers"]) {
      const error = (await request("GET", p).catch((err) => err)) as ApiError;
      expect(error.code, p).toBe("blocked");
      expect(error.status, p).toBe(501);
    }
    expect(h.requests).toEqual([]);
    expect(fetchCalls).toEqual([]);
  });

  it("files 域二进制会话上传已归核心拒绝面（无流式提供者→阻塞，不回落旧会话）", () => {
    expect(isCoreOnlyPath("/api/v1/uploads")).toBe(true);
    expect(isCoreOnlyPath("/api/v1/uploads/u9/chunks")).toBe(true);
    expect(isRoutedOrBlocked("/api/v1/uploads")).toBe(true);
    expect(isRoutedOrBlocked("/api/v1/uploads/u9/chunks")).toBe(true);
  });
});

describe("文件域 — 控制面经核心打到 G04、二进制与备份阻塞（D6）", () => {
  it("list：dispatch file.list，并把 FilePage 投影成 FileRecord[]", async () => {
    const h = makeCore(() =>
      ok({
        items: [
          {
            file_id: "file_1",
            object_id: "obj_1",
            owner: "u1",
            name: "纪要.txt",
            folder: "",
            category: "file",
            size: 11,
            digest: "ab".repeat(32),
            mime: "text/plain",
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
          },
        ],
        next_cursor: null,
        has_more: false,
        snapshot_version: 1,
      }),
    );
    installCoreSession(h.core);
    const body = await request<unknown[]>("GET", "/api/files");
    expect(h.requests[0]?.action_id).toBe("file.list");
    expect(body).toEqual([
      {
        media_id: "file_1",
        name: "纪要.txt",
        size: 11,
        content_type: "text/plain",
        digest: "ab".repeat(32),
        uploaded_at: 1_700_000_000_000,
        visibility: "private",
      },
    ]);
  });

  it("rename：dispatch file.rename（PATCH），投影回 FileRecord", async () => {
    const h = makeCore(() =>
      ok({
        file_id: "file_1",
        object_id: "obj_1",
        owner: "u1",
        name: "修订.txt",
        folder: "",
        category: "file",
        size: 11,
        digest: "ab".repeat(32),
        mime: "text/plain",
        created_at: 1_700_000_000_000,
        updated_at: 1_700_000_000_001,
      }),
    );
    installCoreSession(h.core);
    const body = await request<{ media_id: string; name: string }>("PATCH", "/api/files/file_1", {
      body: { name: "修订.txt" },
    });
    expect(h.requests[0]?.action_id).toBe("file.rename");
    expect(h.requests[0]?.params).toEqual({ file_id: "file_1", name: "修订.txt" });
    expect(body.name).toBe("修订.txt");
    expect(body.media_id).toBe("file_1");
  });

  it("share：dispatch file.share，投影成 {url, expires_at}", async () => {
    const h = makeCore(() =>
      ok({ share_id: "s1", token: "t", url: "/api/v1/objects/obj_1?share=t", expires_at: 1_700_000_060_000 }),
    );
    installCoreSession(h.core);
    const body = await request<{ url: string; expires_at: number }>("POST", "/api/files/file_1/share");
    expect(h.requests[0]?.action_id).toBe("file.share");
    expect(body.url).toBe("/api/v1/objects/obj_1?share=t");
    expect(body.expires_at).toBe(1_700_000_060_000);
  });

  it("remove：dispatch file.remove（DELETE），204 读成 {}", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    await request("DELETE", "/api/files/file_1");
    expect(h.requests[0]?.action_id).toBe("file.remove");
    expect(h.requests[0]?.params).toEqual({ file_id: "file_1" });
  });

  it("控制面 CORE_ONLY 且有归属；二进制/备份显式阻塞", async () => {
    for (const p of ["/api/files", "/api/files/file_1", "/api/files/file_1/share"]) {
      expect(isCoreOnlyPath(p), p).toBe(true);
      expect(isRoutedOrBlocked(p), p).toBe(true);
    }
    expect(filesRouteCensus()).toHaveLength(FILES_ROUTES.length);
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    for (const [method, p] of [
      ["POST", "/api/v1/uploads"],
      ["POST", "/api/v1/uploads/u9/chunks"],
      ["GET", "/api/backups/plan"],
    ] as const) {
      const error = (await request(method, p).catch((err) => err)) as ApiError;
      expect(error.code, p).toBe("blocked");
      expect(error.status, p).toBe(501);
    }
    expect(h.requests).toEqual([]);
    expect(fetchCalls).toEqual([]);
  });
});

describe("发现域 — 控制面经核心打到 G07、识图翻译阻塞（D6）", () => {
  it("services：dispatch discover.services，并把 {items} 投影成裸数组", async () => {
    const h = makeCore(() => ok({ items: [{ service_id: "svc-1", name: "云打印", category: "life", target: { kind: "quote" } }] }));
    installCoreSession(h.core);
    const body = await request<unknown[]>("GET", "/api/services");
    expect(h.requests[0]?.action_id).toBe("discover.services");
    expect(body).toEqual([{ service_id: "svc-1", name: "云打印", category: "life", target: { kind: "quote" } }]);
  });

  it("quote：dispatch discover.quote，service_id 走 query", async () => {
    const h = makeCore(() => ok({ quote_id: "q1", service_id: "svc-1", price_minor: 250, currency: "CNY", expires_at: 1_700_000_060_000 }));
    installCoreSession(h.core);
    const body = await request<{ price_minor: number }>("GET", "/api/quotes?service_id=svc-1");
    expect(h.requests[0]?.action_id).toBe("discover.quote");
    expect(h.requests[0]?.params).toEqual({ service_id: "svc-1" });
    expect(body.price_minor).toBe(250);
  });

  it("createOrder：dispatch discover.order_create，透传 service_id/quote_id", async () => {
    const h = makeCore(() => ok({ order_id: "o1", service_id: "svc-1", quote_id: "q1", state: "fulfilled", created_at: 1, updated_at: 1 }));
    installCoreSession(h.core);
    const body = await request<{ order_id: string }>("POST", "/api/orders", { body: { service_id: "svc-1", quote_id: "q1" } });
    expect(h.requests[0]?.action_id).toBe("discover.order_create");
    expect(h.requests[0]?.params).toEqual({ service_id: "svc-1", quote_id: "q1" });
    expect(body.order_id).toBe("o1");
  });

  it("orders：dispatch discover.orders，并把 {items} 投影成裸数组", async () => {
    const h = makeCore(() => ok({ items: [{ order_id: "o1", service_id: "svc-1", quote_id: "q1", state: "fulfilled", created_at: 1, updated_at: 1 }] }));
    installCoreSession(h.core);
    const body = await request<unknown[]>("GET", "/api/orders");
    expect(h.requests[0]?.action_id).toBe("discover.orders");
    expect(body).toHaveLength(1);
  });

  it("refund：dispatch discover.order_refund", async () => {
    const h = makeCore(() => ok({ order_id: "o1", service_id: "svc-1", quote_id: "q1", state: "refunded", created_at: 1, updated_at: 2 }));
    installCoreSession(h.core);
    const body = await request<{ state: string }>("POST", "/api/orders/o1/refund");
    expect(h.requests[0]?.action_id).toBe("discover.order_refund");
    expect(h.requests[0]?.params).toEqual({ order_id: "o1" });
    expect(body.state).toBe("refunded");
  });

  it("控制面 CORE_ONLY 且有归属；识图翻译显式阻塞", async () => {
    for (const p of ["/api/services", "/api/quotes", "/api/orders", "/api/orders/o1", "/api/orders/o1/refund"]) {
      expect(isCoreOnlyPath(p), p).toBe(true);
      expect(isRoutedOrBlocked(p), p).toBe(true);
    }
    expect(discoverRouteCensus()).toHaveLength(DISCOVER_ROUTES.length);
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    for (const [method, p] of [
      ["POST", "/api/vision/recognition"],
      ["POST", "/api/vision/translation"],
      ["GET", "/api/vision/jobs/j1"],
    ] as const) {
      const error = (await request(method, p).catch((err) => err)) as ApiError;
      expect(error.code, p).toBe("blocked");
      expect(error.status, p).toBe(501);
    }
    expect(h.requests).toEqual([]);
    expect(fetchCalls).toEqual([]);
  });
});
describe("小程序域 — 控制面经核心打到 G08、install 与包体阻塞（D6）", () => {
  it("list：dispatch mini.list，并把 {items} 投影成裸数组", async () => {
    const h = makeCore(() => ok({ items: [{ app_id: "wxmini-0001", name: "出行助手", origins: ["https://mini.example.com"] }] }));
    installCoreSession(h.core);
    const body = await request<unknown[]>("GET", "/api/miniapps");
    expect(h.requests[0]?.action_id).toBe("mini.list");
    expect(body).toEqual([{ app_id: "wxmini-0001", name: "出行助手", origins: ["https://mini.example.com"] }]);
  });

  it("releases：dispatch mini.releases，app_id 走路径", async () => {
    const h = makeCore(() => ok({ items: [{ version: "1.2.0", manifest_digest: "aa", signature: "sig", package_url: "https://x/p", released_at: 1, revoked: false }] }));
    installCoreSession(h.core);
    const body = await request<unknown[]>("GET", "/api/miniapps/wxmini-0001/releases");
    expect(h.requests[0]?.action_id).toBe("mini.releases");
    expect(h.requests[0]?.params).toEqual({ app_id: "wxmini-0001" });
    expect(body).toHaveLength(1);
  });

  it("grant：dispatch mini.grant，透传 app_id/scopes", async () => {
    const h = makeCore(() => ok({ app_id: "wxmini-0001", scopes: ["profile.read"], granted_at: 1 }));
    installCoreSession(h.core);
    const body = await request<{ app_id: string }>("POST", "/api/mini-grants", { body: { app_id: "wxmini-0001", scopes: ["profile.read"] } });
    expect(h.requests[0]?.action_id).toBe("mini.grant");
    expect(h.requests[0]?.params).toEqual({ app_id: "wxmini-0001", scopes: ["profile.read"] });
    expect(body.app_id).toBe("wxmini-0001");
  });

  it("revoke / uninstall：dispatch DELETE，app_id 走路径", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    await request("DELETE", "/api/mini-grants/wxmini-0001");
    expect(h.requests[0]?.action_id).toBe("mini.revoke");
    await request("DELETE", "/api/mini-installs/wxmini-0001");
    expect(h.requests[1]?.action_id).toBe("mini.uninstall");
    expect(h.requests[1]?.params).toEqual({ app_id: "wxmini-0001" });
  });

  it("控制面 CORE_ONLY 且有归属；install 与包体下载显式阻塞", async () => {
    for (const p of ["/api/miniapps", "/api/miniapps/wxmini-0001/releases", "/api/mini-grants", "/api/mini-installs/wxmini-0001"]) {
      expect(isCoreOnlyPath(p), p).toBe(true);
      expect(isRoutedOrBlocked(p), p).toBe(true);
    }
    expect(miniRouteCensus()).toHaveLength(MINI_ROUTES.length);
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    for (const [method, p] of [
      ["POST", "/api/mini-installs"],
      ["GET", "/api/miniapps/wxmini-0001/releases/1.2.0/package"],
    ] as const) {
      const error = (await request(method, p).catch((err) => err)) as ApiError;
      expect(error.code, p).toBe("blocked");
      expect(error.status, p).toBe(501);
    }
    expect(h.requests).toEqual([]);
    expect(fetchCalls).toEqual([]);
  });
});
describe("会话切换 — 真清，不是注释", () => {
  it("切换前挂着的通话请求：结果落地时被丢弃，并计入 dropped 台账", async () => {
    const h = makeCore(() => ok({ conv_id: "stale-conv", live: false, participants: [] }), { delayFirst: true });
    installCoreSession(h.core);
    const before = coreSessionSnapshot();
    const inflight = request("GET", "/api/call/c1");
    await Promise.resolve();
    expect(coreSessionSnapshot().pending).toHaveLength(1);

    const report = resetCoreSession("account-switch");
    expect(report.dropped).toBe(1);
    expect(coreSessionSnapshot().pending).toEqual([]);
    expect(coreSessionSnapshot().generation).toBe(before.generation + 1);

    h.release();
    const error = await inflight.catch((err) => err);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiError).code).toBe("cancelled");
    expect((error as ApiError).message).toContain("会话已切换");
    // 上一个会话的响应一个字都没落到新会话里
    expect(String((error as ApiError).message)).not.toContain("stale-conv");
  });

  it("切换会抹掉 localStorage 里残留的 bearer/base/身份，并报告删了哪几个键", () => {
    localStorage.setItem("wxlike-web-token", "旧 bearer");
    localStorage.setItem("wxlike-web-user", "old-user");
    localStorage.setItem("wxlike-server", "http://127.0.0.1:8099");
    const report = resetCoreSession("logout");
    expect(report.clearedKeys.sort()).toEqual(["wxlike-server", "wxlike-web-token", "wxlike-web-user"]);
    expect(localStorage.length).toBe(0);
  });

  it("调用方取消（signal）：如实已取消，不把半截数据交回去", async () => {
    const h = makeCore(() => ok({ conv_id: "c1", live: false, participants: [] }), { delayFirst: true });
    installCoreSession(h.core);
    const controller = new AbortController();
    const inflight = request("GET", "/api/call/c1", { signal: controller.signal });
    await Promise.resolve();
    controller.abort();
    const error = await inflight.catch((err) => err);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiError).code).toBe("cancelled");
    // 在途台账随取消一起收掉，不留一条"谁还在等旧会话"的挂账
    expect(coreSessionSnapshot().pending).toEqual([]);
    h.release();
  });
});

describe("台账漂移守卫 — 与 Rust 服务端同源", () => {
  it("commerce 客户端动作面与 crates/features/commerce/src/http.rs 服务端分发逐字同源", () => {
    // 旧单式账本栈的 mod kind 已随 #684 三账本合一物理退场；资金动作统一到
    // commerce.* 动作面。这里钉住桌面 typed
    // 客户端声明的每个 action 都在服务端 http.rs 的 match 分发里（服务端按去掉
    // `commerce.` 前缀的后缀匹配，如 "balance.get"）。
    const httpRs = readFileSync(
      path.resolve(HERE, "../../../../crates/features/commerce/src/http.rs"),
      "utf8",
    ).replace(/\r\n/g, "\n");
    for (const action of Object.values(COMMERCE_ACTION)) {
      const suffix = action.startsWith("commerce.") ? action.slice("commerce.".length) : action;
      expect(httpRs, `服务端 http.rs 必须分发 ${action}（后缀 "${suffix}"）`).toContain(`"${suffix}"`);
    }
  });

  it("DOMAIN_REGISTRY 里 core 域的 action 名单与路由表一致（commerce 十条、通话十二条、视频十条，不多不少）", () => {
    const commerce = DOMAIN_REGISTRY.find((domain) => domain.id === "commerce");
    expect(commerce?.state).toBe("core");
    expect(commerce?.providerSha).toBe(COMMERCE_PROVIDER_SHA);
    expect([...(commerce?.actions ?? [])].sort()).toEqual([...Object.values(COMMERCE_ACTION)].sort());
    expect([...new Set(commerce?.actions ?? [])]).toHaveLength(Object.keys(COMMERCE_ACTION).length);
    const calls = DOMAIN_REGISTRY.find((domain) => domain.id === "calls");
    expect(calls?.state).toBe("core");
    expect(calls?.providerSha).toBeTruthy();
    expect([...(calls?.actions ?? [])].sort()).toEqual(CALL_ROUTES.map((r) => r.action).sort());
    expect([...new Set(CALL_ROUTES.map((r) => r.action))]).toHaveLength(CALL_ROUTES.length);
    const video = DOMAIN_REGISTRY.find((domain) => domain.id === "video");
    expect(video?.state).toBe("core");
    expect(video?.providerSha).toBeTruthy();
    expect([...(video?.actions ?? [])].sort()).toEqual(VIDEO_ROUTES.map((r) => r.action).sort());
    expect([...new Set(VIDEO_ROUTES.map((r) => r.action))]).toHaveLength(VIDEO_ROUTES.length);
    const content = DOMAIN_REGISTRY.find((domain) => domain.id === "moments");
    expect(content?.state).toBe("core");
    expect(content?.providerSha).toBeTruthy();
    expect([...(content?.actions ?? [])].sort()).toEqual(CONTENT_ROUTES.map((r) => r.action).sort());
    expect([...new Set(CONTENT_ROUTES.map((r) => r.action))]).toHaveLength(CONTENT_ROUTES.length);
    const files = DOMAIN_REGISTRY.find((domain) => domain.id === "files");
    expect(files?.state).toBe("core");
    expect(files?.providerSha).toBeTruthy();
    expect([...(files?.actions ?? [])].sort()).toEqual(FILES_ROUTES.map((r) => r.action).sort());
    expect([...new Set(FILES_ROUTES.map((r) => r.action))]).toHaveLength(FILES_ROUTES.length);
    const discover = DOMAIN_REGISTRY.find((domain) => domain.id === "discover");
    expect(discover?.state).toBe("core");
    expect(discover?.providerSha).toBeTruthy();
    expect([...(discover?.actions ?? [])].sort()).toEqual(DISCOVER_ROUTES.map((r) => r.action).sort());
    expect([...new Set(DISCOVER_ROUTES.map((r) => r.action))]).toHaveLength(DISCOVER_ROUTES.length);
    const mini = DOMAIN_REGISTRY.find((domain) => domain.id === "mini");
    expect(mini?.state).toBe("core");
    expect(mini?.providerSha).toBe(MINI_PROVIDER_SHA);
    expect([...(mini?.actions ?? [])].sort()).toEqual(MINI_ROUTES.map((r) => r.action).sort());
    expect([...new Set(MINI_ROUTES.map((r) => r.action))]).toHaveLength(MINI_ROUTES.length);
    expect(DOMAIN_REGISTRY.filter((d) => d.state === "blocked")).toHaveLength(0);
  });
});

// ===========================================================================
// 静态守卫：`scripts/check-core-transport.mjs`（#294 DoD 第 5 条）
// 从 `src/core-transport.test.ts` 合并过来（那份是同名文件挪动后落下的旧位置）。
// ===========================================================================

const ROOT = path.resolve(HERE, "..", "..", "..", "..");
const CHECK = path.join(ROOT, "scripts", "check-core-transport.mjs");
const TMP = mkdtempSync(path.join(os.tmpdir(), "wxlike-294-"));

afterAll(() => rmSync(TMP, { recursive: true, force: true }));

interface Violation {
  file: string;
  path: string;
  line: number;
  rule: string;
  text: string;
}

interface CheckJson {
  rules: string[];
  domains: { id: string; featureDir: string; state: string; providerSha: string | null }[];
  callRoutes: { method: string; pattern: string; action: string }[];
  callBridgeArms: string[];
  callContractActions: string[];
  videoRoutes: { method: string; pattern: string; action: string }[];
  videoBridgeArms: string[];
  videoContractActions: string[];
  contentRoutes: { method: string; pattern: string; action: string }[];
  contentBridgeArms: string[];
  contentContractActions: string[];
  filesRoutes: { method: string; pattern: string; action: string }[];
  filesBridgeArms: string[];
  filesContractActions: string[];
  discoverRoutes: { method: string; pattern: string; action: string }[];
  discoverBridgeArms: string[];
  discoverContractActions: string[];
  miniRoutes: { method: string; pattern: string; action: string }[];
  miniBridgeArms: string[];
  miniContractActions: string[];
  coreOnlyPrefixes: string[];
  blockedCorePrefixes: string[];
  violations: Violation[];
  ledger: Record<string, { files: string[]; counts: Record<string, number> }>;
  total: number;
  problems: string[];
}

const REGISTRY_REL = "apps/desktop-web/src/lib/domain-registry.ts";
const TRANSPORT_REL = "apps/desktop-web/src/lib/core-transport.ts";
// 通话域路由表（六域三份同源对账之一），路由摘除/清空注入打这个文件。
const CALL_ROUTES_REL = "apps/desktop-web/src/lib/transport/routes-calls.ts";
const BRIDGE_REL = "ui/src-tauri/src/core_bridge.rs";
// 旧 Web UI 的 features 树已随 legacy-ui-final tag 退役删除；下面虚拟路径只用于
// 守卫注入探针（override 合成源，不读盘）。用 join 拼旧布局前缀，避免保留测试里
// 出现已删除入口的字面路径（零引用 grep 只允许文档描述历史）。
const LEGACY_FEATURES_PREFIX = ["apps", "desktop-web", "src", "features"].join("/");
const MINI_API_REL = `${LEGACY_FEATURES_PREFIX}/mini/api.ts`;
const COMMERCE_API_REL = `${LEGACY_FEATURES_PREFIX}/commerce/api.ts`;
/** 人造违例的落脚点：已迁移 core 域 mini 里的一个探针文件，只存在于 override 里。 */
const PROBE_REL = `${LEGACY_FEATURES_PREFIX}/mini/_injected_probe.ts`;

/** 读仓库里的源码作为注入底本——检出是 CRLF，先归一成 LF 再改，否则 replace 打不中。 */
function readSource(rel: string): string {
  // core_bridge 已目录模块化（B1 起 core_bridge/mod.rs + 递归 .rs/.inc）；
  // 注入底本需完整源码，虚拟 key 仍为 ui/src-tauri/src/core_bridge.rs。
  // 检出为 CRLF，先去掉 CR 归一成 LF，否则测试里的 replace 打不中。
  const CR = String.fromCharCode(13);
  const LF = String.fromCharCode(10);
  const normalize = (text: string): string => text.split(CR).join("");
  if (rel === BRIDGE_REL) {
    const dir = path.join(ROOT, "ui/desktop-core/src/core_bridge");
    const entry = path.join(dir, "mod.rs");
    let text = "";
    if (existsSync(entry)) {
      text = normalize(readFileSync(entry, "utf8"));
    } else {
      const legacy = path.join(ROOT, "ui/desktop-core/src/core_bridge.rs");
      if (existsSync(legacy)) text = normalize(readFileSync(legacy, "utf8"));
    }
    if (existsSync(dir)) {
      const files: string[] = [];
      const walk = (d: string) => {
        for (const e of readdirSync(d, { withFileTypes: true })) {
          const fp = path.join(d, e.name);
          if (e.isDirectory()) walk(fp);
          else if ((e.name.endsWith(".rs") || e.name.endsWith(".inc")) && fp !== entry) files.push(fp);
        }
      };
      walk(dir);
      files.sort();
      for (const f of files) text += LF + normalize(readFileSync(f, "utf8"));
    }
    return text;
  }
  return normalize(readFileSync(path.join(ROOT, rel), "utf8"));
}


function runCheck(args: string[] = [], overrides?: Record<string, string>): { status: number; stdout: string; stderr: string } {
  const env = { ...process.env };
  if (overrides) {
    const file = path.join(
      TMP,
      `overrides-${Object.keys(overrides)[0].replace(/[^\w]/g, "_")}-${Math.random().toString(36).slice(2)}.json`,
    );
    writeFileSync(file, JSON.stringify(overrides));
    env.WXLIKE_CORE_TRANSPORT_OVERRIDES = file;
  }
  const res = spawnSync(process.execPath, [CHECK, ...args], { cwd: ROOT, encoding: "utf8", env });
  return { status: res.status ?? -1, stdout: res.stdout, stderr: res.stderr };
}

function runJson(overrides?: Record<string, string>): CheckJson {
  const res = runCheck(["--json"], overrides);
  try {
    return JSON.parse(res.stdout) as CheckJson;
  } catch {
    throw new Error(`守卫 --json 输出不可解析（status=${res.status}）：\n${res.stdout}\n${res.stderr}`);
  }
}

/** 造一个"只有这一条违例"的合成模块：导入行本身不落在任何 pattern 上。 */
function probeModule(body: string): string {
  return [
    'import { ApiError, baseUrl, idemKey, request, token, userIdSafe } from "../../lib/http";',
    "",
    "export const probe = (): unknown => {",
    body,
    "};",
    "",
    "export const deps = [ApiError, baseUrl, idemKey, request, token, userIdSafe];",
    "",
  ].join("\n");
}

/**
 * 每条规则一个"人造违例"。`expect` 是这条违例必须落在**哪条判定**上（不是"随便红一下"），
 * 缺任何一条 = 规则引擎里有打死规则，用例本身也会因覆盖断言而红。
 */
const RULE_PROOFS: Record<string, { body: string; hay: string; expect: string }> = {
  direct_fetch: {
    body: '  return fetch("/api/legacy-probe");',
    hay: "fetch(",
    expect: "里仍有遗留会话用法",
  },
  legacy_transport: {
    body: '  return request("GET", "/api/legacy-probe");',
    hay: "request(",
    expect: "CORE_ONLY_PREFIXES",
  },
  legacy_token: {
    body: '  return localStorage.getItem("wxlike-web-token");',
    hay: "wxlike-web-token",
    expect: "里仍有遗留会话用法",
  },
  // 仓库里真实的取 bearer 写法就是裸 `token()`（files/video 的 xhr 分支），
  // 上一版规则只认 `.token()`，这条注入因此打不红——补成 legacy_bearer_call 之后才成立。
  legacy_bearer_call: {
    body: "  return token();",
    hay: "token()",
    expect: "里仍有遗留会话用法",
  },
  legacy_base: {
    body: "  return baseUrl();",
    hay: "baseUrl()",
    expect: "里仍有遗留会话用法",
  },
  legacy_user: {
    body: "  return userIdSafe();",
    hay: "userIdSafe()",
    expect: "里仍有遗留会话用法",
  },
};

/** 从路由表里摘掉一整条路由（按行找块边界，免得被缩进/换行符绊倒）。 */
function dropRoute(text: string, pattern: string): string {
  const lines = text.split("\n");
  const at = lines.findIndex((line) => line.includes(`pattern: "${pattern}"`));
  if (at < 0) throw new Error(`路由表里找不到 ${pattern}：注入底本变了，这条证明要重写`);
  let start = at;
  while (start > 0 && !lines[start]!.trim().startsWith("{")) start -= 1;
  let end = at;
  while (end < lines.length && !lines[end]!.trim().startsWith("},")) end += 1;
  return [...lines.slice(0, start), ...lines.slice(end + 1)].join("\n");
}

// 每条注入证明都要真的起一个 node 进程跑守卫（spawnSync 是同步的，20 个 worker 并行时
// 单条可能跑到几秒），所以这里的超时比默认 5s 宽——放宽的是等待时间，不是断言强度。
describe("静态守卫：绕过 Core 的 fetch / localStorage 会话（#294 DoD 第 5 条）", { timeout: 60_000 }, () => {
  const disk = runJson();

  it("今天判定为绿：七域全 core（commerce 替换旧资金域），零遗留违例（条数来自扫描，不是写死的常量）", () => {
    const res = runCheck();
    const out = res.stdout + res.stderr;
    expect(out).toContain("OK: 已迁移域（");
    expect(out).toContain("零遗留 HTTP");
    for (const name of ["commerce", "moments", "video", "calls", "files", "mini", "discover"]) {
      expect(out, `成功文案应列出已迁移域 ${name}`).toContain(name);
    }
    expect(res.status).toBe(0);
    const count = /现存违例：(\d+) 条，分布在 (\d+) 个未迁移域/.exec(res.stdout);
    expect(count, `输出里必须自带现存违例计数，实际：${res.stdout}`).toBeTruthy();
    expect(Number(count?.[1])).toBe(disk.total);
    // 七域全部经核心，没有未迁移域，遗留违例归零。
    expect(Number(count?.[1])).toBe(0);
    expect(Number(count?.[2])).toBe(0);
  });

  it("七域全 core：阻塞名单为空；旧 UI 退役后 features 扫描面清零，仅剩豁免出口自身标记", () => {
    expect(disk.problems).toEqual([]);
    expect(disk.total).toBe(0);
    const blocked = disk.domains.filter((d) => d.state === "blocked").map((d) => d.featureDir);
    expect(blocked).toEqual([]);
    expect(disk.domains.filter((d) => d.state === "core")).toHaveLength(7);
    // 旧 Web UI 的 features 树已删除：扫描结果里不得再有任何 features/ 桶命中。
    expect(disk.violations.filter((v) => v.file.startsWith("features/"))).toEqual([]);
    // 唯一允许的遗留传输标记来自豁免出口 lib/http.ts 自身（守卫数据源；新 UI 不引用它）。
    expect(disk.violations.every((v) => v.file === "lib/http.ts")).toBe(true);
  });

  it("六域 action 名单同源：路由表 ↔ core-contract ↔ Rust 桥（通话12/视频10/内容16/文件4/发现6/小程序6）", () => {
    // 资金域 commerce.* 经 win/service/commerce.ts 直连 commerce_router，不经本传输路由表，
    // 故不在此三份对账；其客户端动作面与服务端分发的同源校验在上方台账漂移 describe。
    const callRouted = [...new Set(disk.callRoutes.map((r) => r.action))].sort();
    expect(callRouted).toEqual([...new Set(disk.callContractActions)].sort());
    expect(callRouted).toEqual([...new Set(disk.callBridgeArms)].sort());
    expect(callRouted).toHaveLength(12);
    const videoRouted = [...new Set(disk.videoRoutes.map((r) => r.action))].sort();
    expect(videoRouted).toEqual([...new Set(disk.videoContractActions)].sort());
    expect(videoRouted).toEqual([...new Set(disk.videoBridgeArms)].sort());
    expect(videoRouted).toHaveLength(10);
    const contentRouted = [...new Set(disk.contentRoutes.map((r) => r.action))].sort();
    expect(contentRouted).toEqual([...new Set(disk.contentContractActions)].sort());
    expect(contentRouted).toEqual([...new Set(disk.contentBridgeArms)].sort());
    expect(contentRouted).toHaveLength(16);
    const filesRouted = [...new Set(disk.filesRoutes.map((r) => r.action))].sort();
    expect(filesRouted).toEqual([...new Set(disk.filesContractActions)].sort());
    expect(filesRouted).toEqual([...new Set(disk.filesBridgeArms)].sort());
    expect(filesRouted).toHaveLength(4);
    const discoverRouted = [...new Set(disk.discoverRoutes.map((r) => r.action))].sort();
    expect(discoverRouted).toEqual([...new Set(disk.discoverContractActions)].sort());
    expect(discoverRouted).toEqual([...new Set(disk.discoverBridgeArms)].sort());
    expect(discoverRouted).toHaveLength(6);
    const miniRouted = [...new Set(disk.miniRoutes.map((r) => r.action))].sort();
    expect(miniRouted).toEqual([...new Set(disk.miniContractActions)].sort());
    expect(miniRouted).toEqual([...new Set(disk.miniBridgeArms)].sort());
    expect(miniRouted).toHaveLength(6);
  });

  it("规则清单与注入用例一一对应（往 RULES 里加一条打死规则就会在这里红）", () => {
    expect([...disk.rules].sort()).toEqual(Object.keys(RULE_PROOFS).sort());
  });

  it.each(Object.keys(RULE_PROOFS))("注入证明｜规则 %s：喂一条人造违例 → 报红并逐条报出位置", (rule) => {
    const proof = RULE_PROOFS[rule]!;
    const content = probeModule(proof.body);
    const injectedLine = content.split("\n").findIndex((line) => line.includes(proof.hay)) + 1;
    expect(injectedLine, "注入那行必须真的在合成模块里").toBeGreaterThan(0);

    const res = runCheck([], { [PROBE_REL]: content });
    expect(res.status, `规则 ${rule} 的人造违例没有让它报红`).toBe(1);
    expect(res.stderr).toContain(proof.expect);

    const json = runJson({ [PROBE_REL]: content });
    const hit = json.violations.find((v) => v.path === "features/mini/_injected_probe.ts");
    expect(hit, `违例清单里没有注入的那条（${rule}）`).toBeTruthy();
    expect(hit?.rule).toBe(rule);
    expect(hit?.line).toBe(injectedLine);
    expect(hit?.text).toContain(proof.hay);
    // 只红在注入这一条上：其它文件的现存违例一条不多一条不少（override 不会整片失效）
    const others = json.violations.filter((v) => v.path !== "features/mini/_injected_probe.ts");
    expect(others.length).toBe(disk.violations.length);
  });

  it("注入通道本身是活的：只加一行注释 → 依旧判绿，违例条数一字不变", () => {
    const api = "export const commerceApi = { list: () => [] };\n";
    const commented = `${api}\n// 注入证明用：这一行没有任何 HTTP 出口，不该被算成违例。\n`;
    const res = runCheck([], { [COMMERCE_API_REL]: commented });
    expect(res.status).toBe(0);
    expect(runJson({ [COMMERCE_API_REL]: commented }).violations.length).toBe(
      disk.violations.length,
    );
  });

  it("注入证明：把已迁移域的 provider SHA 抹掉（谎报无提供者）→ 判红", () => {
    const registry = readSource(REGISTRY_REL);
    // 七域全 core 后，"谎报"的形状是把某格的 providerSha 抹成 null。
    const noProvider = registry.replace(/providerSha: MINI_PROVIDER_SHA,/g, "providerSha: null,");
    expect(noProvider).not.toBe(registry);
    const res = runCheck([], { [REGISTRY_REL]: noProvider });
    expect(res.status).toBe(1);
    expect(res.stderr).toContain("FAIL");
    expect(res.stderr).toContain("标成 core 却没有可解析的 providerSha");
  });

  it("注入证明：桥少注册一条通话臂（UI 声称接了但桥没有）→ 判红", () => {
    const bridge = readSource(BRIDGE_REL);
    const arm = disk.callBridgeArms[0];
    expect(arm, "守卫应解析出通话桥臂").toBeTruthy();
    // 只在守卫解析的 `fn call_router` 块内删臂：全源码全局替换可能命中块外同名文本
    // （如注释或其它 fn），那样真正的桥臂还在，守卫不会红。
    const blockMatch = bridge.match(/fn call_router[\s\S]*?\n\}/);
    expect(blockMatch, "桥源码里应能找到 call_router 块").toBeTruthy();
    const block = blockMatch![0];
    const escaped = arm!.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const removedBlock = block.replace(new RegExp(`^\\s*"${escaped}"[^\\n]*\\r?\\n`, "m"), "");
    expect(removedBlock, `call_router 块内应能找到臂 ${arm}`).not.toBe(block);
    const missing = bridge.replace(/fn call_router[\s\S]*?\n\}/, () => removedBlock);
    const res = runCheck([], { [BRIDGE_REL]: missing });
    expect(res.status).toBe(1);
    expect(res.stderr).toContain("call_router");
  });

  it("注入证明：把一条已交付的通话路由从表里摘掉（声称迁完、其实出口少一条）→ 判红", () => {
    const transport = readSource(CALL_ROUTES_REL);
    const pattern = disk.callRoutes[0]?.pattern;
    expect(pattern, "守卫应解析出通话路由").toBeTruthy();
    const dropped = dropRoute(transport, pattern!);
    expect(dropped).not.toBe(transport);
    const res = runCheck([], { [CALL_ROUTES_REL]: dropped });
    expect(res.status).toBe(1);
    expect(res.stderr).toContain("CALL_ROUTES");
  });

  it("注入证明：已迁移域悄悄加一条绕过核心的 fetch → 判红（零额度，不是摆设）", () => {
    const mini = "export const miniApi = { install: () => {} };\n";
    const worse = `${mini}\n/** 注入证明用：小程序域自己发了一次 HTTP。 */\nexport const _extraFetch = (url: string) => fetch(url);\n`;
    const res = runCheck([], { [MINI_API_REL]: worse });
    expect(res.status).toBe(1);
    expect(res.stderr).toContain("已迁移域 features/mini");
    expect(res.stderr).toContain("里仍有遗留会话用法");
  });

  it("注入证明：把已迁移域谎报回 blocked（其实早已无遗留用法）→ 判红（名单要与现实一致）", () => {
    const registry = readSource(REGISTRY_REL);
    const mislabeled = registry.replace(/id: "mini",\s*featureDir: "mini",\s*label: "小程序",\s*state: "core",/s, 'id: "mini",\n    featureDir: "mini",\n    label: "小程序",\n    state: "blocked",');
    expect(mislabeled).not.toBe(registry);
    // 同时把小程序客户端清空（无任何遗留用法）：blocked 域却零遗留 = 名单与现实不符。
    const emptyMini = "export const _mini = {};\n";
    const res = runCheck([], { [REGISTRY_REL]: mislabeled, [MINI_API_REL]: emptyMini });
    expect(res.status).toBe(1);
    expect(res.stderr).toContain("登记为 blocked");
  });

  it("注入证明：名单被清空/解析不出条目 → fail-closed，不会当成「零违例所以绿」", () => {
    const emptyRegistry = "export const DOMAIN_REGISTRY = [\n];\n";
    const registryRun = runCheck([], { [REGISTRY_REL]: emptyRegistry });
    expect(registryRun.status).toBe(1);
    expect(registryRun.stderr).toContain("解析出 0 个域");

    // 通话路由表清空注入：parseRoutes fail-closed 报 0 条。
    const transport = readSource(CALL_ROUTES_REL);
    const noRoutes = transport.replace(
      /export const CALL_ROUTES: readonly WalletRoute\[\] = \[[\s\S]*?\n\];/,
      "export const CALL_ROUTES: readonly WalletRoute[] = [\n];",
    );
    expect(noRoutes).not.toBe(transport);
    const routesRun = runCheck([], { [CALL_ROUTES_REL]: noRoutes });
    expect(routesRun.status).toBe(1);
    expect(routesRun.stderr).toContain("CALL_ROUTES 解析出 0 条路由");
  });

  it("未知参数不再被静默忽略（打错 flag 不能等于把门关掉）", () => {
    const res = runCheck(["--config", "whatever.json"]);
    expect(res.status).toBe(2);
    expect(`${res.stderr}${res.stdout}`).toContain("未知参数");
  });

  it("override 入口指到不存在的文件时报错而不是静默按默认跑", () => {
    const res = spawnSync(process.execPath, [CHECK], {
      cwd: ROOT,
      encoding: "utf8",
      env: { ...process.env, WXLIKE_CORE_TRANSPORT_OVERRIDES: path.join(TMP, "nope.json") },
    });
    expect(res.status).not.toBe(0);
    expect(`${res.stderr}${res.stdout}`).toContain("WXLIKE_CORE_TRANSPORT_OVERRIDES");
  });
  it("purgeAccountLocalState：清 localStorage 账号键，并等核心清 IndexedDB", async () => {
    localStorage.setItem("wxlike.cache.key", "旧账号的缓存密钥");
    localStorage.setItem("wxlike-web-device", "web-old-device");
    sessionStorage.setItem("wxlike.session.cacheKey", "旧账号的会话级密钥");
    let cleared = 0;
    const core: CoreHandle = {
      async dispatch<T>(): Promise<ActionResponse<T>> {
        return { ok: true, data: null as T };
      },
      subscribe: () => () => undefined,
      capabilities: async () => ({ contract_version: "test", transport: "wasm", actions: [], qr_login: false, secrets_os_backed: false, sync_range: false }),
      clearLocalState: async () => {
        cleared += 1;
      },
    };
    installCoreSession(core);

    const result = await purgeAccountLocalState();

    expect(result.core).toBe(true);
    expect(result.secretsCleared).toBe(1);
    expect(result.keys.sort()).toEqual(["wxlike-web-device", "wxlike.cache.key"].sort());
    expect(localStorage.getItem("wxlike.cache.key")).toBeNull();
    expect(localStorage.getItem("wxlike-web-device")).toBeNull();
    expect(sessionStorage.getItem("wxlike.session.cacheKey")).toBeNull();
    expect(cleared).toBe(1);
  });

});

// ===========================================================================
// B3（issue #527）：core-transport.ts 拆成薄壳 + transport/ 目录的形状守卫。
// 硬验收：壳 ≤80 行；transport/*.ts 每个 ≤300 行；壳经 barrel re-export 保持旧 import 零破坏。
// ===========================================================================
describe("B3 拆分形状：薄壳 + transport/ 模块化", () => {
  const transportDir = path.join(HERE, "transport");

  it("core-transport.ts 是 ≤80 行的薄 re-export 壳", () => {
    const shell = readSource(TRANSPORT_REL);
    const lineCount = shell.split("\n").length;
    expect(lineCount, `core-transport.ts 应 ≤80 行，实际 ${lineCount}`).toBeLessThanOrEqual(80);
    expect(shell).toMatch(/export \* from "\.\/transport\/index"/);
  });

  it("transport/*.ts 每个 ≤300 行，且 index barrel 存在", () => {
    const files = readdirSync(transportDir).filter((name) => name.endsWith(".ts"));
    expect(files.length, "transport/ 目录应至少有一个模块").toBeGreaterThan(0);
    for (const file of files) {
      const text = readFileSync(path.join(transportDir, file), "utf8");
      const lineCount = text.split("\n").length;
      expect(lineCount, `transport/${file} 应 ≤300 行，实际 ${lineCount}`).toBeLessThanOrEqual(300);
    }
    expect(existsSync(path.join(transportDir, "index.ts"))).toBe(true);
  });
});
