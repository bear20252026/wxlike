# M-52 设计原型不得作为验收证据

## 问题

`design/ui-v2/prototype` 是纯前端、local-state-only 的视觉原型，但页面里出现
“LIVE”“实时双端预览”“Fully Interactive”“手机端已同步 · 消息实时互传”等文案。
原型没有生产传输、E2EE、会员/资格/幂等、订单/支付/履约门禁，也没有权限模型；
这些文案容易被当成发布或安全验收证据。

## 改动

- `design/ui-v2/README.md` 增加 `NOT-RELEASE-EVIDENCE（M-52）` 横幅，明确原型
  不得作为发布、安全、E2EE、支付或双端实时同步的验收证据；补充已知边界：
  无后端传输、无密钥协商、无红包/转账资格与幂等校验、无报价/订单/支付/履约
  门禁、无权限模型，Google Fonts/Pexels 仅用于视觉演示。
- 原型文案改为 `静态双端预览（无传输）`、`MOCK`、`Prototype Only`，手机同步
  toast 改为“原型演示：不会同步或发送”。
- 新增 `ci/jobs/contract/check_release_evidence.py`：要求 README 保留
  `NOT-RELEASE-EVIDENCE` 标记；`security/release-reviews/evidence` 下的文本不得
  引用 `design/ui-v2` / `ui-design-v2-source`。挂到 `check_contracts.py`。

## 测试与验证

- `ci/jobs/tests/test_release_evidence.py` 3 passed（干净树、缺少横幅、证据引用
  原型三种情况）。
- `python3 ci/jobs/contract/check_contracts.py` → 0 errors / 2 notes。

## 边界

- 该守卫只覆盖 release evidence 目录与 README 标记，不试图判断设计文案的语义；
  生产行为仍以 `crates/`、`apps/desktop-web/`、`server/` 的代码与测试为准。
