#!/usr/bin/env node
// G01-03（#102 SEAM）packages/wasm-client headless 加载冒烟（E 段）。
//
// 不依赖浏览器：用 Node 内置 WebAssembly 直接实例化 wasm-pack 产物，验证
//   1. 产物齐全且非空（package.json / *.wasm magic / JS glue / .d.ts）；
//   2. wasm 二进制可被实例化、导入可解析（initSync 成功）；
//   3. 导出面完整：WxlikeCore 静态工厂 + 全部核心方法、WxlikeSubscription。
//
// 这只证明"构建产物在 JS 运行时可加载、导出形状正确"，**不**证明浏览器内
// IndexedDB / fetch / WebSocket / WebCrypto / Web Locks 双账号闭环——那部分
// 见 integration-requests/G01/G01-03-e-segment.yaml 的浏览器验收阻塞项。
//
// 退出码：0 SMOKE_PASS；1 实例化/导出失败（真实坏产物）；2 产物缺失/包描述损坏；
//        3 --runtime 模式下 Node 无浏览器 API（NOT_RUN，不是假绿）。
//
// 用法：
//   node tools/wasm-client/smoke.mjs                 # 仅加载冒烟（默认）
//   node tools/wasm-client/smoke.mjs --runtime        # 额外尝试 WxlikeCore.new（需 IndexedDB）
//   node tools/wasm-client/smoke.mjs --base-url URL

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const rootIdx = args.indexOf('--root');
const REPO_ROOT = rootIdx !== -1 ? path.resolve(args[rootIdx + 1]) : path.resolve(SCRIPT_DIR, '..', '..');
const PKG_DIR = path.join(REPO_ROOT, 'packages', 'wasm-client');

const wantRuntime = args.includes('--runtime');
const baseUrlIdx = args.indexOf('--base-url');
const baseUrl = baseUrlIdx !== -1 ? args[baseUrlIdx + 1] : 'http://127.0.0.1:8099';

function fail(code, message) {
  console.error(`SMOKE_FAIL: ${message}`);
  process.exit(code);
}

function checkArtifact(rel, { nonEmpty = true, magic = false } = {}) {
  const abs = path.join(PKG_DIR, rel);
  if (!fs.existsSync(abs)) {
    fail(2, `缺少产物 ${rel}（先运行 bash tools/wasm-client/build.sh 或 ci/run-wasm-client.sh --build）`);
  }
  const stat = fs.statSync(abs);
  if (nonEmpty && stat.size === 0) {
    fail(2, `产物 ${rel} 为空文件，不得视为构建成功`);
  }
  if (magic) {
    const fd = fs.openSync(abs, 'r');
    const buf = Buffer.alloc(4);
    fs.readSync(fd, buf, 0, 4, 0);
    fs.closeSync(fd);
    if (buf[0] !== 0x00 || buf[1] !== 0x61 || buf[2] !== 0x73 || buf[3] !== 0x6d) {
      fail(2, `${rel} 不是合法 wasm 二进制（magic 应为 \\0asm，实际 ${buf.toString('hex')}）`);
    }
  }
  return stat.size;
}

// 1) 产物完整性
const wasmName = 'wxlike-core_bg.wasm';
const jsName = 'wxlike-core.js';
const dtsName = 'wxlike-core.d.ts';
const wasmSize = checkArtifact(wasmName, { magic: true });
const jsSize = checkArtifact(jsName);
const dtsSize = checkArtifact(dtsName);

let pkg;
try {
  pkg = JSON.parse(fs.readFileSync(path.join(PKG_DIR, 'package.json'), 'utf8'));
} catch (err) {
  fail(2, `package.json 无法解析: ${err.message}`);
}
for (const field of ['main', 'types']) {
  const target = pkg[field];
  if (!target) fail(2, `package.json 缺 ${field}`);
  if (!fs.existsSync(path.join(PKG_DIR, target))) {
    fail(2, `package.json ${field}=${target} 指向的文件不存在`);
  }
}
for (const file of pkg.files || []) {
  if (!fs.existsSync(path.join(PKG_DIR, file))) {
    fail(2, `package.json files 声明的 ${file} 不存在`);
  }
}

