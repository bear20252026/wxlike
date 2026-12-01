# M-51：Test-only false green

基线：`60895e18`。本批对应审计 M-51：测试用 `skip`、恒真断言、源码正则
或“缺契约就 return”制造假绿。处置原则是：关键前置缺失即失败；断言必须
能因为生产行为错误而失败；契约缺失不得当作通过。

## 逐项落点

| 位置 | 原问题 | 处置 |
|---|---|---|
| `apps/mobile/test/ffi_smoke_test.dart` | 找不到宿主动态库时 `skip: reason`，整个 FFI 冒烟变成 skipped | 改为 `setUpAll` 中 `fail(...)`；删除三处 `skip: reason`。缺库即红，必须构建 `wxlike_ffi` 或设 `WXLIKE_FFI_LIB` |
| `apps/mobile/test/g12/qr_flow_test.dart` | 直接对 `main.dart` 原文跑正则，注释掉的接线也能匹配 | 新增 `_withoutDartComments()`，先去掉块注释/行注释再匹配；保留静态守卫边界说明 |
| `apps/mobile/test/g12/timeline_test.dart` | `expect(port.flushCalls, greaterThanOrEqualTo(0))` 恒真 | 按生产路径先 `setForeground(true)` 再 `onSignal(ChatSignal.resumed)`，断言 `flushCalls == 1`；同时保留 watch 订阅增长断言 |
| `ui/src-tauri/tests/secret_chat.rs` | 转发用例只构造 `from_conv`，漏掉旧快照/上游仍在发的 `origin_conv` | 循环 `["origin_conv", "from_conv"]` 两种真实 payload，普通转发与合并转发都必须拒绝 |
| `ui/src-tauri/tests/catalog_drift.rs` | 找不到 `core-contract.ts` 或 `ACTIONS` 常量时 `eprintln!("SKIP")` 后 return | 改为 `panic!`：前端契约缺失/格式变化即测试失败，不再静默跳过 |

## 回归守卫

新增 `ci/jobs/tests/test_test_truth.py` 五条测试，防止这些假绿形态回流：

- FFI 冒烟必须含 `setUpAll` + 阻断文案，且不得再出现 `skip: reason`；
- timeline 不得再出现 `greaterThanOrEqualTo(0)`，必须断言 `flushCalls == 1`
  并调用 `onSignal(ChatSignal.resumed)`；
- QR 源码守卫必须去注释后再匹配；
- catalog drift 不得再出现 `eprintln!("SKIP`，必须对缺失契约/常量报错；
- secret chat 转发用例必须同时覆盖 `origin_conv` 与 `from_conv`。

```text
python3 -m unittest ci/jobs/tests/test_test_truth.py -v
  5 passed
```

## 边界

- 本机没有 Flutter/Dart SDK，`apps/mobile` 的三处 Dart 测试未在本地执行；
  CI 的 `flutter` 作业仍按 `MOBILE-NATIVE-SHELLS` 退休台账 skipped。因此本批
  能证明的是“测试源码不再 skip/恒真，且有静态守卫防回流”，不声称 Dart
  用例已在真机或本机跑绿。
- `ui/src-tauri` 测试在本机只做到类型检查/编译阶段；链接因环境缺
  `gdk-3.0`、`webkit2gtk-4.1` 等桌面库失败，实际执行由 CI 的桌面测试矩阵
  覆盖。
- `catalog_drift` 改为硬失败后，缺 `apps/desktop-web` 的裁剪 checkout 不能
  再跑该测试；这是有意为之：没有前端契约就没有 dispatch 面结论。
