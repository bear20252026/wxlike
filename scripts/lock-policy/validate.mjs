// @shared-contract 锁策略唯一校验器（Rust 编译期与 TS 生成期同源）。
//
// 这是 `contracts/lock-policy.json` 的唯一语义校验实现：
// - `ui/src-tauri/build.rs` 在 codegen 前调用 CLI（`node scripts/lock-policy/validate.mjs <json>`），
//   非 0 退出即 build script panic（编译失败）；
// - `scripts/gen-lock-policy-ts.mjs` 直接 import 本模块的 `loadAndValidate`，同一套规则。
//
// 为什么不在两边各写一份：第五/六轮遗留的正是"两份校验逻辑各自漂移"。这里只有一份，
// 规则改动只改这个文件，Rust 与 TS 同时被约束。
//
// 约束（与 docs/full-platform-delivery 的 G00 契约一致）：
// - 顶层只允许 version / allow / deny / deny_prefixes 四个键；
// - version 必须为 1；
// - allow：非空、元素为非空字符串、不重复；
// - deny：非空、元素为 {action, reason} 且两者非空、action 不重复；
// - deny_prefixes：非空、元素为 {prefix, reason} 且两者非空、prefix 不重复、prefix 以 "." 结尾；
// - allow 与 deny 的 action 集合必须不相交；
// - 任何 allow action 都不允许被某个 deny_prefix 匹配（自相矛盾）。
//
// 不做"警告放行"：任何一条不满足都让调用方失败（fail-closed），没有宽松模式。

import { readFileSync } from "node:fs";

const TOP_KEYS = ["version", "allow", "deny", "deny_prefixes"];

function isNonEmptyString(value) {
  return typeof value === "string" && value.trim().length > 0 && value === value.trim();
}

/**
 * 校验锁策略对象。
 * @param {unknown} raw
 * @returns {{ ok: boolean, errors: string[], policy: null | {version:number, allow:string[], deny:{action:string,reason:string}[], deny_prefixes:{prefix:string,reason:string}[]} }}
 */
