#!/usr/bin/env node
/**
 * 锁策略单一来源守卫（第六轮：编译期 codegen；第七轮 A3：校验收敛到共享 validate.mjs）。
 *
 * 唯一事实源：`contracts/lock-policy.json`（version=1 / allow=23 / deny=9 / deny_prefixes=2）。
 * 唯一语义校验器：`scripts/lock-policy/validate.mjs`（Rust build.rs 与 TS gen 脚本同源调用）。
 *
 * 本脚本是**额外守卫**（不是唯一防线，也不再自带一套形状/交集/空串规则）：
 * 1. 调用共享校验器 validate.mjs 做语义校验，并冻结条数 23/9/2；
 * 2. Rust codegen 已生效：build.rs 确实调用共享校验器、自身无第二份规则表、
 *    dispatch.rs 只 include 生成物、无运行时解析残留、lock_policy() 无硬编码 action、
 *    全 Rust 源码不硬编码 deny 文案；
 * 3. TS gen 脚本 import 同一个 loadAndValidate、不自带第二份规则表；
 * 4. 前端 shell codegen（`apps/desktop-web/src/generated/`）由并行前端轮落地；
 *    默认仅 WARN（`--strict-frontend` 转失败），避免误伤并行 WIP。
 *
 * 独立运行：`node scripts/check-lock-policy.mjs`（仓库根目录）。
 * 退出码：Rust/共享校验/冻结条数硬失败 → 非 0；`--strict-frontend` 下前端未迁移 → 非 0。
 */

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";
import { loadAndValidate } from "./lock-policy/validate.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const POLICY_PATH = path.join(ROOT, "contracts", "lock-policy.json");
const VALIDATOR_PATH = path.join(ROOT, "scripts", "lock-policy", "validate.mjs");
const RUST_MANIFEST_DIR = path.join(ROOT, "ui", "desktop-core");
const RUST_SRC = path.join(RUST_MANIFEST_DIR, "src");
const DISPATCH_INC = path.join(RUST_SRC, "core_bridge", "dispatch.rs");
const BUILD_RS = path.join(RUST_MANIFEST_DIR, "build.rs");
const CARGO_TOML = path.join(RUST_MANIFEST_DIR, "Cargo.toml");
const FRONTEND_SHELL = path.join(ROOT, "apps", "desktop-web", "src", "shell");
const FRONTEND_SHELL_LOCK = path.join(FRONTEND_SHELL, "lock-policy.ts");
const FRONTEND_GENERATED = path.join(ROOT, "apps", "desktop-web", "src", "generated", "lock-policy.ts");
const FRONTEND_GEN_SCRIPT = path.join(ROOT, "scripts", "gen-lock-policy-ts.mjs");

const STRICT_FRONTEND = process.argv.includes("--strict-frontend");

const failures = [];
const warnings = [];
const fail = (msg) => failures.push(msg);
const warn = (msg) => warnings.push(msg);

// ---------- 1. 共享校验器（唯一语义规则表）+ 冻结条数 ----------
const validation = loadAndValidate(POLICY_PATH);
if (!validation.ok) {
  console.error(`✗ 共享锁策略校验失败（${POLICY_PATH}）：`);
  for (const e of validation.errors) console.error(`  - ${e}`);
  process.exit(1);
}
const policy = validation.policy;
const allow = policy.allow;
const deny = policy.deny;
const prefixes = policy.deny_prefixes;
const allowSet = new Set(allow);
const denySet = new Set(deny.map((d) => d.action));

// 冻结条数（第六/七轮契约）。语义合法性（version/重复/交集/空串/前缀）由 validate.mjs 负责。
if (allow.length !== 23) fail(`allow 冻结为 23 条，实际 ${allow.length}`);
if (deny.length !== 9) fail(`deny 冻结为 9 条，实际 ${deny.length}`);
if (prefixes.length !== 2) fail(`deny_prefixes 冻结为 2 条，实际 ${prefixes.length}`);

// ---------- 2. Rust codegen 已生效（硬校验，归属 ui/src-tauri） ----------
function walkFiles(dir, exts) {
  const out = [];
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walkFiles(full, exts));
    else if (exts.some((e) => entry.name.endsWith(e))) out.push(full);
  }
  return out;
}

// 去掉 // 行注释与 /* 块注释（保留换行，便于定位），用于代码字面量扫描。
function stripComments(src) {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, (m) => m.replace(/[^\n]/g, " "))
    .replace(/\/\/[^\n]*/g, "");
}

