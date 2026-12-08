# win 桌面壳 Service 层冻结契约（Wave 0）

> 状态：**已冻结（Wave 0 阻塞门）**。A–E 五个并行代理只能消费本文件与 `apps/desktop-web/src/win/service/**`，
> **不许各写一套 store / 不许直接 `invoke("core_dispatch")` / 不许读 `win/data.ts` 当主数据源**。
> 接口签名变更必须先改本文件 + 单测 + 主控评审，禁止在页面里临时加方法绕过。
>
> 适用范围：`apps/desktop-web/src/win/**`（新桌面壳唯一视图层）。旧 `src/shell/**` 只读复用，禁止修改。

---

## 1. 架构与唯一事实源

```
win/pages/**  (视图，Wave 1 由 A–E 迁移；只允许调 service)
      │  useAuth/useConversation/...  (useSyncExternalStore)
      ▼
win/service/react.tsx          DesktopAppServiceProvider / hooks（仅这一层依赖 React）
      │
win/service/app-service.ts     DesktopAppService（React 无关领域服务，五域状态+动作+订阅）
      │  call<T>(actionId, params, opts)
      ▼
win/service/core-client.ts     typed CoreClient（唯一业务出口，复用 shell createTauriCore/newRequest）
      │  core.dispatch(CoreRequest)
      ▼
shell/adapters/tauri-core.ts   invoke("core_dispatch",{request}) + CoreReply 解析（只读复用，不复制协议）
      │
win/service/cursor.ts          ResumeCoordinator（core_subscribe 游标/补发/gap/去重，复用 shell/cursor-store）
```

- **一个领域服务**：`DesktopAppService`（`app-service.ts`），五域 `auth / conversation / message / contact / settings`，
  外加 `resume` 订阅态与顶层 `snapshot()`。
- **一个 typed client**：`CoreClient`（`core-client.ts`），对外只有 `call<T>` / `subscribe` / `capabilities`。
- **两种入口**：
  - 生产单例：`getDesktopAppService()`（`singleton.ts`，懒加载 `selectCore()`）。
  - 测试 / Wave 2 E2E：`createAppService({ client: createCoreClient({ core: fakeCore }) })`，**不依赖 React/DOM**。

### 文件清单（Wave 0 新增）

| 文件 | 职责 |
|---|---|
| `src/win/service/errors.ts` | `ServiceError`、`mapDomainCode`、`stableIdempotencyKey` |
| `src/win/service/core-client.ts` | `CoreClient` + `createCoreClient` |
| `src/win/service/cursor.ts` | `ResumeCoordinator`（游标/补发/gap/去重/重连） |
| `src/win/service/app-service.ts` | `DesktopAppService` + `createAppService` + 五域类型 |
| `src/win/service/singleton.ts` | 进程单例 + `getWinCoreClient` |
| `src/win/service/react.tsx` | Provider + `useSyncExternalStore` hooks |
| `src/win/service/index.ts` | barrel 唯一导入入口 |
| `src/win/service/*.test.ts` | 42 个单测（错误/幂等/乐观回滚/generation/游标 gap 去重） |

`src/win/bridge.ts` 仅保留 **deprecated** `coreDispatch` 兼容壳（转调 `getWinCoreClient().call`，调用即 `console.warn`，**待删除**）；
`win/main.tsx` 已挂 `DesktopAppServiceProvider`，未改任何布局。

---

## 2. 类型签名速查

### 2.1 CoreClient（协议层）

```ts
interface CoreClient {
  /** 成功返回 CoreReply.Ok.data（已解包）；失败抛 ServiceError，绝不返回 null。 */
  call<T>(
    actionId: ActionId,                       // 来自 shell/core-contract ACTIONS 的稳定 id
    params?: Record<string, unknown>,          // 缺省 {}
    opts?: { idempotencyKey?: string },        // 写操作必传（领域层已生成）
  ): Promise<T>;

  subscribe(
    cursor: EventCursor | null,
    handler: (event: EventEnvelope) => void,
    options?: SubscribeOptions,                // options.onResume 收 ResumeAck | ResumeUnavailable
  ): Unsubscribe;

  capabilities(): Promise<CoreCapabilities>;
}

createCoreClient(deps?: {
  core?: CoreHandle;                          // 测试注入；提供后不再 selectCore
  loadCore?: () => Promise<CoreHandle>;        // 生产默认 selectCore().then(s=>s.core)
}): CoreClient;
```

