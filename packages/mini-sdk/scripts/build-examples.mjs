#!/usr/bin/env node
/**
 * G08-05 离线示例小程序批量构建 + 校验脚本。
 *
 * 对 examples/ 下每个含 mini.template.json 的示例：
 *   1. 用 `mini pack` 打成 .dpage 包（离线，不访问任何发布服务）；
 *   2. 解析 pack 报告，断言 app_id / version / digest 与模板一致、blob 非空；
 *   3. 用 `mini inspect` 回读，断言 app_id/version、入口资源已密封且非空。
 *
 * 运行器选择（全部离线）：
 *   - 优先仓库内已构建的 target/debug/mini；
 *   - 否则回退 `cargo run -p wxlike-miniapps --bin mini --`（首次会本地编译）；
 *   - 若 cargo/二进制都不可用，则退化为 Node 侧模板结构校验（不产 blob），
 *     仍能在无 Rust 工具链的 CI 里验证示例清单完整性。
 *
 * 退出码：全部通过 0；任一示例失败 1。
 */

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, statSync, mkdirSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SDK_ROOT = path.resolve(HERE, "..");
const REPO_ROOT = path.resolve(SDK_ROOT, "..", "..");
const EXAMPLES_DIR = path.join(SDK_ROOT, "examples");
const DIST_DIR = path.join(SDK_ROOT, "dist");

const REQUIRED_TEMPLATE_FIELDS = ["app_id", "name", "version", "entry", "min_host"];

function log(msg) {
  process.stdout.write(`${msg}\n`);
}

function fail(msg) {
  process.stderr.write(`build-examples: ${msg}\n`);
  process.exit(1);
}

function resolveRunner() {
  const exeName = process.platform === "win32" ? "mini.exe" : "mini";
  const debugBin = path.join(REPO_ROOT, "target", "debug", exeName);
  if (existsSync(debugBin)) {
    return { kind: "bin", command: debugBin, prefixArgs: [], label: debugBin };
  }
  const cargo = process.platform === "win32" ? "cargo.exe" : "cargo";
  const probe = spawnSync(cargo, ["--version"], { encoding: "utf8" });
  if (probe.status === 0) {
    return {
      kind: "cargo",
      command: cargo,
      prefixArgs: ["run", "-p", "wxlike-miniapps", "--bin", "mini", "--"],
      label: "cargo run -p wxlike-miniapps --bin mini --",
    };
  }
  return null;
}

