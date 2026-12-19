//! `MessageStorePort` 写路径在 SQLite 后端上的对象安全往返测试（issue #571 方向 2）。
//!
//! 不依赖 PostgreSQL：默认 `cargo test -p wxlike-message` 即执行。覆盖端口新增的
//! `append` / `withdraw` / `members` / `stored_ack` 四个写方法经
//! `Arc<dyn MessageStorePort>` 分派到 SQLite 适配器后的语义：
//! 成功 / 重复幂等 / 通道拒绝 / 撤回权限与重复拒绝 / 成员排序与空表 /
//! stored 游标单调、零值不落库与设备隔离。具体 `MessageStore` 的等价单测见
//! `mailbox_contract.rs`（withdraw）与 `g03_02_delivery.rs`（stored_ack）。

use std::sync::Arc;

use wxlike_message::{MailError, MessageStore, MessageStorePort, MessageStorePortError, OwnerType};

/// `append` 成功分配 seq、重复 msg_id 幂等去重不烧号、非法通道被端口错误归一；
/// `members` 空表返回空 Vec，播种后按 `user_id` 升序返回。
#[tokio::test]
async fn sqlite_port_append_idempotent_and_members_sorted() {
    let store = MessageStore::open(None).expect("open in-memory sqlite");
    let owner = (OwnerType::Group, "port-w-append");
    let port: Arc<dyn MessageStorePort> = Arc::new(store.clone());

    let first = port
        .append(owner, "alice", "text", "port-w-m1", "{}")
        .await
        .expect("append first");
    assert_eq!(first, Some(1), "首条消息分配 seq=1");

    // 重复 msg_id：Ok(None)，不报错、不烧 seq。
    let dup = port
        .append(owner, "alice", "text", "port-w-m1", "{}")
        .await
        .expect("duplicate append must not error");
    assert_eq!(dup, None, "重复 msg_id 幂等返回 None");

    let second = port
        .append(owner, "bob", "text", "port-w-m2", "{}")
        .await
        .expect("append second");
    assert_eq!(second, Some(2), "重复投递回滚 seq 递增，下一条仍为 2");

    // 非法通道（high_priority）经端口归一为 Sqlite(WrongChannel)。
    let wrong = port
        .append(owner, "alice", "typing", "port-w-typing", "{}")
        .await
        .expect_err("high_priority 通道必须拒绝落库");
    assert!(
        matches!(
            wrong,
            MessageStorePortError::Sqlite(MailError::WrongChannel(..))
        ),
        "期望 WrongChannel，实际 {wrong:?}"
    );

    // 未注册类型同样拒绝。
    let unknown = port
        .append(owner, "alice", "not-a-real-type", "port-w-x", "{}")
        .await
        .expect_err("未注册类型必须拒绝");
    assert!(
        matches!(
            unknown,
            MessageStorePortError::Sqlite(MailError::UnregisteredType(..))
        ),
        "期望 UnregisteredType，实际 {unknown:?}"
    );

    // 空成员表：返回空 Vec 而非报错。
    assert!(
        port.members(owner).await.expect("empty members").is_empty(),
        "空成员表返回空列表"
    );

    // 乱序播种（具体仓储），端口读取必须 ORDER BY user_id 升序。
    store
        .reset_member_snapshot(
            owner,
            &["zoe".to_string(), "alice".to_string(), "mike".to_string()],
        )
        .expect("reset member snapshot");
    let members = port.members(owner).await.expect("members");
    assert_eq!(members, vec!["alice", "mike", "zoe"], "成员按 user_id 升序");

    // 属主隔离：另一个属主看不到本属主成员。
    let other = (OwnerType::Group, "port-w-append-other");
    assert!(
        port.members(other)
            .await
            .expect("other owner members")
            .is_empty(),
        "不同属主成员相互隔离"
    );
}

/// `withdraw`：非作者 / 不存在拒绝，作者本人成功（逻辑删除 + recalled_at_ms），
/// 重复撤回再次拒绝且不产生第二条变更事件。
#[tokio::test]
async fn sqlite_port_withdraw_author_permission_and_repeat() {
    let store = MessageStore::open(None).expect("open in-memory sqlite");
    let owner = (OwnerType::Group, "port-w-withdraw");
    store
        .append(owner, "alice", "text", "port-w-m1", "{\"t\":\"secret\"}")
        .expect("seed m1");
    store
        .append(owner, "bob", "text", "port-w-m2", "{}")
        .expect("seed m2");
    let port: Arc<dyn MessageStorePort> = Arc::new(store);

    // 伪造他人撤回：WithdrawRefused。
    let forged = port
        .withdraw(owner, "port-w-m1", "mallory")
        .await
        .expect_err("非作者撤回必须拒绝");
    assert!(
        matches!(
            forged,
            MessageStorePortError::Sqlite(MailError::WithdrawRefused)
        ),
        "期望 WithdrawRefused，实际 {forged:?}"
    );

    // 不存在的 msg_id：同样拒绝（无痕迹）。
    let missing = port
        .withdraw(owner, "port-w-ghost", "alice")
        .await
        .expect_err("不存在消息撤回必须拒绝");
    assert!(
        matches!(
            missing,
            MessageStorePortError::Sqlite(MailError::WithdrawRefused)
        ),
        "期望 WithdrawRefused，实际 {missing:?}"
    );

    // 作者本人撤回成功。
    port.withdraw(owner, "port-w-m1", "alice")
        .await
        .expect("author withdraw succeeds");

    let (mails, _) = port
        .fetch(owner, 0, 10)
        .await
        .expect("fetch after withdraw");
    let m1 = mails
        .iter()
        .find(|m| m.msg_id == "port-w-m1")
        .expect("m1 still in timeline (logical delete)");
    assert!(m1.withdrawn, "撤回是逻辑删除：withdrawn=true");
    assert!(m1.recalled_at_ms.is_some(), "recalled_at_ms 被写入");
    assert_eq!(m1.seq, 1, "撤回不塌缩 seq/位置");

    // 重复撤回同一行：拒绝（withdrawn=0 条件挡住）。
    let repeat = port
        .withdraw(owner, "port-w-m1", "alice")
        .await
        .expect_err("重复撤回必须拒绝");
    assert!(
        matches!(
            repeat,
            MessageStorePortError::Sqlite(MailError::WithdrawRefused)
        ),
        "期望 WithdrawRefused，实际 {repeat:?}"
    );

    // 另一条未撤回消息不受影响。
    let m2 = mails
        .iter()
        .find(|m| m.msg_id == "port-w-m2")
        .expect("m2 remains");
    assert!(!m2.withdrawn, "撤回只影响目标消息");
}

