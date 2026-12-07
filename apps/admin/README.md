# wxlike 运营管理台（G14 · apps/admin）

Vite + React 18 + TypeScript 管理台骨架。**只调用 `crates/admin`（adminx）暴露的真实 HTTP 路由**
（`/api/g14/*` 与 `/api/login`、`/api/me`、`/api/logout`），不内置任何表格假数据。

## 运行

```bash
npm install
npm run dev        # http://127.0.0.1:5174 ，/api 代理到 http://127.0.0.1:8090
```

启动后端（另一个终端，需先有经 wxlike-server 迁移过的平台库）：

```bash
WXLIKE_ADMIN_TOKEN=<openssl rand -hex 32> \
WXLIKE_ADMIN_BIND=127.0.0.1:8090 \
cargo run -p wxlike-admin
# 建管理员（口令从环境变量读，不进 argv/history）：
WXLIKE_ADMIN_NEW_PASSWORD=<至少10位> cargo run -p wxlike-admin account add --name admin --role superadmin
```

代理目标可用 `VITE_ADMIN_API_TARGET` 覆盖。生产构建：`npm run build`（先 `tsc --noEmit` 再 `vite build`）。

## 五个页面

| 路由 | 卡片 | 内容 |
| --- | --- | --- |
| `#/audit` | G14-01 | 角色×资源×动作矩阵、审计检索、哈希链校验、步进验证条 |
| `#/governance` | G14-02 | 申诉工单状态机、封禁/解封/踢设备/群治理/批量封禁（两阶段确认） |
| `#/publishing` | G14-03 | 审核规则与队列、审核决策、小程序版本签名/发布/撤回/对账、服务配置 |
| `#/commerce` | G14-04 | 商户/卡券/订单/CSV 导出、退款申请与审批、对账差异挂起、平衡补账分录 |
| `#/operations` | G14-05 | 作业重试/取消、隐私导出/删除请求与一次性取件、健康摘要 |

## 诚实边界

- **无 SSO/OIDC/SAML**：登录页明示仅本地账号密码 + 可选 TOTP；外部身份供应商适配器为 NOT_IMPLEMENTED。
- 危险动作统一走“预览（一次性 confirm 令牌）→ 确认执行”；敏感写需顶栏 TOTP 步进验证窗口。
- 401 回登录页；403/429/502 原样展示后端中文错误；空列表显示真实空态。
- 隐私 `download_token` 仅在创建响应出现一次，页面只做复制/取件链接，不写入 localStorage。
- 后端跨组上游（G02/G05/G08/G07/G06）未合入时，写动作在 adminx 冻结契约下走 fixture/投影，
  页面如实展示后端返回，不伪造成功。详见 `docs/plan/admin.md`。
