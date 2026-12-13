//! G01-02：新 UI（apps/desktop-web，契约 v1）的宿主桥。
//!
//! 前端只发 `ActionRequest`（snake_case JSON）、监听 `core://event`；
//! 这里把 [`IMPLEMENTED_ACTIONS`] 列出的 action_id 映射到 [`AppState`] 的既有业务方法
//! （HTTP 控制面 + QUIC hub + 本地 SQLite 镜像库），**不引入第二套业务
//! 逻辑**——旧 UI 与新 UI 走同一个后端，行为不会分叉。
//!
//! 数据形状以 `apps/desktop-web/src/shell/models.ts` 与 fixture 适配器为
//! 参照（fixture 是新 UI 开发时的参照实现）；本文件里的映射函数负责把
//! 服务端/本地库的事件形状（render.rs 的 payload）转换成 UI 的
//! ChatMessage / Conversation / Contact。
//!
//! 事件：`emit_core` 以 EventEnvelope 形状发 `core://event`，同时把每条信封
//! 记进有界环形日志；收包泵（app_state::start_recv_pump）每条入站消息都会调
//! [`forward_inbound`] 同步转发一份。`core_subscribe` 带的游标即据此补发
//! （见 [`subscribe`] 的诚实边界：同进程能补，跨重启只报 gap）。
//!
//! 未实现的 action 返回 `NOT_IMPLEMENTED` 并注明原因——按"最新 UI 所有
//! 入口都能完成真实操作"的验收口径，宁可明确说没有，也不伪造成功。

include!("core_bridge/types.inc");
include!("core_bridge/redact.inc");
include!("core_bridge/support.inc");
include!("core_bridge/dispatch.inc");
include!("core_bridge/identity.inc");
include!("core_bridge/messaging.inc");
include!("core_bridge/media.inc");
include!("core_bridge/relations.inc");
include!("core_bridge/wallet.inc");
include!("core_bridge/call.inc");
include!("core_bridge/video.inc");
include!("core_bridge/content.inc");
include!("core_bridge/files.inc");
include!("core_bridge/discover.inc");
include!("core_bridge/mini.inc");
include!("core_bridge/search.inc");
include!("core_bridge/prefs.inc");
include!("core_bridge/storage.inc");
include!("core_bridge/platform.inc");
include!("core_bridge/server.inc");
// 第八轮集成：G09/G06/G07/G08/G02 领域碎片（纯 JSON 转发，符号均带域前缀，无交叉冲突）。
include!("core_bridge/domains/calls.inc");
include!("core_bridge/domains/commerce.inc");
include!("core_bridge/domains/discover.inc");
include!("core_bridge/domains/mini.inc");
include!("core_bridge/domains/identity.inc");
// 第九轮集成：G05 内容/收藏/搜索。
include!("core_bridge/domains/content.inc");
// 第四轮：G03 chat 碎片 owner 已修复 4 处（OnceLock 惰性初始化、e.code()/e.message()、conv_id 先 to_string），
// 重新接入：secret 头直连 + messaging.history/session 兜底 + IMPLEMENTED 27 条。
include!("core_bridge/domains/chat.inc");
// 桌面本地直连翻译（translate.local.*）：7 个 raw IPC 收进 core_dispatch，
// 由 g07_discover_domain_router 末尾兜底委托到本碎片（与 translate.* 服务端代理臂区分）。
include!("core_bridge/translate_local.inc");
include!("core_bridge/tests.inc");
