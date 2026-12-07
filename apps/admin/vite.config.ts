import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// 管理台本地 dev server：把 /api 代理到 adminx 进程（crates/admin，默认 127.0.0.1:8090）。
// 生产形态下 adminx 是独立进程（containers/admin），本 SPA 由静态托管或反代提供，
// 不在此代理范围内；前端所有数据都来自真实 HTTP 路由，不写死表格假数据。
const adminTarget = process.env.VITE_ADMIN_API_TARGET ?? "http://127.0.0.1:8090";

export default defineConfig({
  plugins: [react()],
  server: {
    port: 5174,
    host: "127.0.0.1",
    proxy: {
      "/api": {
        target: adminTarget,
        changeOrigin: true,
      },
    },
  },
  preview: {
    port: 5174,
    proxy: {
      "/api": {
        target: adminTarget,
        changeOrigin: true,
      },
    },
  },
});