// 2.1 dispatch.rs：必须 include 生成物，且无运行时解析残留。
const dispatchSrc = fs.existsSync(DISPATCH_INC) ? fs.readFileSync(DISPATCH_INC, "utf8") : "";
if (!dispatchSrc) {
  fail("找不到 ui/desktop-core/src/core_bridge/dispatch.rs");
} else {
  const dispatchCode = stripComments(dispatchSrc);

  const hasGeneratedInclude =
    /include!\s*\(\s*concat!\s*\(\s*env!\(\s*"OUT_DIR"\s*\)\s*,\s*"\/lock_policy_generated\.rs"\s*\)\s*\)\s*/.test(
      dispatchCode,
    );
  if (!hasGeneratedInclude) {
    fail("dispatch.rs 必须 include!(concat!(env!(\"OUT_DIR\"), \"/lock_policy_generated.rs\"))");
  }
  if (!/mod\s+lock_policy_generated\b/.test(dispatchCode)) {
    fail("dispatch.rs 必须把生成物放进私有 mod lock_policy_generated 再 use");
  }
  if (!/use\s+lock_policy_generated::\s*\{[^}]*LOCK_ALLOW[^}]*LOCK_DENY[^}]*LOCK_DENY_PREFIXES/.test(dispatchCode)) {
    fail("dispatch.rs 必须 use 生成物的 LOCK_ALLOW / LOCK_DENY / LOCK_DENY_PREFIXES");
  }

  // 运行时解析残留（第六轮已删除）：任一出现即说明 codegen 未收口。
  const runtimeResidue = [
    /include_str!\s*\(/,
    /serde_json::from_str/,
    /\bOnceLock\b/,
    /\bLockPolicyTable\b/,
    /fn\s+lock_policy_table\b/,
    /\bparse_error\b/,
    /\bLOCK_POLICY_JSON\b/,
    /\bLockPolicyFile\b/,
  ];
  for (const re of runtimeResidue) {
    if (re.test(dispatchCode)) {
      fail(`dispatch.rs 仍有运行时锁策略解析残留：${re.source}（应改为编译期 include! 生成物）`);
    }
  }

  // 抽取 fn lock_policy(...) 函数体，函数体内不得再出现硬编码 action 字符串字面量。
  const m = dispatchCode.match(/fn lock_policy\s*\([^)]*\)\s*->\s*LockPolicy\s*\{/);
  if (!m) {
    fail("找不到 fn lock_policy(...) -> LockPolicy");
  } else {
    const start = m.index + m[0].length;
    let depth = 1;
    let i = start;
    for (; i < dispatchCode.length && depth > 0; i++) {
      if (dispatchCode[i] === "{") depth++;
      else if (dispatchCode[i] === "}") depth--;
    }
    const body = dispatchCode.slice(start, i - 1);
    if (!/LOCK_ALLOW/.test(body) || !/LOCK_DENY/.test(body) || !/LOCK_DENY_PREFIXES/.test(body)) {
      fail("lock_policy() 函数体必须直接查询生成常量 LOCK_ALLOW/LOCK_DENY/LOCK_DENY_PREFIXES");
    }
    const literals = body.match(/"[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+"/g) || [];
    if (literals.length > 0) {
      fail(`lock_policy() 函数体仍有硬编码 action 字面量：${[...new Set(literals)].join(", ")}（应只查生成常量）`);
    }
  }
}

