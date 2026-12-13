#!/usr/bin/env node
// scripts/release/set-version.mjs
//
// WxLike 版本单一真源回写器（被 set-version.sh 包装调用）。
//
// 用法:
//   set-version.sh <x.y.z> [--platform desktop|android|all] [--version-code N]
//                         [--dry-run] [--no-lint] [--root <dir>]
//
// 行为:
//   desktop : 写根 VERSION + apps/desktop-web/package.json +
//             ui/src-tauri/tauri.conf.json + tauri.macos.conf.json +
//             ui/src-tauri/Cargo.toml（桌面主轨）。
//   android : 写 platforms.json 的 android.version/versionCode +
//             apps/mobile-android/app/build.gradle.kts 的 versionName/versionCode。
//             未显式给 --version-code 时，versionCode 在当前值上 +1（只增）。
//   all     : 先 desktop 再 android（显式统一两轨；日常分轨发版请分别调用）。
//
// 幂等: 目标值已一致则不写盘、记为 unchanged；改完默认自动跑 version-lint。
// 不触碰: ui/src-tauri/Cargo.lock（由 cargo update 维护）、任何 UI/业务代码、git。
//
// 退出码: 0=成功（含幂等无变更）; 1=lint 失败或回写失败; 2=参数/环境错误。

import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_ROOT = path.resolve(SCRIPT_DIR, "..", "..");
const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;

function parseArgs(argv) {
  const a = { platform: "desktop", dryRun: false, noLint: false, root: DEFAULT_ROOT, versionCode: null };
  const positional = [];
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i];
    if (tok === "--platform") a.platform = argv[++i];
    else if (tok.startsWith("--platform=")) a.platform = tok.slice("--platform=".length);
    else if (tok === "--version-code") a.versionCode = argv[++i];
    else if (tok.startsWith("--version-code=")) a.versionCode = tok.slice("--version-code=".length);
    else if (tok === "--dry-run") a.dryRun = true;
    else if (tok === "--no-lint") a.noLint = true;
    else if (tok === "--root") a.root = argv[++i];
    else if (tok.startsWith("--root=")) a.root = tok.slice("--root=".length);
    else if (tok === "-h" || tok === "--help") a.help = true;
    else if (tok.startsWith("-")) {
      throw new Error(`未知参数: ${tok}`);
    } else positional.push(tok);
  }
  a.version = positional[0] || null;
  return a;
}

function help() {
  process.stdout.write(
    [
      "用法: set-version.sh <x.y.z> [--platform desktop|android|all] [--version-code N]",
      "                    [--dry-run] [--no-lint] [--root <dir>]",
      "",
      "  desktop  桌面主轨（VERSION + package.json + 两个 tauri.conf + ui Cargo.toml）",
      "  android  Android 独立轨（platforms.json + build.gradle.kts；versionCode 默认 +1）",
      "  all      两轨都写（显式统一；日常建议分轨）",
      "",
      "示例:",
      "  bash scripts/release/set-version.sh 0.6.1 --platform desktop",
      "  bash scripts/release/set-version.sh 0.5.3 --platform android",
      "  bash scripts/release/set-version.sh 0.5.3 --platform android --version-code 8",
      "  bash scripts/release/set-version.sh 0.7.0 --platform all --dry-run",
      "",
    ].join("\n"),
  );
}

// 对单个文件做正则替换；返回 changed/unchanged。dry-run 不写盘。
function replaceInFile(root, rel, regex, replacement, label) {
  const abs = path.join(root, rel);
  if (!fs.existsSync(abs)) {
    throw new Error(`目标文件不存在: ${rel}`);
  }
  const before = fs.readFileSync(abs, "utf8");
  if (!regex.test(before)) {
    throw new Error(`未在 ${rel} 匹配到 ${label}（pattern=${regex}）`);
  }
  const after = before.replace(regex, replacement);
  if (after === before) {
    process.stdout.write(`  [unchanged] ${rel} (${label} 已是目标值)\n`);
    return "unchanged";
  }
  return { rel, before, after, label };
}

