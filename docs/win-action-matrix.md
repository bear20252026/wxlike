# win 桌面壳 Action 映射表 × 页面真实/演示矩阵（Wave 0 基线）

> 用途：A–E 五路并行的**分工依据**。本表是 `docs/win-service-contract.md` 的配套基线，
> 粒度到「哪个组件、哪个交互」。Wave 0 **只冻结 service 层与契约，未迁移页面**，因此当前运行态
> 所有页面仍读 `win/data.ts` / 各页 `*-data.ts` / `fixtures.ts` 或本地 `toast`（下表"当前演示态"列）；
> "真实链路"列是 Wave 1 迁移到 `DesktopAppService` 的**目标 action**，桥侧已核实存在（除特别标注）。
>
> 状态图例：
> - **真实**：桥 `core_bridge` 有对应分支，service 已封装，Wave 1 直接接。
> - **演示**：当前纯 fixture / 本地 state / toast，迁移后切真实 action（须保留显式"演示数据"标识直到切换）。
> - **未实现**：桥无此 action 或 service 未封装，**必须显式报错，禁止回退假数据**。

---

## 一、Action 映射表（页面/交互 → action → 参数 → 投影 → 失败码 → 幂等键）

### 1. auth / 登录 / 锁（`service.auth`）

| 页面/交互（组件） | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 |
|---|---|---|---|---|---|---|
| 启动恢复会话（`LoginContent`/`AppShell` 挂载） | `identity.session.restore` | `{}` | `AuthState.phase/account` | UNAUTHENTICATED→signed_out；TIMEOUT | 无（读） | 真实 |
| 登录态投影刷新（`AppShell` 事件/手动） | `identity.session.projection` | `{}` | `AuthState` | UNAUTHENTICATED/TIMEOUT | 无 | 真实 |
| 账号密码登录（`LoginContent` 表单，当前演示） | `identity.session.login` | `{username,password}` | `phase=authenticated,account` | UNAUTHENTICATED/CONFLICT/VALIDATION | `identity.session.login:${username}` | 真实 |
| 扫码登录-创建二维码（`WaitingLogin`） | `identity.qr_login.create` | `{}` | `qr{challenge_id,qr_content,expires_at_ms}` | TIMEOUT/INTERNAL | `identity.qr_login.create:start` | 真实 |
| 扫码登录-轮询状态（`WaitingLogin`/`ConfirmLogin`） | `identity.qr_login.poll` | `{challenge_id}` | `qr.state`；CONFIRMED→authenticated | NOT_IMPLEMENTED/TIMEOUT | 无（读） | 真实（桥有，ACTIONS 常量待补，service 用字面量） |
| 取消扫码（`WaitingLogin` 返回/关闭） | `identity.qr_login.cancel` | `{challenge_id}` | 清空 qr，phase=signed_out | TIMEOUT | `identity.qr_login.cancel:${challengeId|active}` | 真实 |
| 锁定（`TitleBar` 锁按钮 / 自动锁） | `security.lock` | `{}` | `phase=locked,locked=true` | UNAUTHENTICATED | `security.lock:${reason}` | 真实 |
| 解锁（锁遮罩密码框） | `security.unlock` | `{password}` | `phase=authenticated` | UNAUTHENTICATED/VALIDATION | `security.unlock:${accountId}` | 真实 |
| 退出登录（`SettingsContent` 账号 tab） | `identity.session.logout` | `{}` | 本地 `beginSessionBoundary("logout")` | 网络失败也清本地 | `identity.session.logout:${accountId}` | 真实 |
| 手机端确认/提醒/成功三态（`PhoneConfirm/PhoneReminder/PhoneSuccess`） | 无桌面 action（手机端参考稿） | — | 路由态 `state=phone-*` | — | — | **演示**（桌面无对应交互，仅视觉复刻） |