// 2.2 build.rs：先调共享校验器，再 codegen 四常量；自身不得保留第二份规则表。
const buildSrc = fs.existsSync(BUILD_RS) ? fs.readFileSync(BUILD_RS, "utf8") : "";
if (!buildSrc) {
  fail("找不到 ui/desktop-core/build.rs");
} else {
  const buildCode = stripComments(buildSrc);
  const requiredMarkers = [
    ["lock_policy_generated.rs", "生成文件名"],
    ["LOCK_POLICY_VERSION", "版本常量"],
    ["LOCK_ALLOW", "allow 常量"],
    ["LOCK_DENY", "deny 常量"],
    ["LOCK_DENY_PREFIXES", "prefix 常量"],
    ["rerun-if-changed", "变更重跑指令"],
    ["panic!", "非法形状编译失败"],
    ["CARGO_MANIFEST_DIR", "manifest 绝对路径"],
    ["OUT_DIR", "生成物目录"],
    ["contracts/lock-policy.json", "JSON 输入路径"],
    ["scripts/lock-policy/validate.mjs", "共享校验器路径"],
    ['Command::new("node")', "通过 node 调共享校验器"],
    ["status.success", "校验器非 0 即失败"],
    ["构建需要 Node", "node 缺失的明确报错"],
  ];
  for (const [marker, label] of requiredMarkers) {
    if (!buildCode.includes(marker)) fail(`build.rs 缺少 codegen/共享校验要素：${label}（${marker}）`);
  }
  // rerun-if-changed 必须覆盖共享校验器（改校验规则也要重跑 build script）。
  if (!/rerun-if-changed=\{\}",\s*validator_path\.display\(\)/.test(buildCode)) {
    fail("build.rs 必须 println!(\"cargo:rerun-if-changed={}\", validator_path.display()) 覆盖 validate.mjs");
  }
  // 不得自带第二份语义规则表（旧第六轮的重复/交集/空串判定已删除，统一由 validate.mjs 负责）。
  const secondRuleMarkers = [
    "parse_string_array",
    "parse_pair_array",
    "allow_set",
    "deny_set",
    "prefix_set",
    "KNOWN_TOP",
    "交集",
    "重复条目",
    "trim().is_empty()",
    "allow ∩ deny",
  ];
  for (const marker of secondRuleMarkers) {
    if (buildCode.includes(marker)) {
      fail(`build.rs 仍自带第二份锁策略规则：${marker}（语义校验应只调用 scripts/lock-policy/validate.mjs）`);
    }
  }
}

// 2.3 Cargo.toml：build-dependencies 必须独立声明 serde_json。
const cargoSrc = fs.existsSync(CARGO_TOML) ? fs.readFileSync(CARGO_TOML, "utf8") : "";
if (!cargoSrc) {
  fail("找不到 ui/desktop-core/Cargo.toml");
} else {
  const buildDepSection = cargoSrc.slice(
    cargoSrc.indexOf("[build-dependencies]"),
    cargoSrc.indexOf("[dependencies]"),
  );
  if (!/serde_json/.test(buildDepSection)) {
    fail("Cargo.toml 的 [build-dependencies] 必须声明 serde_json（build.rs 独立编译）");
  }
}

// 2.4 全 Rust 源码：JSON 里的 deny 中文原因不得再以字符串字面量硬编码（单一来源）。
const rustFiles = [
  ...walkFiles(RUST_SRC, [".rs", ".inc"]),
  ...walkFiles(path.join(ROOT, "ui", "src-tauri", "src"), [".rs", ".inc"]),
];
for (const file of rustFiles) {
  const code = stripComments(fs.readFileSync(file, "utf8"));
  for (const d of deny) {
    if (typeof d.reason === "string" && d.reason.trim() && code.includes(d.reason)) {
      fail(`${path.relative(ROOT, file)} 仍硬编码 deny 文案「${d.reason}」（应只存在于 contracts/lock-policy.json）`);
    }
  }
}

// 2.5 TS 生成器：必须 import 同一个共享校验器，且不自带第二份规则表。
const genSrc = fs.existsSync(FRONTEND_GEN_SCRIPT) ? fs.readFileSync(FRONTEND_GEN_SCRIPT, "utf8") : "";
if (!genSrc) {
  fail("找不到 scripts/gen-lock-policy-ts.mjs");
} else {
  const genCode = stripComments(genSrc);
  if (!/lock-policy\/validate\.mjs/.test(genCode) || !/\bloadAndValidate\b/.test(genCode)) {
    fail("gen-lock-policy-ts.mjs 必须 import 共享校验器 ./lock-policy/validate.mjs 的 loadAndValidate");
  }
  const genSecondRuleMarkers = [
    "allowSet",
    "denyActionSet",
    "prefixSet",
    "allow ∩ deny",
    "重复条目",
    'trim() === ""',
    "trim() === ''",
  ];
  for (const marker of genSecondRuleMarkers) {
    if (genCode.includes(marker)) {
      fail(`gen-lock-policy-ts.mjs 仍自带第二份校验规则：${marker}（应只调用共享 validate.mjs）`);
    }
  }
}

// ---------- 3. 前端 shell codegen（并行前端轮；默认 WARN，--strict-frontend 硬校验） ----------
const frontendFiles = walkFiles(FRONTEND_SHELL, [".ts", ".tsx"]);
const frontendHits = [];
const policyActionLiterals = new Set([...allowSet, ...denySet]);
const POLICY_CONTAINER_RE = /\b(ALLOW_ACTIONS|DENY_ACTIONS|DENY_PREFIXES|DENY_REASONS|DENY_PREFIX_REASONS)\b/;
for (const file of frontendFiles) {
  if (/\.(test|spec)\.[tj]sx?$/.test(file)) continue;
  const raw = fs.readFileSync(file, "utf8");
  const code = stripComments(raw);
  if (!POLICY_CONTAINER_RE.test(code)) continue;
  const lines = code.split("\n");
  lines.forEach((line, idx) => {
    const hits = line.match(/"[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+"/g) || [];
    for (const h of hits) {
      const action = h.slice(1, -1);
      if (policyActionLiterals.has(action)) {
        frontendHits.push(`${path.relative(ROOT, file)}:${idx + 1} ${action}`);
      }
    }
  });
}

