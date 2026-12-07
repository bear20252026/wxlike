//! G00-03（#101）组合根装配模块（E 段落地）。
//!
//! 本文件是**自包含**的（仅 std），与 `composition/action-registry.rs` 同一形态：
//! `rustc --edition 2021 --test composition/composition-root.rs` 可独立编译并跑完
//! 测试。它不进 workspace（根 `Cargo.toml` 的 members 由 G00 串行合入，见
//! `composition/registration-map.json` 的 `root-workspace-members`），因此不存在
//! "未验证的源码"状态。
//!
//! # 组合根到底在哪里（真实 include / 注册位置，E 段核对）
//!
//! 领域代理**不得**直接改下列注册文件（desktop-bridge-contract.md 第七节注册协议），
//! 只能在自己的 crate/feature 内实现 handler，并把注册请求写进
//! `integration-requests/<Gxx>/<card>.yaml`，由 G00 / R1 / W1 在每波结束时串行注册：
//!
//! 1. **workspace 成员**：根 `Cargo.toml` `[workspace] members = [...]`
//!    —— 新建 crate 先放 `crates/<name>/Cargo.toml`，**不改 members**；
//!    G00 统一加成员（registration-map id `root-workspace-members`）。
//! 2. **Tauri 侧模块声明**：`ui/src-tauri/src/lib.rs` 的 `mod ...;`
//!    —— R1（既有 Rust 桥代理）独占。
//! 3. **Tauri action 路由臂**：`ui/src-tauri/src/core_bridge/dispatch.inc`
//!    —— 每个 `action_id` 一条 `match` 臂；R1 独占，领域代理只提交 action 形状。
//! 4. **前端 ACTIONS 映射**：`apps/desktop-web/src/shell/core-contract.ts`
//!    —— W1 独占；前端 dispatch 表与 Rust 路由同源。
//! 5. **服务端挂载**：`server/src/lib.rs`（或 `server/src/<domain>_mount.rs`）
//!    —— 服务端路由 / 中间件 / 仓储挂载；COMMERCE 等卡的挂载点由对应 owner 提交。
//! 6. **公共契约挂载**：`composition/action-registry.rs` 挂进 `crates/types`
//!    （REQ-G01-01-mount-registry，见 `integration-requests/G00/G00-03.yaml`），
//!    使 ActionRequest/EventEnvelope/DomainError/ActorContext 成为全部表面的公共类型。
//!
//! 本模块把上述注册动作建模成可校验的 `CompositionRoot`：重复 crate / 重复 action
//! 在装配期报错（不静默覆盖），并产出有序的注册计划 `plan()`，供 G00 串行执行与
//! `tools/composition/check_registration_map.py` 对账。

use std::collections::BTreeMap;

/// 注册点种类：对应上面六类真实位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationKind {
    /// 根 Cargo.toml workspace members（G00）。
    WorkspaceMember,
    /// ui/src-tauri/src/lib.rs 模块声明（R1）。
    RustModule,
    /// core_bridge/dispatch.inc action 路由臂（R1）。
    ActionArm,
    /// apps/desktop-web/src/shell/core-contract.ts ACTIONS（W1）。
    TsAction,
    /// server/src/lib.rs 服务端挂载（服务端 owner）。
    ServerMount,
    /// composition/action-registry.rs 挂进 crates/types（G01-01）。
    RegistryMount,
}

impl RegistrationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RegistrationKind::WorkspaceMember => "workspace-member",
            RegistrationKind::RustModule => "rust-module",
            RegistrationKind::ActionArm => "action-arm",
            RegistrationKind::TsAction => "ts-action",
            RegistrationKind::ServerMount => "server-mount",
            RegistrationKind::RegistryMount => "registry-mount",
        }
    }
}

/// 一个真实注册点：文件、锚点、owner 与插入说明。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationPoint {
    pub id: String,
    pub kind: RegistrationKind,
    /// 相对仓库根的文件路径（必须真实存在，checker 会校验）。
    pub file: String,
    /// 锚点字面量（文件中必须能找到；pending 状态除外）。
    pub anchor: String,
    /// 独占 owner（G00 / R1 / W1 / 服务端 owner）。
    pub owner: String,
    /// 插入内容与注意事项（给串行注册人看的可执行说明）。
    pub insert_hint: String,
    /// present = 锚点已在文件中；pending = 待对应 owner 串行注册。
    pub status: String,
}

/// 一个待注册的 workspace crate。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateRegistration {
    pub name: String,
    pub manifest: String,
    pub owner: String,
    /// 是否已加入根 workspace members（false = 仅落盘，待 G00 串行加）。
    pub workspace_member_added: bool,
}

