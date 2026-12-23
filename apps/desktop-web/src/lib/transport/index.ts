/**
 * 桌面核心传输层桶文件（#686 旧 HTTP 传输层清理后精简）。
 *
 * 旧 `lib/http.ts` 与 `routes-*` 路由表已删除；本桶只导出核心会话内部仍在用的
 * 错误体系、最小类型、显式阻塞路由登记、会话状态/生命周期与显式阻塞 transport。
 * `lib/core-transport.ts` 是本桶的薄壳，确保既有 `import { ... } from "./core-transport"`
 * 零破坏；新代码可直接从 `./transport` 引入。
 */
export * from "./types";
export * from "./projection";
export * from "./routing";
export * from "./state";
export * from "./errors";
export * from "./dispatch";
export * from "./session";
