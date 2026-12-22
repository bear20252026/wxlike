/**
 * 桌面核心传输层薄壳（issue #294 / G10；B3 拆分见 issue #527；#686 旧 HTTP 清理）。
 *
 * 实现按职责拆到 `./transport/`：会话状态与生命周期、严格响应投影、统一错误体系、
 * 显式阻塞路径登记与不回落旧 HTTP 的 coreRoutingTransport。本文件只保留薄 re-export
 * 壳，确保既有 `import { ... } from "./core-transport"` 零破坏。
 *
 * 硬规矩（详见 `./transport/dispatch.ts`）：通用 HTTP 形状出口已随 #686 删除，
 * 任何请求都显式 blocked/501，绝不回落旧 fetch；需要核心能力走 win/service typed client。
 */
export * from "./transport/index";
