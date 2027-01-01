//! 统一搜索编排层（issue #135 的"能被 G02/G05 复用"落点）。
//!
//! 一个 [`SearchService`]，多个 [`Provider`]：G02 把"消息"接进来，G05 把
//! 朋友圈/文章/视频号/状态接进来。编排层只认识三件事——候选、授权、投影，
//! 因此新增一个内容域**不需要**改分页/摘要/错误处理代码。
//!
//! 三条不变式（这是这个文件存在的全部理由）：
//!
//! 1. **先授权、后取正文。** [`Provider::candidates`] 只准返回 id + 排序键；
//!    正文只能在 [`Provider::authorize`] 返回 `true` 之后由
//!    [`Provider::project`] 取。索引里的死行/撤权行不会以任何形式出现。
//! 2. **分页不许漏。** 每个 provider 独立翻页，游标推进看**候选行**，
//!    不是看授权通过的行。老实现按 `limit + 1` 取一批候选、过滤掉不可见的
//!    就宣布 `has_more = false`，于是"最新两条好友可见 + 其后一条公开"这种
//!    数据形态会让后面的公开内容永远检索不到。这里按 k 路归并取满为止。
//! 3. **全局游标稳定。** 排序键 `(created_at DESC, doc_id DESC)` 与服务端
//!    时钟同源，翻页期间新内容不会把旧内容顶出结果集。
//! 4. **时间窗闸两道，provider 那道不算数。** [`TimeRange`] 是半开区间
//!    `[start, end)`；它既进 [`Provider::candidates`] 的入参（让存储层能走
//!    索引），也在归并层按 `created_at` **逐行再量一次**。第二道是必须的：
//!    OpenIM 的检索管道对同一个窗口就是先 `$match` 文档级粗筛、再 `$filter`
//!    数组元素逐条精筛——文档级命中只保证"至少一条在窗内"，不保证"全在窗内"。
//!    我们这里同构：一条候选批里混进窗外的行是可能的（provider 用天粒度、
//!    用 `>=` 忘了 `<`、或索引里存了时钟超前的未来行），归并层不收。
//!
//! 排序键相同的跨域碰撞（两个域同一毫秒且 id 完全相同）在本项目里概率为零
//! （id 由服务端 `random_hex(8)` 生成）。游标仍带 `kind` 段（`kind:at:id`）：
//! 翻页时校验 kind 属于本次选中的 scope 集合，跨 kind 复用游标直接拒绝，
//! 防止拿 A 域页游标去翻 B 域选择集造成越权/错位。

use std::collections::VecDeque;
use std::sync::Arc;

use crate::query::{
    encode_typed_cursor, parse_typed_cursor, NormalizedQuery, QueryError, TimeRange,
};

/// 一条候选：只有 id 和排序键。**不得**携带正文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub doc_id: String,
    pub created_at: i64,
}

/// 一条对外结果。`snippet` 必须是 provider 截好的有界窗口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub doc_id: String,
    pub kind: String,
    pub title: String,
    pub snippet: String,
    pub created_at: i64,
}

/// provider 侧的错误：调用方（平台层）负责翻译成 API 错误，
/// 编排层不猜 HTTP 语义。
pub type ProviderResult<T> = anyhow::Result<T>;

/// 一个可检索的域。
#[async_trait::async_trait]
pub trait Provider: Send + Sync {
    /// 稳定小写名，同时是 `scope` 参数取值。
    fn kind(&self) -> &str;

    /// 取 `(before_at, before_id)` **之前**的候选，最多 `limit` 条，
    /// 按排序键从新到旧。不判权限——那是 [`Self::authorize`] 的事。
    ///
    /// `range` = `None` 表示**不加时间约束**（不是"随便什么时间都行"的放宽：
    /// 可见性仍由 [`Self::authorize`] 裁决）。给了就必须按半开区间
    /// `[start_ms, end_ms)` 处理，并且**尽量下推到存储层**；下推不干净也没关系，
    /// 归并层会逐行再量一次（见文件头不变式 4）。
    fn candidates(
        &self,
        q: &NormalizedQuery,
        range: Option<&TimeRange>,
        before_at: i64,
        before_id: &str,
        limit: usize,
    ) -> ProviderResult<Vec<Candidate>>;

