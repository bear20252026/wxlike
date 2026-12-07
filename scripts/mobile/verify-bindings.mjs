#!/usr/bin/env node
// scripts/mobile/verify-bindings.mjs
//
// 原生移动端（Kotlin/Swift 壳）与共享 Rust core 的**静态契约交叉校验器**。
//
// 它不替代 `gradlew assembleDebug` / `xcodebuild` 的真实编译，只回答三件事：
//   (a) 壳派发的 action（`dispatch("a.b")` 直接字面量，以及喂给 dispatch 的
//       action 常量 / `actionId = "a.b"` 构造）是否存在于 crates/cmd 目录
//       （src/**/*.rs 命令字面量 + data/entries/*.json 的 command）；
//   (b) 壳引用的 FFI 类型（CoreHandle/EventSink/SessionInfo/WxlikeError 及
//       crates/ffi 导出的其余类型；Kotlin 错误名为 WxlikeException）是否出现在
//       对应平台生成的 Kotlin/Swift 绑定里；
//   (c) 壳调用的 core 方法（dispatch/poll/subscribe/cancel/pending/dispose/open
//       以及 core-like 接收者上的方法）是否出现在对应平台生成绑定里。
//
// 流程：
//   1. 真实跑 `cargo build -p wxlike-ffi --features bindgen` +
//      `crates/ffi/regenerate.sh debug` 生成 Kotlin/Swift（--skip-build 可跳过，
//      供 CI 在 regenerate 步骤之后复跑）；
//   2. 只读扫描 apps/mobile-android/**/*.kt 与 apps/mobile-ios/**/*.swift；
//   3. 与 crates/cmd、crates/ffi/generated/{kotlin,swift} 交叉核对；
//   4. 输出缺失清单。
//
// 退出码：
//   0  全部通过；
//   1  发现缺失（action/类型/方法），或构建/生成真实失败；
//   3  前置条件不满足（壳目录尚未创建、缺 cargo、--skip-build 但绑定未生成等），
//      属于 NOT_RUN，不是代码失败，也不是假绿。
//
// 用法：
//   node scripts/mobile/verify-bindings.mjs                 # 构建+生成+校验
//   node scripts/mobile/verify-bindings.mjs --skip-build     # 绑定已生成，只校验
//   node scripts/mobile/verify-bindings.mjs --json           # 额外输出 JSON 报告
//   node scripts/mobile/verify-bindings.mjs --self-test     # 内置合成夹具自测（不碰 cargo）
//   node scripts/mobile/verify-bindings.mjs --check-exports # 普查真实生成绑定是否含 Round2 关键导出
//   node scripts/mobile/verify-bindings.mjs --root <dir>     # 指定仓库根（自测用）

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const DEFAULT_ROOT = path.resolve(SCRIPT_DIR, '..', '..');

const SHELL_DIRS = [
  { platform: 'android', rel: 'apps/mobile-android', exts: ['.kt'], bindingLang: 'kotlin' },
  { platform: 'ios', rel: 'apps/mobile-ios', exts: ['.swift'], bindingLang: 'swift' },
];

const CMD_SRC_DIR = 'crates/cmd/src';
const CMD_ENTRIES_DIR = 'crates/cmd/data/entries';
const FFI_LIB_RS = 'crates/ffi/src/lib.rs';
const BINDING_DIRS = [
  { lang: 'kotlin', rel: 'crates/ffi/generated/kotlin', exts: ['.kt'] },
  { lang: 'swift', rel: 'crates/ffi/generated/swift', exts: ['.swift'] },
];

// crates/ffi/src/lib.rs `pub use` 之外的兜底类型清单（防止解析失败时漏检）。
const FALLBACK_FFI_TYPES = [
  'CoreHandle', 'EventSink', 'SessionInfo', 'WxlikeError', 'Cache', 'WxlikeClient',
  'ChatMessage', 'FfiMediaBlob', 'FfiMediaUploadResult', 'FfiMediaUploadSession',
  'FfiMediaUploadStatus', 'FfiQrDecision', 'FfiQrExchangeResult', 'FfiQrPoll',
  'FfiQrScanResult', 'FfiQrTicket', 'FfiSmsChallenge', 'FfiUploadPartAck',
  'ConversationList', 'ConversationRow', 'FlushReport', 'LiveInfo', 'LiveState',
  'MessagePage', 'OutboxEntry', 'OutboxState', 'OutboxSummary', 'SendOutcome', 'UnreadState',
  // 平台生成名 / 协议名（uniffi 官方后端差异）
  'WxlikeException', 'CoreHandleProtocol',
];