### 2. conversation / 会话列表（`service.conversation`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 |
|---|---|---|---|---|---|---|
| 会话列表（`ChatRows`，当前读 `CHATS`） | `messaging.conversations.list` | `{filter,query,limit,offset}` | `ConversationState.items/unreadTotal` | TIMEOUT/UNAUTHENTICATED | 无（读） | 真实 |
| 选中会话（`ChatRows` 点击） | 本地 `conversation.select(id)` | `conv_id` | `selectedId`（UI 态，无 action） | — | — | 真实（本地） |
| 列表过滤 all/unread/groups（`ListColumn`） | `messaging.conversations.list` | `{filter}` | 过滤后 items | TIMEOUT | 无 | 真实 |
| 搜索会话（`ChatsListHead` 搜索框） | `messaging.conversations.list` | `{query}` | 匹配 items | TIMEOUT | 无 | 真实 |
| 置顶/取消置顶（`ChatRows` 右键/菜单） | `messaging.conversation.pin` | `{conv_id,value}` | 回显 conversation.pinned（乐观+回滚） | CONFLICT/TIMEOUT | `messaging.conversation.pin:${convId}:${value}` | 真实 |
| 免打扰/取消（会话菜单） | `messaging.conversation.mute` | `{conv_id,value}` | conversation.muted（乐观+回滚） | CONFLICT/TIMEOUT | `messaging.conversation.mute:${convId}:${value}` | 真实 |
| 全部已读（`ChatsListHead`/菜单） | `messaging.conversation.read_all` | `{}` | unreadTotal=0（乐观+失败回滚） | TIMEOUT | `messaging.conversation.read_all:all` | 真实 |
| 草稿读取（进入会话 `Composer`） | `messaging.draft.get` | `{conv_id}` | `drafts[convId]` | NOT_IMPLEMENTED/TIMEOUT | 无（读） | 真实 |
| 草稿保存（`Composer` 输入防抖） | `messaging.draft.save` | `{conv_id,text}` | `drafts[convId]` | VALIDATION/TIMEOUT | `messaging.draft.save:${convId}:${text}` | 真实 |
| 草稿清除（发送成功后） | `messaging.draft.clear` | `{conv_id}` | 删除 drafts 键 | TIMEOUT | `messaging.draft.clear:${convId}` | 真实 |
| 发起/确保会话（`ContactsDetail` 发消息） | `messaging.conversation.ensure` | `{user_id}` | 新建/已有 conversation | UNAUTHENTICATED/TIMEOUT | `messaging.conversation.ensure:${userId}` | 真实 |

### 3. message / 消息（`service.message`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 |
|---|---|---|---|---|---|---|
| 历史分页（`MessageList` 上拉/进入） | `messaging.messages.page` | `{conv_id,limit,before}` | `byConv[convId]`、nextCursor/hasMore | TIMEOUT/UNAUTHENTICATED | 无（读） | 真实 |
| 发送文本（`Composer` 发送，当前 `onSend` 仅本地） | `messaging.send` | `{conv_id,body,client_msg_id}` | 乐观 PENDING→SENT/LOCAL_QUEUED | CONFLICT/VALIDATION/TIMEOUT | `messaging.send:${convId}:${clientMsgId}` | 真实 |
| 失败消息重试（气泡"重试"） | `messaging.send`（复用）/ `messaging.retry` | 同 send；或 `{msg_id}` | FAILED→PENDING→SENT | CONFLICT/TIMEOUT | **复用原 send key**；retry 用 `messaging.retry:${msgId}` | 真实 |
| 撤回（`MessageList` 右键自己消息） | `messaging.recall` | `{conv_id,msg_id}` | 消息 state=RECALLED | FORBIDDEN/CONFLICT/TIMEOUT | `messaging.recall:${convId}:${msgId}` | 真实 |
| 转发（消息菜单→选目标） | `messaging.forward` | `{from_conv_id,msg_ids,target_conv_ids}` | `created` 计数 | VALIDATION/TIMEOUT | `messaging.forward:${from}:${msgIds}:${targets}` | 真实 |
| 已读上报（进入会话/滚动到底） | `messaging.read` | `{conv_id}` | 会话 unread=0、unreadTotal 扣减 | TIMEOUT | `messaging.read:${convId}` | 真实 |
| 发送图片（`ImagePreviewLayer`/`Composer` 附件） | `media.upload.begin`→`media.upload.part`→`media.upload.complete` + `messaging.send`(body.image) | 分片上传后 `{conv_id,body:{kind:"image",media_id}}` | 图片消息 SENT | TIMEOUT/VALIDATION | send key 同文本规则 | 真实（上传链 Wave 1 接） |
| 图片预览/大图（`chat/image-preview.tsx`、`overlays.ImagePreview`） | `media.blob.get` | `{media_id}` | 二进制/URL | NOT_IMPLEMENTED/TIMEOUT | 无（读） | 真实 |
| 表情/截图/语音输入/按住说话（`Composer` 按钮） | 无独立 action（本地面板/录音） | — | 本地 UI；语音消息走 `media.upload`+send | — | — | **演示**（当前 toast） |

