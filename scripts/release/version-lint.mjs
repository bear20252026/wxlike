#!/usr/bin/env node
// scripts/release/version-lint.mjs
//
// WxLike 版本单一真源校验器（被 version-lint.sh 包装调用，也可直接 node 运行）。
//
// 本脚本是 release 版本校验的【唯一入口】，合并了原 check-version-convergence.py
// 的全部职责：
//   A. 源值校验（原 version-lint.mjs）：
//      读根 VERSION + scripts/release/platforms.json，按 source.type
//      （regex / contains / file_exists / cargo_metadata）校验各平台版本源。
//   B. 结构与策略校验（原 check-version-convergence.py）：
//      1. desktop.enforce=true、versionRef=VERSION、五个必需 source id 齐全；
//      2. android.enforce=true、versionRef=platform:android.version、
//         version/versionCode 类型正确、build.gradle.kts 两处与 platforms.json 一致、
//         note 含「分轨」；
//      3. flutter-legacy.enforce=false 且登记 apps/mobile/pubspec.yaml 源；
//      4. docs/release/version-tracks.md 存在且含 Android。
//      原收敛脚本以子进程再跑一次 version-lint.sh 来保证「值校验通过」；合并后
//      本进程内直接完成源值校验，覆盖等价且不再有重复进程。
//
// Rust 版本源（cargo_metadata 类型）：
//   通过 `cargo metadata --format-version 1 --locked
//   --manifest-path <manifest>` 读取官方 JSON 中的 package 版本，不再用正则解析
//   Cargo.toml。注意：不能加 --no-deps —— 实测 --no-deps 会让 --locked 跳过
//   Cargo.lock 闭合校验（Cargo.toml 版本漂移时仍 exit 0）；去掉 --no-deps 后
//   --locked 会在锁不闭合时 exit 101。cargo 缺失 / 命令失败 / JSON 解析失败 /
//   包缺失 / 锁不闭合一律显式 FAIL（fail-closed），绝不跳过源后仍报 PASS。
//
// 退出码：
//   0  所有 enforce=true 的源一致，且结构/策略检查全部通过（disabled 平台仅告警）。
//   1  存在强制源不一致 / cargo metadata 失败 / 结构策略漂移 / 权威文件缺失。
//   2  用法或环境错误（参数、VERSION/platforms.json 解析失败、node 之外的启动错误）。
//
// 设计原则：列出全部差异后再退出，而不是遇到第一个就停；不修改任何文件。

import fs from "node:fs";
import path from "node:path";
import os from "node:os";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_ROOT = path.resolve(SCRIPT_DIR, "..", "..");

// 原 check-version-convergence.py 钉死的桌面五源 id（结构必需，不可改名）。
const DESKTOP_REQUIRED_IDS = [
  "desktop-package-json",
  "desktop-tauri-conf",
  "desktop-tauri-macos-conf",
  "desktop-tauri-cargo",
  "desktop-about-mechanism",
];

const ANDROID_GRADLE_REL = "apps/mobile-android/app/build.gradle.kts";
const TRACKS_DOC_REL = "docs/release/version-tracks.md";
const FLUTTER_PUBSPEC_REL = "apps/mobile/pubspec.yaml";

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
      "release 版本唯一校验入口：源值一致（regex/contains/file_exists/cargo_metadata）",
      " + 结构与策略（desktop 五源 / android 分轨 / flutter 盘点 / 分轨文档）。",
      "退出码: 0=通过; 1=不一致或结构漂移（含 cargo metadata 失败）; 2=用法/解析错误。",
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

