/**
 * 受控迁移层的核心路由（issue #294 / G10；B3 拆分见 issue #527）。
 *
 * 实现已按职责拆到 `./transport/`：会话状态与生命周期、七域路由表、严格响应投影、
 * 错误归一化、按域路由的核心 transport 与 signal 取消竞态。本文件只保留薄 re-export
 * 壳，确保全仓既有 `import { ... } from "./core-transport"` 零破坏。
 *
 * 三条硬规矩（详见 `./transport/dispatch.ts` 与各路由模块）：
 * 1. 不回落：已迁移域无对应 action 时返回 blocked+501，绝不偷偷回退旧 HTTP；
 * 2. 不编字段：投影只搬运桥给的字段，缺字段抛错，未知 kind 不猜方向；
 * 3. 不跨会话：每次 dispatch 记 generation，会话切换后旧代次结果一律丢弃。
 */
export * from "./transport/index";
