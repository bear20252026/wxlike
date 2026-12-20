//! Bridge state shared between the host and JS land.

#[derive(Default, Clone, Debug)]
pub struct BridgeState {
    pub logs: std::collections::VecDeque<String>,
    pub title: String,
    pub storage: std::collections::BTreeMap<String, String>,
    /// 本次执行已发生的 wxhost 桥调用数（执行期调用预算计量，#669 MEDIUM #16）。
    pub bridge_calls_used: u64,
    /// 桥调用硬上限；`None` 表示不限制（引擎默认）。超限在 native 调用入口立即抛错，
    /// 由 Boa 在 guest 调用栈内中断，而不是等整段脚本执行完再事后检查。
    pub bridge_call_limit: Option<u64>,
}