`call` 内部用 `newRequest(actionId, params, idempotencyKey)` 生成
`{ action_id, request_id, schema_version:1, idempotency_key?, params }`，与 Rust `CoreRequest` 对齐。

### 2.2 DesktopAppService（领域层）

```ts
class DesktopAppService {
  readonly auth:        Domain<AuthState> & AuthActions;
  readonly conversation:Domain<ConversationState> & ConversationActions;
  readonly message:     Domain<MessageState> & MessageActions;
  readonly contact:     Domain<ContactState> & ContactActions;
  readonly settings:   Domain<SettingsState> & SettingsActions;
  readonly resume:      Domain<ResumeState>;

  snapshot(): AppServiceSnapshot;              // 顶层聚合（Node/E2E 用；React 请按域订阅）
  getGeneration(): number;
  beginSessionBoundary(reason: "logout"|"account-switch"|"lock"|"server-switch"): SessionBoundaryReport;

  startEvents(scope?: { serverBaseUrl?: string|null; accountId?: string|null }): void;
  stopEvents(): void;
  refetch(actionIds: string[]): Promise<void>; // gap 重拉清单入口
}

interface Domain<T> { snapshot(): T; subscribe(listener: () => void): () => void; }

createAppService(deps: {
  client: CoreClient;
  now?: () => number;        // 测试固定时间
  uuid?: () => string;       // 测试固定 client_msg_id
}): DesktopAppService;
```

### 2.3 五域动作（完整签名以 `app-service.ts` 为准）

- **auth**：`restore()` · `refreshProjection()` · `login(username,password)` · `startQrLogin()` ·
  `pollQr(challengeId?)` · `cancelQrLogin(challengeId?)` · `lock()` · `unlock(password)` · `logout()`
- **conversation**：`list(filter?,query?)` · `select(id)` · `setFilter(f)` · `setQuery(q)` ·
  `setPinned(convId,value)` · `setMuted(convId,value)` · `readAll()` ·
  `getDraft(convId)` · `saveDraft(convId,text)` · `clearDraft(convId)` · `ensure(peerUserId)`
- **message**：`page(convId,before?)` · `select(convId)` ·
  `send(convId,body,opts?)` · `retrySend(convId,clientMsgId)` · `retryServer(msgId)` ·
  `recall(convId,msgId)` · `forward(fromConvId,msgIds,targetConvIds)` · `markRead(convId)`
- **contact**：`list(query?,star?,tag?)` · `incomingRequests()` · `sendRequest(userId,message)` ·
  `acceptRequest(requestId)` · `declineRequest(requestId)` · `block(userId)`
- **settings**：`getPreferences()` · `setPreferences(patch)` · `getServerConfig()` · `setServerConfig(baseUrl)`

> 动作返回值：读动作返回归一化后的数组/对象（同时写入域快照）；写动作多为 `Promise<void>`，
> 乐观更新失败时**抛 `ServiceError`** 并已回滚本地态，页面用 try/catch 或 hook 的 `error` 展示。

---

## 3. ServiceError 码表（唯一错误类型）

`CoreReply.Err` 与 invoke reject 都归一为 `ServiceError`：

```ts
class ServiceError extends Error {
  readonly code: ServiceErrorCode;   // 见下表
  readonly message: string;
  readonly retryable: boolean;
  readonly actionId: string;
  readonly requestId: string;
  readonly rawCode?: string;         // 桥原始 code，仅日志/E2E
  readonly cause?: unknown;
}
```