// 2) 实例化（initSync 直接吃 wasm 字节，不依赖 fetch/浏览器）
let mod;
try {
  mod = await import(pathToFileURL(path.join(PKG_DIR, jsName)).href);
} catch (err) {
  fail(1, `JS glue 导入失败: ${err.message.split('\n')[0]}`);
}
const initSync = mod.initSync || mod.default;
if (typeof initSync !== 'function') {
  fail(1, 'JS glue 未导出 initSync/default 初始化函数');
}
const wasmBytes = fs.readFileSync(path.join(PKG_DIR, wasmName));
let initOutput;
try {
  // wasm-bindgen 0.13 的非弃用签名：initSync({ module: bytes })
  initOutput = initSync({ module: wasmBytes });
} catch (err) {
  fail(1, `wasm 实例化失败（导入不满足或二进制损坏）: ${String(err.message || err).split('\n')[0]}`);
}
if (!initOutput || typeof initOutput !== 'object') {
  fail(1, 'initSync 未返回实例化输出');
}

// 3) 导出面
const { WxlikeCore, WxlikeSubscription } = mod;
if (typeof WxlikeCore !== 'function') {
  fail(1, '导出缺少 WxlikeCore 类');
}
if (typeof WxlikeCore.new !== 'function') {
  fail(1, 'WxlikeCore 缺少静态工厂 new(baseUrl)');
}
const requiredMethods = [
  'capabilities', 'dispatch', 'pump_once', 'retry_outbox', 'set_token',
  'shutdown', 'subscribe', 'clear_local_state',
];
const missingMethods = requiredMethods.filter((m) => typeof WxlikeCore.prototype[m] !== 'function');
if (missingMethods.length) {
  fail(1, `WxlikeCore 原型缺少方法: ${missingMethods.join(', ')}`);
}
if (typeof WxlikeSubscription !== 'function') {
  fail(1, '导出缺少 WxlikeSubscription 类');
}
for (const m of ['unsubscribe', 'isUnsubscribed']) {
  if (typeof WxlikeSubscription.prototype[m] !== 'function') {
    fail(1, `WxlikeSubscription 缺少方法 ${m}`);
  }
}

console.log('SMOKE_PASS: wasm-client 加载闭环成立（Node headless）');
console.log(`  package=${pkg.name}@${pkg.version} main=${pkg.main} types=${pkg.types}`);
console.log(`  artifacts: ${wasmName}=${wasmSize}B, ${jsName}=${jsSize}B, ${dtsName}=${dtsSize}B`);
console.log(`  exports: WxlikeCore.new + ${requiredMethods.length} methods, WxlikeSubscription`);

// 4) 可选运行时探针（默认不跑；Node 无 IndexedDB 时如实 NOT_RUN）
if (wantRuntime) {
  if (typeof globalThis.indexedDB === 'undefined') {
    console.log('NOT_RUN: --runtime 需要 IndexedDB（WxlikeCore.new 打开本地库并获取租约）；'
      + '当前 Node 运行时无全局 indexedDB，浏览器双账号闭环需 headless Chrome，见 G01-03-e-segment.yaml');
    process.exit(3);
  }
  try {
    const core = await Promise.race([
      WxlikeCore.new(baseUrl),
      new Promise((_, reject) => setTimeout(() => reject(new Error('new() 8s 超时')), 8000)),
    ]);
    if (!core || typeof core.capabilities !== 'function') {
      fail(1, 'WxlikeCore.new 返回对象缺少 capabilities()');
    }
    console.log(`SMOKE_PASS_RUNTIME: WxlikeCore.new(${baseUrl}) 成功`);
    await core.shutdown?.();
  } catch (err) {
    fail(1, `WxlikeCore.new(${baseUrl}) 失败: ${String(err.message || err).split('\n')[0]}`);
  }
}
process.exit(0);