### 4. contact / 通讯录（`service.contact`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 |
|---|---|---|---|---|---|---|
| 联系人列表（`ContactsListBody`，当前 `CONTACTS`/`CONTACT_GROUPS_LOCAL`） | `relations.list` | `{query,star,tag}` | `ContactState.items/tags` | TIMEOUT/UNAUTHENTICATED | 无 | 真实 |
| 字母索引（`ContactsIndexBar`） | 本地过滤 `items` | letter | 滚动定位（无 action） | — | — | 真实（本地） |
| 星标朋友（`ContactsListBody` 星标区） | `relations.list`(star=true) / `relations.star.set` | `{star}` / `{user_id,star}` | 星标分组 | TIMEOUT | `relations.star.set:${userId}:${star}` | 真实（star.set 桥有，service 待补薄封装） |
| 好友请求列表（`ContactsList` 新的朋友） | `relations.requests.incoming` | `{}` | `ContactState.requests` | TIMEOUT | 无 | 真实 |
| 发起好友请求（`ContactsDetail`/搜索） | `relations.request.send` | `{user_id,message}` | 请求已发 | CONFLICT/VALIDATION | `relations.request.send:${userId}` | 真实 |
| 接受请求（请求卡片） | `relations.request.accept` | `{request_id}` | 移出 requests、刷新 list | CONFLICT/TIMEOUT | `relations.request.accept:${requestId}` | 真实 |
| 拒绝请求（请求卡片） | `relations.request.decline` | `{request_id}` | 移出 requests | CONFLICT/TIMEOUT | `relations.request.decline:${requestId}` | 真实 |
| 拉黑（`ContactsDetail` 菜单） | `relations.block` | `{user_id}` | contact.blocked=true | FORBIDDEN/CONFLICT | `relations.block:${userId}` | 真实 |
| 联系人资料/备注/共同群（`ContactsDetail`） | `relations.profile` / `relations.note.set` / `relations.common_groups` | `{user_id}` / `{user_id,note}` | 资料/备注/群 | NOT_IMPLEMENTED/TIMEOUT | note: `relations.note.set:${userId}` | 真实（profile/common_groups/note 桥有，service 待补） |
| 发起会话/音视频通话（`ContactsDetail` 按钮） | `messaging.conversation.ensure`；通话 `call.*`/`video.*`（Wave 后续域） | `{user_id}` | 进入会话/通话 | NOT_IMPLEMENTED | ensure key 同上 | ensure 真实；音视频 **未实现（本轮五域不含）** |