| ServiceErrorCode | 来源 / 映射 | retryable | 页面处理 |
|---|---|---|---|
| `NOT_IMPLEMENTED` | 桥 `NOT_IMPLEMENTED`；或 invoke 报 `core_dispatch` 不存在 | 否 | 显式"当前版本未实现"，**禁止假数据** |
| `UNAUTHENTICATED` | 桥 `UNAUTHENTICATED` | 否 | 跳登录 / 触发 `auth.restore()` |
| `FORBIDDEN` | 桥 `FORBIDDEN` | 否 | 提示无权限，不重试 |
| `CONFLICT` | 桥 `CONFLICT`（如重复幂等/状态冲突） | 否（按 message） | 刷新投影后再试 |
| `TIMEOUT` | 桥 `DEPENDENCY_UNAVAILABLE`；invoke 超时/网络特征 | **是** | 显示"重试"，复用同一幂等键 |
| `OFFLINE` | 桥 `OFFLINE` | 是 | 离线提示 + 重试 |
| `VALIDATION` | 桥 `VALIDATION` | 否 | 表单内联报错 |
| `RATE_LIMITED` | 桥 `RATE_LIMITED` | 是（退避） | 提示稍后再试 |
| `CANCELLED` | 桥 `CANCELLED` | 否 | 静默/取消态 |
| `INTERNAL` | 桥 `INTERNAL` | 视桥标记 | 通用错误 + 重试 |
| `UNKNOWN` | 未登记桥码 / 非 Error 抛出 | 否 | 上报日志，不吞错 |

**铁律**：禁止 `catch { return null }`、禁止把 `ServiceError` 当成功、禁止页面自行 `invoke` 吞错。
`NOT_IMPLEMENTED` 必须如实抛出并在 UI 显式报错（矩阵标"未实现"），不得回退到 `win/data.ts` 假数据。

---

## 4. 幂等键规则（写操作默认带 key，重试复用）

### 4.1 生成器

```ts
stableIdempotencyKey(actionId, ...parts): string
// 结果：`${actionId}:${part1}:${part2}...`，非 [A-Za-z0-9._:=-] 字符替换为 `_`，截断 180 字符；
// null/undefined 段归一为空串（保留段位置）。确定性：同一逻辑操作多次调用结果相同。
```

### 4.2 各写操作 key 规则（冻结）

| 操作 | 幂等键 |
|---|---|
| `message.send` | `messaging.send:${convId}:${clientMsgId}`（`clientMsgId` 由 service 用 `uuid()` 生成，重试复用） |
| `message.retrySend` | **复用原 send 的 key**（从失败消息 `idempotency_key` 读取），不重新生成 |
| `message.retryServer` | `messaging.retry:${msgId}` |
| `message.recall` | `messaging.recall:${convId}:${msgId}` |
| `message.forward` | `messaging.forward:${fromConvId}:${msgIds.join(",")}:${targetConvIds.join(",")}` |
| `message.markRead` | `messaging.read:${convId}` |
| `conversation.setPinned` | `messaging.conversation.pin:${convId}:${value}` |
| `conversation.setMuted` | `messaging.conversation.mute:${convId}:${value}` |
| `conversation.readAll` | `messaging.conversation.read_all:all` |
| `draft.save` | `messaging.draft.save:${convId}:${text}` |
| `draft.clear` | `messaging.draft.clear:${convId}` |
| `auth.login` | `identity.session.login:${username}` |
| `auth.startQrLogin` | `identity.qr_login.create:start`（同一"开始扫码"逻辑操作去重） |
| `auth.cancelQrLogin` | `identity.qr_login.cancel:${challengeId|active}` |
| `contact.sendRequest` | `relations.request.send:${userId}` |
| `contact.acceptRequest` | `relations.request.accept:${requestId}` |
| `contact.declineRequest` | `relations.request.decline:${requestId}` |
| `contact.block` | `relations.block:${userId}` |
| `settings.setPreferences` | `preferences.set:${sortedPatchKv}`（patch key 排序后拼接，保证同 patch 同 key） |
| `settings.setServerConfig` | `app.server.config.set:${baseUrl}` |

**规则**：读操作（list/get/page/projection/capabilities）不带 key；写操作必须经 service 生成 key，
页面不要自己拼 `randomUUID()` 当重试 key。网络超时重试时**必须**复用原 key（service 已保证），
否则服务端会重复执行（重复发消息/重复置顶）。

---

## 5. 订阅 / 游标 / 重连 / gap / 去重

