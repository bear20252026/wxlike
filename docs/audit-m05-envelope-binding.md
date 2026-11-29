# M-05：EncryptedEnvelope 元数据与已认证身份严格绑定

审计证据：`crates/core/src/e2ee.rs:1255-1265,1339-1350`（当时行号）——
`sender_user` / `session_id` / `rotation_epoch` 都在 `Sealed` 之外，`open_envelope`
只校验结构、收件设备、代次，然后用**调用方传入**的 `peer_user` 去解密，
信封自报的 `sender_user` 完全不参与判断。审计同时注明没找到生产 caller。

## 风险

`Sealed` 的 AEAD 只保证"这段密文属于我和 `peer_user` 的会话"，不保证
"信封上写的发送者就是 `peer_user`"。中继（或任何能改信封的中间人）把
`sender_user` 换成别人，接收端照样解得开——只要展示层信了信封字段，就
可以把 alice 发的消息记到 mallory 头上。`session_id` 同理：它是路由提示，
不做校验就可能把别的会话的密文塞进这条链上试解密。

## 修复

选择审计给出的"严格绑定"路径（另一条"纳入 AEAD"要改 wire format，
而当前没有生产 caller，见下）：

`open_envelope` 的校验顺序变成 结构 → 收件设备 → 代次 → **身份绑定** → 解密：

- `envelope.sender_user` 必须等于调用方传入的 `peer_user`（`peer_user` 来自
  已认证的传输层，不是信封）；不等就 `Malformed`。
- 本地已有与该对端的会话时，`envelope.session_id` 必须等于
  `session_id_with(peer_user)`；不等就 `Malformed`。首次预密钥消息时本地
  还没有会话，此步跳过（建链后双方 session id 一致，测试覆盖）。

这两条把"信封自报的身份"降级为**提示**：真正生效的身份只能来自调用方已
认证的上下文。

## 测试

新建 `crates/core/tests/envelope_binding.rs`（此前 crypto 信封一条测试都
没有），4 条：

- `envelope_round_trips_and_binds_the_second_message_to_the_session`：预密钥
  建链 → 第二条走已有会话，`seal` 与 `open` 两侧 `session_id` 相同。
- `rewritten_sender_user_is_refused`：先正常解一条，再把 `sender_user` 改成
  `mallory`——旧实现照样解得开（sender 不在 AEAD 里），新实现拒绝。
- `rewritten_session_id_is_refused`：把第二条的 `session_id` 改掉必须拒绝；
  同一份未被改动的副本仍然可解（拒绝的是伪造副本，不是整条链）。
- `wrong_recipient_device_and_epoch_are_refused`：收件设备不匹配、代次过期
  仍按原语义拒绝，正例仍通过。

## 影响面与残留

- `seal_envelope` / `open_envelope` 目前**没有生产 caller**（审计原文如此，
  本次全仓复查一致），所以这是公共 API 的防误用收紧，不改任何线上行为。
- 残留：把这些字段真正放进 AEAD（AAD）需要 `ENVELOPE_VERSION` 升到 2，
  会改 wire format。当前无 caller、无兼容包袱，建议在第一次接入多设备
  信封时随 v2 一起做；本次不预先改协议版本。这条残留写进本文档，不隐瞒。

## 验证

- `cargo test -p wxlike-core --test envelope_binding --locked`：4 passed。
- `cargo test -p wxlike-core --locked`：全量通过。
- `cargo clippy -p wxlike-core --all-targets --locked -- -D warnings`、`cargo fmt
  --all -- --check`：通过；unwrap 70 → 70；Platform 278 / pub=0；authz
  249/249 PASS。