function writeIfChanged(root, rel, result, dryRun) {
  if (result === "unchanged") return "unchanged";
  if (dryRun) {
    process.stdout.write(`  [dry-run] 将写入 ${rel} (${result.label})\n`);
    return "dry-run";
  }
  fs.writeFileSync(path.join(root, rel), result.after, "utf8");
  process.stdout.write(`  [changed]   ${rel} (${result.label})\n`);
  return "changed";
}

function setDesktop(root, version, dryRun) {
  process.stdout.write(`-- desktop 主轨 -> ${version}\n`);
  const actions = [];

  // 1) VERSION：替换首个语义化版本行，保留注释头。
  const versionRel = "VERSION";
  const versionAbs = path.join(root, versionRel);
  if (!fs.existsSync(versionAbs)) {
    throw new Error("缺少根 VERSION 文件");
  }
  const versionBefore = fs.readFileSync(versionAbs, "utf8");
  const versionAfter = versionBefore.replace(
    /^\s*v?\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?\s*$/m,
    version,
  );
  if (versionAfter === versionBefore) {
    process.stdout.write(`  [unchanged] ${versionRel}\n`);
  } else if (dryRun) {
    process.stdout.write(`  [dry-run] 将写入 ${versionRel}\n`);
  } else {
    fs.writeFileSync(versionAbs, versionAfter, "utf8");
    process.stdout.write(`  [changed]   ${versionRel}\n`);
  }

  // 2) 桌面各源：精确替换首个 "version" 字段 / Cargo package version。
  const literalTargets = [
    {
      rel: "apps/desktop-web/package.json",
      re: /("version"\s*:\s*")([^"]+)(")/,
      repl: `$1${version}$3`,
      label: "package.json version",
    },
    {
      rel: "ui/src-tauri/tauri.conf.json",
      re: /("version"\s*:\s*")([^"]+)(")/,
      repl: `$1${version}$3`,
      label: "tauri.conf.json version",
    },
    {
      rel: "ui/src-tauri/tauri.macos.conf.json",
      re: /("version"\s*:\s*")([^"]+)(")/,
      repl: `$1${version}$3`,
      label: "tauri.macos.conf.json version",
    },
    {
      rel: "ui/src-tauri/Cargo.toml",
      re: /^version\s*=\s*"[^"]+"\s*$/m,
      repl: `version = "${version}"`,
      label: "ui/src-tauri/Cargo.toml package version",
    },
  ];

  for (const t of literalTargets) {
    const result = replaceInFile(root, t.rel, t.re, t.repl, t.label);
    writeIfChanged(root, t.rel, result, dryRun);
    actions.push(result);
  }

  process.stdout.write(
    "  提示: ui/src-tauri/Cargo.lock 的 wxlike-ui 条目为生成文件，本脚本不直接改；\n" +
      "        若 lint 报告其不一致，请在 ui/src-tauri 下执行 `cargo update -p wxlike-ui` 后提交。\n",
  );
}

