//! G14 集成测试脚手架：真路由、真会话、真审计落库；只有**域侧端口**用 fixture
//! （上游卡 G02-05/G05-05/G07-07/G08-04 未合入，任务单允许并行开发期用 fixture，
//! 但最终 ACCEPTED 必须换真实域——见 `docs/g14-delivery.md` 的"未结项"一节）。
//!
//! 与 `tests/common` 的分工：那边管"平台库 + 管理员登录"，这边只加 G14 需要的
//! 账号矩阵与带 6 位动态码的 step-up 流程。

#![allow(dead_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::Value;

use wxlike_admin::auth::Role;
use wxlike_admin::identity::FixturePort;
use wxlike_admin::privacy_port::FixturePrivacyPort;
use wxlike_admin::{AccountStore, App, PlatformRead, Store};

use crate::common;

/// G14 需要的全部角色各一人。密码统一，TOTP 全部绑定——因为敏感动作要求
/// step-up，没绑 TOTP 的账号根本测不到那条路径。
pub const ROLES: &[(&str, Role)] = &[
    ("root", Role::Superadmin),
    ("mod", Role::Moderator),
    ("pub", Role::Publisher),
    ("fin", Role::Finance),
    ("view", Role::Viewer),
];

pub struct Env {
    pub dir: common::TempDir,
    pub app: Arc<App>,
    pub identity: Arc<FixturePort>,
    pub commerce: Arc<wxlike_commerce::Commerce>,
    pub sandbox: wxlike_commerce::infrastructure::SandboxHandle,
    pub privacy: Arc<FixturePrivacyPort>,
    secrets: HashMap<String, String>,
    tokens: HashMap<String, String>,
}

impl Env {
    pub async fn new(tag: &str) -> Self {
        let dir = common::TempDir::create(tag);
        let platform_db = dir.join("wxlike.db");
        // 平台库用真迁移建出来：G14 的读面不走它，但 App 需要一个真的只读连接。
        let _ = common::platform(&platform_db);
        let accounts_db = dir.join("adminx.db");
        let accounts = AccountStore::open(&accounts_db).await.unwrap();
        let store = Store::open(&accounts_db).await.unwrap();
        let cfg = common::cfg(
            platform_db.clone(),
            accounts_db.clone(),
            "http://127.0.0.1:1".into(),
        );

        let identity = Arc::new(FixturePort::new());
        let (commerce_inner, sandbox) =
            wxlike_commerce::Commerce::sandbox_in_memory_with_handle().unwrap();
        let commerce = Arc::new(commerce_inner);
        let privacy = Arc::new(FixturePrivacyPort::new());
        let app = App::assemble_with_ports(
            PlatformRead::open(&platform_db).unwrap(),
            accounts,
            store,
            cfg,
            identity.clone(),
            commerce.clone(),
            privacy.clone(),
        )
        .unwrap();

        let mut secrets = HashMap::new();
        for (name, role) in ROLES {
            app.accounts().add(name, common::PW, *role).await.unwrap();
            let secret = app.accounts().totp_enroll(name).await.unwrap();
            // confirm 用 S-1 步：给同窗口内随后的 login(S) 与 step-up(S+1)
            // 留出三个严格递增且都在 ±1 skew 内的步码（#669 #3 原子消费）。
            let code = common::code_at_offset(&secret, -1);
            app.accounts().totp_confirm(name, &code).await.unwrap();
            secrets.insert((*name).to_string(), secret);
        }

        Self {
            dir,
            app,
            identity,
            commerce,
            sandbox,
            privacy,
            secrets,
            tokens: HashMap::new(),
        }
    }

    pub fn accounts_db(&self) -> PathBuf {
        self.dir.join("adminx.db")
    }

    pub fn code(&self, name: &str) -> String {
        common::current_totp_code(self.secrets.get(name).expect("账号已初始化"))
    }

    /// 下一 30s 步动态码：Env 初始化 confirm 已消费当前步，后续 step-up 必须
    /// 换新步码（#654 HIGH 7 防重放）。
    pub fn next_code(&self, name: &str) -> String {
        common::next_totp_code(self.secrets.get(name).expect("账号已初始化"))
    }

    /// 登录拿到 `mfa=true` 的会话令牌（走真登录，不是塞一条会话进库）。
    /// Env 初始化 confirm 消费 S-1，登录用当前步 S（#669 #3 登录原子消费）。
    pub async fn token(&mut self, name: &str) -> String {
        if let Some(t) = self.tokens.get(name) {
            return t.clone();
        }
        let secret = self.secrets.get(name).expect("账号已初始化");
        let code = common::code_at_offset(secret, 0);
        let (session, token) = self
            .app
            .accounts()
            .login(
                name,
                common::PW,
                Some(&code),
                self.app.config().session_ttl_ms,
                "",
            )
            .await
            .unwrap();
        assert!(session.mfa, "{name} 的会话必须 mfa=true");
        self.tokens.insert(name.to_string(), token.clone());
        token
    }

    pub fn router(&self) -> Router {
        self.app.router()
    }

    pub async fn call(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let r: Request<Body> = common::req(method, path, body, token);
        common::call(&self.router(), r).await
    }

    /// 完成一次步进验证（敏感动作的前置条件）。
    /// confirm(S-1) + login(S) 已消费，step-up 用 S+1（#669 #3 原子消费防重放）。
    pub async fn step_up(&mut self, name: &str) {
        let token = self.token(name).await;
        let secret = self.secrets.get(name).expect("账号已初始化");
        let code = common::code_at_offset(secret, 1);
        let (status, body) = self
            .call(
                "POST",
                "/api/g14/session/stepup",
                Some(&token),
                Some(serde_json::json!({ "code": code })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "step-up 失败: {body}");
    }

    /// 一次性完成"登录 + 步进验证"，返回令牌。
    pub async fn ready(&mut self, name: &str) -> String {
        let token = self.token(name).await;
        self.step_up(name).await;
        token
    }

    /// 批量封禁的两阶段助手：先拿预览令牌，再带 confirm 执行。
    /// 返回执行响应，断言预览阶段 200 且令牌存在。
    pub async fn batch(
        &mut self,
        token: &str,
        reason: &str,
        targets: &[&str],
    ) -> (StatusCode, Value) {
        let payload = serde_json::json!({"reason": reason, "targets": targets});
        let (status, preview) = self
            .call(
                "POST",
                "/api/g14/identity/batch",
                Some(token),
                Some(payload.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "批量预览失败: {preview}");
        let confirm = preview["result"]["confirmation"]["token"]
            .as_str()
            .expect("批量预览必须返回一次性确认令牌");
        let mut execute = payload;
        execute["confirm"] = serde_json::json!(confirm);
        self.call(
            "POST",
            "/api/g14/identity/batch",
            Some(token),
            Some(execute),
        )
        .await
    }
}

/// 断言状态码并返回 body，失败时把 body 打出来——否则调试只有一句 "assert failed"。
pub fn expect(status: StatusCode, want: StatusCode, body: &Value) -> Value {
    assert_eq!(status, want, "实际响应: {body}");
    body.clone()
}