- 传输只用 `CoreClient.subscribe(cursor, handler, { onResume })` → `CoreHandle.subscribe`
  （内部 `core_subscribe(cursor)` + `core://event`），**不另造传输**。
- 游标持久化复用 `shell/cursor-store.ts`（sessionStorage，按 `serverBaseUrl + accountId` 隔离）；
  `ResumeCoordinator`（`cursor.ts`）在其之上做 win 专用协调，语义一致：`cursor` / `head` /
  `replayed_from` / `replayed_to` 全部来自桥回执，不臆造位点。
- **去重**：同一 `event_id` 只处理一次（补发与实时可能重叠）；去重集合上限 2000，淘汰最旧。
- **gap（补不出）**：`onResume` 回执 `gap=true` 时，`ResumeCoordinator` 把 `refetch: string[]`
  交给 `DesktopAppService.refetch(ids)`，按 action 重拉对应投影（conversations/relations/requests/
  preferences/messages.page）；**不静默丢事件**。桥确认的 `cursor` 无论 gap 与否都落盘作为下次位点。
- **unavailable**：回执 `{unavailable:true,code,message}`（NOT_IMPLEMENTED/坏回执/invoke 失败）时
  不伪造 `gap:false`，`refetch` 保守全量重拉四格投影。
- **断线重连**：`stop()` 解绑、`start()` 幂等重订阅；`startEvents()` 幂等（重复调用不叠加监听）。
- **会话边界**：`beginSessionBoundary()` 调 `coordinator.resetForBoundary()` 清空内存位点、去重台账与持久游标，
  旧代次事件/补发不得进入新会话。
- 事件路由（`handleEvent`）目前覆盖：`message.created`、`conversation.upsert`、`unread.updated`、
  `session.state`、`qr.state`、`preferences.updated`；未登记类型前向兼容忽略，畸形事件不炸流。

---

## 6. 五域 snapshot 形状（React `useSyncExternalStore`）

> 每个域 `snapshot()` 返回**稳定引用**（仅在该域 `set` 时更换），可直接喂 `useSyncExternalStore`。
> 下列为字段摘要；完整类型见 `app-service.ts`。

### 6.1 auth `AuthState`

```ts
{
  phase: "loading"|"signed_out"|"waiting"|"confirm"|"authenticated"|"locked"|"error";
  account: { user_id:string; name:string; avatar?:string; device_id?:string; session_id?:string } | null;
  qr: { challenge_id:string; state:string; qr_content?:string; expires_at_ms?:number; raw?:unknown } | null;
  locked: boolean; lockReason: string|null; busy: boolean; error: ServiceError|null;
}
```

### 6.2 conversation `ConversationState`

```ts
{
  items: Conversation[];            // {conv_id,kind,title,unread,pinned,muted,last_preview,last_at_ms,draft}
  selectedId: string|null; unreadTotal: number;
  filter: "all"|"unread"|"groups"; query: string;
  loading: boolean; loaded: boolean; error: ServiceError|null;
  drafts: Record<string,string>;
}
```

### 6.3 message `MessageState`

```ts
{
  byConv: Record<string, ChatMessage[]>;
  nextCursor: Record<string,string|null>; hasMore: Record<string,boolean>;
  activeConvId: string|null; loading: boolean; error: ServiceError|null;
}
// ChatMessage = { msg_id, client_msg_id?, conv_id, seq?, sender:{user_id,name},
//   direction:"in"|"out", body:MessageBody, state:"PENDING"|"SENT"|"FAILED"|"RECALLED",
//   created_at_ms, error?:ServiceError|null, idempotency_key? }
```

### 6.4 contact `ContactState`

```ts
{
  items: Contact[];                 // {user_id,name,tags:string[],star,online,blocked}
  requests: FriendRequest[];        // {request_id,from:{user_id,name},message,status,created_at_ms}
  tags: string[]; loading: boolean; loaded: boolean; error: ServiceError|null;
}
```

### 6.5 settings `SettingsState`

```ts
{
  preferences: Preferences|null;    // 任意键值（theme/compact/notification_preview/enter_to_send/...）
  serverConfig: { base_url:string; default_base_url?:string; source?:string; configurable?:boolean }|null;
  loading: boolean; error: ServiceError|null;
}
```