function readPlatformsDoc(root) {
  const platformsPath = path.join(root, "scripts", "release", "platforms.json");
  let doc;
  try {
    doc = JSON.parse(fs.readFileSync(platformsPath, "utf8"));
  } catch (e) {
    return { error: `无法解析 ${path.relative(root, platformsPath)}: ${e.message}` };
  }
  if (!doc.platforms || typeof doc.platforms !== "object") {
    return { error: "platforms.json 缺少 platforms 对象" };
  }
  return { doc, platformsPath };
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

// 解析 cargo 可执行文件：CARGO 环境变量优先；其次 PATH 扫描；再回退 ~/.cargo/bin。
// 都找不到时返回裸 "cargo"，由 spawnSync ENOENT 走显式 FAIL（绝不静默跳过）。
function resolveCargoBinary() {
  if (process.env.CARGO && process.env.CARGO.trim()) return process.env.CARGO.trim();
  const exe = process.platform === "win32" ? "cargo.exe" : "cargo";
  const pathDirs = (process.env.PATH || "").split(path.delimiter);
  for (const dir of pathDirs) {
    if (!dir) continue;
    const candidate = path.join(dir, exe);
    try {
      if (fs.statSync(candidate).isFile()) return candidate;
    } catch {
      // 目录不存在或不可访问，继续扫描下一个 PATH 条目。
    }
  }
  const homeCargo = path.join(os.homedir(), ".cargo", "bin", exe);
  try {
    if (fs.statSync(homeCargo).isFile()) return homeCargo;
  } catch {
    // 无 ~/.cargo/bin，交给 spawnSync 产生 ENOENT。
  }
  return "cargo";
}

// 用官方 cargo metadata JSON 读取指定 package 版本；任何失败都返回 ok:false。
// 静态只读：--locked 校验锁闭合且不改 Cargo.lock；不运行 cargo build/check/test。
// 不加 --offline：CI 冷缓存没有 crates.io index 时会误报依赖缺失；联网仅为 metadata 解析。
function readCargoPackageVersion(root, source) {
  const manifestRel = source.file; // 约定为 manifest 相对路径，如 ui/src-tauri/Cargo.toml
  const manifestAbs = path.join(root, manifestRel);
  if (!fs.existsSync(manifestAbs)) {
    return { ok: false, reason: `cargo metadata 清单缺失: ${manifestRel}` };
  }
  const packageName = source.package;
  if (!packageName) {
    return { ok: false, reason: "cargo_metadata source 缺少 package 字段（如 wxlike-ui）" };
  }

  const cargoBin = resolveCargoBinary();
  const args = [
    "metadata",
    "--format-version",
    "1",
    "--locked",
    "--manifest-path",
    manifestAbs,
  ];

  let res;
  try {
    res = spawnSync(cargoBin, args, {
      cwd: root,
      encoding: "utf8",
      timeout: 120_000,
      // 不带 --no-deps 时 metadata JSON 含全部依赖（本仓约 4.4MB），需放宽默认 1MB buffer。
      maxBuffer: 64 * 1024 * 1024,
      env: process.env,
    });
  } catch (e) {
    return { ok: false, reason: `无法启动 cargo（${cargoBin}）: ${e.message}` };
  }
  if (res.error) {
    return { ok: false, reason: `cargo 不可用（${cargoBin}）: ${res.error.message}` };
  }
  if (res.status !== 0) {
    const tail = (res.stderr || "").trim().slice(-600) || (res.stdout || "").trim().slice(-600);
    return {
      ok: false,
      reason: `cargo metadata --locked 失败 exit=${res.status}（锁不闭合/清单错误/工具链问题）: ${tail}`,
    };
  }

  let meta;
  try {
    meta = JSON.parse(res.stdout);
  } catch (e) {
    return { ok: false, reason: `cargo metadata 输出 JSON 解析失败: ${e.message}` };
  }
  const pkg = Array.isArray(meta.packages)
    ? meta.packages.find((p) => p && p.name === packageName)
    : null;
  if (!pkg) {
    return { ok: false, reason: `cargo metadata 未返回包 ${packageName}（包缺失或 manifest 错误）` };
  }
  if (!pkg.version) {
    return { ok: false, reason: `cargo metadata 包 ${packageName} 缺少 version 字段` };
  }
  return { ok: true, value: pkg.version };
}

function extractActual(source, content, root) {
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
  if (source.type === "cargo_metadata") {
    return readCargoPackageVersion(root, source);
  }
  return { ok: false, reason: `未知 source.type: ${source.type}` };
}

// ---- 结构与策略检查（合并自 check-version-convergence.py）----
// 每条返回 {id, status: PASS|FAIL, detail}；任何 FAIL 都令总退出码非零。
// add(id, ok, passDetail, failDetail)：PASS/FAIL 分别给可读文案。
function runStructuralChecks(doc, root) {
  const checks = [];
  const add = (id, ok, passDetail, failDetail) =>
    checks.push({ id, status: ok ? "PASS" : "FAIL", detail: ok ? passDetail : failDetail });
  const platforms = doc.platforms || {};

  // 1. 桌面主轨结构：enforce=true、versionRef=VERSION、五个必需源 id 齐全。
  const desktop = platforms.desktop;
  if (!desktop || desktop.enforce !== true) {
    add("desktop-enforce", false, "", "desktop 平台必须 enforce=true");
  } else {
    add("desktop-enforce", true, "desktop.enforce=true", "desktop.enforce 必须为 true");
    add(
      "desktop-versionref",
      desktop.versionRef === "VERSION",
      "desktop.versionRef=VERSION（根 VERSION 权威）",
      `desktop.versionRef 必须为 VERSION（根 VERSION 权威），实际=${JSON.stringify(desktop.versionRef)}`,
    );
    const ids = new Set((desktop.sources || []).map((s) => s?.id));
    const missing = DESKTOP_REQUIRED_IDS.filter((id) => !ids.has(id));
    add(
      "desktop-required-sources",
      missing.length === 0,
      `五个必需源 id 齐全: ${DESKTOP_REQUIRED_IDS.join(", ")}`,
      `desktop 缺少强制源: ${missing.join(", ")}`,
    );
  }

  // 2. Android 有意分轨：enforce/versionRef/字段类型/gradle 两处一致/note 含分轨。
  const android = platforms.android;
  if (!android || android.enforce !== true) {
    add("android-enforce", false, "", "android 平台必须 enforce=true（有意分轨，不是漏改）");
  } else {
    add("android-enforce", true, "android.enforce=true（有意分轨）", "android.enforce 必须为 true");
    add(
      "android-versionref",
      android.versionRef === "platform:android.version",
      "android.versionRef=platform:android.version",
      `android.versionRef 必须指向 platform:android.version，实际=${JSON.stringify(android.versionRef)}`,
    );
    const nameOk = typeof android.version === "string" && android.version.trim() !== "";
    const codeOk = Number.isInteger(android.versionCode);
    add(
      "android-version-fields",
      nameOk && codeOk,
      `android.version=${JSON.stringify(android.version)}、versionCode=${android.versionCode} 类型正确`,
      `android 必须声明非空字符串 version 与整数 versionCode；实际 version=${JSON.stringify(android.version)} versionCode=${JSON.stringify(android.versionCode)}`,
    );

    const gradleAbs = path.join(root, ANDROID_GRADLE_REL);
    let gradle = "";
    let gradleFileExists = fs.existsSync(gradleAbs);
    if (gradleFileExists) {
      gradle = fs.readFileSync(gradleAbs, "utf8");
    }
    add(
      "android-gradle-file",
      gradleFileExists,
      `${ANDROID_GRADLE_REL} 存在`,
      `缺少 ${ANDROID_GRADLE_REL}`,
    );
    const nameMatch = gradle.match(/versionName\s*=\s*"([^"]+)"/);
    const codeMatch = gradle.match(/versionCode\s*=\s*(\d+)/);
    const gradleName = nameMatch ? nameMatch[1] : null;
    const gradleCode = codeMatch ? Number(codeMatch[1]) : null;
    add(
      "android-gradle-version-name",
      gradleName === android.version,
      `build.gradle.kts versionName=${gradleName} 与 platforms.json 一致`,
      `build.gradle.kts versionName=${gradleName} 与 platforms.json android.version=${JSON.stringify(android.version)} 不一致`,
    );
    add(
      "android-gradle-version-code",
      gradleCode === android.versionCode,
      `build.gradle.kts versionCode=${gradleCode} 与 platforms.json 一致`,
      `build.gradle.kts versionCode=${gradleCode} 与 platforms.json android.versionCode=${JSON.stringify(android.versionCode)} 不一致`,
    );
    add(
      "android-note-track",
      typeof android.note === "string" && android.note.includes("分轨"),
      "android.note 含『分轨』语义说明",
      "android.note 必须写明『有意分轨』语义（包含『分轨』）",
    );
  }

  // 3. Flutter 旧树显式盘点：enforce=false 且登记 apps/mobile/pubspec.yaml 源。
  const flutter = platforms["flutter-legacy"];
  if (!flutter || flutter.enforce !== false) {
    add(
      "flutter-legacy-enforce",
      false,
      "",
      "flutter-legacy 必须以 enforce=false 盘点登记（退役但 CI 仍构建，待主代理决策）",
    );
  } else {
    add("flutter-legacy-enforce", true, "flutter-legacy.enforce=false（显式盘点，不静默放过）", "flutter-legacy.enforce 必须为 false");
    const registered = (flutter.sources || []).some(
      (s) => s && s.file === FLUTTER_PUBSPEC_REL,
    );
    add(
      "flutter-legacy-pubspec-registered",
      registered,
      `已登记 ${FLUTTER_PUBSPEC_REL} 版本源`,
      `flutter-legacy 必须登记 ${FLUTTER_PUBSPEC_REL} 版本源`,
    );
  }

  // 4. Android 分轨策略有书面文档。
  const tracksAbs = path.join(root, TRACKS_DOC_REL);
  let tracksText = "";
  let tracksExists = fs.existsSync(tracksAbs);
  if (tracksExists) {
    tracksText = fs.readFileSync(tracksAbs, "utf8");
  }
  add(
    "version-tracks-doc",
    tracksExists && tracksText.includes("Android"),
    `${TRACKS_DOC_REL} 存在且说明 Android 分轨`,
    `缺少 ${TRACKS_DOC_REL} 或未说明 Android 分轨`,
  );

  return checks;
}

