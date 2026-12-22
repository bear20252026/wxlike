#!/usr/bin/env node
/**
 * #294（G10）/#686（旧传输层清理）静态守卫：
 *
 * 1. 生产业务模块里"绕过 Core 直接 fetch"、"重新引入已删除的 lib/http.ts 或
 *    transport/routes-*.ts"、"从 localStorage 读会话（bearer/base/身份）"必须被逐条抓到；
 * 2. 旧传输层文件（http.ts、routes-{calls,content,discovery,files,video,wallet}.ts）
 *    必须保持物理删除，禁止回流；
 * 3. 域名单同源：`lib/domain-registry.ts` 的 actions ∩ `shell/core-contract.ts`
 *    的 ACTIONS ∩ `ui/src-tauri/src/core_bridge/` 的桥子路由，漂移即红；
 * 4. 已迁移 core 域零遗留 HTTP 用法；blocked 域必须名实相符；core 域必须记录 providerSha。
 *
 * ## 规则引擎可注入
 *
 * `runChecks(overrides)` 把"读到的源码"当成输入，默认从磁盘读；用例可以只替换其中
 * 一个文件的内容来证明规则**真的可达**（注入证明），而不去改仓库里的文件。
 *
 * `--json` 会把 `rules`（规则名清单）一起吐出来，用例据此逐条喂人造违例并断言它报红，
 * 同时断言"规则清单里的每一条都有对应的注入用例"。
 *
 * 用法：
 *   node scripts/check-core-transport.mjs                 # 人读输出
 *   node scripts/check-core-transport.mjs --json          # 机读（违例逐条带位置）
 *   node scripts/check-core-transport.mjs --emit-baseline # 打印当前债台账（只用来收紧基线）
 */
import fs from "node:fs";
import path from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
export const ROOT = path.resolve(HERE, "..");
const WEB_REL = "apps/desktop-web/src";

