//! G05-05 热搜源端口与「无真实热度源 → not_implemented」诚实降级。
//!
//! 契约 search-v1：热搜必须来自去重并防刷的真实聚合（[`crate::trends::rank_trends_paged`]
//! 是纯排名函数）。**没有接入真实聚合存储时，绝不返回伪造榜单**：
//! [`UnavailableTrends`] 的 `available()=false`，[`trends_or_unavailable`] 据此产出
//! [`TrendsOutcome::Unavailable`]，桥/UI 显示「热搜暂不可用：未接入真实热度源」。

use crate::trends::TrendTerm;

/// 热搜数据来源（服务端挂载层用 content_index 7d 聚合实现）。
pub trait TrendsSource: Send + Sync {
    /// 取 `[now-window, now]` 窗口内的候选热词（排名由纯函数完成，这里只取行/词）。
    fn top_terms(&self, since_ms: i64, limit: usize) -> anyhow::Result<Vec<TrendTerm>>;
    /// 源是否真实可用；false 时编排层直接返回 not_implemented，不调用 top_terms。
    fn available(&self) -> bool {
        true
    }
}

/// 显式不可用源：默认装配，保证未挂载时不伪造榜单。
pub struct UnavailableTrends;

impl TrendsSource for UnavailableTrends {
    fn top_terms(&self, _since_ms: i64, _limit: usize) -> anyhow::Result<Vec<TrendTerm>> {
        Err(anyhow::anyhow!(
            "not_implemented: 未接入真实热度聚合源（需服务端挂载 content_index 7d 去重聚合）"
        ))
    }
    fn available(&self) -> bool {
        false
    }
}

/// 热搜编排结果（挂载层序列化为 `{available, not_implemented, terms, reason}`）。
#[derive(Clone, Debug)]
pub enum TrendsOutcome {
    /// 真实榜单。
    Ready {
        terms: Vec<TrendTerm>,
        window_ms: i64,
    },
    /// 无真实源或源报错：明确 not_implemented + 原因，不返回空数组冒充榜单。
    Unavailable { reason: String },
}

/// 统一入口：`source=None` 或 `available=false` 或取数报错都归为 Unavailable。
pub fn trends_or_unavailable(
    source: Option<&dyn TrendsSource>,
    since_ms: i64,
    limit: usize,
) -> TrendsOutcome {
    let Some(source) = source else {
        return TrendsOutcome::Unavailable {
            reason: "not_implemented: 未配置热搜源（无真实热度聚合，不伪造榜单）".to_string(),
        };
    };
    if !source.available() {
        return TrendsOutcome::Unavailable {
            reason: "not_implemented: 热搜源显式不可用（未接入真实热度聚合）".to_string(),
        };
    }
    match source.top_terms(since_ms, limit) {
        Ok(terms) => TrendsOutcome::Ready {
            terms,
            window_ms: since_ms,
        },
        Err(err) => TrendsOutcome::Unavailable {
            reason: format!("not_implemented: {err:#}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeSource {
        available: bool,
        terms: Vec<TrendTerm>,
    }
    impl TrendsSource for FakeSource {
        fn top_terms(&self, _since: i64, _limit: usize) -> anyhow::Result<Vec<TrendTerm>> {
            Ok(self.terms.clone())
        }
        fn available(&self) -> bool {
            self.available
        }
    }

    #[test]
    fn no_source_is_unavailable_not_fake() {
        assert!(matches!(
            trends_or_unavailable(None, 1, 10),
            TrendsOutcome::Unavailable { .. }
        ));
        let off = UnavailableTrends;
        assert!(matches!(
            trends_or_unavailable(Some(&off), 1, 10),
            TrendsOutcome::Unavailable { .. }
        ));
    }

    #[test]
    fn ready_source_passes_terms() {
        let src = FakeSource {
            available: true,
            terms: vec![TrendTerm {
                term: "x".into(),
                score: 1,
                doc_count: 1,
                distinct_authors: 1,
            }],
        };
        match trends_or_unavailable(Some(&src), 100, 10) {
            TrendsOutcome::Ready { terms, .. } => assert_eq!(terms.len(), 1),
            other => panic!("expected ready, got {other:?}"),
        }
    }
}
