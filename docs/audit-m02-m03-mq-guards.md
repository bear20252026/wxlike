# M-02 / M-03：设备撤销的归属校验与无存储撤回

两条都在 `crates/net/src/mq_hub.rs`，同属“控制面只按全局表/缺省放行”的问题，
合并一批修，测试入口分别落在 `governance_link` 与 `reliable_msg`。

## M-02 `disconnect_device` 未按 user 限定

### 根因

`HubState.conn_devices` 只有 `ConnId -> device_id`，没有归属信息；
`disconnect_device(user, device_id)` 用 `devices.iter().find(|(_, d)| d == device_id)`
取**第一个**匹配的连接，然后按调用方给的 `user` 去 `disconnect_conn`。

`device_id` 是客户端在 `ClientHello` 里自称的，没有任何唯一性约束。两个用户
都叫 `d1` 时：

- 找到的可能是对方的 `ConnId`；
- `disconnect_conn` 先 `conn_closers.remove(&conn_id)` 并 `close()`，**不看
  归属**，所以对方的连接会被真的关掉；
- 返回值还是 `true`（“撤销成功”）。

### 修复

```rust
let candidates: Vec<ConnId> = /* 所有 device_id 相同的连接 */;
let owned = {
    let peers = self.state.peers.read().await;
    peers.get(user).and_then(|conns| {
        candidates.into_iter().find(|c| conns.contains_key(c))
    })
};
```

只有 `peers[user]` 里确实存在的 `ConnId` 才会被交给 `disconnect_conn`；否则
返回 `false`（“该用户名下没有这台设备”）。候选先收集再加锁查归属，避免两把
锁嵌套。

### 测试

`crates/net/tests/governance_link.rs::disconnect_device_is_scoped_to_the_owner`：

1. u1 用 `d2`（u2 的设备名）撤 → 必须 `false`，u2 连接不受影响；
   旧实现会命中 u2 的 `ConnId`、关掉连接并返回 `true`，所以这条能稳定复现。
2. u1 撤自己的 `d1` → `true`，只有自己的连接关闭。
3. u2 也认领 `d1` 之后，u1 再撤 `d1` → `false`，u2 的同名设备仍在线
   （此时全局表里唯一的 `d1` 就是 u2 的，旧实现必然误杀）。

## M-03 无 Store 时 recall 放行

### 根因

`handle_recall` 的授权判断：

```rust
let permitted = match (&state.storage, env.refers_to()) {
    (Some(store), Some(target)) => store.withdraw(&target, &env.sender)?,
    (None, _) => true,          // 没有 store 就放行
    (Some(_), None) => false,
};
```

没有归档副本时无法确认“这条消息是不是 sender 自己写的”，放行等于让任意
成员撤回别人的消息。审计也注明默认生产不走这条（`server/src/lib.rs:422`
始终 `storage: Some(...)`），但它是一个真实的 fail-open 分支。

另外原顺序是**先** `mailbox.withdraw` **再**判 `permitted`：在“有 mailbox、
无 store”的部署里，未授权撤回会先删掉信箱副本，再被拒绝——留下半个副作用。

### 修复

- `(None, _) => false`：没有权威存储就 fail closed，不转发、不落副作用。
- 把 `mailbox.withdraw` 移到授权通过之后，保证“要么全做、要么不做”。

### 测试

`crates/net/tests/reliable_msg.rs::recall_without_a_store_is_refused`：

- 无 store 的 hub 上 alice → bob 的正常投递仍然成功（不能把整个数据面关掉）；
- alice 撤回自己刚发的消息：bob 在 300 ms 内收不到任何撤回帧（旧实现会转发）。

## 影响面

- 生产 `wxlike-server` 始终注入 `Store`，M-03 的默认生产行为不变；变化只在
  无存储的测试/单机 hub（包括 `crates/net/examples/chat.rs`：示例里的撤回
  现在不再转发，这是有意的 fail closed）。
- `disconnect_device` 的调用方（管理端设备撤销、`server` 的联动路径）拿到的
  布尔语义不变：`true` = 确实断开了该用户名下的连接。
- 全量 `crates/net`（61 unit + 24 个集成文件）通过；`wxlike-server` 的测试在
  CI 上覆盖（本机没能跑完，见下方验证）。

## 验证

- `cargo test -p wxlike-net --test governance_link --locked`：5 passed（新增
  `disconnect_device_is_scoped_to_the_owner`）。
- `cargo test -p wxlike-net --test reliable_msg --locked`：11 passed（新增
  `recall_without_a_store_is_refused`）。
- `cargo test -p wxlike-net --locked`：全量 unit + 24 个集成测试文件全绿。
- `cargo fmt --all -- --check`：通过；unwrap 70 → 70（+0）；Platform 278 / pub=0；
  authz 249 routes / 249 matrix rows PASS。
- `cargo test -p wxlike-server` 与 `cargo clippy --workspace --all-targets --
  -D warnings` 本机没跑完：这台审计 VM 是 4 核 + 网络盘，`wxlike-server` 的
  `--test` 目标链接阶段单个 lld 写出 6.5 GB、50 分钟无进展，已终止；两者都在
  CI 的 `ci` workflow 里覆盖（`cargo test --workspace` 与 clippy job），以 CI
  结果为准。撤回路径的两条相关集成测试 `mailbox_mirror` 不在本次改动的语义
  范围内（无 store 才走 fail closed）。
