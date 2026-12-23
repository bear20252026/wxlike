import { execSync } from "node:child_process";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

const here = path.dirname(fileURLToPath(import.meta.url));

/** Git sha for build provenance; empty when git is unavailable (fallback then). */
function gitSha(): string {
  try {
    return execSync("git rev-parse --short HEAD", { cwd: here, stdio: ["ignore", "pipe", "ignore"] })
      .toString()
      .trim();
  } catch {
    return "";
  }
}

const appVersion = JSON.parse(readFileSync(path.join(here, "package.json"), "utf8")).version as string;

/** Strict CSP for production builds; the dev variant below adds what Vite's
 *  dev server needs (inline react-refresh preamble, HMR websocket, itself).
 *
 *  `ipc:` + `http://ipc.localhost` are NOT optional here. The Tauri host
 *  (`ui/src-tauri/tauri.conf.json`, `app.security.csp`) injects its own
 *  `<meta http-equiv="Content-Security-Policy">` next to ours
 *  (tauri-utils/html.rs::inject_csp appends a second tag — it does not merge),
 *  and several policies on one document are enforced together: a request must
 *  satisfy every one of them. Without `ipc:` here the intersection is empty and
 *  `core_dispatch` is blocked in the packaged app — the React shell would boot
 *  straight into the "unavailable core" fallback.
 *
 *  `http://127.0.0.1:8099` / `ws://127.0.0.1:8099` / `frame-src … https:` are
 *  honoured by the browser build only (same-origin platform API, mini-app
 *  iframes). Inside the Tauri bundle the host's `connect-src ipc: …` wins, so
 *  the seven HTTP-path suites (wallet/moments/video/files/mini/discover/calls)
 *  stay blocked there. That is deliberate: they must move onto the Rust bridge
 *  (issues #293/#294), not be granted a wider CSP. Guarded by
 *  `node scripts/check-tauri-host.mjs`.
 */
const CSP_STRICT =
  "default-src 'self'; img-src 'self' data: blob:; media-src 'self' data: blob:; " +
  "style-src 'self' 'unsafe-inline'; frame-src 'self' https:; " +
  "connect-src 'self' ipc: http://ipc.localhost http://127.0.0.1:8099 ws://127.0.0.1:8099";

const DEV_ORIGIN = "http://localhost:5183";
const CSP_DEV =
  "default-src 'self'; img-src 'self' data: blob:; media-src 'self' data: blob:; " +
  "style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; frame-src 'self' https:; " +
  `connect-src 'self' ipc: http://ipc.localhost http://127.0.0.1:8099 ws://127.0.0.1:8099 ${DEV_ORIGIN} ws://localhost:5183 http://127.0.0.1:5183 ws://127.0.0.1:5183`;

/**
 * 旧壳退役后根路径 / 不再有应用入口：dev server 把 `/` 与 `/index.html`
 * 302 到 `/win.html`，保证 `vite dev` 访问根路径不会渲染旧壳（旧壳已删）。
 * 生产构建的根路径跳转由 `public/index.html`（meta refresh，无 app 脚本）承担，
 * 它被原样拷进 dist，不参与 rollup input。
 */
function rootRedirect(): Plugin {
  return {
    name: "wxlike-root-redirect",
    configureServer(server) {
      server.middlewares.use((req, res, next) => {
        const pathname = (req.url ?? "").split("?")[0];
        if (pathname === "/" || pathname === "/index.html") {
          res.statusCode = 302;
          res.setHeader("Location", "/win.html");
          res.end();
          return;
        }
        next();
      });
    },
  };
}

/** Injects the CSP <meta> via transformIndexHtml: strict on build, lenient on
 *  serve — a static meta in index.html could not be both. */
function cspMeta(): Plugin {
  return {
    name: "wxlike-csp-meta",
    transformIndexHtml: {
      order: "pre",
      handler(html, ctx) {
        const csp = ctx.server ? CSP_DEV : CSP_STRICT;
        const tag = `\n    <meta http-equiv="Content-Security-Policy" content="${csp}" />`;
        return html.replace("</title>", "</title>" + tag);
      },
    },
  };
}

export default defineConfig(({ mode }) => {
  const production = mode === "production";
  // Windows 安装包构建：只关心 Tauri 宿主（走 Rust 桥），浏览器 WASM 核心
  // （packages/wasm-client，需要 wasm-pack 产物）在 CI 里没有预构建，
  // 标记为 external 让 win.html 仍能产出，动态 import 在宿主内不会被走到。
  const winBuild = process.env.WX_WIN_BUILD === "1";
  return {
    plugins: [react(), tailwindcss(), cspMeta(), rootRedirect()],
    resolve: {
      alias: {
        "@": path.resolve(here, "src"),
        "@service": path.resolve(here, "../../packages/desktop-service/src"),
      },
    },
    server: { port: 5183 },
    define: {
      // Build provenance for the About page / fixture appInfo. Always defined
      // so `import.meta.env.VITE_*` reads don't depend on shell env vars.
      "import.meta.env.VITE_GIT_SHA": JSON.stringify(gitSha() || "dev"),
      "import.meta.env.VITE_BUILD_TIME": JSON.stringify(new Date().toISOString()),
      "import.meta.env.VITE_APP_VERSION": JSON.stringify(appVersion),
    },
    build: {
      target: "es2022",
      // Vite 8 起 build.rollupOptions 更名为 build.rolldownOptions（Rolldown/Oxc）。
      rolldownOptions: {
        external: winBuild ? ["wxlike-core"] : [],
        // 旧 Web 壳（旧根 index.html → 旧入口 main/app → 旧 features 业务树）已退役：
        // 唯一 build input 是新 UI win.html（Tauri 主窗口 url 同为 win.html）。
        // 根路径 / 的生产跳转由 public/index.html 静态文件承担（无 module script，
        // 不会被当成第二个 app entry）；dev 兜底见 rootRedirect()。
        input: {
          win: path.resolve(here, "win.html"),
        },
      },
      // Sources are shipped to users; keep maps out of production bundles.
      sourcemap: !production,
    },
  };
});
