# M-11：上游 actor 硬编码、`submitted_by` 客户端可控

审计基线 `60895e18`；本条对应 `AUDIT-60895e18.md` 的 M-11（Medium）。

## 根因

审计说的是"审计归因可伪造"，拆开是两个独立的口子：

1. **审核条目**：`POST /api/g14/publishing/submissions` 的 body 里带 `submitted_by`，
   `new_item` 的逻辑是"body 非空就用 body，否则用会话 actor"。也就是说，
   任何能提交审核的人都能把"谁提交的"写成别人。
2. **域侧命令**：`HttpContentPort` 与 `HttpMoneyPort` 调上游时把 actor 写死成
   字符串 `"admin"`——上游收到的 `x-admin-actor` 永远是一个不存在的账号，
   就算后台这边的审计行是对的，域侧那条记录也无法追到人。

两者都不是授权绕过（准入、角色、step-up 都还在），但"出了事查谁"这件事被削掉了。

## 修复

### 归因只来自 AuthContext

- `Submission` 删掉 `submitted_by` 字段；`g14.rs::SubmissionBody` 同步删掉。
  客户端再在 body 里塞 `submitted_by`，serde 直接忽略（结构体没有这个字段）。
- `new_item` 只写 `submitted_by: actor.to_string()`，不再看 body。
- 数据库列 `g14_review_item.submitted_by` 不变，`Item.submitted_by` 仍然返回，
  只是取值的唯一来源变成了会话。

### 端口显式携带 actor

`ContentPort` 的四个方法（`set_visibility` / `sign_package` / `publish_release` /
`revoke_release`）与 `MoneyPort::apply_refund` 都新增第一个参数 `actor: &str`：

- `HttpContentPort::post` 把它传给 `Upstream::call_with_idempotency`，
  替换掉硬编码的 `"admin"`；
- `HttpMoneyPort::apply_refund` 同样把 `actor` 传给上游；
- `FixtureContentPort` 把 `actor` 记进每次调用的 detail JSON（键 `actor`），
  `FixtureMoneyPort` 新增 `actors: Mutex<Vec<String>>` 与 `actors()` 访问器。
  这样"actor 真的透到域侧"可以被测试断言，而不是靠读代码相信。

服务层调用点全部在已有 `actor: &str` 的上下文里（`apply_decision`、`sign`、
`publish`、`revoke`、`approve_refund`），只是把参数往下传；没有新增取 actor 的路径，
也没有从 body/config 读 actor 的旁路。

## 测试

- `publishing::tests::submitted_by_is_always_the_authenticated_actor`：以 `ops` 提交，
  落库的 `submitted_by == "ops"`。
- `g14_03_publishing.rs::submitted_by_in_the_body_is_ignored`（集成，真 router）：
  body 里带 `"submitted_by": "someone_else"`，响应里 `item.submitted_by == "mod"`。
- `g14_03_publishing.rs::takedown_and_restore_change_client_visible_state` 追加断言：
  域侧 `set_visibility` 的 detail 里 `actor == "mod"`（原来只断言 `state`）。
- `g14_04_commerce.rs` 追加断言：第二人复核放款后 `money.actors() == ["root"]`。
- `cargo test -p wxlike-admin --lib --locked`：150 passed；
  `cargo clippy -p wxlike-admin --all-targets -- -D warnings`：通过。

## 影响面

- 客户端**行为变化**：`submitted_by` 这个入参从此无效。它是审计漏洞本身，
  不是兼容性承诺；后台 SPA 没有用它（提交表单只发 kind/subject/version/idem）。
- 上游契约不变：`x-admin-actor` 头还在，只是值从常量变成真实账号名。
- `privacy_port` 里取产物用的是系统读者 `"adminx"`，属于读操作的服务身份，
  不是"谁批准了动作"，不在本条范围内。

## 已知边界

- actor 的来源仍是 adminx 会话（`AuthContext`）。如果某个部署把静态令牌用于写，
  `auth::require` 早已拒绝（D3 契约），所以写路径的 actor 必然对应一个登录的人。
- 域侧是否**校验** `x-admin-actor` 与自己的账号体系一致，取决于域侧实现；
  本条只保证后台不再发假身份，不能替域侧做鉴权。
- 归因修复不回填历史数据：老条目里的 `submitted_by` 可能本来就是 body 写的，
  没有可信来源可以纠正，只能保证从此以后正确。

## CI 收尾：断言放错了用例

`f41b12f` 的 `test` / `coverage` job 红在
`g14_04_commerce.rs::small_refund_needs_only_one_approval`：
`left: ["fin"]`、`right: ["root"]`。

原因是同一段"approved + 一次出账"的断言文本在该文件里出现两次，批量替换把
"复核人是 root"的期望同时塞进了小额单人审批的用例；那条用例的批准人本来就是
`fin`（单人即可放行小额退款）。修正为：

- 双人复核用例（`refund_over_threshold_needs_two_different_approvers`）：
  `money.actors() == ["root"]`——出账归因是第二复核人；
- 小额单人用例：`money.actors() == ["fin"]`——出账归因就是批准人。

两条合起来覆盖了 `MoneyPort` 的两种放款路径，且都断言"上游收到的 actor 是真人"，
不是只看"有没有调用"。