### 6.6 resume `ResumeState`

```ts
{ status:"idle"|"subscribed"|"gap"|"unavailable";
  cursor:{stream_id:string;cursor:string}|null; head:number|null;
  reason:string|null; refetch:string[]; lastEventId:string|null; }
```

顶层 `service.snapshot()` 额外含 `generation:number` 与上述五域 + resume（Node/E2E 用；React 按域订阅）。

---

## 7. 页面只能这样取数（示例）

### 7.1 React 页面（Wave 1 标准姿势）

```tsx
import { useAuth, useConversation, useMessage, useDesktopAppService } from "../service";

function ChatList() {
  const conv = useConversation();                 // 域快照，自动重渲染
  const svc = useDesktopAppService();             // 动作

  useEffect(() => { void svc.conversation.list(); }, [svc]);

  return (
    <ul>
      {conv.items.map((c) => (
        <li key={c.conv_id} onClick={() => svc.conversation.select(c.conv_id)}>
          {c.title} · {c.unread}
          <button onClick={() => svc.conversation.setPinned(c.conv_id, !c.pinned)}>置顶</button>
        </li>
      ))}
    </ul>
  );
}

function Composer({ convId }: { convId: string }) {
  const svc = useDesktopAppService();
  const [text, setText] = useState("");
  const send = async () => {
    try {
      await svc.message.send(convId, { kind: "text", text });   // 自动幂等键 + 乐观 PENDING
      setText("");
    } catch (e) {
      // 失败已落 FAILED，消息气泡显示"重试"；不要在这里把它当成功清空
    }
  };
  return <input value={text} onChange={(e) => setText(e.target.value)} onKeyDown={...} />;
}
```

### 7.2 Node / vitest / Wave 2 E2E（不依赖 React）

```ts
import { createCoreClient, createAppService } from "./service";
// 测试：注入 fake core；真服务端 E2E：注入 HTTP/直连 core 的 CoreHandle（Wave 2 提供）
const client = createCoreClient({ core: fakeCore });
const svc = createAppService({ client });
await svc.auth.restore();
await svc.conversation.list();
const snap = svc.snapshot();          // 直接断言
```

### 7.3 订阅域快照（非 React 场景）

```ts
const unsub = svc.conversation.subscribe(() => {
  console.log("conv changed", svc.conversation.snapshot().items.length);
});
unsub();
```

---

## 8. 禁止事项（红线，评审/CI 会查）

1. **不得**在 `win/service/**` 之外 `invoke("core_dispatch")`；`win/bridge.ts` 的 `coreDispatch` 仅 deprecated 兼容壳，待删除。
2. **不得**自建 store / 自写 `useState` 镜像核心数据当主数据源；页面本地 UI 态（输入框文本、弹窗开关、选中 tab）除外。
3. **不得**直接 `import` `shell/adapters/tauri-core` 或 `shell/core-contract` 的 `CoreHandle` 到页面；页面只依赖 `win/service` barrel。
4. **不得**把 `win/data.ts` / 各页 `*-data.ts` / `fixtures.ts` 当主数据源；它们仅允许在"演示态标识"下作为**显式 demo 兜底**，且必须有可见"演示数据"标识（见 action-matrix）。
5. **不得** `catch { return null }` 吞错、不得把 `ServiceError` 当成功、不得在 `NOT_IMPLEMENTED` 时回退假数据。
6. **不得**在重试时更换幂等键；写操作必须经 service 生成 key。
7. **不得**修改 `src/shell/**`、`src/features/**`、`src/app.tsx`、`index.html`、`vite.config.ts`、`crates/**`、`server/**`、`contracts/**`、`ui/src-tauri/**`、`package.json`；不得新增 npm 依赖 / `npm install`。
8. **不得**改 `win.html` 作为 vite/Tauri 默认入口的现状；不得改 `pages/**` 布局结构（Wave 1 只换取数入口，className/字号/主色不动）。
9. **不得**在页面里直接读 `sessionStorage` 游标；游标只经 `ResumeCoordinator`。

---

## 9. bridge 兼容壳与迁移