### 5. settings / 设置（`service.settings`）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 |
|---|---|---|---|---|---|---|
| 读取偏好（`SettingsContent` 挂载） | `preferences.get` | `{}` | `SettingsState.preferences` | TIMEOUT | 无 | 真实 |
| 通用-外观主题（`SettingsContent` 主题分段） | `preferences.set` | `{patch:{theme}}` | 乐观合并+回滚 | VALIDATION/TIMEOUT | `preferences.set:${sortedKv}` | 真实 |
| 通用-字体大小/语言/翻译目标/自动翻译/只读文件/网络历史（`GeneralPanel`） | `preferences.set` | `{patch:{font_size,language,translate_target,auto_translate,read_only_files,web_history}}` | preferences 合并 | VALIDATION | 同上 | 真实（任意 patch 持久化） |
| 快捷键-自定义/清除/恢复默认（`ShortcutsPanel`） | `preferences.set`（键位表）+ `platform.shortcut.register`（注册全局） | `{patch:{shortcuts}}` / `{action,accelerator}` | 键位持久化/注册结果 | VALIDATION/NOT_IMPLEMENTED | `preferences.set:shortcuts=...` | 持久化真实；全局注册桥有 `platform.shortcut.register`（Wave 1 接） |
| 通知-新消息/提示音/桌面弹层/震动/免打扰（`NotifyPanel`） | `preferences.set` | `{patch:{notify_*,dnd_*}}` | preferences 合并 | VALIDATION | 同上 | 真实（偏好持久化）；系统通知 `platform.notification.show` 桥有 |
| 账号与存储-存储状态（`AccountPanel`） | `storage.status` | `{}` | 用量/路径 | TIMEOUT | 无 | 真实（service 待补薄封装） |
| 账号与存储-清除缓存（`AccountPanel`） | `storage.cache.clear` | `{}` | 清理结果 | TIMEOUT | `storage.cache.clear:${scope}` | 真实（待补） |
| 更改存储位置（`AccountPanel` 按钮） | 无专用 action（桥无存储位置迁移） | — | — | — | — | **未实现（桥无此 action）**，显式报错 |
| 插件-开关（`PluginsPanel`） | `preferences.set` | `{patch:{plugins:{name:bool}}}` | preferences 合并 | VALIDATION | 同上 | 真实（偏好）；插件安装/卸载走 `mini.*`/插件域（本轮不含） |
| 关于-版本/检查更新（`AboutPanel`） | `app.info` | `{}` | 版本/平台 | TIMEOUT | 无 | 真实（待补） |
| 服务器配置（登录/设置服务器地址） | `app.server.config.get` / `app.server.config.set` | `{}` / `{base_url}` | `serverConfig` | VALIDATION/TIMEOUT | `app.server.config.set:${baseUrl}` | 真实 |
| 开机自启（`AccountPanel`/通用） | `platform.autostart.get` / `platform.autostart.set`（桥有 get，set 待核） | `{}` / `{enabled}` | 自启状态 | NOT_IMPLEMENTED | `platform.autostart.set:${enabled}` | get 真实；set 需 Wave 1 核实 |

### 6. discover / favorites / moments / mini / articles（本轮五域之外，Wave 1 后续代理）

| 页面/交互 | action_id | 关键参数 | 成功投影 | 主要失败码 | 幂等键 | 状态 |
|---|---|---|---|---|---|---|
| 发现菜单（`DiscoverMenuRows/List/Page`，当前 `DISCOVER_ENTRIES`） | `discover.services` | `{}` | 服务目录 | TIMEOUT | 无 | 真实（目录）；短视频/游戏入口无 action→演示/未实现 |
| 朋友圈-动态流（`MomentsContent`，当前 `MOMENTS_POSTS`） | `moment.feed` | `{cursor,limit}` | 动态列表 | TIMEOUT | 无 | 真实（service 待补） |
| 朋友圈-发布（`MomentsContent` 发布按钮） | `moment.publish` | `{text,media_ids}` | 新动态 | VALIDATION/TIMEOUT | `moment.publish:${clientId}` | 真实（待补） |
| 朋友圈-点赞/取消（`MomentsContent` 点赞） | `moment.like` / `moment.unlike` | `{moment_id}` | 点赞态 | CONFLICT/TIMEOUT | `moment.like:${momentId}` | 真实（待补） |
| 朋友圈-评论（`MomentsContent` 评论输入） | `moment.comment` | `{moment_id,text}` | 评论 | VALIDATION/TIMEOUT | `moment.comment:${momentId}:${clientId}` | 真实（待补） |
| 朋友圈-刷新/通知（`MomentsContent` 头部） | `moment.feed` / 通知事件 | — | 刷新 | TIMEOUT | 无 | 真实；通知铃铛当前 toast 演示 |
| 收藏-分类导航（`FavoritesNavBody`，当前 `FAV_NAV`） | `favorite.list` | `{category,cursor}` | 收藏列表 | TIMEOUT | 无 | 真实（待补） |
| 收藏-打开/写笔记（`FavoritesCategory`/`FavoritesStorage`） | `favorite.one` / `favorite.add` / `favorite.update` / `favorite.remove` | `{favorite_id}` / `{title,content,url}` | 详情/增改删 | NOT_IMPLEMENTED/CONFLICT | add/update: `favorite.add:${clientId}` | 真实（待补）；"写笔记"当前演示 |
| 小程序-我的常用/最近/游戏/政务（`MiniAppsContent`，当前 `MINI_APPS`/fixtures） | `mini.list` / `mini.releases` / `mini.grants` | `{scope}` | 小程序列表 | TIMEOUT | 无 | 真实（列表） |
| 小程序-安装（`MiniAppsContent`） | **无** `mini.install` | — | — | NOT_IMPLEMENTED | — | **未实现（桥无此 action）** |
| 公众号/文章列表与详情（`ArticlesListColumn`/`ArticlesContent`，当前 `ARTICLES`） | **无文章域 action**（`content_router` 无 articles/publishers） | — | — | NOT_IMPLEMENTED | — | **未实现（桥无此 action）** |
| 搜索（发现-搜索入口） | `search.query` | `{q,scope,cursor}` | 结果集 | VALIDATION/TIMEOUT | 无（读） | 真实（待补） |