    /// 权威表裁决：这条对 `viewer` 可见吗？
    async fn authorize(&self, viewer: &str, doc_id: &str) -> ProviderResult<bool>;

    /// 取正文 + 出摘要。`None` = 索引里剩个死行，直接丢弃。
    /// 实现必须自己再挡一次未授权访问（纵深防御），不能假定
    /// 调用方一定先问过 [`Self::authorize`]。
    fn project(&self, doc_id: &str, q: &NormalizedQuery) -> ProviderResult<Option<Item>>;
}

#[derive(Debug)]
pub enum SearchError {
    Query(QueryError),
    UnknownScope(String),
    Internal(anyhow::Error),
}

impl std::fmt::Display for SearchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SearchError::Query(err) => f.write_str(err.as_str()),
            SearchError::UnknownScope(kind) => write!(f, "unknown search scope: {kind}"),
            SearchError::Internal(err) => write!(f, "search failed: {err:#}"),
        }
    }
}

impl std::error::Error for SearchError {}

impl From<QueryError> for SearchError {
    fn from(err: QueryError) -> Self {
        SearchError::Query(err)
    }
}

impl From<anyhow::Error> for SearchError {
    fn from(err: anyhow::Error) -> Self {
        SearchError::Internal(err)
    }
}

/// 一页结果。`next_cursor` 为空串表示没有后续（与平台既有契约一致）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub items: Vec<Item>,
    pub next_cursor: String,
    pub has_more: bool,
}

/// 一个域在归并中的状态：自己的游标 + 已授权缓冲。
struct Lane {
    provider: Arc<dyn Provider>,
    at: i64,
    id: String,
    buf: VecDeque<Item>,
    /// 该域索引已翻到底（最后一批不足一页）。
    done: bool,
    /// 本次检索的时间窗；`None` = 不加约束。见 [`Self::fill`] 的第二道闸。
    range: Option<TimeRange>,
}

/// 多域检索编排器：注册一批 [`Provider`]，对外只暴露一个 [`Self::search`]。
pub struct SearchService {
    providers: Vec<Arc<dyn Provider>>,
}

/// 单页候选批量下限：至少取这么多，免得每翻一步都打一次库。
const MIN_BATCH: usize = 32;
/// 单页结果上限（与平台侧 `MAX_SEARCH_PAGE` 同量级，编排层再兜一道）。
const MAX_LIMIT: usize = 100;
/// 一次合并里跨 lane 拉取（fill）总次数上限：防止异常 provider 游标不前进
/// 导致 merge_lanes 无界循环/无限鉴权。超限显式报错（fail-closed），不静默截断。
const MAX_MERGE_FILLS: usize = 256;

/// [`SearchService::search_in`] 的全部入参：查看者、查询串、作用域、游标、
/// 页大小与可选时间窗。
#[derive(Debug, Clone, Copy)]
pub struct SearchInInput<'a> {
    pub viewer: &'a str,
    pub input: &'a str,
    pub scopes: &'a [String],
    pub cursor: Option<&'a str>,
    pub limit: usize,
    pub range: Option<&'a TimeRange>,
}

impl SearchService {
    pub fn new(providers: Vec<Arc<dyn Provider>>) -> Self {
        Self { providers }
    }

    /// 已注册的 scope 名（给自省/文档用）。
    pub fn scopes(&self) -> Vec<String> {
        self.providers
            .iter()
            .map(|p| p.kind().to_string())
            .collect()
    }