- `win/bridge.ts` 的 `coreDispatch(method,payload)` 已改为：`console.warn` + `getWinCoreClient().call(method, payload)`，
  失败抛 `ServiceError`（不再吞 null）。**标注：待删除**，页面迁完后连同 `invokeCmd` 中仅服务于 `core_dispatch` 的部分一并清理；
  `winControl/winState/isTauri`（窗口控制，非 core_dispatch）保留。
- `win/main.tsx` 已在 `ThemeProvider > ToastProvider` 内挂 `DesktopAppServiceProvider`，未改 DOM 结构。

---

## 10. 测试与门禁（Wave 0 已跑绿）

```bash
cd apps/desktop-web
WX_WIN_BUILD=1 npx tsc --noEmit
WX_WIN_BUILD=1 npm run build
npm run check:host
npx vitest run            # win/service 42 个用例 + 既有测试不回归
```

单测覆盖：CoreReply 各错误码映射、invoke reject 归类、幂等键确定性/清洗、send 乐观 PENDING→SENT/FAILED、
重试复用 key 且不重复 append、readAll/pin 失败回滚、generation 旧响应丢弃、subscribe 去重、gap 重拉、
unavailable 全量重拉、游标 reset、订阅通知与不可变快照。

---

## 11. 需要补契约 / 桥缺失的 action（不在本轮自行造 id）

| 需求 | 现状 | 处置 |
|---|---|---|
| `identity.qr_login.poll` | 桥已实现（`identity.inc` 委托 G02），但 `shell/core-contract.ts` 的 `ACTIONS` 未收录 | service 内用字面量 `QR_LOGIN_POLL_ACTION`，待 shell 补常量后替换 |
| `mini.install`（小程序安装） | 桥无此 action（`mini.list/releases/grants/...` 有，install 明确阻塞） | 矩阵标"未实现（桥无此 action）"，页面显式报错，不造假 |
| 公众号/文章 `articles` / `publishers` | 桥无文章域 action（`content_router` 仅 moment/favorite/report/sticker） | 矩阵标"未实现（桥无此 action）" |
| 群成员"添加成员" | 桥有 `relations.group.members/kick/settings.set`，无 `group.member.add` | 矩阵标"未实现（桥无此 action）"，添加按钮显式 NOT_IMPLEMENTED |
| 短视频/游戏/视频号 | `discover.services` 仅服务目录，无对应 action | 演示态或 NOT_IMPLEMENTED，按矩阵标注 |
| 自定义快捷键持久化 | `platform.shortcut.register` 存在（注册全局快捷键）；用户自定义键位持久化走 `preferences.set` patch | Wave 1 与平台层确认后定 action |

> 若 Wave 1 发现某个 action 在 `core_bridge` 里**没有对应分支**，**不要自造 id**：在 `docs/win-action-matrix.md`
> 标 `未实现（桥无此 action）`，并回报主控进入"补契约 + 测试"流程（本轮不授权改 `crates/**`、`contracts/**`）。

---

## 12. Wave 1 变更记录（2026-12-08，基准 `1f7688f`，版本 `0.4.0`）

> 本节只记录 Wave 1 代码核对后**新增/修正的约定**；与前文冲突时以本节为准。逐条证据见
> `docs/win-action-matrix.md` 与 `docs/win-real-demo-inventory.md`。

### 12.1 修正：`relations.block` 必须显式带 `blocked: true`

| 项 | 约定 |
|---|---|
| action | `relations.block`（`app-service.ts:1090` `blockContact`） |
| 必带参数 | `{ user_id, blocked: true }`，**不得省略 `blocked`** |
| 原因 | 桥侧 `relations.inc:120-124` 对 `blocked` 缺省按 `false` 解析（走 DELETE/取消拉黑语义）；Wave 0 原实现漏传会把"拉黑"执行成"取消拉黑" |
| 正确实现 | service 固定 `blocked: true`（`app-service.ts:1097`）；页面仅在确认弹窗后调用（`contacts-real.tsx:454`），成功才更新本地 blocked 态（`app-service.ts:1101-1104`），失败列表不变 |
| 幂等键 | `relations.block:${userId}`（契约 §4.2 已列） |

