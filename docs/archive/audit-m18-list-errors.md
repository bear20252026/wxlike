# M-18：conv.list 不再静默返回半份会话

## 结论

`conv.list` 的群列表、好友列表请求失败时直接返回 `DomainError`，不再 `if let Ok(...)` 吞掉错误、把剩余部分当成完整列表返回。未读单条失败仍按原设计降级为 `unread: null` + `unread_error`，因为那是可缺省的附属字段。

## 根因

`crates/client-core/src/runtime/router.rs::conv_list`：

```rust
if let Ok(groups) = get_json(...).await { ... }
if let Ok(friends) = get_json(...).await { ... }
```

两个主体列表失败时循环不执行，函数仍 `Ok(Value::Array(out))`。调用方无法区分“没有群/好友”和“请求失败”，会把空/半份结果写进缓存或 UI。

## 修复

- 两处改为 `?`，错误沿 `TransportError -> DomainError` 冒泡；UI 走既有 dispatch 错误面提示并允许重试。
- 未读循环保持逐条容错，不因单个会话的未读接口失败拖垮整个列表。
- 新增单测 `conv_list_surfaces_group_and_friend_failures`：群接口 500 断言 `internal`，好友接口 403 断言 `forbidden`；既有成功/未读降级用例不变。

## 证据

```
$ cargo test -p wxlike-client-core --lib --locked conv_list
test result: ok. 3 passed; 0 failed; ...
```

## 残余风险

- 没有引入“partial + errors[]”结构：任一主体列表失败即整体失败。对调用方更安全，但少了一次请求就拿到部分列表的可用性；若产品需要 partial，必须在契约里新增字段并让三端消费。