---

## 二、页面 × 真实/演示矩阵（全量组件清单，A–E 分工依据）

> "当前"列描述 Wave 0 提交时的运行态（页面未迁移）；"Wave 1 目标"列给迁移后的真实链路。
> 截图门禁只允许「fixture → service 空态」这一种差异；未登录导致的空态是**正确行为**，须在 UI 显式空态标识，不得塞回 fixture。

### 1. 应用骨架与导航（`win/shell.tsx`、`win/main.tsx`、`win/router.ts`、`win/overlays.tsx`）

| 路由/位置 | 组件 | Wave 1 目标真实链路 | 当前演示态 | 未实现/备注 |
|---|---|---|---|---|
| 全窗口 | `AppShell`（侧栏 Rail + 列表列 + 内容列） | `auth.restore` + `conversation.list` + `startEvents` | 静态布局 + `CHATS` | 布局不动，只换取数 |
| 顶栏 | `TitleBar`（标题/窗口控制） | 窗口控制走 `winControl`（非 core_dispatch，保留） | 本地 | 锁按钮接 `security.lock` |
| 左侧导航 | `Rail`（聊天/通讯录/收藏/发现/设置/头像） | `auth.account`、未读总数 `conversation.unreadTotal` | 本地高亮 | 头像/未读接 service |
| 列表列头 | `ChatsListHead`（搜索/新建/全部已读） | `conversation.list`/`readAll` | 本地 | 新建会话→`conversation.ensure`/`new_chat` |
| 聊天列表 | `ChatRows` | `conversation.list` + 事件 `conversation.upsert/unread.updated` | `data.CHATS` | Wave 1 主迁移点之一 |
| 通知浮层 | `NotificationLayer`（`overlays.tsx`） | `platform.notification.show` + 事件 | 本地开关演示 | 系统通知权限 `platform.notification.permission` |
| 图片浮层 | `ImagePreview`（`overlays.tsx`） | `media.blob.get` | 本地占位 | 与 `chat/image-preview.tsx` 区分 |
| 悬浮窗 | `FloatingWindow`（`overlays.tsx`） | `conversation.list`（迷你会话） | 本地演示 | 悬浮窗窗口控制保留 |

### 2. 聊天域（`win/pages/chat.tsx`、`chat/*`）

| 路由 | 组件 | Wave 1 目标真实链路 | 当前演示态 | 未实现/备注 |
|---|---|---|---|---|
| `/chats`（无 id） | `ChatContent` 空态 + `ChatRows` | 未选会话空态（显式"选择会话"） | `CHATS` + 空态 | 未登录空态正确 |
| `/chats/:id` | `ChatContent`（消息列+输入+侧栏面板） | `message.page` + `conversation` + `message.markRead` | `MESSAGES`/`SELF_MSGS` | 布局不动 |
| 消息列表 | `MessageList`（`chat/messages.tsx`） | `message.page`、`message.created` 事件、撤回/转发 | `Msg[]` props | 分页 before 游标 |
| 水印 | `Watermark`（`chat/messages.tsx`） | 本地/账号水印（`auth.account`） | 静态 | 不属 core |
| 输入框 | `Composer`（`chat/composer.tsx`） | `message.send` + `draft.get/save/clear` | `onSend` 本地 toast | 附件/表情/语音当前演示 |
| 群设置弹窗 | `GroupSettingsModal`（`chat/group-settings.tsx`） | `relations.group.settings.set`、`preferences.set`（外观/字体/语言/翻译） | 本地 toast | 群名/公告/成员接群 action |
| 群成员栏 | `MembersPanel`（`chat/members.tsx`） | `relations.group.members`、`relations.group.kick` | `GROUP_MEMBERS` | **添加成员桥无 action**→显式 NOT_IMPLEMENTED |
| 待发图片预览 | `ImagePreviewLayer`（`chat/image-preview.tsx`） | `media.upload.*` + `message.send`(image) | "已发送（本地演示态）" | 上传链 Wave 1 |