export const RULES = {
  direct_fetch: {
    pattern: /\bfetch\s*\(/,
    why: "绕过核心会话直接 fetch（打包宿主里必被 CSP 拦，且不经认证核心会话）",
  },
  deleted_transport_import: {
    pattern:
      /from\s*["'][^"']*(?:lib\/http|transport\/routes-(?:calls|content|discovery|files|video|wallet))[^"']*["']/,
    why: "旧传输层模块（lib/http.ts、transport/routes-*.ts）已在 #686 删除；禁止重新引入旧 HTTP 出口",
  },
  legacy_transport: {
    pattern: /\brequest\s*(<[^>]*>)?\s*\(/,
    why: "仍经遗留公共 transport 的 request() 发请求——旧出口已删除，应改用 win/service typed client",
  },
  legacy_token: {
    pattern: /\.token\(\)|localStorage\.getItem\(\s*"[^"]*(?:token|bearer)[^"]*"|authorization:\s*[`"']Bearer|\bsaveSession\(|\bsetBaseUrl\(/,
    why: "从独立 localStorage 会话里取 bearer（#294 要删的就是这条依赖）",
  },
  legacy_bearer_call: {
    pattern: /\btoken\s*\(\s*\)/,
    why: "直接调用旧 lib/http 的 token() 取独立 localStorage 里的 bearer",
  },
  legacy_base: {
    pattern: /\bbaseUrl\(\)|localStorage\.getItem\(\s*"wxlike-server/,
    why: "服务器地址取自独立 localStorage，而不是核心会话里的那一份",
  },
  legacy_user: {
    pattern: /\buserIdSafe\s*\(\s*\)|\buserId\s*\(\s*\)/,
    why: "界面自己从 localStorage 取用户身份，而不是读核心会话投影",
  },
};

/** 已经整体走 CoreHandle 的 shell 域：一条遗留用法都不许有。 */
export const SHELL_CORE_DIRS = new Set(["auth", "chat", "contacts", "search", "settings"]);

/** #686 已物理删除的旧传输层文件；守卫显式禁止它们回流（含 #684 已删的 wallet 路由）。 */
export const DELETED_MODULES = [
  "apps/desktop-web/src/lib/http.ts",
  "apps/desktop-web/src/lib/transport/routes-calls.ts",
  "apps/desktop-web/src/lib/transport/routes-content.ts",
  "apps/desktop-web/src/lib/transport/routes-discovery.ts",
  "apps/desktop-web/src/lib/transport/routes-files.ts",
  "apps/desktop-web/src/lib/transport/routes-video.ts",
  "apps/desktop-web/src/lib/transport/routes-wallet.ts",
];

/**
 * 债台账：未迁移域的现存违例，实测于 `--emit-baseline`。
 * 每个域的 provider 落地后，删掉对应条目并把域改成 core；条数变少要同时把这里降下来。
 */
export const DEBT_BASELINE = {};

const CONFIG_SOURCES = [
  "apps/desktop-web/src/lib/domain-registry.ts",
  "apps/desktop-web/src/lib/core-transport.ts",
  "apps/desktop-web/src/shell/core-contract.ts",
  "ui/src-tauri/src/core_bridge.rs",
];

function normalize(text) {
  return text.replace(/\r\n/g, "\n");
}

/**
 * core_bridge 源码装配（Batch B1 起目录模块化）：
 * 入口 `core_bridge/mod.rs` + 递归收集 `core_bridge/` 下全部 `.rs`/`.inc`。
 * 虚拟 key 仍保留为 `ui/src-tauri/src/core_bridge.rs`，以兼容既有 override 注入与断言文案。
 */
function readBridgeSource() {
  const dir = path.join(ROOT, "ui/desktop-core/src/core_bridge");
  const entry = path.join(dir, "mod.rs");
  let text = "";
  if (fs.existsSync(entry)) {
    text += normalize(fs.readFileSync(entry, "utf8"));
  } else {
    const legacy = path.join(ROOT, "ui/desktop-core/src/core_bridge.rs");
    if (fs.existsSync(legacy)) text += normalize(fs.readFileSync(legacy, "utf8"));
  }
  if (fs.existsSync(dir)) {
    const files = [];
    const walk = (d) => {
      for (const e of fs.readdirSync(d, { withFileTypes: true })) {
        const p = path.join(d, e.name);
        if (e.isDirectory()) {
          walk(p);
        } else if ((e.name.endsWith(".rs") || e.name.endsWith(".inc")) && p !== entry) {
          files.push(p);
        }
      }
    };
    walk(dir);
    files.sort();
    for (const f of files) text += "\n" + normalize(fs.readFileSync(f, "utf8"));
  }
  return text;
}

/** 默认输入：磁盘上现在这些文件。 */
function readDefaultSources() {
  const sources = new Map();
  for (const rel of CONFIG_SOURCES) {
    if (rel === "ui/src-tauri/src/core_bridge.rs") {
      sources.set(rel, readBridgeSource());
      continue;
    }
    const abs = path.join(ROOT, rel);
    if (fs.existsSync(abs)) {
      sources.set(rel, normalize(fs.readFileSync(abs, "utf8")));
    } else sources.set(rel, "");
  }
  const base = path.join(ROOT, WEB_REL);
  if (fs.existsSync(base)) {
    for (const rel of walkFiles(base)) {
      sources.set(`${WEB_REL}/${rel}`, normalize(fs.readFileSync(path.join(base, rel), "utf8")));
    }
  }
  return sources;
}

function* walkFiles(dir, prefix = "") {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const abs = path.join(dir, entry.name);
    const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
    if (entry.isDirectory()) {
      yield* walkFiles(abs, rel);
      continue;
    }
    if (!/\.(ts|tsx)$/.test(entry.name)) continue;
    if (/\.test\.(ts|tsx)$/.test(entry.name)) continue;
    if (/(^|\/)(tests?|__fixtures__|fixture[s]?(\/|$))/i.test(rel)) continue;
    yield rel;
  }
}

// ---------------------------------------------------------------------------
// 从源码里取回名单（不在脚本里维护第二份常量）
// ---------------------------------------------------------------------------

/** 解析 domain-registry.ts 里的 action 常量数组（ACTIONS.x 或字面量）。 */
function parseActionConstants(text, contract) {
  const map = new Map();
  for (const m of text.matchAll(/const\s+(\w+)\s*=\s*\[([\s\S]*?)\]\s*as const/g)) {
    const actions = [];
    for (const item of m[2].matchAll(/"([^"]+)"|ACTIONS\.(\w+)/g)) {
      if (item[1]) actions.push(item[1]);
      else if (item[2]) actions.push(contract[item[2]] ?? `#unresolved:ACTIONS.${item[2]}`);
    }
    map.set(m[1], actions);
  }
  return map;
}

function parseDomainRegistry(text, problems, actionConstants) {
  if (!text) {
    problems.push("缺少 domain-registry.ts：本守卫的域名单来源断了");
    return [];
  }
  const block = text.match(/export const DOMAIN_REGISTRY[\s\S]*?\n\];/);
  if (!block) {
    problems.push("domain-registry.ts 里找不到 DOMAIN_REGISTRY 数组：无法核对域状态");
    return [];
  }
  // providerSha 允许写成常量引用（`providerSha: WALLET_PROVIDER_SHA`），这里解析回字面量。
  const constants = new Map(
    [...text.matchAll(/const\s+(\w+)\s*(?::\s*string\s*)?=\s*"([^"]+)"/g)].map((m) => [m[1], m[2]]),
  );
  const entries = [];
  // 条目以两空格缩进的 `},` 收尾，避免被 reason 模板字符串里的 `}` 提前截断。
  for (const match of block[0].matchAll(/\{\s*id:\s*"([^"]+)"[\s\S]*?\n\s*\},/g)) {
    const raw = match[0];
    const featureDir = raw.match(/featureDir:\s*"([^"]+)"/)?.[1] ?? null;
    const state = raw.match(/state:\s*"([^"]+)"/)?.[1] ?? null;
    const shaToken = raw.match(/providerSha:\s*(null|"[^"]+"|[A-Za-z_]\w*)/)?.[1] ?? null;
    const providerSha =
      shaToken === null || shaToken === "null"
        ? null
        : shaToken.startsWith('"')
          ? shaToken.slice(1, -1)
          : constants.get(shaToken) ?? `?unresolved:${shaToken}`;
    const actionsToken = raw.match(/actions:\s*([A-Za-z_]\w*)/)?.[1] ?? null;
    const actions = actionsToken ? (actionConstants.get(actionsToken) ?? []) : [];
    if (!featureDir || !state) {
      problems.push(`DOMAIN_REGISTRY 有条目缺 featureDir/state：${match[1]}`);
      continue;
    }
    entries.push({ id: match[1], featureDir, state, providerSha, actions });
  }
  if (entries.length === 0) problems.push("DOMAIN_REGISTRY 解析出 0 个域：规则会空转，故 fail-closed");
  return entries;
}

function parseStringArray(text, name, label, problems) {
  if (!text) {
    problems.push(`${label}：文件缺失，读不到 ${name}`);
    return [];
  }
  const block = text.match(new RegExp(`(?:export )?const ${name}[^=]*=\\s*\\[([\\s\\S]*?)\\];`));
  if (!block) {
    problems.push(`${label} 里找不到 ${name}：这条显式阻塞名单消失了`);
    return [];
  }
  return [...block[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]);
}

function parseContractActions(text, problems) {
  if (!text) {
    problems.push("core-contract.ts 缺失：action id 的来源断了");
    return {};
  }
  const block = text.match(/export const ACTIONS\s*=\s*\{([\s\S]*?)\}\s*as const/);
  if (!block) {
    problems.push("core-contract.ts 里找不到 ACTIONS：action id 的来源断了");
    return {};
  }
  return Object.fromEntries([...block[1].matchAll(/(\w+):\s*"([^"]+)"/g)].map((m) => [m[1], m[2]]));
}

/**
 * 已迁移域的同源对账配置。#686 后 UI 侧 action 名单来自 domain-registry.ts 的
 * actions 常量（旧 routes-* 路由表已删）；这里仍与契约 ACTIONS、桥子路由三份对账。
 */
const MIGRATED_DOMAINS = [
  {
    id: "calls",
    actionPrefix: "call.",
    routerName: "call_router",
    registryLabel: "DOMAIN_REGISTRY 的 CALL_ACTIONS",
    contractLabel: "core-contract 的 ACTIONS.call*",
    bridgeLabel: "core_bridge.rs 的 call_router",
  },
  {
    id: "video",
    actionPrefixes: ["video.", "live."],
    routerName: "video_router",
    registryLabel: "DOMAIN_REGISTRY 的 VIDEO_ACTIONS",
    contractLabel: "core-contract 的 ACTIONS.video*/live*",
    bridgeLabel: "core_bridge.rs 的 video_router",
  },
  {
    id: "moments",
    actionPrefixes: ["moment.", "favorite.", "report.", "sticker."],
    routerName: "content_router",
    registryLabel: "DOMAIN_REGISTRY 的 CONTENT_ACTIONS",
    contractLabel: "core-contract 的 ACTIONS.moment*/favorite*/report*/sticker*",
    bridgeLabel: "core_bridge.rs 的 content_router",
  },
  {
    id: "files",
    actionPrefix: "file.",
    routerName: "files_router",
    registryLabel: "DOMAIN_REGISTRY 的 FILES_ACTIONS",
    contractLabel: "core-contract 的 ACTIONS.file*",
    bridgeLabel: "core_bridge.rs 的 files_router",
  },
  {
    id: "discover",
    actionPrefix: "discover.",
    routerName: "discover_router",
    registryLabel: "DOMAIN_REGISTRY 的 DISCOVER_ACTIONS",
    contractLabel: "core-contract 的 ACTIONS.discover*",
    bridgeLabel: "core_bridge.rs 的 discover_router",
  },
  {
    id: "mini",
    actionPrefix: "mini.",
    routerName: "mini_router",
    registryLabel: "DOMAIN_REGISTRY 的 MINI_ACTIONS",
    contractLabel: "core-contract 的 ACTIONS.mini*",
    bridgeLabel: "core_bridge.rs 的 mini_router",
  },
];

function domainPrefixes(cfg) {
  return cfg.actionPrefixes ?? [cfg.actionPrefix];
}

function parseBridgeArms(text, problems, domain) {
  const { routerName } = domain;
  if (!text) {
    problems.push(`core_bridge.rs 缺失：无法核对桥真实注册的 ${routerName} 臂`);
    return [];
  }
  const block = text.match(new RegExp(`fn ${routerName}[\\s\\S]*?\\n\\}`));
  if (!block) {
    problems.push(`core_bridge.rs 里找不到 ${routerName}：桥的 ${routerName} 臂无法核对`);
    return [];
  }
  const alt = domainPrefixes(domain)
    .map((p) => p.replace(/\./g, "\\."))
    .join("|");
  const armRe = new RegExp(`"((?:${alt})[\\w.]+)"`, "g");
  return [...block[0].matchAll(armRe)].map((m) => m[1]);
}

// ---------------------------------------------------------------------------
// 扫描 + 规则
// ---------------------------------------------------------------------------

function scan(sources) {
  const found = [];
  const byDir = new Map();
  for (const [rel, text] of sources) {
    if (!rel.startsWith(`${WEB_REL}/`)) continue;
    const file = rel.slice(`${WEB_REL}/`.length);
    const top = file.split("/")[0];
    const dir = top === "features" ? `features/${file.split("/")[1]}` : file;
    // 遗留会话/transport 规则只在确实从已删除的旧模块引了符号时才启用，
    // 避免把无关的 `request()`（如 Notification 权限）误判成旧出口。
    const legacyImports = [
      ...text.matchAll(
        /import\s*(?:type\s*)?\{([^}]*)\}\s*from\s*"[^"]*(?:lib\/http|transport\/routes-)[^"]*"/g,
      ),
    ].map((m) => m[1]);
    const dynamicLegacyImport = /import\(\s*"[^"]*(?:lib\/http|transport\/routes-)[^"]*"\s*\)/.test(text);
    const imports = (symbol) => legacyImports.some((clause) => new RegExp(`\\b${symbol}\\b`).test(clause));
    const gate = {
      legacy_transport: imports("request") || dynamicLegacyImport,
      legacy_user: imports("userIdSafe") || imports("userId"),
      legacy_bearer_call: imports("token") || dynamicLegacyImport,
    };
    text.split("\n").forEach((line, index) => {
      const trimmed = line.trim();
      if (trimmed.startsWith("//") || trimmed.startsWith("/*") || trimmed.startsWith("*")) return;
      for (const [rule, spec] of Object.entries(RULES)) {
        if (!spec.pattern.test(line)) continue;
        if (gate[rule] === false) continue;
        const hit = { file: dir, path: file, line: index + 1, rule, text: trimmed.slice(0, 120) };
        found.push(hit);
        byDir.set(dir, [...(byDir.get(dir) ?? []), hit]);
      }
    });
  }
  const byDomain = new Map();
  for (const hit of found) {
    const dir = hit.file.startsWith("features/") ? hit.file.slice("features/".length).split("/")[0] : null;
    if (!dir) continue;
    const bucket = byDomain.get(dir) ?? {};
    bucket[hit.rule] = (bucket[hit.rule] ?? 0) + 1;
    byDomain.set(dir, bucket);
  }
  return { found, byDir, byDomain };
}

/**
 * 全部判定。`overrides` 用仓库根相对路径覆盖单个文件内容（注入证明用），
 * 其余仍从磁盘读——所以被注入的那条规则红，别的规则照旧，不会整片失效。
 */
export function runChecks(overrides = {}) {
  const sources = readDefaultSources();
  for (const [rel, text] of Object.entries(overrides)) {
    sources.set(
      rel.startsWith(`${WEB_REL}/`) || rel.startsWith("apps/") || rel.startsWith("ui/")
        ? rel
        : `${WEB_REL}/${rel}`,
      normalize(text),
    );
  }

  const problems = [];
  const notes = [];
  const registryText = sources.get("apps/desktop-web/src/lib/domain-registry.ts") ?? "";
  const contract = parseContractActions(sources.get("apps/desktop-web/src/shell/core-contract.ts") ?? "", problems);
  const actionConstants = parseActionConstants(registryText, contract);
  const domains = parseDomainRegistry(registryText, problems, actionConstants);
  const bridgeText = sources.get("ui/src-tauri/src/core_bridge.rs") ?? "";
  // 显式阻塞名单保留在精简后的 transport/routing.ts；守卫合并读取 transport 目录。
  let transportText = sources.get("apps/desktop-web/src/lib/core-transport.ts") ?? "";
  for (const [rel, text] of sources) {
    if (rel.startsWith("apps/desktop-web/src/lib/transport/") && rel.endsWith(".ts")) {
      transportText += `\n${text}`;
    }
  }
  const blockedCorePrefixes = parseStringArray(transportText, "BLOCKED_CORE_PREFIXES", "transport/routing.ts", problems);

  // 三份名单同源：domain-registry actions ↔ 契约 ACTIONS ↔ 桥子路由。
  const registryParity = MIGRATED_DOMAINS.map((cfg) => {
    const domain = domains.find((d) => d.id === cfg.id);
    const registryActions = [...new Set(domain?.actions ?? [])].sort();
    const prefixes = domainPrefixes(cfg);
    const contractActions = Object.values(contract)
      .filter((id) => prefixes.some((p) => id.startsWith(p)))
      .sort();
    const bridgeArms = [...new Set(parseBridgeArms(bridgeText, problems, cfg))].sort();
    return { cfg, registryActions, contractActions, bridgeArms };
  });

  const { found, byDir, byDomain } = scan(sources);

  /** (a) 旧 HTTP 出口零回流：生产代码禁止直接 fetch、禁止重新引入已删模块；文件必须保持删除。 */
  {
    const fetchHits = found.filter((h) => h.rule === "direct_fetch");
    if (fetchHits.length > 0) {
      problems.push(
        `生产代码禁止直接 fetch（旧 HTTP 出口已删除）：${fetchHits.map((h) => `${h.path}:${h.line}`).join(", ")}`,
      );
    }
    const reimportHits = found.filter((h) => h.rule === "deleted_transport_import");
    if (reimportHits.length > 0) {
      problems.push(
        `禁止重新引入已删除的旧传输模块：${reimportHits.map((h) => `${h.path}:${h.line}`).join(", ")}`,
      );
    }
    for (const rel of DELETED_MODULES) {
      if (fs.existsSync(path.join(ROOT, rel))) {
        problems.push(`旧传输层文件必须保持删除（#686）：${rel}`);
      }
    }
  }

  /** (b) 已走核心的 shell 域不许碰遗留 transport/遗留会话（一条都不许）。 */
  for (const dir of SHELL_CORE_DIRS) {
    const hits = byDomain.get(dir) ?? {};
    if (Object.keys(hits).length > 0) {
      problems.push(`shell 域 features/${dir} 本应只用 CoreHandle，却碰了遗留出口：${JSON.stringify(hits)}`);
    }
  }

  /** (c) 每个有遗留用法的 feature 目录都必须在注册表里有说法。 */
  {
    const known = new Set([...domains.map((d) => d.featureDir), ...SHELL_CORE_DIRS]);
    for (const dir of new Set([...byDomain.keys()])) {
      if (!known.has(dir)) {
        problems.push(`features/${dir} 有遗留 HTTP/fetch 用法，却没登记在 DOMAIN_REGISTRY 里：新增域必须先说清它的 provider`);
      }
    }
  }

  /** (d) 已迁移 core 域零额度（含 legacy_transport，旧 request() 也不许回流）。 */
  const coreDomains = domains.filter((d) => d.state === "core");
  const blockedDomains = domains.filter((d) => d.state === "blocked");
  for (const domain of coreDomains) {
    const hits = { ...(byDomain.get(domain.featureDir) ?? {}) };
    if (Object.keys(hits).length > 0) {
      problems.push(
        `已迁移域 features/${domain.featureDir}（${domain.id}，provider ${domain.providerSha ?? "?"}）里仍有遗留会话用法：` +
          Object.entries(hits).map(([rule, n]) => `${rule}×${n}`).join(", "),
      );
      for (const hit of byDir.get(`features/${domain.featureDir}`) ?? []) {
        problems.push(`  ↳ ${hit.path}:${hit.line} ${hit.rule}｜${RULES[hit.rule].why}`);
      }
    }
  }

  /** (e) blocked 域名不副实：登记成阻塞、实际早已没有遗留用法 = 名单与现实不符。 */
  for (const domain of blockedDomains) {
    if (!byDomain.has(domain.featureDir)) {
      problems.push(
        `features/${domain.featureDir}（${domain.id}）登记为 blocked，但它生产代码里没有任何遗留 HTTP 用法：` +
          `要么它已经迁走（改成 core 并记录 provider SHA），要么这条登记是空占位`,
      );
    }
  }

  /** (f) 标 core 却不记录 provider SHA = 卡面"消费者记录该 SHA"没落地。 */
  for (const domain of coreDomains) {
    if (!domain.providerSha || domain.providerSha.startsWith("?unresolved")) {
      problems.push(`域 ${domain.id} 标成 core 却没有可解析的 providerSha（${domain.providerSha ?? "null"}）：#294 要求消费方记录提供者 SHA`);
    }
  }

  /** (g) 三份名单同源（registry actions ↔ 契约 ACTIONS ↔ 桥子路由）。 */
  {
    const cmp = (label, a, b, bLabel) => {
      const missing = b.filter((x) => !a.includes(x));
      const extra = a.filter((x) => !b.includes(x));
      if (missing.length || extra.length) {
        problems.push(`${label} 与 ${bLabel} 不一致：只在 ${label} 有 = [${extra.join(", ")}]；只在 ${bLabel} 有 = [${missing.join(", ")}]`);
      }
    };
    for (const { cfg, registryActions, contractActions, bridgeArms } of registryParity) {
      cmp(cfg.registryLabel, registryActions, contractActions, cfg.contractLabel);
      cmp(cfg.contractLabel, contractActions, bridgeArms, cfg.bridgeLabel);
      const unresolved = registryActions.filter((a) => a.includes("unresolved"));
      if (unresolved.length > 0) {
        problems.push(`${cfg.registryLabel} 有 action 解析不出 id：${unresolved.join(", ")}`);
      }
    }
  }

  /** (i) 债台账：blocked 域的违例文件集合与条数必须与基线完全一致（只许降不许升）。 */
  const ledger = {};
  for (const [dir, expected] of Object.entries(DEBT_BASELINE)) {
    const hits = byDomain.get(dir) ?? {};
    const got = {
      files: [...new Set((byDir.get(`features/${dir}`) ?? []).map((h) => h.path))].sort(),
      counts: { ...hits },
    };
    ledger[dir] = got;
    const sameFiles = JSON.stringify([...expected.files].sort()) === JSON.stringify(got.files);
    const sameCounts =
      Object.entries(expected.counts).every(([rule, n]) => (got.counts[rule] ?? 0) === n) &&
      Object.entries(got.counts).every(([rule, n]) => (expected.counts[rule] ?? 0) === n);
    if (!sameFiles || !sameCounts) {
      problems.push(
        `债台账漂移：features/${dir} 期望 文件=${JSON.stringify(expected.files)} 条数=${JSON.stringify(expected.counts)}，` +
          `实际 文件=${JSON.stringify(got.files)} 条数=${JSON.stringify(got.counts)}。` +
          `只允许变好——迁完就把这条删掉并把域改成 core，别加新违例。`,
      );
    }
  }
  const total = Object.values(ledger).reduce((sum, d) => sum + Object.values(d.counts).reduce((s, n) => s + n, 0), 0);
  notes.push(`现存违例：${total} 条，分布在 ${Object.keys(DEBT_BASELINE).length} 个未迁移域（已迁移域额度 0）`);
  notes.push(`旧 HTTP 传输层（lib/http.ts + routes-* 六表）保持删除；显式阻塞前缀 ${blockedCorePrefixes.length} 条，通用出口一律 blocked/501`);
  for (const { cfg, registryActions } of registryParity) {
    notes.push(`${cfg.id} 出口归属：registry actions ${registryActions.length} 条 ↔ 契约 ↔ ${cfg.routerName} 三份同源`);
  }

  return {
    problems,
    notes,
    domains,
    registryParity,
    blockedCorePrefixes,
    violations: found,
    ledger,
    total,
  };
}

/**
 * `WXLIKE_CORE_TRANSPORT_OVERRIDES=<json>`：`{"相对路径": "该文件的新内容"}`。
 * 只用于让**用例**能注入一份改过的源码来证明规则可达（注入红），不落盘、不改仓库文件。
 */
function readOverridesFromEnv() {
  const file = process.env.WXLIKE_CORE_TRANSPORT_OVERRIDES;
  if (!file) return {};
  if (!fs.existsSync(file)) {
    throw new Error(`WXLIKE_CORE_TRANSPORT_OVERRIDES 指向的文件不存在：${file}`);
  }
  return JSON.parse(fs.readFileSync(file, "utf8"));
}

// ---------------------------------------------------------------------------
// CLI
// ---------------------------------------------------------------------------

function main() {
  const argv = process.argv.slice(2);
  const KNOWN_FLAGS = ["--json", "--emit-baseline"];
  const unknownFlags = argv.filter((a) => a.startsWith("-") && !KNOWN_FLAGS.includes(a));
  if (unknownFlags.length > 0) {
    console.error(`FAIL: 未知参数 ${unknownFlags.join(" ")}；本脚本只认 ${KNOWN_FLAGS.join(" ")}`);
    process.exit(2);
  }
  const result = runChecks(readOverridesFromEnv());
  const payload = {
    rules: Object.keys(RULES),
    domains: result.domains.map((d) => ({ ...d, violations: result.ledger[d.featureDir]?.counts ?? {} })),
    registryParity: result.registryParity.map(({ cfg, registryActions, contractActions, bridgeArms }) => ({
      id: cfg.id,
      registryActions,
      contractActions,
      bridgeArms,
    })),
    blockedCorePrefixes: result.blockedCorePrefixes,
    violations: result.violations,
    ledger: result.ledger,
    total: result.total,
    problems: result.problems,
  };
  if (argv.includes("--emit-baseline")) {
    console.log(JSON.stringify(result.ledger, null, 2));
    process.exit(result.problems.length > 0 ? 1 : 0);
  }
  if (argv.includes("--json")) {
    console.log(JSON.stringify(payload, null, 2));
    process.exit(result.problems.length > 0 ? 1 : 0);
  }
  for (const line of result.notes) console.log(`  · ${line}`);
  if (result.problems.length > 0) {
    console.error(`FAIL: scripts/check-core-transport.mjs 发现 ${result.problems.length} 个问题：`);
    for (const p of result.problems) console.error(`  ✗ ${p}`);
    process.exit(1);
  }
  const core = result.domains.filter((d) => d.state === "core").map((d) => d.id);
  console.log(
    `OK: 已迁移域（${core.join("/") || "无"}）零遗留 HTTP；旧 HTTP 出口保持删除；action 名单三份同源`,
  );
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main();
}