    /// 注册 wxlike-content 真实内容 Provider（`moment`/`article`/`video`/`status`
    /// 四个 scope）。
    ///
    /// 可见性授权在 Provider 的 `authorize` 内逐条走内容域读时裁决（先授权后投影），
    /// 无权内容不会进入结果；内容库为空时候选为空、自然回空页，不编造内容。
    /// 重复调用会重复注册（同名多 Provider 时编排层全部保留，见 `Self::select`），
    /// 挂载层应只装配一次。
    pub fn register_content(&mut self, content: Arc<wxlike_content::Content>) {
        for kind in ["moment", "article", "video", "status"] {
            self.providers
                .push(crate::content_provider::content_provider_for(
                    Arc::clone(&content),
                    kind,
                ));
        }
    }

    /// 某 scope 是否已注册（server 可据此在搜索响应里给明确 `available` 标志；
    /// 未注册时该 scope 走 fail-closed 空页/UnknownScope，不返回编造结果）。
    pub fn has_scope(&self, kind: &str) -> bool {
        self.providers.iter().any(|p| p.kind() == kind)
    }

    /// 内容域四个 scope（moment/article/video/status）是否全部注册。
    pub fn content_available(&self) -> bool {
        ["moment", "article", "video", "status"]
            .iter()
            .all(|k| self.has_scope(k))
    }