function main() {
  const args = parseArgs(process.argv.slice(2));
  if (args.help) {
    help();
    return 0;
  }
  const root = path.resolve(args.root);
  const jsonMode = args.json === true;

  const emitFatal = (message, code) => {
    if (jsonMode) {
      process.stdout.write(JSON.stringify({ ok: false, fatal: message }, null, 2) + "\n");
    } else {
      process.stderr.write(`[FATAL] ${message}\n`);
    }
    return code;
  };

  const versionInfo = readVersionFile(root);
  if (versionInfo.error) return emitFatal(versionInfo.error, 2);
  const primaryVersion = versionInfo.version;

  const platformsInfo = readPlatformsDoc(root);
  if (platformsInfo.error) return emitFatal(platformsInfo.error, 2);
  const doc = platformsInfo.doc;

  // ---- A. 源值校验 ----
  const results = []; // {platform, enforce, id, file, status, expected, actual, note, detail}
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
      const absFile = relFile ? path.join(root, relFile) : null;
      const expected = resolveExpected(source.expected, primaryVersion, doc, platformId);
      let status;
      let actual;
      let detail = "";

      if (expected === undefined) {
        status = "FAIL";
        detail = `无法解析 expected=${source.expected}`;
      } else if (source.type === "cargo_metadata") {
        // cargo_metadata 由官方命令读取，manifest 存在性/命令失败均在 extract 内 fail-closed。
        const extracted = extractActual(source, "", root);
        if (!extracted.ok) {
          status = "FAIL";
          detail = extracted.reason;
        } else {
          actual = extracted.value;
          status = String(actual) === String(expected) ? "PASS" : "FAIL";
          if (status === "FAIL") {
            detail = `版本不一致: 实际=${actual} 期望=${expected}`;
          }
        }
      } else if (!absFile || !fs.existsSync(absFile)) {
        if (source.optional) {
          status = "SKIP";
          detail = "可选源文件不存在";
        } else {
          status = "FAIL";
          detail = "源文件缺失";
        }
      } else {
        const content = fs.readFileSync(absFile, "utf8");
        const extracted = extractActual(source, content, root);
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

  // ---- B. 结构与策略校验 ----
  const structural = runStructuralChecks(doc, root);
  const structuralFailures = structural.filter((c) => c.status === "FAIL").length;
  const totalFailures = enforcedFailures + structuralFailures;

  // ---- JSON 输出（--json）----
  if (jsonMode) {
    const failures = [
      ...results
        .filter((r) => r.status === "FAIL")
        .map((r) => `[${r.platform}/${r.id}] ${r.detail || `actual=${r.actual} expected=${r.expected}`}`),
      ...structural.filter((c) => c.status === "FAIL").map((c) => `[${c.id}] ${c.detail}`),
    ];
    const report = {
      ok: totalFailures === 0,
      root,
      primaryVersion,
      primary: doc.primary || "desktop",
      sources: results,
      structural,
      counts: {
        enforcedChecks,
        enforcedFailures,
        disabledReports,
        structuralChecks: structural.length,
        structuralFailures,
      },
      failures,
    };
    process.stdout.write(JSON.stringify(report, null, 2) + "\n");
    return totalFailures === 0 ? 0 : 1;
  }

  // ---- 人类可读输出 ----
  const out = [];
  out.push("== WxLike 版本单一真源校验（值 + 结构/策略合并入口） ==");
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
  out.push("-- 源值校验 --");
  for (const r of results) {
    const tag = r.status === "PASS" ? "PASS" : r.status === "SKIP" ? "SKIP" : r.status === "WARN" ? "WARN" : "FAIL";
    const line = `[${tag}] ${r.platform.padEnd(7)} ${String(r.id).padEnd(28)} ${r.file}`;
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
  out.push("-- 结构与策略检查（合并自 check-version-convergence.py）--");
  for (const c of structural) {
    out.push(`[${c.status}] ${c.id.padEnd(28)} ${c.detail}`);
  }
  out.push("");

  if (totalFailures === 0) {
    out.push(
      `RESULT: PASS — ${enforcedChecks} 个强制源一致；${structural.length} 项结构/策略检查通过；${disabledReports} 个 disabled/可选项仅报告。`,
    );
    if (disabledReports > 0) {
      out.push("注意: disabled 平台（如 iOS 脚手架）未参与强制一致性，属显式声明而非静默放过。");
    }
    process.stdout.write(out.join("\n") + "\n");
    return 0;
  }

  out.push(
    `RESULT: FAIL — ${enforcedFailures} 个强制源失败、${structuralFailures} 项结构/策略失败；请用 scripts/release/set-version.sh 统一、修正 platforms.json 或补齐结构/文档。`,
  );
  process.stderr.write(out.join("\n") + "\n");
  return 1;
}

const code = main();
process.exit(code);