### 3. 通讯录（`win/pages/contacts.tsx`、`contacts/*`）

| 路由 | 组件 | Wave 1 目标真实链路 | 当前演示态 | 未实现/备注 |
|---|---|---|---|---|
| `/contacts` | `ContactsList` + `ContactsListBody` | `relations.list`、`relations.requests.incoming` | `CONTACTS`/`CONTACT_GROUPS_LOCAL` | 主迁移点 |
| 字母索引 | `ContactsIndexBar` | 本地过滤 | 静态字母 | 无 action |
| 紧凑列表 | `ContactsCompactList` | `relations.list` | fixture | 宽/中屏适配 |
| 联系人详情 | `ContactsDetail`（`contacts.tsx` 内容列） | `relations.profile`、`relations.common_groups`、`relations.note.set`、`relations.block`、`conversation.ensure` | `findContact` fixture | 音视频通话本轮未实现 |
| 通讯录水印 | `ContactsWatermark` | `auth.account` | 静态 | — |

### 4. 收藏（`win/pages/favorites.tsx`、`favorites/*`）

| 路由 | 组件 | Wave 1 目标真实链路 | 当前演示态 | 未实现/备注 |
|---|---|---|---|---|
| `/favorites` | `FavoritesList` + `FavoritesNavBody` | `favorite.list`（分类） | `FAV_NAV`/`FAV_ALL` | 主迁移点 |
| 收藏分类内容 | `FavoritesCategory` | `favorite.list`/`favorite.one` | `favItemsFor` fixture | 写笔记→`favorite.add/update` |
| 收藏存储/链接 | `FavoritesStorage` | `favorite.list`(links) | `FAV_LINKS` | — |
| 紧凑导航 | `FavoritesCompactNav` | `favorite.list` | fixture | — |

### 5. 发现（`win/pages/discover.tsx`、`discover/*`、`moments.tsx`、`moments/*`、`miniapps.tsx`、`articles.tsx`）

| 路由 | 组件 | Wave 1 目标真实链路 | 当前演示态 | 未实现/备注 |
|---|---|---|---|---|
| `/discover` | `DiscoverList` + `DiscoverMenuRows/List/Page` | `discover.services` | `DISCOVER_ENTRIES` | 短视频/游戏无 action |
| 发现设置弹窗 | `DiscoverSettingsModal` | `preferences.set` | 本地 | — |
| `/discover/moments` | `MomentsContent`（`moments/moments-view.tsx`） | `moment.feed/publish/like/comment` | `MOMENTS_POSTS` | 发布/点赞/评论待补 service |
| `/discover/mini` | `MiniAppsContent`（`miniapps.tsx`） | `mini.list/releases/grants` | `MINI_APPS`/`MINI_RECENT/MINE/GAMES/GOV` | **安装 `mini.install` 桥无** |
| `/discover/articles` | `ArticlesListColumn` + `ArticlesContent` | 无 | `ARTICLES`/`ARTICLE_LIST_ROWS` | **文章域桥无 action**→NOT_IMPLEMENTED |
| 发现-搜索 | `DiscoverContent`(sub=search) | `search.query` | 本地 | 待补 |

### 6. 设置（`win/pages/settings.tsx`）

| tab | 组件 | Wave 1 目标真实链路 | 当前演示态 | 未实现/备注 |
|---|---|---|---|---|
| `account` 账号与存储 | `AccountPanel` | `identity.session.projection/logout`、`storage.status/cache.clear`、`app.info` | 本地演示 | 更改存储位置桥无 |
| `general` 通用 | `GeneralPanel`（主题/字体/语言/翻译/自动翻译/只读文件/网络历史） | `preferences.get/set` | 本地 state + toast | 全部可持久化 |
| `shortcuts` 快捷键 | `ShortcutsPanel` | `preferences.set` + `platform.shortcut.register` | `SHORTCUTS` + toast | 全局注册待接 |
| `notify` 通知 | `NotifyPanel` | `preferences.set` + `platform.notification.show/permission` | 本地 switch | 系统通知权限 |
| `plugins` 插件 | `PluginsPanel` | `preferences.set`（开关） | 本地插件列表 | 插件安装走 mini/插件域 |
| `about` 关于 | `AboutPanel` | `app.info` | 静态版本 | 检查更新待核 |
| 弹窗壳 | `SettingsContent`（`SettingsModal`） | 挂载时 `settings.getPreferences/getServerConfig` | 本地 | 布局不动 |

