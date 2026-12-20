关联任务 #___；职责组 #___；总跟踪 #80。

## 交付内容

<!-- 按既有格式：模块/文件、契约、集成申请等 -->

## borrow-first 对照（必填）

- [ ] 已查 [docs/reference-quickmap.md](../docs/reference-quickmap.md) 本组行
- [ ] 本 PR 涉及的功能存在 Tier 0 / refs 参照：**是 → 填下行；否 → 写"无对照"及理由**
  - 参照仓库与入口：`refs/<repo>` 的 `<目录/文件>`（上游 `仓库@SHA`）
  - 引入方式：vendoring / 直接依赖 / 按原语境重写 / 仅行为参照
- [ ] 引入外部代码时已附七要素（上游 SHA、文件级许可、NOTICE、适配差异、上游测试改编）
- [ ] 未引入任何反编译/逆向产物（微信及第三方专有代码一行不进分发物）

## 验证

<!-- cargo test / clippy / quality-gate / 设备验收等 -->

## Phase 0 双轨冻结自检（#671；Reviewer 按 #657 四问人工审查，非正则门禁）

- [ ] 未新增 `pg_sql` / `pg_upsert` 调用点（新 PG 访问走既有仓储/迁移）
- [ ] 未在 `migrations/` 外新增内联 `CREATE TABLE`（DDL 均在 `migrations/`；测试用隔离库/schema）
- [ ] 未向 `ui/src-tauri` 堆业务逻辑（新动作面向 `client-core`，壳层仅薄转发）
- [ ] 已按 #657 四问自查：确有必要 / 有补偿测试 / 未靠放宽护栏或豁免过关 / 按内聚拆分