function setAndroid(root, version, versionCodeArg, dryRun) {
  process.stdout.write(`-- android 独立轨 -> ${version}\n`);
  const platformsRel = "scripts/release/platforms.json";
  const platformsAbs = path.join(root, platformsRel);
  const doc = JSON.parse(fs.readFileSync(platformsAbs, "utf8"));
  const android = doc.platforms.android;
  if (!android) throw new Error("platforms.json 缺少 platforms.android");

  // versionCode 决策（保证幂等）：
  //   - 显式 --version-code N：用 N（仍校验只增不减）；
  //   - 未显式且目标版本 == 当前 android.version：重复执行，保持当前 code，不自动 +1；
  //   - 未显式且版本在变化：当前 code +1（发新版默认递增）。
  const currentCode = Number(android.versionCode || 0);
  const currentVersion = String(android.version || "");
  let nextCode;
  if (versionCodeArg != null) {
    if (!/^\d+$/.test(String(versionCodeArg))) throw new Error(`--version-code 必须是正整数: ${versionCodeArg}`);
    nextCode = Number(versionCodeArg);
    if (nextCode < currentCode) {
      throw new Error(
        `versionCode 只增不减：当前 ${currentCode}，目标 ${nextCode}；如确需回退请显式 --version-code。`,
      );
    }
  } else if (currentVersion === version) {
    nextCode = currentCode;
  } else {
    nextCode = currentCode + 1;
  }

  // 1) platforms.json
  const beforeJson = JSON.stringify(doc, null, 2) + "\n";
  android.version = version;
  android.versionCode = nextCode;
  const afterJson = JSON.stringify(doc, null, 2) + "\n";
  if (afterJson === beforeJson) {
    process.stdout.write(`  [unchanged] ${platformsRel} (android.version/versionCode)\n`);
  } else if (dryRun) {
    process.stdout.write(`  [dry-run] 将写入 ${platformsRel} (android ${version} / code ${nextCode})\n`);
  } else {
    fs.writeFileSync(platformsAbs, afterJson, "utf8");
    process.stdout.write(`  [changed]   ${platformsRel} (android ${version} / code ${nextCode})\n`);
  }

  // 2) build.gradle.kts
  const gradleRel = "apps/mobile-android/app/build.gradle.kts";
  const gradleAbs = path.join(root, gradleRel);
  let gradle = fs.readFileSync(gradleAbs, "utf8");
  const nameRe = /versionName\s*=\s*"[^"]+"/;
  const codeRe = /versionCode\s*=\s*\d+/;
  if (!nameRe.test(gradle)) throw new Error("build.gradle.kts 未匹配 versionName");
  if (!codeRe.test(gradle)) throw new Error("build.gradle.kts 未匹配 versionCode");
  const nextGradle = gradle
    .replace(nameRe, `versionName = "${version}"`)
    .replace(codeRe, `versionCode = ${nextCode}`);
  if (nextGradle === gradle) {
    process.stdout.write(`  [unchanged] ${gradleRel} (versionName/versionCode 已是目标值)\n`);
  } else if (dryRun) {
    process.stdout.write(`  [dry-run] 将写入 ${gradleRel} (versionName=${version}, versionCode=${nextCode})\n`);
  } else {
    fs.writeFileSync(gradleAbs, nextGradle, "utf8");
    process.stdout.write(`  [changed]   ${gradleRel} (versionName=${version}, versionCode=${nextCode})\n`);
  }
}

function runLint(root) {
  const lintSh = path.join(root, "scripts", "release", "version-lint.sh");
  const res = spawnSync("bash", [lintSh, "--root", root], { stdio: "inherit" });
  return res.status ?? 1;
}

function main() {
  let args;
  try {
    args = parseArgs(process.argv.slice(2));
  } catch (e) {
    process.stderr.write(`[FATAL] ${e.message}\n`);
    help();
    return 2;
  }
  if (args.help || !args.version) {
    help();
    return args.help ? 0 : 2;
  }
  if (!SEMVER_RE.test(args.version)) {
    process.stderr.write(`[FATAL] 版本号不符合 semver（x.y.z）: ${args.version}\n`);
    return 2;
  }
  if (!["desktop", "android", "all"].includes(args.platform)) {
    process.stderr.write(`[FATAL] --platform 必须是 desktop|android|all，收到: ${args.platform}\n`);
    return 2;
  }
  const root = path.resolve(args.root);
  if (!fs.existsSync(path.join(root, "VERSION"))) {
    process.stderr.write(`[FATAL] --root 下找不到 VERSION: ${root}\n`);
    return 2;
  }

  process.stdout.write(`== set-version: ${args.version} (platform=${args.platform}${args.dryRun ? ", dry-run" : ""}) ==\n`);
  try {
    if (args.platform === "desktop" || args.platform === "all") {
      setDesktop(root, args.version, args.dryRun);
    }
    if (args.platform === "android" || args.platform === "all") {
      setAndroid(root, args.version, args.versionCode, args.dryRun);
    }
  } catch (e) {
    process.stderr.write(`[FATAL] 回写失败: ${e.message}\n`);
    return 1;
  }

  if (args.dryRun) {
    process.stdout.write("dry-run 完成：未写盘，跳过自动 lint。去掉 --dry-run 执行真实回写。\n");
    return 0;
  }
  if (args.noLint) {
    process.stdout.write("已跳过自动 version-lint（--no-lint）。\n");
    return 0;
  }
  process.stdout.write("\n-- 自动运行 version-lint --\n");
  return runLint(root);
}

process.exit(main());