### 7. 登录五态（`win/pages/login.tsx`）

| 路由 state | 组件 | Wave 1 目标真实链路 | 当前演示态 | 未实现/备注 |
|---|---|---|---|---|
| `waiting` | `WaitingLogin`（二维码卡） | `auth.startQrLogin` + `pollQr` + `cancelQrLogin` | 静态二维码占位 | 主迁移点 |
| `confirm` | `ConfirmLogin`（手机确认遮罩） | `pollQr`（CONFIRMED→authenticated） | 静态遮罩 | — |
| `phone-confirm` | `PhoneConfirm`（400 宽手机端） | 无桌面 action（手机端参考稿） | 视觉复刻 + 跳转 | **演示**，桌面无对应 |
| `phone-reminder` | `PhoneReminder` | 无 | 视觉复刻 | **演示** |
| `phone-success` | `PhoneSuccess` | `auth.restore`/`projection` 成功后进入主壳 | 视觉复刻 | 成功态以真实 projection 为准 |
| 未登录访问主壳 | `AppShell`/`LoginContent` 守卫 | `auth.restore`→signed_out 跳 `/login?state=waiting` | 直接渲染 | 未登录空态正确，不塞 fixture |

---

## 三、需要补契约 / 桥缺失的 action（回报主控，禁止自造 id）

1. `identity.qr_login.poll`：桥已实现，`shell/core-contract.ts` ACTIONS 常量未收录；service 暂用字面量，待 shell 补常量。
2. `mini.install`：桥无（`mini.list/releases/grants/grant/revoke/uninstall` 有），小程序安装按钮显式 NOT_IMPLEMENTED。
3. 文章/公众号 `articles`/`publishers`：`content_router` 无对应分支，`/discover/articles` 显式 NOT_IMPLEMENTED。
4. 群成员添加 `relations.group.member.add`：桥仅有 `group.members/kick/settings.set`，添加成员显式 NOT_IMPLEMENTED。
5. 短视频/游戏/视频号：`discover.services` 仅服务目录，无播放/游戏 action，按演示或 NOT_IMPLEMENTED 标注。
6. 存储位置迁移：无 `storage.location.set`，"更改存储位置"显式 NOT_IMPLEMENTED。
7. `platform.autostart.set`：`platform.autostart.get` 已核实，set 需 Wave 1 在 `platform.inc` 复核后再接。
8. 音视频通话 `call.*`/`video.*`、钱包 `wallet.*`、直播 `live.*` 等不在本轮五域，A–E 若触及需另开 service 域并补契约。

---

## 四、A–E 五路分工建议（Wave 1，供主控切分）

- **A 聊天列表/会话**：`shell.tsx` 的 `ChatRows/ChatsListHead/ListColumn` + `conversation` 域 + 事件 `conversation.upsert/unread.updated`。
- **B 聊天详情/消息/输入/群设置/成员/图片**：`pages/chat.tsx`、`chat/*` + `message` 域 + 上传链 + 草稿。
- **C 通讯录/好友请求**：`pages/contacts.tsx`、`contacts/*` + `contact` 域。
- **D 收藏/发现/朋友圈/小程序/文章**：`favorites/*`、`discover/*`、`moments/*`、`miniapps.tsx`、`articles.tsx`（含 NOT_IMPLEMENTED 显式报错）。
- **E 设置/登录/浮层**：`settings.tsx`、`login.tsx`、`overlays.tsx` + `auth`/`settings` 域 + 通知/窗口。

> 每路只允许从 `win/service` barrel 导入；迁移一个组件就把它从"当前演示态"切到"Wave 1 目标真实链路"，
> 并在本矩阵把该行状态改为"真实"。**不要**改 `pages/**` 布局结构、不要新增 store、不要直接 invoke。