/// `stored_ack`：seq=0 不落库；首次前进、重复/陈旧拒绝、更高游标前进；
/// 游标按设备隔离，read 游标不被 stored ack 回退。
#[tokio::test]
async fn sqlite_port_stored_ack_monotonic_zero_and_device_isolation() {
    let store = MessageStore::open(None).expect("open in-memory sqlite");
    let owner = (OwnerType::Group, "port-w-ack");
    store
        .append(owner, "alice", "text", "port-w-m1", "{}")
        .expect("seed");
    let port: Arc<dyn MessageStorePort> = Arc::new(store.clone());
    let conv = "port-w-ack";

    // seq=0 恒 false，且不创建 device_cursor 行。
    assert!(
        !port
            .stored_ack("bob", "dev1", conv, 0)
            .await
            .expect("zero ack"),
        "seq=0 不是游标"
    );
    assert_eq!(
        store.device_cursor("dev1", conv).expect("cursor"),
        (0, 0),
        "零值 ack 不得落库"
    );

    // 首次 3 前进。
    assert!(
        port.stored_ack("bob", "dev1", conv, 3)
            .await
            .expect("first stored ack"),
        "首次 stored ack 返回 true"
    );
    assert_eq!(store.device_cursor("dev1", conv).expect("cursor").0, 3);

    // 重复同值 / 陈旧低 seq 均拒绝，游标不回退。
    assert!(
        !port
            .stored_ack("bob", "dev1", conv, 3)
            .await
            .expect("repeat"),
        "重复 ack 不前进"
    );
    assert!(
        !port
            .stored_ack("bob", "dev1", conv, 2)
            .await
            .expect("stale"),
        "陈旧 ack 被拒绝"
    );
    assert_eq!(
        store.device_cursor("dev1", conv).expect("cursor").0,
        3,
        "stored 游标单调不回退"
    );

    // 更高 seq 前进。
    assert!(
        port.stored_ack("bob", "dev1", conv, 5)
            .await
            .expect("advance"),
        "更高游标前进"
    );
    assert_eq!(store.device_cursor("dev1", conv).expect("cursor").0, 5);

    // 设备隔离：dev2 从未 ack，游标仍为 0。
    assert_eq!(
        store
            .device_cursor("dev2", conv)
            .expect("other device cursor"),
        (0, 0),
        "stored 游标按设备隔离"
    );

    // 不同会话隔离：同一设备在另一 conv 上独立计数。
    let other_conv = "port-w-ack-other";
    // 先为另一会话播种属主（append 建投影 + mailbox）；未知会话会被 fail-closed 拒绝。
    store
        .append(
            (OwnerType::Group, other_conv),
            "alice",
            "text",
            "port-w-ack-other-m1",
            "{}",
        )
        .expect("seed other conv");
    assert!(
        port.stored_ack("bob", "dev1", other_conv, 2)
            .await
            .expect("other conv ack"),
        "另一会话首次 ack 前进"
    );
    assert_eq!(
        store
            .device_cursor("dev1", other_conv)
            .expect("other conv cursor")
            .0,
        2
    );
    assert_eq!(
        store
            .device_cursor("dev1", conv)
            .expect("original conv unchanged")
            .0,
        5,
        "会话间游标隔离"
    );
}

/// 未知会话（投影与 mailbox 均无属主）的 `stored_ack` 必须显式 BadOwner：
/// 直接后端调用返回 `MailError::BadOwner`，经端口包装为 `MessageStorePortError::Sqlite`；
/// 错误发生在推进游标之前，device_cursor 保持默认 (0,0)，不被创建/推进。
#[tokio::test]
async fn sqlite_port_stored_ack_unknown_conv_fails_bad_owner_without_cursor() {
    let store = MessageStore::open(None).expect("open in-memory sqlite");
    let port: Arc<dyn MessageStorePort> = Arc::new(store.clone());
    let unknown = "port-w-ack-unknown";

    let direct = store
        .stored_ack("bob", "dev1", unknown, 3)
        .expect_err("未知会话必须 BadOwner");
    assert!(
        matches!(&direct, MailError::BadOwner(c) if c.as_str() == unknown),
        "期望 MailError::BadOwner({unknown})，实际 {direct:?}"
    );

    let via_port = port
        .stored_ack("bob", "dev1", unknown, 3)
        .await
        .expect_err("端口未知会话必须报错");
    assert!(
        matches!(
            &via_port,
            MessageStorePortError::Sqlite(MailError::BadOwner(c)) if c.as_str() == unknown
        ),
        "期望端口包装的 Sqlite(BadOwner({unknown}))，实际 {via_port:?}"
    );

    assert_eq!(
        store.device_cursor("dev1", unknown).expect("cursor read"),
        (0, 0),
        "未知会话不得创建/推进 device_cursor"
    );
}