// CoreHandle / WxlikeClient 的公开方法（crates/ffi/src/core_handle.rs、client/mod.rs）。
// 壳里以这些名字调用时，即使接收者变量名不含 core/handle/client 也纳入校验。
// 统一存 normIdent 形式（小写去下划线），使壳里的 camelCase（setToken）与 Rust
// snake_case（set_token）都能命中；比对时同样走 normIdent。
const KNOWN_CORE_METHODS = new Set([
  // CoreHandle 基础面
  'open', 'dispatch', 'poll', 'subscribe', 'cancel', 'pending', 'dispose',
  // Round2：CoreHandle token / outbox / secrets 注入（core_handle.rs）
  'settoken', 'cleartoken', 'outboxstatus', 'outboxflush', 'outboxretry', 'outboxdrop',
  'openwithsecrets',
  // WxlikeClient 类型化面（壳经网关调用，兜底识别；client/mod.rs）
  'mediauploadpart', 'mediauploadbegin', 'mediauploadcomplete', 'mediauploadstatus',
  'mediablobget', 'flushoutbox', 'retryoutbox', 'dropoutbox', 'registerpushtoken',
]);

// FFI 类型名（Kotlin/Swift 生成）。壳里以 `name: FfiType` 声明的接收者才是
// 真正的 FFI 对象；包装层（CoreGateway / WxlikeClientGateway）的变量虽常叫
// core/client，但类型不是 FFI，其上的壳自定义方法（startSubscribing/smsChallenge）
// 不应被当成 FFI 方法校验。
const FFI_TYPE_NAMES = 'CoreHandle|CoreHandleProtocol|CoreHandleInterface|WxlikeClient|EventSink';
const FFI_TYPE_RE = new RegExp(`\\b([A-Za-z_][A-Za-z0-9_]*)\\s*:\\s*(?:${FFI_TYPE_NAMES})\\b`, 'g');

