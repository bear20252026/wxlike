import js from "@eslint/js";
import tseslint from "typescript-eslint";
import reactHooks from "eslint-plugin-react-hooks";

export default tseslint.config(
  { ignores: ["dist/**", "node_modules/**", "coverage/**"] },

  js.configs.recommended,
  ...tseslint.configs.recommended,

  {
    files: ["src/**/*.{ts,tsx}"],
    plugins: { "react-hooks": reactHooks },
    rules: {
      // Minimal recommended set for the hooks plugin: the two rules the React
      // team maintains. exhaustive-deps stays a warning because the codebase
      // has intentional effect deps omitted behind eslint-disable comments.
      "react-hooks/rules-of-hooks": "error",
      "react-hooks/exhaustive-deps": "warn",
      "@typescript-eslint/no-unused-vars": [
        "error",
        {
          argsIgnorePattern: "^_",
          varsIgnorePattern: "^_",
          caughtErrorsIgnorePattern: "^_",
        },
      ],
    },
  },

  {
    // Vite/Node config files are not browser code; keep them lintable but
    // without the react-hooks rules.
    files: ["*.config.ts", "eslint.config.js"],
    rules: {
      "react-hooks/rules-of-hooks": "off",
      "react-hooks/exhaustive-deps": "off",
    },
  },

  {
    // P3-S2 Task4：win/pages 生产代码禁止绕过唯一服务入口直连传输层。
    // 页面只允许经 win/service barrel 的 getWinBridgeApi / getCommerceClient /
    // useDesktopAppService 取数；测试/mock 文件豁免（见 Task4 回执豁免清单）。
    files: ["src/win/pages/**/*.{ts,tsx}"],
    ignores: ["**/*.test.{ts,tsx}", "**/*.spec.{ts,tsx}", "**/__mocks__/**"],
    rules: {
      "no-restricted-imports": [
        "error",
        {
          paths: [
            {
              name: "**/service/singleton",
              message: "页面禁止直接 import service/singleton；改用 win/service barrel 的 getWinBridgeApi/getCommerceClient。",
            },
            {
              name: "**/service/core-client",
              message: "页面禁止直连 CoreClient 传输层；改用 getWinBridgeApi()/getCommerceClient()。",
            },
            {
              name: "**/lib/core-transport",
              message: "页面禁止直连 core-transport；统一经 win/service 装配出口。",
            },
          ],
          patterns: [
            {
              group: ["**/service", "**/service/**"],
              importNames: ["getWinCoreClient", "createWinBridgeApi"],
              message: "页面禁止调用 getWinCoreClient/createWinBridgeApi；改用 getWinBridgeApi() 单一装配出口。",
            },
            {
              // 生产页面禁止静态依赖 demo 种子/演示组件；仅允许在显式 demo 分支内
              // 用动态 import() 加载（no-restricted-imports 不拦截 import() 表达式）。
              group: ["**/demo/**"],
              message: "生产页面禁止静态 import demo 种子/演示组件；仅允许显式 demo 分支内动态 import()。",
            },
          ],
        },
      ],
    },
  },
);