/// 一个待注册的 action_id（跨表面同源）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionRegistration {
    pub action_id: String,
    pub owner: String,
    pub handler_crate: String,
    /// Rust 路由臂是否已注册（dispatch.inc）。
    pub rust_arm_registered: bool,
    /// 前端 ACTIONS 映射是否已注册（core-contract.ts）。
    pub ts_action_registered: bool,
}

/// 组合根装配期错误：重复注册是 bug，必须在装配期暴露，不能静默覆盖。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssemblyError {
    DuplicateCrate(String),
    DuplicateAction(String),
    DuplicatePoint(String),
    MissingField(String),
}

impl std::fmt::Display for AssemblyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AssemblyError::DuplicateCrate(n) => write!(f, "重复注册 crate: {n}"),
            AssemblyError::DuplicateAction(a) => write!(f, "重复注册 action: {a}"),
            AssemblyError::DuplicatePoint(id) => write!(f, "重复注册点 id: {id}"),
            AssemblyError::MissingField(field) => write!(f, "注册点缺字段: {field}"),
        }
    }
}

impl std::error::Error for AssemblyError {}

/// 组合根：收集 crate / action / 注册点，产出有序注册计划。
#[derive(Debug, Default)]
pub struct CompositionRoot {
    crates: BTreeMap<String, CrateRegistration>,
    actions: BTreeMap<String, ActionRegistration>,
    points: BTreeMap<String, RegistrationPoint>,
}

impl CompositionRoot {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册一个 workspace crate；同名重复 = 错误（不覆盖）。
    pub fn register_crate(&mut self, reg: CrateRegistration) -> Result<(), AssemblyError> {
        if reg.name.is_empty() || reg.manifest.is_empty() {
            return Err(AssemblyError::MissingField("crate.name/manifest".into()));
        }
        if self.crates.contains_key(&reg.name) {
            return Err(AssemblyError::DuplicateCrate(reg.name));
        }
        self.crates.insert(reg.name.clone(), reg);
        Ok(())
    }

    /// 注册一个 action_id；同一 action 不得在两个 handler crate 重复注册。
    pub fn register_action(&mut self, reg: ActionRegistration) -> Result<(), AssemblyError> {
        if reg.action_id.is_empty() || reg.handler_crate.is_empty() {
            return Err(AssemblyError::MissingField("action.action_id/handler_crate".into()));
        }
        if self.actions.contains_key(&reg.action_id) {
            return Err(AssemblyError::DuplicateAction(reg.action_id));
        }
        self.actions.insert(reg.action_id.clone(), reg);
        Ok(())
    }

    /// 登记一个真实注册点（文件/锚点/owner）。
    pub fn add_point(&mut self, point: RegistrationPoint) -> Result<(), AssemblyError> {
        if point.id.is_empty() || point.file.is_empty() || point.owner.is_empty() {
            return Err(AssemblyError::MissingField("point.id/file/owner".into()));
        }
        if self.points.contains_key(&point.id) {
            return Err(AssemblyError::DuplicatePoint(point.id));
        }
        self.points.insert(point.id.clone(), point);
        Ok(())
    }

    pub fn crates(&self) -> impl Iterator<Item = &CrateRegistration> {
        self.crates.values()
    }

    pub fn actions(&self) -> impl Iterator<Item = &ActionRegistration> {
        self.actions.values()
    }

    pub fn points(&self) -> impl Iterator<Item = &RegistrationPoint> {
        self.points.values()
    }

    /// 待办注册计划：按 kind 排序（先 workspace 成员，再 Rust 模块/路由，
    /// 再前端映射，最后服务端挂载与契约挂载），保证串行合入时依赖顺序正确。
    pub fn plan(&self) -> Vec<&RegistrationPoint> {
        let order = |k: RegistrationKind| match k {
            RegistrationKind::WorkspaceMember => 0,
            RegistrationKind::RegistryMount => 1,
            RegistrationKind::RustModule => 2,
            RegistrationKind::ActionArm => 3,
            RegistrationKind::TsAction => 4,
            RegistrationKind::ServerMount => 5,
        };
        let mut points: Vec<&RegistrationPoint> = self.points.values().collect();
        points.sort_by_key(|p| (order(p.kind), p.id.clone()));
        points
    }

