/**
 * #686 旧传输层清理后的桌面核心传输测试（本仓里唯一一份）。
 *
 * ## 上半部分：commerce typed client 只经 CoreHandle/action，永不触碰独立 localStorage
 *
 * 刻意把 `globalThis.fetch` 装成"一调用就红"的探针：旧会话的 `wxlike-web-token`
 * 预先躺在 localStorage 里，只要有任何请求绕过核心去发 HTTP，探针就炸。
 *
 * ## 中段：旧 HTTP 出口已物理删除
 *
 * `lib/http.ts` 与 `transport/routes-*.ts` 删除后，通用 HTTP 形状出口由
 * `coreRoutingTransport()` 显式 blocked（501），绝不回落 fetch；会话代次/清理与
 * 账号本地状态（含核心 clearLocalState）行为保持不变。
 *
 * ## 下半部分：`scripts/check-core-transport.mjs` 不是空转的
 *
 * 用 vitest 跑守卫脚本（口径同 `src/host-config.test.ts` 跑 #158 守卫）。重点是
 * **注入证明**：走脚本 override 入口在内存里换一份文件，断言每条规则真的报红并
 * 报出 `文件:行｜规则`；规则清单从 `--json` 的 `rules` 读，用例与之一一对应。
 */

import { afterAll, afterEach, beforeEach, describe, expect, it } from "vitest";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  ApiError,
  BLOCKED_CORE_PREFIXES,
  __resetCoreSessionForTests,
  coreRoutingTransport,
  coreSessionSnapshot,
  installCoreSession,
  isBlockedPath,
  purgeAccountLocalState,
  resetCoreSession,
  session,
  toApiError,
  uninstallCoreSession,
} from "./core-transport";
import {
  type ActionRequest,
  type ActionResponse,
  type CoreCapabilities,
  type CoreHandle,
  type DomainError,
  type ErrorCode,
} from "../shell/core-contract";
import { createCoreClient } from "../win/service/core-client";
import { COMMERCE_ACTION, createCommerceClient } from "../win/service/commerce";
import { COMMERCE_PROVIDER_SHA, DOMAIN_REGISTRY, MINI_PROVIDER_SHA } from "./domain-registry";

const HERE = path.dirname(fileURLToPath(import.meta.url));

interface Harness {
  core: CoreHandle;
  requests: ActionRequest[];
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
  fetchCalls = [];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    fetchCalls.push(String(input));
    throw new Error(`不该发 HTTP：${String(input)}`);
  }) as typeof fetch;
});