### 12.2 宿主层职责：`main.tsx` 唯一负责事件流、鉴权闸门与锁屏

| 职责 | 位置 | 约定 |
|---|---|---|
| 事件流生命周期 | `win/main.tsx:28-35` `useEventStream` | 非 demo 才 `startEvents()`（`app-service.ts:1176`），卸载 `stopEvents()`；**demo 模式不订阅**（`:31`）。页面/组件不得自行 `subscribe` 或 `startEvents` |
| 启动恢复与鉴权闸门 | `win/main.tsx:44-67` `useAuthGate` | 启动先 `identity.session.restore`（`:52`）；`signed_out`/恢复错误 → `#/login`，`authenticated` 停在 login → `#/chats`（`:59-63`）；`float`/`login` 路由例外。页面不得各自实现登录跳转判断 |
| 锁屏覆盖 | `win/main.tsx:171-173` | `auth.phase==="locked"` 时宿主层全屏渲染 `LockScreen`，不渲染上个账号的主壳数据；解锁走 `security.unlock`（`lock-screen.tsx:35`），成功后由闸门切回 |
| 锁屏快捷键 | `win/main.tsx:70-87` `useLockShortcut` | ⌘⌃Q（macOS）/ Win+L（Windows）调 `security.lock`（`:79`）；**TitleBar 不设锁按钮**（`shell.tsx:13-70` 仅窗口控制），`?state=lock` 仅作路由兜底（`real-login.tsx:247`） |
| 宿主菜单广播 | `win/main.tsx:110-150` `useMacMenu` | macOS 菜单经 `window.dispatchEvent(new CustomEvent("wx:new-chat"|"wx:focus-search"))` 下发；`wx:focus-search` 有监听（`conversation-list.tsx:52-58`），`wx:new-chat` 当前**无监听者**（新建聊天按钮亦 no-op，见清单 §3） |

### 12.3 页面不得自行 `invoke`；二级页薄数据层只允许走 `win/service` barrel

| 约定 | 说明 |
|---|---|
| 禁止直接 `invoke` | `win/pages/**` 不得 import `@tauri-apps/api/core` 或自行 `invoke("core_dispatch", ...)`；统一经 `win/service`（`useDesktopAppService()` / `getDesktopAppService()` / `getWinCoreClient()`，barrel 见 `win/service/index.ts`） |
| 允许的页面内薄 api 层 | 二级页可在页面目录内建 `*-api.ts`（如 `favorites/favorites-api.ts`、`moments/moments-api.ts`、`discover/discover-api.ts`），但**只能从 `../../service` barrel 导入** `getWinCoreClient`、`stableIdempotencyKey`、`toServiceError` 等，不得新增 store、不得绕过 core-client |
| typed CoreClient 直调 | 允许页面经 `getWinCoreClient().call(actionId, body)` 调桥中存在的 action（如 `chat/members.tsx:149-151` 调 `relations.group.members`）；该路径与 domain service 等价，失败同样抛 `ServiceError`，但后续应收敛进 domain service |
| 禁止跨层 import | 页面不得 import `win/shell/core-contract.ts` 的 `ACTIONS` 常量或 `win/service/app-service.ts` 内部实现；需要新 action 时先在 service 域补方法/常量，再由页面调用 |

### 12.4 `isDemoMode()` 的语义边界（`win/demo.ts`）

| 边界 | 约定 |
|---|---|
| 唯一开关 | `?demo=1` / `window.__WXLIKE_DEMO=1` / `localStorage["wx.demo"]==="1"` 三来源（`demo.ts:27-37`），首次求值后缓存并写 `data-wx-demo`（`:57-65`）；不得在页面内另造演示开关 |
| 演示态只做预览 | `isDemoMode()` 为 true 时，页面只渲染 fixture/只读预览，**不发任何 core action、不订阅事件、不做 restore/闸门/锁屏快捷键**（`main.tsx:31,51,56,73`；`settings.tsx:422`；`use-preferences.ts:12`；`conversation-draft.ts` 早退） |
| 演示态不是数据源回退 | 真实态（非 demo）下 action 失败必须走错误态/回滚/FAILED，**禁止 catch 后回退到 fixture 或伪造成功**（`demo.ts:20` 铁律：写操作在演示态走不出去，不许假成功） |
| 真实态下的本地占位不算 demo 分支 | 部分组件在非 demo 时仍只做本地 state/toast（如 `discover/settings-modal.tsx`、`chat/group-settings.tsx`、`overlays.tsx` 的 `NotificationLayer`、`macos/context-menu.tsx`）；它们**不属 `isDemoMode()` 分支**，矩阵统一标"演示（真实态仍为本地占位）"并在清单 §3 登记，不得误标为"真实" |
| 演示态与截图 | `?demo=1` 仅用于视觉回归截图；无 Tauri/无服务端时真实态呈现错误态/空态是预期（见清单 §4.1-4.2），截图门禁不得把真实态错误态当回归 |