function runMini(runner, cliArgs) {
  const args = [...runner.prefixArgs, ...cliArgs];
  const res = spawnSync(runner.command, args, {
    cwd: REPO_ROOT,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  if (res.error) {
    throw new Error(`无法启动 ${runner.label}: ${res.error.message}`);
  }
  if (res.status !== 0) {
    throw new Error(
      `${runner.label} ${cliArgs.join(" ")} 退出 ${res.status}\n${res.stderr || res.stdout}`,
    );
  }
  const stdout = (res.stdout || "").trim();
  try {
    return JSON.parse(stdout);
  } catch {
    throw new Error(`mini 输出不是 JSON：${stdout.slice(0, 500)}`);
  }
}

function listExampleDirs() {
  if (!existsSync(EXAMPLES_DIR)) fail(`示例目录不存在：${EXAMPLES_DIR}`);
  return readdirSync(EXAMPLES_DIR, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => path.join(EXAMPLES_DIR, entry.name))
    .filter((dir) => existsSync(path.join(dir, "mini.template.json")))
    .sort();
}

function validateTemplateShape(dir, template) {
  const problems = [];
  for (const field of REQUIRED_TEMPLATE_FIELDS) {
    if (template[field] === undefined || template[field] === "") {
      problems.push(`缺少必填字段 ${field}`);
    }
  }
  if (!/^[a-z0-9]+(\.[a-z0-9_-]+)+$/.test(String(template.app_id ?? ""))) {
    problems.push(`app_id 形态非法：${template.app_id}`);
  }
  if (!/^\d+\.\d+\.\d+/.test(String(template.version ?? ""))) {
    problems.push(`version 必须是 semver：${template.version}`);
  }
  if (!Array.isArray(template.capabilities)) {
    problems.push("capabilities 必须是数组");
  }
  const entryPath = path.join(dir, String(template.entry ?? "index.js"));
  if (!existsSync(entryPath)) problems.push(`入口文件不存在：${template.entry}`);
  return problems;
}

function buildWithMini(runner, dir) {
  const templatePath = path.join(dir, "mini.template.json");
  const template = JSON.parse(readFileSync(templatePath, "utf8"));
  const problems = validateTemplateShape(dir, template);
  if (problems.length) fail(`${path.basename(dir)} 模板校验失败：\n - ${problems.join("\n - ")}`);

  mkdirSync(DIST_DIR, { recursive: true });
  const outBlob = path.join(DIST_DIR, `${template.app_id}-${template.version}.dpage`);

  const packReport = runMini(runner, [
    "pack",
    dir,
    "--manifest",
    templatePath,
    "--out",
    outBlob,
  ]);
  if (packReport.app_id !== template.app_id) {
    fail(`${template.app_id}: pack app_id 不一致：${packReport.app_id}`);
  }
  if (packReport.version !== template.version) {
    fail(`${template.app_id}: pack version 不一致：${packReport.version}`);
  }
  if (!packReport.digest || typeof packReport.digest !== "string" || packReport.digest.length < 16) {
    fail(`${template.app_id}: pack 报告缺少有效 digest`);
  }
  if (!existsSync(outBlob) || statSync(outBlob).size === 0) {
    fail(`${template.app_id}: 产物 blob 缺失或为空：${outBlob}`);
  }

  const inspectReport = runMini(runner, ["inspect", outBlob]);
  if (inspectReport.app_id !== template.app_id) {
    fail(`${template.app_id}: inspect app_id 不一致：${inspectReport.app_id}`);
  }
  if (inspectReport.version !== template.version) {
    fail(`${template.app_id}: inspect version 不一致：${inspectReport.version}`);
  }
  const entryResource = (inspectReport.resources ?? []).find(
    (r) => r.path === template.entry,
  );
  if (!entryResource || entryResource.bytes <= 0) {
    fail(`${template.app_id}: inspect 未密封入口资源 ${template.entry}`);
  }

  return {
    app_id: template.app_id,
    version: template.version,
    blob: path.relative(SDK_ROOT, outBlob),
    digest: packReport.digest,
    resources: inspectReport.resources.length,
  };
}

function nodeFallback(dir) {
  const templatePath = path.join(dir, "mini.template.json");
  const template = JSON.parse(readFileSync(templatePath, "utf8"));
  const problems = validateTemplateShape(dir, template);
  if (problems.length) fail(`${path.basename(dir)} 模板校验失败：\n - ${problems.join("\n - ")}`);
  return {
    app_id: template.app_id,
    version: template.version,
    blob: "(node-fallback 未生成 blob)",
    digest: null,
    resources: 1,
  };
}

function main() {
  const dirs = listExampleDirs();
  if (dirs.length === 0) fail(`examples/ 下没有含 mini.template.json 的示例`);

  const runner = resolveRunner();
  const mode = runner ? `mini CLI（${runner.label}）` : "Node 模板结构校验回退（无 cargo/mini）";
  log(`G08-05 离线构建示例：${dirs.length} 个，模式：${mode}`);

  const results = [];
  for (const dir of dirs) {
    const result = runner ? buildWithMini(runner, dir) : nodeFallback(dir);
    results.push(result);
    log(
      `  ✓ ${result.app_id}@${result.version} -> ${result.blob}` +
        (result.digest ? ` digest=${result.digest.slice(0, 16)}… resources=${result.resources}` : ""),
    );
  }

  log(`全部 ${results.length} 个示例通过离线校验。`);
}

main();