afterEach(() => {
  globalThis.fetch = realFetch;
  __resetCoreSessionForTests();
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

  it("流水金额不猜方向：字符串分（含负号）原样保留，不 Number 化、不翻符号", async () => {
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

  it("401/403 如实映射：核心说不许，就是不许，不折成空载荷", () => {
    for (const [code, status, expected] of [
      ["UNAUTHENTICATED", 401, "unauthorized"],
      ["FORBIDDEN", 403, "forbidden"],
      ["VALIDATION", 400, "bad_request"],
      ["CONFLICT", 409, "conflict"],
      ["RATE_LIMITED", 429, "rate_limited"],
      ["OFFLINE", 0, "network"],
    ] as const) {
      const domainError: DomainError = {
        code,
        message: `server said ${code}`,
        retryable: false,
        request_id: "test",
      };
      const error = toApiError(domainError, "/api/call/c1");
      expect(error, code).toBeInstanceOf(ApiError);
      expect(error.status, code).toBe(status);
      expect(error.code, code).toBe(expected);
      expect(error.message, code).toContain(`server said ${code}`);
    }
  });
});

describe("旧 HTTP 传输层已删除：通用出口显式 blocked，绝不回流 fetch", () => {
  it("未装核心：coreRoutingTransport 抛 blocked/501，不发 fetch", async () => {
    const error = await coreRoutingTransport()("GET", "/api/cards").catch((e) => e);
    expect(error).toBeInstanceOf(ApiError);
    expect((error as ApiError).code).toBe("blocked");
    expect((error as ApiError).status).toBe(501);
    expect(fetchCalls).toEqual([]);
  });

  it("装上核心后任意路径仍显式 blocked：不 dispatch、不发 fetch", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    for (const [method, p] of [
      ["GET", "/api/cards"],
      ["POST", "/api/payment-intents"],
      ["GET", "/api/video/v1"],
      ["GET", "/api/call/c1"],
      ["GET", "/api/services"],
      ["GET", "/api/miniapps"],
    ] as const) {
      const error = await coreRoutingTransport()(method, p).catch((e) => e);
      expect(error, p).toBeInstanceOf(ApiError);
      expect((error as ApiError).code, p).toBe("blocked");
      expect((error as ApiError).status, p).toBe(501);
    }
    expect(h.requests).toEqual([]);
    expect(fetchCalls).toEqual([]);
  });

  it("卸载核心后同样 blocked（无旧 fetch 回落）", async () => {
    const h = makeCore(() => ok({}));
    installCoreSession(h.core);
    uninstallCoreSession();
    const error = await coreRoutingTransport()("GET", "/api/cards").catch((e) => e);
    expect((error as ApiError).code).toBe("blocked");
    expect(h.requests).toEqual([]);
    expect(fetchCalls).toEqual([]);
  });

  it("BLOCKED_CORE_PREFIXES 保留显式阻塞策略，isBlockedPath 命中模板与子路径", () => {
    expect(BLOCKED_CORE_PREFIXES.length).toBeGreaterThan(0);
    for (const p of [
      "/api/payment-intents",
      "/api/withdrawals",
      "/api/cards",
      "/api/entitlements",
      "/api/v1/uploads",
      "/api/vision",
      "/api/mini-installs",
      "/api/miniapps/wxmini-0001/releases/1.2.0/package",
    ]) {
      expect(isBlockedPath(p), p).toBe(true);
    }
    // 控制面路径不在显式阻塞清单（它们同样被通用出口 blocked，但走默认 unsupported 分支）。
    expect(isBlockedPath("/api/call/c1")).toBe(false);
  });

  it("旧传输文件物理删除：http.ts 与五张 routes 表（含 #684 已删 wallet）不存在", () => {
    for (const rel of [
      "http.ts",
      "transport/routes-calls.ts",
      "transport/routes-content.ts",
      "transport/routes-discovery.ts",
      "transport/routes-files.ts",
      "transport/routes-video.ts",
      "transport/routes-wallet.ts",
    ]) {
      expect(existsSync(path.join(HERE, rel)), rel).toBe(false);
    }
  });
});

describe("会话切换 — 真清，不是注释", () => {
  it("resetCoreSession 推进代次、清空在途台账并累计 dropped", () => {
    session.pending.add("req-1");
    const before = coreSessionSnapshot();
    const report = resetCoreSession("account-switch");
    expect(report.dropped).toBe(1);
    expect(coreSessionSnapshot().pending).toEqual([]);
    expect(coreSessionSnapshot().generation).toBe(before.generation + 1);
    expect(coreSessionSnapshot().dropped).toBe(1);
  });

  it("切换会抹掉 localStorage 里残留的 bearer/base/身份，并报告删了哪几个键", () => {
    localStorage.setItem("wxlike-web-token", "旧 bearer");
    localStorage.setItem("wxlike-web-user", "old-user");
    localStorage.setItem("wxlike-server", "http://127.0.0.1:8099");
    const report = resetCoreSession("logout");
    expect(report.clearedKeys.sort()).toEqual(["wxlike-server", "wxlike-web-token", "wxlike-web-user"]);
    expect(localStorage.length).toBe(0);
  });

  it("install/uninstall 只维护核心句柄，不注册任何旧 HTTP fallback", () => {
    const h = makeCore(() => ok({}));
    expect(coreSessionSnapshot().installed).toBe(false);
    installCoreSession(h.core);
    expect(coreSessionSnapshot().installed).toBe(true);
    uninstallCoreSession();
    expect(coreSessionSnapshot().installed).toBe(false);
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
      capabilities: async () => ({
        contract_version: "test",
        transport: "wasm",
        actions: [],
        qr_login: false,
        secrets_os_backed: false,
        sync_range: false,
      }),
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

describe("台账漂移守卫 — 与 Rust 服务端同源", () => {
  it("commerce 客户端动作面与 crates/features/commerce/src/http.rs 服务端分发逐字同源", () => {
    const httpRs = readFileSync(
      path.resolve(HERE, "../../../../crates/features/commerce/src/http.rs"),
      "utf8",
    ).replace(/\r\n/g, "\n");
    for (const action of Object.values(COMMERCE_ACTION)) {
      const suffix = action.startsWith("commerce.") ? action.slice("commerce.".length) : action;
      expect(httpRs, `服务端 http.rs 必须分发 ${action}（后缀 "${suffix}"）`).toContain(`"${suffix}"`);
    }
  });

  it("DOMAIN_REGISTRY：七域全 core，commerce 动作面与 typed client 一致，mini provider SHA 记录", () => {
    const commerce = DOMAIN_REGISTRY.find((domain) => domain.id === "commerce");
    expect(commerce?.state).toBe("core");
    expect(commerce?.providerSha).toBe(COMMERCE_PROVIDER_SHA);
    expect([...(commerce?.actions ?? [])].sort()).toEqual([...Object.values(COMMERCE_ACTION)].sort());
    const mini = DOMAIN_REGISTRY.find((domain) => domain.id === "mini");
    expect(mini?.state).toBe("core");
    expect(mini?.providerSha).toBe(MINI_PROVIDER_SHA);
    expect(DOMAIN_REGISTRY.filter((d) => d.state === "blocked")).toHaveLength(0);
  });
});

// ===========================================================================
// 静态守卫：`scripts/check-core-transport.mjs`（#294 DoD 第 5 条 / #686 旧 HTTP 回流禁止）
// ===========================================================================

const ROOT = path.resolve(HERE, "..", "..", "..", "..");
const CHECK = path.join(ROOT, "scripts", "check-core-transport.mjs");
const TMP = mkdtempSync(path.join(os.tmpdir(), "wxlike-686-"));

afterAll(() => rmSync(TMP, { recursive: true, force: true }));

interface Violation {
  file: string;
  path: string;
  line: number;
  rule: string;
  text: string;
}

interface RegistryParity {
  id: string;
  registryActions: string[];
  contractActions: string[];
  bridgeArms: string[];
}

interface CheckJson {
  rules: string[];
  domains: { id: string; featureDir: string; state: string; providerSha: string | null; actions?: string[] }[];
  registryParity: RegistryParity[];
  blockedCorePrefixes: string[];
  violations: Violation[];
  ledger: Record<string, { files: string[]; counts: Record<string, number> }>;
  total: number;
  problems: string[];
}

const REGISTRY_REL = "apps/desktop-web/src/lib/domain-registry.ts";
const TRANSPORT_REL = "apps/desktop-web/src/lib/core-transport.ts";
const BRIDGE_REL = "ui/src-tauri/src/core_bridge.rs";
// 旧 Web UI 的 features 树已退役删除；下面虚拟路径只用于守卫注入探针（override 合成源，不读盘）。
const LEGACY_FEATURES_PREFIX = ["apps", "desktop-web", "src", "features"].join("/");
const MINI_API_REL = `${LEGACY_FEATURES_PREFIX}/mini/api.ts`;
const COMMERCE_API_REL = `${LEGACY_FEATURES_PREFIX}/commerce/api.ts`;
const PROBE_REL = `${LEGACY_FEATURES_PREFIX}/mini/_injected_probe.ts`;

function readSource(rel: string): string {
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

/** 造一个"只有这一条违例"的合成模块：顶部 import 行是旧模块引用（deleted_transport_import 规则的载体）。 */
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

/** 每条规则一个"人造违例"；expect 是这条违例必须落在的判定文案上。 */
const RULE_PROOFS: Record<string, { body: string; hay: string; expect: string }> = {
  direct_fetch: {
    body: '  return fetch("/api/legacy-probe");',
    hay: "fetch(",
    expect: "里仍有遗留会话用法",
  },
  deleted_transport_import: {
    body: "  return null;",
    hay: "lib/http",
    expect: "禁止重新引入已删除的旧传输模块",
  },
  legacy_transport: {
    body: '  return request("GET", "/api/legacy-probe");',
    hay: "request(",
    expect: "里仍有遗留会话用法",
  },
  legacy_token: {
    body: '  return localStorage.getItem("wxlike-web-token");',
    hay: "wxlike-web-token",
    expect: "里仍有遗留会话用法",
  },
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

describe("静态守卫：旧 HTTP 回流禁止 + 同源名单（#294/#686）", { timeout: 60_000 }, () => {
  const disk = runJson();

  it("今天判定为绿：七域全 core，零遗留违例（条数来自扫描，不是写死的常量）", () => {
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
    expect(Number(count?.[1])).toBe(0);
    expect(Number(count?.[2])).toBe(0);
  });

  it("七域全 core：problems 为空、零违例、无 features 桶命中，旧传输文件物理删除", () => {
    expect(disk.problems).toEqual([]);
    expect(disk.total).toBe(0);
    const blocked = disk.domains.filter((d) => d.state === "blocked").map((d) => d.featureDir);
    expect(blocked).toEqual([]);
    expect(disk.domains.filter((d) => d.state === "core")).toHaveLength(7);
    expect(disk.violations.filter((v) => v.file.startsWith("features/"))).toEqual([]);
    for (const rel of [
      "apps/desktop-web/src/lib/http.ts",
      "apps/desktop-web/src/lib/transport/routes-calls.ts",
      "apps/desktop-web/src/lib/transport/routes-content.ts",
      "apps/desktop-web/src/lib/transport/routes-discovery.ts",
      "apps/desktop-web/src/lib/transport/routes-files.ts",
      "apps/desktop-web/src/lib/transport/routes-video.ts",
      "apps/desktop-web/src/lib/transport/routes-wallet.ts",
    ]) {
      expect(existsSync(path.join(ROOT, rel)), rel).toBe(false);
    }
  });

  it("六域 action 名单同源：DOMAIN_REGISTRY actions ↔ core-contract ↔ Rust 桥（12/10/16/4/6/6）", () => {
    const expected: Record<string, number> = { calls: 12, video: 10, moments: 16, files: 4, discover: 6, mini: 6 };
    for (const [id, n] of Object.entries(expected)) {
      const parity = disk.registryParity.find((p) => p.id === id);
      expect(parity, `缺少 ${id} 对账`).toBeTruthy();
      expect(parity!.registryActions).toEqual([...new Set(parity!.contractActions)].sort());
      expect(parity!.registryActions).toEqual([...new Set(parity!.bridgeArms)].sort());
      expect(parity!.registryActions).toHaveLength(n);
    }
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
    const hit = json.violations.find((v) => v.path === "features/mini/_injected_probe.ts" && v.rule === rule);
    expect(hit, `违例清单里没有注入的那条（${rule}）`).toBeTruthy();
    expect(hit?.line).toBe(injectedLine);
    expect(hit?.text).toContain(proof.hay);
    // 只红在注入文件上：其它文件的现存违例一条不多一条不少（override 不会整片失效）。
    const others = json.violations.filter((v) => v.path !== "features/mini/_injected_probe.ts");
    expect(others.length).toBe(disk.violations.length);
  });

  it("注入通道本身是活的：只加一行注释 → 依旧判绿，违例条数一字不变", () => {
    const api = "export const commerceApi = { list: () => [] };\n";
    const commented = `${api}\n// 注入证明用：这一行没有任何 HTTP 出口，不该被算成违例。\n`;
    const res = runCheck([], { [COMMERCE_API_REL]: commented });
    expect(res.status).toBe(0);
    expect(runJson({ [COMMERCE_API_REL]: commented }).violations.length).toBe(disk.violations.length);
  });

  it("注入证明：把已迁移域的 provider SHA 抹掉（谎报无提供者）→ 判红", () => {
    const registry = readSource(REGISTRY_REL);
    const noProvider = registry.replace(/providerSha: MINI_PROVIDER_SHA,/g, "providerSha: null,");
    expect(noProvider).not.toBe(registry);
    const res = runCheck([], { [REGISTRY_REL]: noProvider });
    expect(res.status).toBe(1);
    expect(res.stderr).toContain("FAIL");
    expect(res.stderr).toContain("标成 core 却没有可解析的 providerSha");
  });

  it("注入证明：桥少注册一条通话臂（UI 声称接了但桥没有）→ 判红", () => {
    const bridge = readSource(BRIDGE_REL);
    const arm = disk.registryParity.find((p) => p.id === "calls")?.bridgeArms[0];
    expect(arm, "守卫应解析出通话桥臂").toBeTruthy();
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
    const mislabeled = registry.replace(
      /id: "mini",\s*featureDir: "mini",\s*label: "小程序",\s*state: "core",/s,
      'id: "mini",\n    featureDir: "mini",\n    label: "小程序",\n    state: "blocked",',
    );
    expect(mislabeled).not.toBe(registry);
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
});

// ===========================================================================
// B3（issue #527）：core-transport.ts 薄壳 + transport/ 目录形状守卫。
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