    /// `scopes` 为空 = 全部已注册域；不认识的 scope 直接报错，
    /// **不静默退化成全量**（那会把"只能搜公开内容"的调用变成越权探测面）。
    ///
    /// 不带时间窗的入口，等价于 [`Self::search_in`] 传 [`None`]。
    pub async fn search(
        &self,
        viewer: &str,
        input: &str,
        scopes: &[String],
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page, SearchError> {
        self.search_in(&SearchInInput {
            viewer,
            input,
            scopes,
            cursor,
            limit,
            range: None,
        })
        .await
    }

    /// 带时间窗的一页。`range` 是半开区间 `[start, end)`，`None` = 不加约束。
    ///
    /// 窗口只做**收窄**：它不会因为"传了个窗"就让原本不可见的行变可见，
    /// 也不会因为窗口解析失败而回退到无界（[`TimeRange::from_date`] 直接
    /// `Err`，这个 `Err` 会顺着 [`SearchError::Query`] 变成 4xx）。
    pub async fn search_in(&self, input: &SearchInInput<'_>) -> Result<Page, SearchError> {
        let SearchInInput {
            viewer,
            input,
            scopes,
            cursor,
            limit,
            range,
        } = *input;
        let q = NormalizedQuery::parse(input)?;
        let selected = self.select(scopes)?;
        if selected.is_empty() {
            return Ok(Page {
                items: Vec::new(),
                next_cursor: String::new(),
                has_more: false,
            });
        }
        let limit = limit.clamp(1, MAX_LIMIT);
        let batch = (limit + 1).max(MIN_BATCH);
        // 游标带 kind：必须落在本次选中的 scope 集合内，跨 kind 复用直接拒绝。
        let allowed_kinds: Vec<String> = selected.iter().map(|p| p.kind().to_string()).collect();
        let (_, before_at, before_id) = parse_typed_cursor(cursor, &allowed_kinds)?;
        let range = range.copied();

        let mut lanes: Vec<Lane> = selected
            .into_iter()
            .map(|provider| Lane {
                provider,
                at: before_at,
                id: before_id.clone(),
                buf: VecDeque::new(),
                done: false,
                range,
            })
            .collect();

        let (items, has_more) = merge_lanes(&mut lanes, &q, viewer, batch, limit).await?;
        let next_cursor = items
            .last()
            .map(|last| encode_typed_cursor(&last.kind, last.created_at, &last.doc_id))
            .unwrap_or_default();
        Ok(Page {
            items,
            next_cursor,
            has_more,
        })
    }

    fn select(&self, scopes: &[String]) -> Result<Vec<Arc<dyn Provider>>, SearchError> {
        if scopes.is_empty() {
            return Ok(self.providers.clone());
        }
        let mut out: Vec<Arc<dyn Provider>> = Vec::with_capacity(scopes.len());
        for want in scopes {
            let trimmed = want.trim().to_lowercase();
            if trimmed.is_empty() {
                continue;
            }
            // 同名多注册（配置错误）时**全部保留**：只取第一个会让后面的
            // provider 被静默屏蔽，那正好是一个"看不到某类内容"的越权遮挡。
            let matched: Vec<Arc<dyn Provider>> = self
                .providers
                .iter()
                .filter(|p| p.kind() == trimmed.as_str())
                .cloned()
                .collect();
            if matched.is_empty() {
                return Err(SearchError::UnknownScope(trimmed.clone()));
            }
            for provider in matched {
                if !out.iter().any(|held| Arc::ptr_eq(held, &provider)) {
                    out.push(provider);
                }
            }
        }
        Ok(out)
    }
}

/// 多域归并消费：反复"补缓冲 → 取队头冠军"，直到取满 `limit` 或所有域见底。
/// 单独成函数是为了让 [`SearchService::search`] 只负责编排，扫描/翻页细节都在这。
async fn merge_lanes(
    lanes: &mut [Lane],
    q: &NormalizedQuery,
    viewer: &str,
    batch: usize,
    limit: usize,
) -> Result<(Vec<Item>, bool), SearchError> {
    let mut items: Vec<Item> = Vec::with_capacity(limit.min(16));
    let mut has_more = false;
    let mut fills = 0usize;
    loop {
        if items.len() == limit {
            // 取满即停：还有缓冲或未翻完的域 => 有下一页
            has_more = lanes.iter().any(|lane| !lane.buf.is_empty() || !lane.done);
            break;
        }
        for lane in lanes.iter_mut() {
            while lane.buf.is_empty() && !lane.done {
                fills += 1;
                if fills > MAX_MERGE_FILLS {
                    return Err(SearchError::Internal(anyhow::anyhow!(
                        "merge_lanes exceeded fill budget {MAX_MERGE_FILLS}; \
                         provider cursor may be stuck or authorization loop unbounded"
                    )));
                }
                lane.fill(q, viewer, batch).await?;
            }
        }
        let Some(winner) = head_winner(lanes) else {
            break;
        };
        let Some(head) = lanes[winner].buf.pop_front() else {
            break;
        };
        items.push(head);
    }
    Ok((items, has_more))
}

/// 归并冠军：队头排序键最大的 lane 下标。
fn head_winner(lanes: &[Lane]) -> Option<usize> {
    let mut best: Option<usize> = None;
    for (idx, lane) in lanes.iter().enumerate() {
        let Some(head) = lane.buf.front() else {
            continue;
        };
        let better = match best.and_then(|b| lanes[b].buf.front()) {
            None => true,
            Some(cur) => {
                (head.created_at, head.doc_id.as_str()) > (cur.created_at, cur.doc_id.as_str())
            }
        };
        if better {
            best = Some(idx);
        }
    }
    best
}

impl Lane {
    async fn fill(
        &mut self,
        q: &NormalizedQuery,
        viewer: &str,
        batch: usize,
    ) -> Result<(), SearchError> {
        let page = self
            .provider
            .candidates(q, self.range.as_ref(), self.at, &self.id, batch)?;
        if let Some(last) = page.last() {
            // 游标跟着**候选**走，不是跟着可见行走：否则一整批不可见的候选
            // 会被反复重取（死循环），或被当成"到底了"（漏数据）。
            self.at = last.created_at;
            self.id = last.doc_id.clone();
        }
        if page.len() < batch {
            self.done = true;
        }
        for candidate in page {
            // 第二道闸：窗外的行直接丢，连授权都不问。被丢掉的行仍然推进了
            // 上面的游标，所以翻页不会原地打转（这正是 OpenIM 在 mgo 侧对数组
            // 元素再 filter 一次所要防的那类"粗筛过宽"）。
            if !self.range.is_none_or(|r| r.contains(candidate.created_at)) {
                continue;
            }
            if !self.provider.authorize(viewer, &candidate.doc_id).await? {
                continue;
            }
            if let Some(item) = self.provider.project(&candidate.doc_id, q)? {
                self.buf.push_back(item);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::DAY_MS;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    /// 编排层的单元测试：这里的 provider 是脚本化的**排序夹具**，只用来钉死
    /// 归并/游标算法，不冒充任何业务实现。真实域 provider 的验收在
    /// `crates/platform/tests/g05_content.rs` 走 SQLite + HTTP。
    struct Fake {
        kind: &'static str,
        /// `(created_at, doc_id, visible)`
        rows: Vec<(i64, String, bool)>,
        fetches: AtomicUsize,
    }

    impl Fake {
        fn new(kind: &'static str, rows: &[(i64, &str, bool)]) -> Self {
            Self {
                kind,
                rows: rows
                    .iter()
                    .map(|(at, id, v)| (*at, (*id).to_string(), *v))
                    .collect(),
                fetches: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl Provider for Fake {
        fn kind(&self) -> &str {
            self.kind
        }
        fn candidates(
            &self,
            q: &NormalizedQuery,
            range: Option<&TimeRange>,
            before_at: i64,
            before_id: &str,
            limit: usize,
        ) -> ProviderResult<Vec<Candidate>> {
            self.fetches.fetch_add(1, AtomicOrdering::SeqCst);
            let needle = q.text().to_string();
            let mut matched: Vec<&(i64, String, bool)> = self
                .rows
                .iter()
                .filter(|(_, id, _)| id.contains(&needle))
                .filter(|(at, id, _)| {
                    *at < before_at || (*at == before_at && id.as_str() < before_id)
                })
                // 下推到"存储层"的那道闸：故意做成**粗筛**——按天对齐，
                // 用来验证归并层会补第二道（见 cross_check 用例）。
                .filter(|(at, _, _)| {
                    range.is_none_or(|r| {
                        let day_floor = at.div_euclid(DAY_MS) * DAY_MS;
                        day_floor < r.end_ms() && day_floor + DAY_MS > r.start_ms()
                    })
                })
                .collect();
            matched.sort_by(|a, b| (b.0, b.1.as_str()).cmp(&(a.0, a.1.as_str())));
            Ok(matched
                .into_iter()
                .take(limit)
                .map(|(at, id, _)| Candidate {
                    doc_id: id.clone(),
                    created_at: *at,
                })
                .collect())
        }
        async fn authorize(&self, _viewer: &str, doc_id: &str) -> ProviderResult<bool> {
            Ok(self
                .rows
                .iter()
                .find(|(_, id, _)| id == doc_id)
                .is_some_and(|(_, _, visible)| *visible))
        }
        fn project(&self, doc_id: &str, q: &NormalizedQuery) -> ProviderResult<Option<Item>> {
            let Some((at, _, visible)) = self.rows.iter().find(|(_, id, _)| id == doc_id) else {
                return Ok(None);
            };
            if !visible {
                // provider 自己也挡一次：不能只靠调用方守规矩
                return Err(anyhow::anyhow!("projection without authorization"));
            }
            Ok(Some(Item {
                doc_id: doc_id.to_string(),
                kind: self.kind.to_string(),
                title: format!("{} title", self.kind),
                snippet: q.snippet(&format!("body of {doc_id}"), 40),
                created_at: *at,
            }))
        }
    }

    /// 时刻意排布：最新的两条朋友圈**不可见**，其后才是公开内容。
    fn service() -> SearchService {
        SearchService::new(vec![
            Arc::new(Fake::new(
                "moment",
                &[
                    (50, "m0001", false),
                    (40, "m0002", false),
                    (30, "m0030", true),
                    (20, "m0020", false),
                    (10, "m0010", true),
                ],
            )),
            Arc::new(Fake::new(
                "article",
                &[(45, "a0045", true), (15, "a0015", false)],
            )),
        ])
    }

    fn ids(page: &Page) -> Vec<String> {
        page.items.iter().map(|i| i.doc_id.clone()).collect()
    }

    #[tokio::test]
    async fn invisible_candidates_do_not_truncate_the_page() {
        // 回归用例：老实现 kind=moment、limit=2 只取 3 条候选（50/40/30），
        // 过滤掉两条不可见后回 1 条并宣布 has_more=false —— m0010 永远搜不到。
        let svc = service();
        let page = svc
            .search("u", "m0", &["moment".to_string()], None, 2)
            .await
            .unwrap();
        assert_eq!(ids(&page), ["m0030", "m0010"], "不可见候选不占结果位");
        assert!(!page.has_more);
    }

    #[tokio::test]
    async fn cross_scope_merge_is_global_order() {
        let page = service().search("u", "00", &[], None, 10).await.unwrap();
        assert_eq!(ids(&page), ["a0045", "m0030", "m0010"]);
        // 游标必须带 kind 段，且 kind 是最后一条结果所属域
        assert_eq!(page.next_cursor, "moment:10:m0010");
    }

    #[tokio::test]
    async fn cursor_kind_mismatch_is_rejected() {
        let svc = service();
        // moment 单域取一页，游标带 moment kind
        let page = svc
            .search("u", "m0", &["moment".to_string()], None, 10)
            .await
            .unwrap();
        assert!(page.next_cursor.starts_with("moment:"));
        // 拿 moment 游标去翻 article-only 选择集 → 跨 kind 复用被拒
        let err = svc
            .search(
                "u",
                "a0",
                &["article".to_string()],
                Some(&page.next_cursor),
                10,
            )
            .await;
        assert!(
            matches!(err, Err(SearchError::Query(QueryError::MalformedCursor))),
            "{err:?}"
        );
        // 手工构造的跨 kind 游标同样被拒
        let err = svc
            .search(
                "u",
                "00",
                &["moment".to_string()],
                Some("article:10:a0045"),
                10,
            )
            .await;
        assert!(
            matches!(err, Err(SearchError::Query(QueryError::MalformedCursor))),
            "{err:?}"
        );
        // 旧两段式游标（缺 kind）fail-closed，不做猜测兼容
        let err = svc.search("u", "00", &[], Some("10:m0010"), 10).await;
        assert!(
            matches!(err, Err(SearchError::Query(QueryError::MalformedCursor))),
            "{err:?}"
        );
        // 同 kind 游标在同选择集内可正常翻页（对照：不误伤）
        let ok = svc
            .search(
                "u",
                "m0",
                &["moment".to_string()],
                Some("moment:30:m0030"),
                10,
            )
            .await;
        assert!(ok.is_ok(), "{:?}", ok.err());
    }

    /// 游标不前进、候选全部不可见的异常 provider：merge_lanes 必须被预算截断报错。
    struct StuckFake {
        kind: &'static str,
        calls: AtomicUsize,
    }

    #[async_trait::async_trait]
    impl Provider for StuckFake {
        fn kind(&self) -> &str {
            self.kind
        }
        fn candidates(
            &self,
            _q: &NormalizedQuery,
            _range: Option<&TimeRange>,
            _before_at: i64,
            _before_id: &str,
            limit: usize,
        ) -> ProviderResult<Vec<Candidate>> {
            self.calls.fetch_add(1, AtomicOrdering::SeqCst);
            // 永远返回满批、同一排序键，游标不前进
            Ok((0..limit)
                .map(|_| Candidate {
                    doc_id: "stuck".to_string(),
                    created_at: 100,
                })
                .collect())
        }
        async fn authorize(&self, _viewer: &str, _doc_id: &str) -> ProviderResult<bool> {
            Ok(false)
        }
        fn project(&self, _doc_id: &str, _q: &NormalizedQuery) -> ProviderResult<Option<Item>> {
            Ok(None)
        }
    }

    #[tokio::test]
    async fn merge_lanes_stuck_provider_is_bounded() {
        let stuck = Arc::new(StuckFake {
            kind: "moment",
            calls: AtomicUsize::new(0),
        });
        let svc = SearchService::new(vec![stuck.clone() as Arc<dyn Provider>]);
        let err = svc.search("u", "m", &[], None, 10).await.unwrap_err();
        assert!(matches!(err, SearchError::Internal(_)), "{err:?}");
        assert!(
            stuck.calls.load(AtomicOrdering::SeqCst) <= MAX_MERGE_FILLS + 1,
            "fill 次数必须有界"
        );
    }

    #[tokio::test]
    async fn paging_covers_every_visible_row_exactly_once() {
        let svc = service();
        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..12 {
            let page = svc
                .search("u", "00", &[], cursor.as_deref(), 1)
                .await
                .unwrap();
            if page.items.is_empty() {
                break;
            }
            seen.push(page.items[0].doc_id.clone());
            if !page.has_more {
                break;
            }
            cursor = Some(page.next_cursor.clone());
        }
        assert_eq!(seen, ["a0045", "m0030", "m0010"]);
    }

    #[tokio::test]
    async fn cursor_page_two_continues_where_page_one_stopped() {
        let svc = service();
        let first = svc.search("u", "00", &[], None, 2).await.unwrap();
        assert_eq!(ids(&first), ["a0045", "m0030"]);
        assert!(first.has_more);
        let second = svc
            .search("u", "00", &[], Some(&first.next_cursor), 2)
            .await
            .unwrap();
        assert_eq!(ids(&second), ["m0010"]);
        assert!(!second.has_more);
    }

    #[tokio::test]
    async fn empty_authorization_returns_empty_not_an_error() {
        let svc = SearchService::new(vec![Arc::new(Fake::new("moment", &[(1, "m1", false)]))]);
        let page = svc.search("u", "m1", &[], None, 10).await.unwrap();
        assert!(page.items.is_empty());
        assert!(!page.has_more);
        assert_eq!(page.next_cursor, "");
    }

    #[tokio::test]
    async fn unknown_scope_is_refused_instead_of_widening() {
        let err = service()
            .search("u", "a0", &["wallet".to_string()], None, 10)
            .await;
        assert!(
            matches!(&err, Err(SearchError::UnknownScope(kind)) if kind == "wallet"),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn query_validation_is_the_same_gate_for_every_domain() {
        assert!(matches!(
            service().search("u", "   ", &[], None, 10).await,
            Err(SearchError::Query(QueryError::Empty))
        ));
    }

    #[tokio::test]
    async fn repeated_paging_does_not_rescan_the_whole_index() {
        // 归并应当只按域打有限几次候选；游标推进后不再回头
        let arc = Arc::new(Fake::new(
            "moment",
            &[
                (9, "m9", false),
                (8, "m8", false),
                (7, "m7", true),
                (6, "m6", true),
            ],
        ));
        let svc = SearchService::new(vec![Arc::clone(&arc) as Arc<dyn Provider>]);
        let page = svc.search("u", "m", &[], None, 1).await.unwrap();
        assert_eq!(ids(&page), ["m7"]);
        assert_eq!(
            arc.fetches.load(AtomicOrdering::SeqCst),
            1,
            "一批候选就够填满 limit=1，不该重复扫"
        );
    }

    /// 固定一个"天对齐"的时刻，让粗筛与精筛必然分叉。
    const DAY0: i64 = 20_000 * DAY_MS;

    fn day_service() -> SearchService {
        SearchService::new(vec![Arc::new(Fake::new(
            "moment",
            &[
                (DAY0 + 10, "m0010", true),
                (DAY0 + 90, "m0090", true),
                // 同一天的晚些时刻：天粒度粗筛**放它过**，只有逐行量才拦得住
                (DAY0 + 500, "m0500", true),
            ],
        ))])
    }

    #[tokio::test]
    async fn coarse_provider_window_is_narrowed_by_the_merge_layer() {
        // 借自 OpenIM：文档级 $match 只保证"至少一条在窗内"，数组元素还要
        // 再 $filter 一次。这里 provider 故意按天粗筛，归并层必须补上精确闸。
        let window = TimeRange::between(DAY0, DAY0 + 100).unwrap();
        let page = day_service()
            .search_in(&SearchInInput {
                viewer: "u",
                input: "m0",
                scopes: &[],
                cursor: None,
                limit: 10,
                range: Some(&window),
            })
            .await
            .unwrap();
        assert_eq!(
            ids(&page),
            ["m0090", "m0010"],
            "m0500 在同一天的粗筛窗口里，但不在 [start,end) 里"
        );
        assert!(!page.has_more);
    }

    #[tokio::test]
    async fn absent_range_is_no_constraint_not_a_widening() {
        // 同一份数据、同一套授权位，不传窗口 = 不加时间约束，三条都出。
        // 这条用例是为"缺省即放宽"证伪：放宽与否只由 authorize 决定，
        // 时间窗从来不是第二把开门的钥匙。
        let page = day_service()
            .search("u", "m0", &[], None, 10)
            .await
            .unwrap();
        assert_eq!(ids(&page), ["m0500", "m0090", "m0010"]);
    }

    #[tokio::test]
    async fn window_fully_outside_yields_empty_not_everything() {
        let arc = Arc::new(Fake::new("moment", &[(9, "m9", true), (8, "m8", true)]));
        let svc = SearchService::new(vec![Arc::clone(&arc) as Arc<dyn Provider>]);
        let far = TimeRange::between(100_000_000, 200_000_000).unwrap();
        let page = svc
            .search_in(&SearchInInput {
                viewer: "u",
                input: "m",
                scopes: &[],
                cursor: None,
                limit: 10,
                range: Some(&far),
            })
            .await
            .unwrap();
        assert!(page.items.is_empty(), "窗外就是窗外，不能退化成全量");
        assert!(!page.has_more);
        assert_eq!(page.next_cursor, "");
        // 窗外的行仍然走完了候选（一次），这是"游标跟候选走"的推论
        assert_eq!(arc.fetches.load(AtomicOrdering::SeqCst), 1);
    }

    #[tokio::test]
    async fn window_survives_paging() {
        // 翻页时窗口是每次 fill 都量的，不是只在首页量：否则第二页会把
        // 窗外行放进来。
        let window = TimeRange::between(DAY0, DAY0 + 100).unwrap();
        let svc = day_service();
        let first = svc
            .search_in(&SearchInInput {
                viewer: "u",
                input: "m0",
                scopes: &[],
                cursor: None,
                limit: 1,
                range: Some(&window),
            })
            .await
            .unwrap();
        assert_eq!(ids(&first), ["m0090"]);
        assert!(first.has_more);
        let second = svc
            .search_in(&SearchInInput {
                viewer: "u",
                input: "m0",
                scopes: &[],
                cursor: Some(&first.next_cursor),
                limit: 1,
                range: Some(&window),
            })
            .await
            .unwrap();
        assert_eq!(ids(&second), ["m0010"]);
        assert!(!second.has_more, "窗外那条不该被当成还有下一页");
    }

    #[tokio::test]
    async fn one_day_window_is_half_open_across_the_boundary() {
        // OpenIM 的 sendTime 一天 = [dayStart, dayStart+1d)。
        // 借它的日期串构造，右端那一毫秒必须落在窗外。
        let date = "1970-01-01";
        let day = TimeRange::from_date(date).unwrap();
        assert_eq!(day, TimeRange::between(0, DAY_MS).unwrap());
        let svc = SearchService::new(vec![Arc::new(Fake::new(
            "moment",
            &[(DAY_MS, "mnext", true), (DAY_MS - 1, "mprev", true)],
        ))]);
        let page = svc
            .search_in(&SearchInInput {
                viewer: "u",
                input: "m",
                scopes: &[],
                cursor: None,
                limit: 10,
                range: Some(&day),
            })
            .await
            .unwrap();
        assert_eq!(ids(&page), ["mprev"], "次日 00:00 属于下一天");
    }
}