export function validateLockPolicy(raw) {
  const errors = [];
  const fail = (msg) => errors.push(msg);

  if (raw === null || typeof raw !== "object" || Array.isArray(raw)) {
    return { ok: false, errors: ["顶层必须是 JSON 对象"], policy: null };
  }

  const keys = Object.keys(raw).sort();
  const expected = [...TOP_KEYS].sort();
  if (keys.join(",") !== expected.join(",")) {
    fail(`顶层键必须恰好是 ${TOP_KEYS.join(" / ")}，实际是 ${keys.join(" / ") || "（空）"}`);
  }

  if (raw.version !== 1) {
    fail(`version 必须为 1，实际 ${JSON.stringify(raw.version)}`);
  }

  const allow = [];
  if (!Array.isArray(raw.allow) || raw.allow.length === 0) {
    fail("allow 必须是非空数组");
  } else {
    const seen = new Set();
    raw.allow.forEach((item, i) => {
      if (!isNonEmptyString(item)) {
        fail(`allow[${i}] 必须是非空字符串（且首尾无空白），实际 ${JSON.stringify(item)}`);
        return;
      }
      if (seen.has(item)) fail(`allow 存在重复 action：${item}`);
      seen.add(item);
      allow.push(item);
    });
  }

  const deny = [];
  if (!Array.isArray(raw.deny) || raw.deny.length === 0) {
    fail("deny 必须是非空数组");
  } else {
    const seen = new Set();
    raw.deny.forEach((item, i) => {
      if (item === null || typeof item !== "object" || Array.isArray(item)) {
        fail(`deny[${i}] 必须是 {action, reason} 对象`);
        return;
      }
      const itemKeys = Object.keys(item).sort().join(",");
      if (itemKeys !== "action,reason") {
        fail(`deny[${i}] 只能有 action / reason 两个键，实际 ${itemKeys || "（空）"}`);
      }
      if (!isNonEmptyString(item.action)) {
        fail(`deny[${i}].action 必须是非空字符串，实际 ${JSON.stringify(item.action)}`);
      }
      if (!isNonEmptyString(item.reason)) {
        fail(`deny[${i}].reason 必须是非空字符串（用户可见中文文案），实际 ${JSON.stringify(item.reason)}`);
      }
      if (isNonEmptyString(item.action)) {
        if (seen.has(item.action)) fail(`deny 存在重复 action：${item.action}`);
        seen.add(item.action);
        deny.push({ action: item.action, reason: item.reason });
      }
    });
  }

  const prefixes = [];
  if (!Array.isArray(raw.deny_prefixes) || raw.deny_prefixes.length === 0) {
    fail("deny_prefixes 必须是非空数组");
  } else {
    const seen = new Set();
    raw.deny_prefixes.forEach((item, i) => {
      if (item === null || typeof item !== "object" || Array.isArray(item)) {
        fail(`deny_prefixes[${i}] 必须是 {prefix, reason} 对象`);
        return;
      }
      const itemKeys = Object.keys(item).sort().join(",");
      if (itemKeys !== "prefix,reason") {
        fail(`deny_prefixes[${i}] 只能有 prefix / reason 两个键，实际 ${itemKeys || "（空）"}`);
      }
      if (!isNonEmptyString(item.prefix)) {
        fail(`deny_prefixes[${i}].prefix 必须是非空字符串，实际 ${JSON.stringify(item.prefix)}`);
      } else if (!item.prefix.endsWith(".")) {
        fail(`deny_prefixes[${i}].prefix 必须以 "." 结尾（避免误匹配同名前缀），实际 ${item.prefix}`);
      }
      if (!isNonEmptyString(item.reason)) {
        fail(`deny_prefixes[${i}].reason 必须是非空字符串，实际 ${JSON.stringify(item.reason)}`);
      }
      if (isNonEmptyString(item.prefix)) {
        if (seen.has(item.prefix)) fail(`deny_prefixes 存在重复 prefix：${item.prefix}`);
        seen.add(item.prefix);
        prefixes.push({ prefix: item.prefix, reason: item.reason });
      }
    });
  }

  for (const action of allow) {
    if (deny.some((entry) => entry.action === action)) {
      fail(`allow 与 deny 相交：${action}`);
    }
    const matched = prefixes.find((entry) => action.startsWith(entry.prefix));
    if (matched) {
      fail(`allow 中的 ${action} 被 deny_prefix "${matched.prefix}" 匹配（自相矛盾）`);
    }
  }

  if (errors.length > 0) return { ok: false, errors, policy: null };
  return {
    ok: true,
    errors: [],
    policy: { version: raw.version, allow, deny, deny_prefixes: prefixes },
  };
}

/**
 * 读取并校验锁策略文件。
 * @param {string} jsonPath
 */
export function loadAndValidate(jsonPath) {
  let text;
  try {
    text = readFileSync(jsonPath, "utf8");
  } catch (err) {
    return { ok: false, errors: [`读不到锁策略文件 ${jsonPath}：${err.message}`], policy: null };
  }
  let raw;
  try {
    raw = JSON.parse(text);
  } catch (err) {
    return { ok: false, errors: [`锁策略 JSON 解析失败（${jsonPath}）：${err.message}`], policy: null };
  }
  return validateLockPolicy(raw);
}

/** CLI：`node scripts/lock-policy/validate.mjs <lock-policy.json>`，非法即 exit 1。 */
const invokedDirectly = process.argv[1] && import.meta.url.endsWith(process.argv[1].replace(/\\/g, "/").split("/").pop());
if (invokedDirectly) {
  const jsonPath = process.argv[2];
  if (!jsonPath) {
    console.error("用法：node scripts/lock-policy/validate.mjs <contracts/lock-policy.json>");
    process.exit(2);
  }
  const result = loadAndValidate(jsonPath);
  if (!result.ok) {
    console.error(`锁策略非法（${jsonPath}）：`);
    for (const err of result.errors) console.error(`  - ${err}`);
    process.exit(1);
  }
  console.log(
    `OK: 锁策略合法（version=${result.policy.version}，allow=${result.policy.allow.length}，` +
      `deny=${result.policy.deny.length}，deny_prefixes=${result.policy.deny_prefixes.length}）`,
  );
}
