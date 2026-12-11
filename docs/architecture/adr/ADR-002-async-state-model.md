# ADR-002 · 统一异步状态模型（8 状态）

- **状态**：Accepted（Phase 1 设计，未实施）
- **日期**：2026-12-11
- **相关**：`08 §3`、`10 S2/S5`、`06 RC-1`、`04 A-03/A-21`、`01 D-20`

## 背景

同一种"异步加载"在四个端有四种写法，且都缺状态：

| 端 | 现状 | 证据 |
|---|---|---|
| 桌面 | 只有 `EmptyState`，无 `AsyncView`/`ErrorBoundary`；每页自己 `if (loading)` | `win/ui.tsx:299-308`、`01 §3` |
| Android | 44 页里**只有 `ChatsPage`** 有完整 `Loading/Empty/Failed/Ready`；其余 41 页无异步三态 | `04 A-03` |
| Rust | 能力桩与真实现混在 `IMPLEMENTED_ACTIONS` 里，UI 无法区分"没实现"与"加载失败" | `02 R-12` |
| 服务端 | 诚实 501（正面），但客户端把它当异常 | `03 §7` |

具体事故：0.4.3 的 Android 白屏，根因三件套——`realItems == null` 无条件回退 demo、成功但 0 条渲染纯白、`realError` 只赋值不渲染（`04 A-28`，已修但只修了一页）。同构问题在桌面存在（`01 D-20/D-27`）。

## 决策

定义**唯一的 8 状态语义**，四端同义：

`Idle | Loading | Refreshing | Ready<T> | Empty | Failed<E> | FailedWithStale<E> | Unavailable<R>`

两条硬规则：
1. **空态 ≠ 错误态 ≠ 未实现**（三种状态三种渲染，出口不同）；
2. **有缓存时刷新失败不得清空**（`Refreshing` 与 `FailedWithStale` 就是为此存在）。

实现载体：桌面 `AsyncView` + `useAsyncResource`；Android `UiState<T>` + ViewModel；Rust 通过能力探针返回 `Unavailable(reason)`；服务端 501 映射为 `Unavailable` 而非 `Failed`。

## 后果

**正面**：白屏/假数据显示/错误不可见这三类问题在结构上无法再出现；每页的三态变成可测试的纯函数（`ChatsPageStateTest` 已验证这个模式可行）；跨端体验一致。

**负面/成本**：`FailedWithStale` 会让"旧数据 + 错误横幅"成为常态，需要设计规范配合（横幅位置、消失时机）；`Unavailable` 需要为每个能力写 reason 文案（工作量在文案不在代码）。

**关键约束**：`AsyncView` 不是"再包一层 div"——它必须接管**请求发起**（`useAsyncResource`），否则页面仍会自己 `useEffect` 拉数据，状态又会分叉。

## 替代方案（已否决）

| 方案 | 否决理由 |
|---|---|
| 只做 `Loading/Error/Empty` 三态 | 无法表达"有旧数据的刷新失败"，正是 `A-21` 的缺口 |
| 用 React Query / SWR 全量替换 | 桌面无该依赖、体积与离线语义不匹配；Android 也无法共用 |
| 每端各自定义（桌面 4 态、Android 5 态） | 跨端一致性测试无法写，回归会分叉 |

## 验收

1. 44 页 Android 与全部桌面列表页的状态矩阵变成测试清单且全绿。
2. 断网刷新：有旧数据 → 不清空 + 横幅；无数据 → `Failed` + 重试。
3. 删掉所有 `buildDemo*` 后，生产构建仍通过（证明没有 demo 兜底）。
