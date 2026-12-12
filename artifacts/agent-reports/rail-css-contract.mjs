#!/usr/bin/env node
/**
 * Rail P0 源码契约断言（非 vitest 补充取证）。
 * 背景：本机 vitest worker 池在本轮环境确定性 60s 超时（见 rail-test-env-blocked.txt），
 * 为不把“测试文件已写”当成“已执行通过”，用本脚本对共享 CSS/组件源码做可复跑的静态契约校验。
 * 它不能替代 vitest 运行时断言；vitest 用例见 src/win/shell/rail-compact.test.tsx、
 * src/win/macos/swipe-rail.test.ts。
 *
 * 复跑：node artifacts/agent-reports/rail-css-contract.mjs
 */
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const read = (p) => readFileSync(resolve(root, p), "utf8");

const winCss = read("apps/desktop-web/src/win/win.css");
const macosCss = read("apps/desktop-web/src/win/macos/macos.css");
const swipeTs = read("apps/desktop-web/src/win/macos/swipe.ts");
const shellTsx = read("apps/desktop-web/src/win/shell.tsx");
const mainTsx = read("apps/desktop-web/src/win/main.tsx");

let failures = 0;
function check(name, cond, detail = "") {
  const tag = cond ? "PASS" : "FAIL";
  if (!cond) failures += 1;
  console.log(`[${tag}] ${name}${detail ? ` -- ${detail}` : ""}`);
}

/** 取出某个 @media 块的完整文本（按花括号配对）。 */
function mediaBlock(src, mediaHeader) {
  const start = src.indexOf(mediaHeader);
  if (start < 0) return null;
  const braceStart = src.indexOf("{", start);
  let depth = 0;
  for (let i = braceStart; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}") {
      depth--;
      if (depth === 0) return src.slice(braceStart + 1, i);
    }
  }
  return null;
}

/** 取块内某个选择器规则体（选择器文本精确匹配前缀）。 */
function ruleBody(block, selector) {
  const idx = block.indexOf(selector);
  if (idx < 0) return null;
  const braceStart = block.indexOf("{", idx);
  let depth = 0;
  for (let i = braceStart; i < block.length; i++) {
    if (block[i] === "{") depth++;
    else if (block[i] === "}") {
      depth--;
      if (depth === 0) return block.slice(braceStart + 1, i);
    }
  }
  return null;
}

// 1) 旧 bug 模式不得在共享 win.css 任何【真实规则】复活：.wx-rail 不得 display:none。
//    先剥离 /* 注释 */（修复说明注释里会引用旧写法 .wx-rail{display:none}，不能误判）。
const winCssNoComments = winCss.replace(/\/\*[\s\S]*?\*\//g, "");
const railDisplayNone = /\.wx-rail\s*\{[^}]*display\s*:\s*none/.test(winCssNoComments);
check("win.css 全文件不存在 .wx-rail{display:none}（旧 P0 根因不得复活）", !railDisplayNone);

// 2) 560-759 档：56px 窄栏 + 内部纵向滚动 + 内容 min-width:0。
const compact = mediaBlock(winCss, "@media (max-width: 759px)");
check("win.css 存在 @media (max-width: 759px) 段", compact !== null);
if (compact) {
  const rail = ruleBody(compact, ".wx-rail");
  check("759 档 .wx-rail width:56px", !!rail && /width\s*:\s*56px/.test(rail));
  check("759 档 .wx-rail flex:0 0 56px", !!rail && /flex\s*:\s*0\s+0\s+56px/.test(rail));
  check("759 档 .wx-rail overflow-y:auto（高度不足内部滚动）", !!rail && /overflow-y\s*:\s*auto/.test(rail));
  check("759 档 .wx-rail 未 display:none", !!rail && !/display\s*:\s*none/.test(rail));
  const list = ruleBody(compact, ".wx-list");
  const content = ruleBody(compact, ".wx-content");
  check("759 档 .wx-list min-width:0（防横向溢出）", !!list && /min-width\s*:\s*0/.test(list));
  check("759 档 .wx-content min-width:0", !!content && /min-width\s*:\s*0/.test(content));
  check("759 档保留 data-pane 单栏切换", /data-pane="content"\] \.wx-list\s*\{[^}]*display\s*:\s*none/.test(compact) &&
    /data-pane="list"\] \.wx-content\s*\{[^}]*display\s*:\s*none/.test(compact));
}

// 3) 360-559 档：body 保持 row（Rail 在左，不被压成顶栏），Rail 52px。
const mini = mediaBlock(winCss, "@media (max-width: 559px)");
check("win.css 存在 @media (max-width: 559px) 段", mini !== null);
if (mini) {
  const body = ruleBody(mini, ".wx-body");
  const rail = ruleBody(mini, ".wx-rail");
  check("559 档 .wx-body flex-direction:row（Rail 保持左侧竖栏）", !!body && /flex-direction\s*:\s*row/.test(body));
  check("559 档 .wx-rail width:52px", !!rail && /width\s*:\s*52px/.test(rail));
}

// 4) macOS 平台锁：html[data-wx-platform=macos] .wx-rail 必须 display:flex。
check(
  "macos.css 存在 html[data-wx-platform=\"macos\"] .wx-rail{display:flex} 可见性锁",
  /html\[data-wx-platform="macos"\]\s*\.wx-rail\s*\{[^}]*display\s*:\s*flex/.test(macosCss),
);

// 5) macOS 边缘滑动手势：Rail 不得被加入 wheel 排除列表（window 级监听不被 Rail 拦截）。
check("swipe.ts 含 Rail 不得加入排除列表的注释锁", /wx-rail[\s\S]{0,120}不得/.test(swipeTs));

// 6) Shell 主导航始终渲染；main.tsx 不得对 AppShell 传 rail={false}。
check("shell.tsx 保留 {rail !== false && <Rail .../>}", /rail\s*!==\s*false\s*&&\s*<Rail/.test(shellTsx));
check("main.tsx 未向 AppShell 传 rail={false}（收藏页不得主动关 Rail）", !/rail\s*=\s*\{\s*false\s*\}/.test(mainTsx));

console.log(`\n${failures === 0 ? "ALL CONTRACT CHECKS PASSED" : `${failures} CHECK(S) FAILED`}`);
process.exit(failures === 0 ? 0 : 1);
