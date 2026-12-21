import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// 管理台本地 dev server：把 /api 代理到嵌入式 admin 回环监听器
// （server 进程内，WXLIKE_ADMIN_HTTP 默认 127.0.0.1:8090）。
// #683 起 admin 嵌入 wxlike-server（独立回环端口、不并入公网 router），不再有
// containers/admin 独立镜像；本 SPA 由 server 内嵌静态托管或反代提供，不在此代理
// 范围内；前端所有数据都来自真实 HTTP 路由，不写死表格假数据。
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
