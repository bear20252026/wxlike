#!/usr/bin/env node
// scripts/release/version-lint.mjs
//
// WxLike 版本单一真源校验器（被 version-lint.sh 包装调用，也可直接 node 运行）。
//
// 权威输入：
//   - 根 VERSION：桌面主发布轨版本（desktop）。
//   - scripts/release/platforms.json：平台映射表（desktop/android/ios），
//     android 为显式声明的独立版本线，ios 为未构建脚手架（enforce=false）。
//
// 退出码：
//   0  所有 enforce=true 的源一致（disabled 平台仅告警，不影响退出码）。
//   1  存在 enforce 源不一致 / 权威文件缺失 / 解析失败。
//   2  用法或环境错误（参数、JSON 解析等）。
//
// 设计原则：列出全部差异后再退出，而不是遇到第一个就停；不修改任何文件。

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_ROOT = path.resolve(SCRIPT_DIR, "..", "..");

function parseArgs(argv) {
  const args = { root: DEFAULT_ROOT, json: false };
  for (let i = 0; i < argv.length; i += 1) {
    const a = argv[i];
    if (a === "--root") {
      args.root = argv[++i];
    } else if (a.startsWith("--root=")) {
      args.root = a.slice("--root=".length);
    } else if (a === "--json") {
      args.json = true;
    } else if (a === "-h" || a === "--help") {
      args.help = true;
    } else {
      args.positional = args.positional || [];
      args.positional.push(a);
    }
  }
  return args;
}

function help() {
  process.stdout.write(
    [
      "用法: version-lint.sh [--root <repo-root>] [--json]",
      "",
      "校验根 VERSION 与 scripts/release/platforms.json 声明的各版本源一致。",
      "退出码: 0=通过; 1=存在不一致; 2=用法/解析错误。",
      "",
    ].join("\n"),
  );
}

function readVersionFile(root) {
  const file = path.join(root, "VERSION");
  if (!fs.existsSync(file)) {
    return { error: `缺少权威版本文件: ${path.relative(root, file)}` };
  }
  const text = fs.readFileSync(file, "utf8");
  const m = text.match(/^\s*v?(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?)\s*$/m);
  if (!m) {
    return { error: `VERSION 中未找到语义化版本号（期望形如 0.6.0）: ${file}` };
  }
  return { version: m[1], file };
}

function resolveExpected(spec, primaryVersion, platformsDoc, platformId) {
  if (spec === "present" || spec === "absent") return spec;
  if (spec === "VERSION") return primaryVersion;
  if (spec.startsWith("platform:")) {
    const fieldPath = spec.slice("platform:".length); // e.g. android.version
    const [pid, ...rest] = fieldPath.split(".");
    let cur = platformsDoc.platforms?.[pid];
    for (const key of rest) {
      if (cur == null) return undefined;
      cur = cur[key];
    }
    return cur;
  }
  return undefined;
}

