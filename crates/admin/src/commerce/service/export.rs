//! 商户资金服务的职责子模块（由 `commerce/service.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl CommerceService {
    // -- 导出 ---------------------------------------------------------------

    /// 订单导出（CSV）。带个人信息，要求 `ExportPii` + step-up。
    pub fn export_orders(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        scope: &MerchantScope,
        filter: &OrderFilter,
    ) -> Result<String> {
        auth::require(role, Resource::Order, Action::ExportPii)?;
        self.stepup.require(actor, Action::ExportPii)?;
        let page = self.orders(scope, filter)?;
        let mut csv =
            String::from("order_id,merchant_id,internal_no,external_no,amount_cents,state\n");
        for o in &page.rows {
            csv.push_str(&format!(
                "{},{},{},{},{},{}\n",
                csv_cell(&o.id),
                csv_cell(&o.merchant_id),
                csv_cell(&o.internal_no),
                csv_cell(&o.external_no),
                o.amount_cents,
                csv_cell(&o.state),
            ));
        }
        self.audit.append(
            Draft::new(actor, role.as_str(), "commerce.export_orders", "order", "")
                .reason("导出订单报表（含个人信息）")
                .trace(trace)
                .detail(serde_json::json!({"rows": page.rows.len()})),
        )?;
        Ok(csv)
    }
}
