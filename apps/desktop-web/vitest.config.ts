import path from "node:path";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

const here = path.dirname(fileURLToPath(import.meta.url));
// 与 vite.config.ts 同源：vitest 运行时加载本配置（而非 vite.config.ts），
// 必须显式注入 VITE_APP_VERSION，否则 About 回退分支在测试里读到 undefined → 0.0.0。
const appVersion = JSON.parse(readFileSync(path.join(here, "package.json"), "utf8")).version as string;

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      "@": path.resolve(here, "src"),
      "@service": path.resolve(here, "../../packages/desktop-service/src"),
    },
  },
  define: {
    "import.meta.env.VITE_APP_VERSION": JSON.stringify(appVersion),
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src/test/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
    restoreMocks: true,
  },
});