function extractActual(source, content) {
  if (source.type === "regex") {
    const re = new RegExp(source.pattern, "m");
    const m = content.match(re);
    if (!m) return { ok: false, reason: "未匹配到版本字段（pattern 无命中）" };
    return { ok: true, value: m[1] ?? m[0] };
  }
  if (source.type === "contains") {
    const needle = source.pattern;
    const found = needle.startsWith("/") && needle.endsWith("/")
      ? new RegExp(needle.slice(1, -1), "m").test(content)
      : content.includes(needle);
    return found ? { ok: true, value: "present" } : { ok: false, reason: `缺少标记: ${needle}` };
  }
  if (source.type === "file_exists") {
    return { ok: true, value: "exists" };
  }
  return { ok: false, reason: `未知 source.type: ${source.type}` };
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  if (args.help) {
    help();
    return 0;
  }
  const root = path.resolve(args.root);

  const versionInfo = readVersionFile(root);
  if (versionInfo.error) {
    process.stderr.write(`[FATAL] ${versionInfo.error}\n`);
    return 2;
  }
  const primaryVersion = versionInfo.version;

  const platformsPath = path.join(root, "scripts", "release", "platforms.json");
  let doc;
  try {
    doc = JSON.parse(fs.readFileSync(platformsPath, "utf8"));
  } catch (e) {
    process.stderr.write(`[FATAL] 无法解析 ${path.relative(root, platformsPath)}: ${e.message}\n`);
    return 2;
  }
  if (!doc.platforms || typeof doc.platforms !== "object") {
    process.stderr.write("[FATAL] platforms.json 缺少 platforms 对象\n");
    return 2;
  }

  const results = []; // {platform, enforce, id, file, status, expected, actual, note}
  let enforcedFailures = 0;
  let enforcedChecks = 0;
  let disabledReports = 0;

  const platformIds = Object.keys(doc.platforms);
  for (const platformId of platformIds) {
    const platform = doc.platforms[platformId];
    const enforce = platform.enforce !== false;
    const sources = Array.isArray(platform.sources) ? platform.sources : [];

    for (const source of sources) {
      const relFile = source.file;
      const absFile = path.join(root, relFile);
      const expected = resolveExpected(source.expected, primaryVersion, doc, platformId);
      let status;
      let actual;
      let detail = "";

      if (expected === undefined) {
        status = "FAIL";
        detail = `无法解析 expected=${source.expected}`;
      } else if (!fs.existsSync(absFile)) {
        if (source.optional) {
          status = "SKIP";
          detail = "可选源文件不存在";
        } else {
          status = "FAIL";
          detail = "源文件缺失";
        }
      } else {
        const content = fs.readFileSync(absFile, "utf8");
        const extracted = extractActual(source, content);
        if (!extracted.ok) {
          status = "FAIL";
          detail = extracted.reason;
        } else {
          actual = extracted.value;
          if (source.type === "contains" || source.type === "file_exists") {
            status = "PASS";
          } else if (String(actual) === String(expected)) {
            status = "PASS";
          } else {
            status = "FAIL";
            detail = `版本不一致: 实际=${actual} 期望=${expected}`;
          }
        }
      }

      if (status === "FAIL" && !enforce) {
        status = "WARN"; // disabled 平台不令 lint 失败
      }
      if (enforce) {
        if (status === "FAIL") enforcedFailures += 1;
        else if (status === "PASS") enforcedChecks += 1;
      } else {
        disabledReports += 1;
      }

      results.push({
        platform: platformId,
        enforce,
        id: source.id,
        file: relFile,
        status,
        expected: expected ?? "-",
        actual: actual ?? "-",
        note: source.note || "",
        detail,
      });
    }
  }

  // ---- 人类可读输出 ----
  const out = [];
  out.push("== WxLike 版本单一真源校验 ==");
  out.push(`仓库根      : ${root}`);
  out.push(`主发布轨    : ${doc.primary || "desktop"} = ${primaryVersion} (VERSION)`);
  out.push("平台轨声明  :");
  for (const platformId of platformIds) {
    const p = doc.platforms[platformId];
    const flag = p.enforce === false ? "disabled" : "enforce ";
    const ver = p.versionRef === "VERSION" ? primaryVersion : p.version;
    const extra = p.versionCode != null ? ` (versionCode=${p.versionCode})` : "";
    out.push(`  [${flag}] ${platformId.padEnd(8)} track=${(p.track || platformId).padEnd(8)} expected=${ver}${extra}`);
    if (p.note) out.push(`             说明: ${p.note}`);
  }
  out.push("");
  out.push("-- 源校验 --");
  for (const r of results) {
    const tag = r.status === "PASS" ? "PASS" : r.status === "SKIP" ? "SKIP" : r.status === "WARN" ? "WARN" : "FAIL";
    const line = `[${tag}] ${r.platform.padEnd(7)} ${r.id.padEnd(28)} ${r.file}`;
    out.push(line);
    if (r.status === "PASS" && r.actual !== "-") {
      out.push(`         actual=${r.actual} expected=${r.expected}`);
    } else if (r.status === "FAIL" || r.status === "WARN") {
      out.push(`         ${r.detail || `actual=${r.actual} expected=${r.expected}`}`);
    } else if (r.status === "SKIP") {
      out.push(`         ${r.detail}`);
    }
  }
  out.push("");

  if (enforcedFailures === 0) {
    out.push(`RESULT: PASS — ${enforcedChecks} 个强制源一致；${disabledReports} 个 disabled/可选项仅报告。`);
    if (disabledReports > 0) {
      out.push("注意: disabled 平台（如 iOS 脚手架）未参与强制一致性，属显式声明而非静默放过。");
    }
    process.stdout.write(out.join("\n") + "\n");
    return 0;
  }

  out.push(`RESULT: FAIL — ${enforcedFailures} 个强制源不一致，请用 scripts/release/set-version.sh 统一或修正 platforms.json。`);
  process.stderr.write(out.join("\n") + "\n");
  return 1;
}

const code = main();
process.exit(code);