// 前端 codegen 归并行前端子代理所有（本轮禁写 apps/desktop-web）。默认只报告状态（WARN），
// 保证 `node scripts/check-lock-policy.mjs` exit 0；加 --strict-frontend 才硬校验：
// 生成物存在、shell 引用 generated、无硬编码 action 字面量、TS 生成物与 JSON 一致（--check）。
const generatedExists = fs.existsSync(FRONTEND_GENERATED);
const shellExists = fs.existsSync(FRONTEND_SHELL_LOCK);
const shellSrc = shellExists ? fs.readFileSync(FRONTEND_SHELL_LOCK, "utf8") : "";
const shellImportsGenerated = /from\s+["'][^"']*generated\/lock-policy["']/.test(shellSrc);
const frontendMigrated = generatedExists && shellExists && shellImportsGenerated && frontendHits.length === 0;

if (STRICT_FRONTEND) {
  if (!generatedExists) fail("缺少 apps/desktop-web/src/generated/lock-policy.ts（前端 codegen 未落地）");
  if (!shellExists) {
    fail("缺少 apps/desktop-web/src/shell/lock-policy.ts");
  } else if (!shellImportsGenerated) {
    fail("shell/lock-policy.ts 必须从 ../generated/lock-policy 取清单");
  }
  if (frontendHits.length > 0) {
    fail(`shell 仍有硬编码锁策略 action 字面量：\n  ${frontendHits.join("\n  ")}`);
  }
  if (generatedExists) {
    const genOutSrc = fs.readFileSync(FRONTEND_GENERATED, "utf8");
    for (const marker of ["LOCK_POLICY_VERSION", "LOCK_ALLOW", "LOCK_DENY", "LOCK_DENY_PREFIXES", "@generated"]) {
      if (!genOutSrc.includes(marker)) fail(`前端生成物 ${path.relative(ROOT, FRONTEND_GENERATED)} 缺少 ${marker}`);
    }
  }
  if (fs.existsSync(FRONTEND_GEN_SCRIPT)) {
    try {
      execFileSync("node", [FRONTEND_GEN_SCRIPT, "--check"], { cwd: ROOT, stdio: "pipe" });
    } catch (e) {
      fail(`前端 TS 生成物与 contracts/lock-policy.json 不一致（gen-lock-policy-ts.mjs --check 失败）：${e.stderr?.toString() || e.message}`);
    }
  }
} else if (!frontendMigrated) {
  const reason = !generatedExists
    ? "前端 codegen 生成物尚未落地（scripts/gen-lock-policy-ts.mjs + apps/desktop-web/src/generated/）"
    : !shellImportsGenerated
      ? "shell/lock-policy.ts 尚未改为引用 ../generated/lock-policy"
      : `shell 仍有 ${frontendHits.length} 处硬编码 action 字面量`;
  warn(`前端锁策略迁移未完成（${reason}）；本轮默认仅 WARN，加 --strict-frontend 可转失败。`);
}

// ---------- 汇总 ----------
console.log(`contracts/lock-policy.json：allow=${allow.length} deny=${deny.length} deny_prefixes=${prefixes.length}（共享校验器 validate.mjs 通过）`);
console.log("Rust codegen：build.rs 先调共享校验器再生成 + dispatch.rs include! 生成物（无运行时解析残留）");
console.log("TS codegen：gen-lock-policy-ts.mjs import 共享 loadAndValidate（无第二份规则表）");
if (warnings.length) {
  console.warn("\n[WARN] " + warnings.join("\n[WARN] "));
}
if (failures.length) {
  console.error("\n✗ check-lock-policy 失败：");
  for (const f of failures) console.error("  - " + f);
  process.exit(1);
}
console.log("OK: 锁策略 JSON 自洽（23/9/2）；Rust/TS 编译期 codegen 与共享校验已生效；前端扫描完成。");
if (!STRICT_FRONTEND && !frontendMigrated) {
  console.log("（前端 codegen 迁移为待完成告警；加 --strict-frontend 可将其转为失败。）");
}
process.exit(0);
