/**
 * 桌面核心传输层 barrel（issue #527 B3）。
 *
 * `core-transport.ts` 保留为薄 re-export 壳，既有
 * `import { ... } from "./core-transport"` 零破坏；新代码可直接从 `./transport` 引入。
 */
export * from "./types";
export * from "./projection";
export * from "./routes-wallet";
export * from "./routes-calls";
export * from "./routes-video";
export * from "./routes-content";
export * from "./routes-files";
export * from "./routes-discovery";
export * from "./routing";
export * from "./state";
export * from "./errors";
export * from "./dispatch";
export * from "./session";