    /// 渲染人读的注册清单（G00 串行注册时逐条执行/勾销）。
    pub fn render_plan(&self) -> String {
        let mut out = String::new();
        out.push_str("# 组合根注册计划（composition/composition-root.rs 生成）\n");
        out.push_str(&format!(
            "# crates={} actions={} points={}\n",
            self.crates.len(),
            self.actions.len(),
            self.points.len()
        ));
        for p in self.plan() {
            out.push_str(&format!(
                "- [{}] {} [{}] owner={}\n    file: {}\n    anchor: {}\n    hint: {}\n",
                p.status,
                p.id,
                p.kind.as_str(),
                p.owner,
                p.file,
                p.anchor,
                p.insert_hint,
            ));
        }
        let pending_crates: Vec<&CrateRegistration> =
            self.crates.values().filter(|c| !c.workspace_member_added).collect();
        if !pending_crates.is_empty() {
            out.push_str("\n## 待 G00 加入根 Cargo.toml members 的 crate\n");
            for c in pending_crates {
                out.push_str(&format!(
                    "- {} ({}) owner={} manifest={}\n",
                    c.name, c.manifest, c.owner, c.manifest
                ));
            }
        }
        let pending_actions: Vec<&ActionRegistration> = self
            .actions
            .values()
            .filter(|a| !a.rust_arm_registered || !a.ts_action_registered)
            .collect();
        if !pending_actions.is_empty() {
            out.push_str("\n## 待 R1/W1 串行注册的 action\n");
            for a in pending_actions {
                out.push_str(&format!(
                    "- {} handler={} owner={} rust_arm={} ts_action={}\n",
                    a.action_id, a.handler_crate, a.owner,
                    a.rust_arm_registered, a.ts_action_registered
                ));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(id: &str, kind: RegistrationKind, status: &str) -> RegistrationPoint {
        RegistrationPoint {
            id: id.into(),
            kind,
            file: "Cargo.toml".into(),
            anchor: "members".into(),
            owner: "G00".into(),
            insert_hint: "add member".into(),
            status: status.into(),
        }
    }

    #[test]
    fn duplicate_crate_is_an_error_not_a_silent_overwrite() {
        let mut root = CompositionRoot::new();
        let c = CrateRegistration {
            name: "wxlike-demo".into(),
            manifest: "crates/demo/Cargo.toml".into(),
            owner: "G08".into(),
            workspace_member_added: false,
        };
        root.register_crate(c.clone()).unwrap();
        assert_eq!(root.register_crate(c), Err(AssemblyError::DuplicateCrate("wxlike-demo".into())));
    }

    #[test]
    fn duplicate_action_is_rejected() {
        let mut root = CompositionRoot::new();
        let a = ActionRegistration {
            action_id: "mini.list".into(),
            owner: "G08".into(),
            handler_crate: "wxlike-container".into(),
            rust_arm_registered: false,
            ts_action_registered: false,
        };
        root.register_action(a.clone()).unwrap();
        assert_eq!(root.register_action(a), Err(AssemblyError::DuplicateAction("mini.list".into())));
    }

    #[test]
    fn duplicate_point_id_is_rejected() {
        let mut root = CompositionRoot::new();
        root.add_point(point("p1", RegistrationKind::WorkspaceMember, "present")).unwrap();
        assert_eq!(
            root.add_point(point("p1", RegistrationKind::WorkspaceMember, "present")),
            Err(AssemblyError::DuplicatePoint("p1".into()))
        );
    }

    #[test]
    fn plan_orders_workspace_member_before_action_arms() {
        let mut root = CompositionRoot::new();
        root.add_point(point("arm", RegistrationKind::ActionArm, "pending-r1")).unwrap();
        root.add_point(point("member", RegistrationKind::WorkspaceMember, "present")).unwrap();
        root.add_point(point("ts", RegistrationKind::TsAction, "pending-w1")).unwrap();
        let ids: Vec<&str> = root.plan().iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["member", "arm", "ts"]);
    }

    #[test]
    fn render_plan_lists_pending_crates_and_actions() {
        let mut root = CompositionRoot::new();
        root.register_crate(CrateRegistration {
            name: "wxlike-demo".into(),
            manifest: "crates/demo/Cargo.toml".into(),
            owner: "G08".into(),
            workspace_member_added: false,
        })
        .unwrap();
        root.register_action(ActionRegistration {
            action_id: "demo.ping".into(),
            owner: "G08".into(),
            handler_crate: "wxlike-demo".into(),
            rust_arm_registered: false,
            ts_action_registered: false,
        })
        .unwrap();
        let text = root.render_plan();
        assert!(text.contains("wxlike-demo"));
        assert!(text.contains("demo.ping"));
        assert!(text.contains("待 G00 加入根 Cargo.toml members"));
    }

    #[test]
    fn empty_fields_are_rejected() {
        let mut root = CompositionRoot::new();
        assert!(root.register_crate(CrateRegistration {
            name: String::new(),
            manifest: "x".into(),
            owner: "G00".into(),
            workspace_member_added: false,
        }).is_err());
        assert!(root.add_point(RegistrationPoint {
            id: "x".into(),
            kind: RegistrationKind::ActionArm,
            file: String::new(),
            anchor: "a".into(),
            owner: "G00".into(),
            insert_hint: String::new(),
            status: "present".into(),
        }).is_err());
    }
}