const ACTION_RE = /^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+$/;
const DOTTED_TOKEN_RE = /[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+/g;
const STRING_LITERAL_RE = /"((?:\\.|[^"\\])*)"|'((?:\\.|[^'\\])*)'/g;
const METHOD_CALL_RE = /\b([A-Za-z_][A-Za-z0-9_]*)\.([A-Za-z_][A-Za-z0-9_]*)\s*\(/g;
// 显式 action 构造上下文：actionId = "x" / action = "x" / action_id: "x" / CoreActionRequest(...)
const ACTION_CONTEXT_RE = /(action_?id|coreactionrequest|dispatch)\b[^"']{0,120}$/i;

function log(msg) {
  process.stdout.write(`${msg}\n`);
}

function normIdent(name) {
  // 归一化：小写 + 去下划线，使 Kotlin/Swift camelCase 与 Rust snake_case 可比对。
  return String(name).toLowerCase().replace(/_/g, '');
}

function walkFiles(dir, exts) {
  const out = [];
  if (!fs.existsSync(dir)) return out;
  const skip = new Set(['node_modules', '.gradle', 'build', '.git', '.idea', 'DerivedData']);
  const stack = [dir];
  while (stack.length) {
    const cur = stack.pop();
    let entries;
    try {
      entries = fs.readdirSync(cur, { withFileTypes: true });
    } catch {
      continue;
    }
    for (const ent of entries) {
      if (skip.has(ent.name)) continue;
      const p = path.join(cur, ent.name);
      if (ent.isDirectory()) stack.push(p);
      else if (exts.some((e) => p.endsWith(e))) out.push(p);
    }
  }
  return out;
}

function lineOf(text, index) {
  let n = 1;
  for (let i = 0; i < index && i < text.length; i++) if (text[i] === '\n') n++;
  return n;
}

// 找到 `dispatch(` 调用的实参窗口（做括号配对，容忍嵌套括号与字符串）。
function matchCallWindow(text, openParenIndex) {
  let depth = 0;
  let inStr = null;
  let escape = false;
  for (let i = openParenIndex; i < text.length; i++) {
    const ch = text[i];
    if (inStr) {
      if (escape) escape = false;
      else if (ch === '\\') escape = true;
      else if (ch === inStr) inStr = null;
      continue;
    }
    if (ch === '"' || ch === "'" || ch === '`') { inStr = ch; continue; }
    if (ch === '(') depth++;
    else if (ch === ')') {
      depth--;
      if (depth === 0) return text.slice(openParenIndex + 1, i);
    }
  }
  return text.slice(openParenIndex + 1);
}

// 从单个壳文件提取 action：
//  1) dispatch(...) 实参窗口内的 action（直接字面量 / JSON action 字段）；
//  2) 壳内 action 常量 / actionId 构造里的点分字面量（喂给 dispatch 的间接派发）。
function extractActionsFromShell(text, file, cmdNamespaces) {
  const found = [];
  const seen = new Set();
  const push = (action, line, kind) => {
    const key = `${action}@${file}:${line}`;
    if (seen.has(key)) return;
    seen.add(key);
    found.push({ action, file, line, kind });
  };

  // 1) dispatch 调用窗口
  const dispatchRe = /\bdispatch\s*\(/g;
  let m;
  while ((m = dispatchRe.exec(text)) !== null) {
    const window = matchCallWindow(text, m.index + m[0].length - 1);
    const line = lineOf(text, m.index);
    const jsonAction = /"action"\s*:\s*"([^"]+)"/.exec(window);
    if (jsonAction && ACTION_RE.test(jsonAction[1])) push(jsonAction[1], line, 'dispatch-json');
    for (const sm of window.matchAll(STRING_LITERAL_RE)) {
      const lit = (sm[1] ?? sm[2] ?? '').trim();
      if (ACTION_RE.test(lit)) push(lit, line, 'dispatch-arg');
    }
    for (const tm of window.matchAll(DOTTED_TOKEN_RE)) {
      if (ACTION_RE.test(tm[0])) push(tm[0], line, 'dispatch-arg');
    }
  }

  // 2) 常量 / actionId 上下文（间接派发）
  for (const sm of text.matchAll(STRING_LITERAL_RE)) {
    const lit = (sm[1] ?? sm[2] ?? '').trim();
    if (!ACTION_RE.test(lit)) continue;
    const line = lineOf(text, sm.index);
    const prefix = text.slice(Math.max(0, sm.index - 120), sm.index);
    const ns = lit.split('.')[0];
    const inActionContext = ACTION_CONTEXT_RE.test(prefix);
    if (cmdNamespaces.has(ns) || inActionContext) {
      push(lit, line, inActionContext ? 'action-context' : 'action-constant');
    }
  }
  return found;
}

// 收集文件内显式声明为 FFI 类型的接收者变量名（Kotlin/Swift 属性与函数参数）。
function extractFfiReceivers(text) {
  const receivers = new Set();
  for (const m of text.matchAll(FFI_TYPE_RE)) receivers.add(m[1]);
  return receivers;
}

function extractMethodsFromShell(text, file, ffiReceivers) {
  const found = [];
  const re = new RegExp(METHOD_CALL_RE.source, 'g');
  let m;
  while ((m = re.exec(text)) !== null) {
    const receiver = m[1];
    const method = m[2];
    // 命中 FFI 类型接收者（如 handle: CoreHandle、client: WxlikeClient），
    // 或方法名本身就是 CoreHandle/WxlikeClient 公开面（兜底未显式标注类型的调用；
    // 归一化后比对，兼容壳侧 camelCase 与 Rust snake_case）。
    const keep = ffiReceivers.has(receiver) || KNOWN_CORE_METHODS.has(normIdent(method));
    if (!keep) continue;
    found.push({ method, receiver, file, line: lineOf(text, m.index) });
  }
  return found;
}

function extractTypeReferences(text, file, ffiTypes) {
  const found = [];
  for (const type of ffiTypes) {
    const re = new RegExp(`\\b${type.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\b`, 'g');
    if (re.test(text)) found.push({ type, file });
  }
  return found;
}

function collectJsonCommands(dir) {
  const ids = new Set();
  if (!fs.existsSync(dir)) return ids;
  const walk = (node) => {
    if (Array.isArray(node)) { node.forEach(walk); return; }
    if (node && typeof node === 'object') {
      if (typeof node.command === 'string' && ACTION_RE.test(node.command)) ids.add(node.command);
      for (const v of Object.values(node)) walk(v);
    }
  };
  for (const file of walkFiles(dir, ['.json'])) {
    try { walk(JSON.parse(fs.readFileSync(file, 'utf8'))); } catch { /* 非 JSON 或解析失败跳过 */ }
  }
  return ids;
}

function loadCmdActions(root) {
  const set = new Set();
  const srcDir = path.join(root, CMD_SRC_DIR);
  if (fs.existsSync(srcDir)) {
    for (const file of walkFiles(srcDir, ['.rs'])) {
      const text = fs.readFileSync(file, 'utf8');
      for (const sm of text.matchAll(STRING_LITERAL_RE)) {
        const lit = (sm[1] ?? sm[2] ?? '').trim();
        if (ACTION_RE.test(lit)) set.add(lit);
      }
      for (const tm of text.matchAll(DOTTED_TOKEN_RE)) {
        if (ACTION_RE.test(tm[0])) set.add(tm[0]);
      }
    }
  }
  for (const id of collectJsonCommands(path.join(root, CMD_ENTRIES_DIR))) set.add(id);
  return set;
}

function parseFfiExportTypes(root) {
  const file = path.join(root, FFI_LIB_RS);
  const types = new Set(FALLBACK_FFI_TYPES);
  if (fs.existsSync(file)) {
    const text = fs.readFileSync(file, 'utf8');
    for (const stmt of text.matchAll(/pub\s+use\s+[^;]+;/gs)) {
      for (const id of stmt[0].matchAll(/[A-Za-z_][A-Za-z0-9_]*/g)) {
        const name = id[0];
        if (/^[A-Z][A-Za-z0-9_]+$/.test(name)) types.add(name);
      }
    }
  }
  return [...types];
}

function loadBindingCorpus(root, lang) {
  const b = BINDING_DIRS.find((x) => x.lang === lang);
  if (!b) return null;
  const files = walkFiles(path.join(root, b.rel), b.exts);
  if (files.length === 0) return null;
  const norm = new Set();
  for (const file of files) {
    const text = fs.readFileSync(file, 'utf8');
    for (const m of text.matchAll(/[A-Za-z_][A-Za-z0-9_]*/g)) norm.add(normIdent(m[0]));
  }
  return { files, norm };
}

function findCargo() {
  if (process.env.CARGO && fs.existsSync(process.env.CARGO)) return process.env.CARGO;
  const homeCargo = path.join(os.homedir(), '.cargo', 'bin', 'cargo');
  if (fs.existsSync(homeCargo)) return homeCargo;
  return 'cargo'; // 交给 PATH；调用失败时归类为缺工具链
}

function runBuildAndGenerate(root) {
  const cargo = findCargo();
  try {
    execFileSync(cargo, ['build', '-p', 'wxlike-ffi', '--features', 'bindgen'], {
      cwd: root, stdio: ['ignore', 'pipe', 'pipe'],
    });
  } catch (err) {
    const detail = (err.stderr ? err.stderr.toString() : '') + (err.stdout ? err.stdout.toString() : '');
    return { ok: false, reason: `cargo build -p wxlike-ffi --features bindgen 失败：\n${detail.slice(-4000)}` };
  }
  try {
    execFileSync('bash', ['crates/ffi/regenerate.sh', 'debug'], {
      cwd: root, stdio: ['ignore', 'pipe', 'pipe'],
    });
  } catch (err) {
    const detail = (err.stderr ? err.stderr.toString() : '') + (err.stdout ? err.stdout.toString() : '');
    return { ok: false, reason: `crates/ffi/regenerate.sh debug 失败：\n${detail.slice(-4000)}` };
  }
  return { ok: true };
}

function collectShellFiles(root) {
  const collected = [];
  const missing = [];
  for (const sd of SHELL_DIRS) {
    const dir = path.join(root, sd.rel);
    if (!fs.existsSync(dir)) { missing.push(sd.rel); continue; }
    for (const file of walkFiles(dir, sd.exts)) {
      collected.push({ platform: sd.platform, bindingLang: sd.bindingLang, file });
    }
  }
  return { collected, missing };
}

// 核心校验。返回 { code, report }；不调用 process.exit，便于 --self-test 复用。
function run(root, opts = {}) {
  const skipBuild = !!opts.skipBuild;
  const asJson = !!opts.json;

  const { collected: shellFiles, missing: missingShellDirs } = collectShellFiles(root);
  if (shellFiles.length === 0) {
    const msg = [
      'NOT_RUN: 原生壳目录尚未创建，verify-bindings 无壳可校验（退出码 3，非失败）。',
      `  期望目录：${SHELL_DIRS.map((d) => d.rel).join('、')}`,
      '  并行目录（apps/mobile-android、apps/mobile-ios、contracts/mobile）就绪后运行：',
      '    node scripts/mobile/verify-bindings.mjs',
    ].join('\n');
    return { code: 3, report: { status: 'not-run', reason: 'shell-dirs-absent', missingShellDirs, message: msg } };
  }

  if (!skipBuild) {
    const built = runBuildAndGenerate(root);
    if (!built.ok) {
      const cargoMissing = /no such file|ENOENT|not found/i.test(built.reason) && !fs.existsSync(findCargo());
      return {
        code: cargoMissing ? 3 : 1,
        report: { status: cargoMissing ? 'not-run' : 'fail', reason: cargoMissing ? 'cargo-missing' : 'build-failed', message: built.reason },
      };
    }
  }

  const cmdActions = loadCmdActions(root);
  if (cmdActions.size === 0) {
    return { code: 3, report: { status: 'not-run', reason: 'crates/cmd-absent', message: `未在 ${CMD_SRC_DIR} / ${CMD_ENTRIES_DIR} 读到任何 action，仓库布局异常或 crates/cmd 缺失。` } };
  }
  const cmdNamespaces = new Set([...cmdActions].map((a) => a.split('.')[0]));

  const neededLangs = [...new Set(shellFiles.map((f) => f.bindingLang))];
  const corpora = {};
  for (const lang of ['kotlin', 'swift']) {
    corpora[lang] = loadBindingCorpus(root, lang);
  }
  const missingCorpus = neededLangs.filter((lang) => !corpora[lang]);
  if (missingCorpus.length > 0) {
    return {
      code: skipBuild ? 3 : 1,
      report: {
        status: skipBuild ? 'not-run' : 'fail',
        reason: 'bindings-absent',
        message: skipBuild
          ? `未找到 ${missingCorpus.join('/')} 生成绑定；先运行 bash crates/ffi/regenerate.sh debug，或去掉 --skip-build。`
          : `构建/生成后仍未找到 ${missingCorpus.join('/')} 绑定（crates/ffi/generated/）。`,
      },
    };
  }

  const ffiTypes = parseFfiExportTypes(root);

  const actions = [];
  const types = [];
  const methods = [];
  for (const { platform, bindingLang, file } of shellFiles) {
    const text = fs.readFileSync(file, 'utf8');
    const ffiReceivers = extractFfiReceivers(text);
    for (const a of extractActionsFromShell(text, file, cmdNamespaces)) actions.push({ ...a, platform });
    for (const t of extractTypeReferences(text, file, ffiTypes)) types.push({ ...t, platform, bindingLang });
    for (const m of extractMethodsFromShell(text, file, ffiReceivers)) methods.push({ ...m, platform, bindingLang });
  }

  // (a) action ↔ crates/cmd
  const actionSeen = new Map();
  const actionMissing = [];
  for (const a of actions) {
    if (!actionSeen.has(a.action)) actionSeen.set(a.action, []);
    actionSeen.get(a.action).push(`${a.file}:${a.line}`);
    if (!cmdActions.has(a.action)) {
      actionMissing.push({ action: a.action, platform: a.platform, locations: [`${a.file}:${a.line}`] });
    }
  }
  const actionMissingUnique = [...new Map(actionMissing.map((x) => [x.action, x])).values()];

  // (b) 类型 ↔ 对应平台生成绑定（含 Kotlin 错误名别名 WxlikeError→WxlikeException）
  const typeMissing = [];
  const typeSeen = new Set();
  for (const t of types) {
    const key = `${t.platform}:${t.type}`;
    if (typeSeen.has(key)) continue;
    typeSeen.add(key);
    const corpus = corpora[t.bindingLang];
    if (corpus.norm.has(normIdent(t.type))) continue;
    if (t.bindingLang === 'kotlin' && t.type === 'WxlikeError' && corpus.norm.has('wxlikeexception')) continue;
    typeMissing.push({ type: t.type, platform: t.platform, file: t.file });
  }

  // (c) 方法 ↔ 对应平台生成绑定
  const methodMissing = [];
  const methodSeen = new Set();
  for (const m of methods) {
    const key = `${m.platform}:${m.method}@${m.receiver}`;
    if (methodSeen.has(key)) continue;
    methodSeen.add(key);
    const corpus = corpora[m.bindingLang];
    if (!corpus.norm.has(normIdent(m.method))) {
      methodMissing.push({ method: m.method, receiver: m.receiver, platform: m.platform, file: m.file, line: m.line });
    }
  }

  const missingCount = actionMissingUnique.length + typeMissing.length + methodMissing.length;
  const report = {
    status: missingCount === 0 ? 'pass' : 'fail',
    root,
    shellFiles: shellFiles.length,
    missingShellDirs,
    cmdActionCount: cmdActions.size,
    bindingFiles: {
      kotlin: corpora.kotlin ? corpora.kotlin.files.length : 0,
      swift: corpora.swift ? corpora.swift.files.length : 0,
    },
    actions: { checked: actionSeen.size, missing: actionMissingUnique },
    types: { checked: typeSeen.size, missing: typeMissing },
    methods: { checked: methodSeen.size, missing: methodMissing },
  };

  if (!asJson) {
    log('== mobile binding contract verification ==');
    log(`root: ${root}`);
    log(`shell files scanned: ${shellFiles.length}（缺失目录: ${missingShellDirs.join(', ') || '无'}）`);
    log(`crates/cmd actions indexed: ${cmdActions.size}; binding files: kotlin=${corpora.kotlin ? corpora.kotlin.files.length : 0} swift=${corpora.swift ? corpora.swift.files.length : 0}`);
    log('');
    log(`[actions] 派发 action 去重 ${actionSeen.size} 个（dispatch 实参 + action 常量/actionId）`);
    if (actionMissingUnique.length === 0) log('  [OK] 全部 action 存在于 crates/cmd');
    else for (const x of actionMissingUnique) log(`  [MISSING] action "${x.action}"（${x.platform}）不在 crates/cmd（引用: ${x.locations.join(', ')}）`);
    log(`[types] FFI 类型引用 ${typeSeen.size} 个`);
    if (typeMissing.length === 0) log('  [OK] 全部引用类型出现在对应平台生成绑定');
    else for (const x of typeMissing) log(`  [MISSING] 类型 "${x.type}"（${x.platform}）未出现在生成绑定（${x.file}）`);
    log(`[methods] core 方法调用 ${methodSeen.size} 个`);
    if (methodMissing.length === 0) log('  [OK] 全部 core 方法出现在对应平台生成绑定');
    else for (const x of methodMissing) log(`  [MISSING] 方法 "${x.receiver}.${x.method}"（${x.platform}）未出现在生成绑定（${x.file}:${x.line}）`);
    log('');
    if (missingCount === 0) {
      log('PASS: 壳引用的 action / FFI 类型 / core 方法均能在命令表与生成绑定中找到。');
      log('注意：这是静态契约校验，不替代 gradlew/xcodebuild 真实编译与真机验证。');
    } else {
      log(`FAIL: ${missingCount} 项缺失（action ${actionMissingUnique.length} / 类型 ${typeMissing.length} / 方法 ${methodMissing.length}）。`);
    }
  }
  return { code: missingCount === 0 ? 0 : 1, report };
}

// 期望在生成绑定中出现的 Round2 关键导出（canonical snake 名；语料归一化后匹配 camelCase）。
// 仅普查"生成绑定是否真的导出"，不替代壳↔绑定的方法交叉校验（run）。
const EXPECTED_EXPORTS = [
  { name: 'CoreHandle', langs: ['kotlin', 'swift'] },
  { name: 'EventSink', langs: ['kotlin', 'swift'] },
  { name: 'WxlikeClient', langs: ['kotlin', 'swift'] },
  { name: 'OutboxSummary', langs: ['kotlin', 'swift'] },
  { name: 'set_token', langs: ['kotlin', 'swift'] },
  { name: 'clear_token', langs: ['kotlin', 'swift'] },
  { name: 'open_with_secrets', langs: ['kotlin', 'swift'] },
  { name: 'outbox_status', langs: ['kotlin', 'swift'] },
  { name: 'outbox_flush', langs: ['kotlin', 'swift'] },
  { name: 'outbox_retry', langs: ['kotlin', 'swift'] },
  { name: 'outbox_drop', langs: ['kotlin', 'swift'] },
  { name: 'media_upload_part', langs: ['kotlin', 'swift'] },
];

function checkExports(root) {
  const corpora = {};
  for (const lang of ['kotlin', 'swift']) corpora[lang] = loadBindingCorpus(root, lang);
  const absent = ['kotlin', 'swift'].filter((l) => !corpora[l]);
  if (absent.length) {
    log(`NOT_RUN: 缺少生成绑定（${absent.join('/')}）；先运行 bash crates/ffi/regenerate.sh debug。退出码 3。`);
    return 3;
  }
  const missing = [];
  let checked = 0;
  for (const exp of EXPECTED_EXPORTS) {
    for (const lang of exp.langs) {
      checked += 1;
      if (!corpora[lang].norm.has(normIdent(exp.name))) missing.push(`${exp.name}@${lang}`);
    }
  }
  log('== FFI 导出普查（--check-exports）==');
  log(`期望导出 ${checked} 项（${EXPECTED_EXPORTS.length} 个符号 × 平台）；绑定语料文件 kotlin=${corpora.kotlin.files.length} swift=${corpora.swift.files.length}`);
  if (missing.length === 0) {
    log('PASS: Round2 关键导出（CoreHandle token/outbox/secrets、WxlikeClient media 分片、OutboxSummary）均在生成绑定中。');
    return 0;
  }
  for (const m of missing) log(`  [MISSING] ${m}`);
  log(`FAIL: ${missing.length} 项导出未在生成绑定中找到。`);
  return 1;
}

function runSelfTest() {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wxlike-verify-selftest-'));
  const results = [];
  const assert = (cond, msg) => {
    if (!cond) throw new Error(`self-test 断言失败: ${msg}`);
    results.push(msg);
  };
  try {
    // 1) 空仓库（无壳目录）→ exit 3，不崩栈
    const empty = path.join(tmp, 'empty');
    fs.mkdirSync(empty, { recursive: true });
    const r0 = run(empty, { skipBuild: true, json: true });
    assert(r0.code === 3, '无壳目录时退出码为 3');

    // 2) 良好夹具：action/类型/方法全部对得上（Kotlin 用 WxlikeException）
    const good = path.join(tmp, 'good');
    fs.mkdirSync(path.join(good, 'apps/mobile-android/src'), { recursive: true });
    fs.mkdirSync(path.join(good, 'crates/cmd/src/catalog'), { recursive: true });
    fs.mkdirSync(path.join(good, 'crates/ffi/src'), { recursive: true });
    fs.mkdirSync(path.join(good, 'crates/ffi/generated/kotlin/uniffi/wxlike_ffi'), { recursive: true });
    fs.mkdirSync(path.join(good, 'crates/ffi/generated/swift'), { recursive: true });
    fs.writeFileSync(path.join(good, 'apps/mobile-android/src/Main.kt'), [
      'package com.wxlike',
      'class Main {',
      '  fun f(h: CoreHandle, s: EventSink, i: SessionInfo, e: WxlikeException, c: WxlikeClient) {',
      '    h.dispatch("conv.list")',
      '    h.poll(100)',
      '    h.subscribe(s)',
      '    h.cancel("r1")',
      '    h.dispose()',
      '    h.setToken("t")',
      '    h.clearToken()',
      '    h.outboxStatus()',
      '    h.openWithSecrets("{}", "{}")',
      '    val o: OutboxSummary = c.outboxStatus()',
      '    c.mediaUploadPart("u", 0UL, byteArrayOf(), "d")',
      '  }',
      '}',
    ].join('\n'));
    fs.writeFileSync(path.join(good, 'crates/cmd/src/catalog/mod.rs'), 'const A: &[&str] = &["conv.list", "msg.send"];\n');
    fs.writeFileSync(path.join(good, 'crates/ffi/src/lib.rs'), [
      'pub use core_handle::{CoreHandle, EventSink};',
      'pub use types::{SessionInfo};',
      'pub use error::{WxlikeError};',
    ].join('\n'));
    fs.writeFileSync(path.join(good, 'crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt'), [
      'class CoreHandle { fun dispatch(requestJson: String): String; fun poll(timeoutMs: ULong): String;',
      '  fun subscribe(sink: EventSink); fun cancel(requestId: String); fun dispose();',
      '  fun setToken(token: String); fun clearToken(); fun outboxStatus(): String;',
      '  fun openWithSecrets(configJson: String, secretsJson: String): CoreHandle; }',
      'interface EventSink { fun onEvent(eventJson: String) }',
      'data class SessionInfo(val id: String)',
      'sealed class WxlikeException : Exception()',
      'class WxlikeClient { fun outboxStatus(): OutboxSummary; fun mediaUploadPart(uploadId: String, offset: ULong, bytes: ByteArray, digest: String): FfiUploadPartAck; }',
      'data class OutboxSummary(val pending: UInt)',
      'data class FfiUploadPartAck(val partId: String)',
    ].join('\n'));
    fs.writeFileSync(path.join(good, 'crates/ffi/generated/swift/wxlike_ffi.swift'), 'public class CoreHandle {}\n');
    const r1 = run(good, { skipBuild: true, json: true });
    assert(r1.code === 0, `良好夹具应通过，实际 code=${r1.code}，报告=${JSON.stringify(r1.report?.missing ?? r1.report?.reason)}`);

    // 3) 坏夹具：未知 action（常量间接派发）/ 缺失类型 / 缺失方法
    const bad = path.join(tmp, 'bad');
    fs.mkdirSync(path.join(bad, 'apps/mobile-ios/Sources'), { recursive: true });
    fs.mkdirSync(path.join(bad, 'crates/cmd/src'), { recursive: true });
    fs.mkdirSync(path.join(bad, 'crates/ffi/src'), { recursive: true });
    fs.mkdirSync(path.join(bad, 'crates/ffi/generated/swift'), { recursive: true });
    fs.writeFileSync(path.join(bad, 'apps/mobile-ios/Sources/Shell.swift'), [
      'final class Shell {',
      '  static let bogus: String = "conv.nope"',
      '  func call(_ core: CoreHandle) {',
      '    core.dispatch("conv.list")',
      '    core.bogusMethod()',
      '    let s: SessionInfo? = nil',
      '  }',
      '  func fallback(_ client: AnyObject) {',
      '    client.set_token("x")',
      '  }',
      '}',
    ].join('\n'));
    fs.writeFileSync(path.join(bad, 'crates/cmd/src/lib.rs'), 'const A: &[&str] = &["conv.list"];\n');
    fs.writeFileSync(path.join(bad, 'crates/ffi/src/lib.rs'), 'pub use core_handle::CoreHandle; pub use types::SessionInfo;\n');
    fs.writeFileSync(path.join(bad, 'crates/ffi/generated/swift/wxlike_ffi.swift'), [
      'public class CoreHandle { public func dispatch(requestJson: String) throws -> String { "" } }',
    ].join('\n'));
    const r2 = run(bad, { skipBuild: true, json: true });
    assert(r2.code === 1, '坏夹具应退出 1');
    assert(r2.report.actions.missing.some((x) => x.action === 'conv.nope'), '检出未知 action（常量间接派发）');
    assert(r2.report.methods.missing.some((x) => x.method === 'bogusMethod'), '检出缺失方法');
    assert(r2.report.methods.missing.some((x) => x.method === 'set_token'), '未标注接收者的新方法经 KNOWN 兜底被检出');
    assert(r2.report.types.missing.some((x) => x.type === 'SessionInfo'), '检出缺失类型');

    log('self-test 通过：');
    for (const msg of results) log(`  - ${msg}`);
    return 0;
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
}

function parseArgs(argv) {
  const opts = { skipBuild: false, json: false, selfTest: false, checkExports: false, root: DEFAULT_ROOT };
  for (let i = 2; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--skip-build') opts.skipBuild = true;
    else if (a === '--json') opts.json = true;
    else if (a === '--self-test') opts.selfTest = true;
    else if (a === '--check-exports') opts.checkExports = true;
    else if (a === '--root') { opts.root = path.resolve(argv[++i]); }
    else if (a === '-h' || a === '--help') {
      log('用法: node scripts/mobile/verify-bindings.mjs [--skip-build] [--json] [--self-test] [--check-exports] [--root DIR]');
      process.exit(0);
    } else {
      log(`未知参数: ${a}`);
      process.exit(2);
    }
  }
  return opts;
}

function main() {
  const opts = parseArgs(process.argv);
  if (opts.selfTest) process.exit(runSelfTest());
  if (opts.checkExports) process.exit(checkExports(opts.root));
  const { code } = run(opts.root, opts);
  process.exit(code);
}

main();
