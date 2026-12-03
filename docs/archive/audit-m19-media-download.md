# M-19：浏览器媒体下载鉴权面已随旧 UI 退役

## 结论

审计指向的 `ui/src/web/media.ts:52-55` 与 `session.ts:151-158` 已在 C-02（`0ebb54f`）整体删除；当前桌面端没有“无鉴权直连 `/api/media/{id}`”的浏览器下载路径。整对象下载在新客户端里显式 `blockedError`，预览只走短期签名 URL。

## 证据

- 删除提交：`0ebb54f audit: retire old UI and implement browser v3 WS (C-02/C-04)`，`ui/src/web/media.ts`（111 行）与 `ui/src/web/session.ts`（180 行）均为删除。
- `apps/desktop-web/src/features/files/api.ts::download` / `downloadBytes`：没有流式核心提供者时抛 `blockedError`，不会静默 `fetch` 未鉴权 URL。
- 预览：`apps/desktop-web/src/features/content/MomentsPage.tsx` 使用 `/api/media/{id}/url` 的短期签名链接，由服务端签发、过期失效。
- `apps/desktop-web/src/lib/core-transport.test.ts` 断言 `/api/media/m1` 属于 core-only 路径，浏览器直连会被路由层拦下。

## 未做

- 没有新增“过期/撤销”集成测试：新客户端目前不提供整对象下载，签名 URL 的过期由服务端 `crates/platform/src/media.rs` 的既有测试覆盖；等流式下载契约落地时再补客户端侧的过期/撤销用例。

## 残余风险

- 整对象下载仍是功能缺口（显式 blocked），待核心流式 action 契约落地；安全面不依赖它。
