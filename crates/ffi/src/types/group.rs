//! 群管理 DTO。由 `types.rs` 再导出给绑定层。

/// 建群结果：群 id + 首次包含的成员总数（含创建者）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiGroupCreated {
    pub group_id: String,
    pub members: i64,
}

/// 群资料快照（改名后/群资料页共用）。
#[derive(uniffi::Record, Clone, Debug)]
pub struct FfiGroupInfo {
    pub id: String,
    pub name: String,
    pub owner_uid: String,
    pub my_role: String,
    pub visibility: String,
    pub dissolved: bool,
}
