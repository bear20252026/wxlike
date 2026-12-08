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