### 12.5 Wave 1 写操作失败 UI 与"无假成功"约定

1. **乐观更新必须可回滚**：pin/mute/readAll（`conversation-actions.ts:26-56` + `app-service.ts:751-801`）、`preferences.set`（`app-service.ts:1130-1141`）、favorite remove（`favorites-real.tsx:87-95`）、moment like/comment（`moments-real.tsx:73-107`）均先存快照，catch 中还原并 toast 真实错误码。
2. **消息发送失败落 FAILED**：`messaging.send` 乐观 PENDING，`executeSend` 成功置 SENT/LOCAL_QUEUED、失败置 FAILED（`app-service.ts:891,925-938`）；FAILED 气泡保留重试入口，重试复用原 `idempotency_key`（`app-service.ts:951`）。
3. **成功后才改态的写操作**：撤回（`app-service.ts:971`）、拉黑（`:1101`）、接受/拒绝请求（`:1079,:1087`）、服务器配置（`:1168`）均 `await` 成功后才更新本地快照；失败不改态。
4. **页面 catch 行为**：toast / InlineError / 内联错误；不清空输入、不关闭弹窗、不乐观追加（`composer.tsx:156-159`、`favorites-real.tsx:266-274`、`moments-real.tsx:135-141`、`contacts-real.tsx:74,86,111,461`）。
5. **未实现能力显式呈现**：桥无 action 或页面未接时用 `NotImplemented`（`discover/secondary-ui.tsx:16-52`）/ `aria-disabled` + 提示文案，禁止静默成功。

### 12.6 其他 Wave 1 核实/修正项

| 项 | 结论 |
|---|---|
| `identity.qr_login.poll` | 桥已实现：`ui/src-tauri/src/core_bridge/domains/identity.inc:714`（`act_g02_identity_qr_poll`）；`shell/core-contract.ts` ACTIONS 常量仍缺，service 暂用字面量 `QR_LOGIN_POLL_ACTION`（`app-service.ts:28`），后续补常量替换 |
| 扫码轮询策略 | 2s 起指数退避封顶 15s（`use-qr-login.ts:36-37,180-183`），页面隐藏暂停（`:111-114`），CONFIRMED/SUCCESS 后必须 `restore()` 成功才跳转（`:124-141`） |
| 草稿生命周期 | 过渡方案为 DOM 事件委托（`shell/conversation-draft.ts:9-14` 注释）：`wx:draft-get/save` 自定义事件 + 隐藏 textarea；待 Composer 支持 draft props 后收敛；`messaging.draft.clear` 已封装但发送成功后尚未调用（清单 §3-D） |
| 附件上传 | `media.upload.begin/part/complete` 512KiB 分片（`chat/media-api.ts:30,50,70,81`），完成后才 `messaging.send`；历史大图 `media.blob.get` 只读查看（`chat/image-preview.tsx:83`） |
| 群成员 | `relations.group.members` 经 typed CoreClient 直调（`chat/members.tsx:149`）；`relations.group.member.add` 桥无，添加按钮显式未实现（`:226`） |
| 版本号 | 桌面壳版本升至 `0.4.0`（`apps/desktop-web/package.json` / `win` 构建常量） |
| 文档配套 | 状态逐行核对结果见 `docs/win-action-matrix.md`；真实/演示/未实现总表、写操作清单、未实现清单与已知限制见 `docs/win-real-demo-inventory.md` |
