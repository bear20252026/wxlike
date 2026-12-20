//! `wxlike-search` — 检索层（ADR-22，borrow-first：嵌入式全文检索用
//! **Tantivy**，自 2026-10-17 起替换 P1 的子串过渡实现）。
//!
//! 这个 crate 是 G02（消息检索）与 G05（公开内容检索）**共用**的地基，
//! 分三层：
//!
//! * [`query`] —— 查询侧内核：输入校验/小写化、切词、LIKE 转义、有界摘要、
//!   半开时间窗 [`query::TimeRange`]。两个域都从这里过，改一处两边同时生效。
//! * [`unified`] —— 编排层：多域归并、稳定游标、**先授权后投影**的
//!   [`unified::Provider`] 契约、**时间窗双闸**（provider 粗筛 + 归并逐行精筛）。
//!   G05 的内容 provider 与 G02 的消息 provider 在这里汇成同一个 `/api/search` 语义。
//! * [`trends`] —— 热搜聚合纯函数（时间窗 + 单作者贡献上限 + 去重作者计分），
//!   分页遵守**先排名后切片**：统计基数按整窗算，翻页不改变总量。
//!
//! [`SearchIndex`] 是信箱的**投影索引，不是真相**：索引只存
//! `(conv_id, seq, sender)` 与**只索引不存储**的 text ngram 词项，外加
//! `doc_key={conv_id}:{seq}` 删除键；可见性裁决永远在权威存储
//! （命中结果回 Store 验证撤回状态与授权会话集，`authorize` 由调用方执行）。
//! 撤回/删除必须经 [`SearchIndex::delete_message`]/[`SearchIndex::delete_conversation`]
//! （或 [`IndexerHandle::submit_delete_message`] 等墓碑任务）从索引移除，
//! 原文不留在 Tantivy 磁盘。索引可随时弃可重建（[`IndexerHandle`] 重放）——**写入与查询分离**：
//! [`SearchIndex::open_writer`] 独占 writer（tantivy 目录锁全局唯一），
//! [`SearchIndex::open_query`] 是无 writer 的只读副本，检索前 Manual reload。
//!
//! 分词：ngram(1..=10) 单字段——CJK 无词边界，ngram 让"慢速"命中"慢速模式"，
//! 同时让英文 "pineapple" 命中 "pineapples"（≤10 字符内前缀/子串皆可）。
//! 查询侧的切词就是 [`query::tokenize`]，把用户输入切成字母数字/CJK token
//! 后 AND 起来，Tantivy 查询语法（AND/OR/field:）不会泄漏给终端用户。

pub mod content_provider;
pub mod query;
pub mod trends;
pub mod trends_source;
pub mod unified;

use std::fmt;
use std::path::Path;

use anyhow::Context as _;
use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, Occur, Query, TermQuery};
use tantivy::schema::{IndexRecordOption, Schema, Value as _, STORED, STRING, TEXT};
use tantivy::{doc, Index, IndexReader, IndexWriter, ReloadPolicy, Term};

pub use content_provider::{
    content_provider_for, ContentAuthorizer, ContentProjector, ContentProvider,
    ContentSearchBackend, ContentSource, PortProvider,
};
pub use query::{NormalizedQuery, QueryError, TimeRange, DAY_MS, MAX_RANGE_SPAN_MS};
pub use trends::{
    rank_trends, rank_trends_paged, utc_date_key, TrendDoc, TrendOptions, TrendRanking, TrendStats,
    TrendTerm,
};
pub use trends_source::{trends_or_unavailable, TrendsOutcome, TrendsSource, UnavailableTrends};
pub use unified::{Candidate, Item, Page, Provider, ProviderResult, SearchError, SearchService};

/// 命中：调用方拿它回权威存储取正文并做撤回/授权裁决。
#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub conv_id: String,
    pub seq: i64,
    pub sender: String,
    pub score: f32,
}

pub struct SearchIndex {
    reader: IndexReader,
    /// `None` = 只读副本（查询端）。同一目录的全局只允许一个 writer
    /// （tantivy 目录锁），所以写端在后台索引线程手里。
    writer: Option<IndexWriter>,
    f_conv: tantivy::schema::Field,
    f_seq: tantivy::schema::Field,
    f_sender: tantivy::schema::Field,
    f_text: tantivy::schema::Field,
    f_doc_key: tantivy::schema::Field,
}

/// ngram 分词器名（1..=10）。
const NGRAM: &str = "ngram10";

/// 单次检索允许的授权会话 id 上限：防止超大 filter 构造巨型查询放大扫描。
const MAX_CONV_FILTER: usize = 256;

/// 打开目录索引；不存在时按本 crate 的 schema 新建（索引可弃可重建）。
fn open_dir_index(dir: &Path) -> anyhow::Result<Index> {
    std::fs::create_dir_all(dir)?;
    if dir.join("meta.json").exists() {
        Index::open_in_dir(dir).context("open tantivy index")
    } else {
        let (schema, ..) = build_schema();
        Index::create_in_dir(dir, schema).context("create tantivy index")
    }
}

fn build_schema() -> (
    Schema,
    tantivy::schema::Field,
    tantivy::schema::Field,
    tantivy::schema::Field,
    tantivy::schema::Field,
    tantivy::schema::Field,
) {
    let mut builder = Schema::builder();
    let f_conv = builder.add_text_field("conv_id", STRING | STORED);
    let f_seq = builder.add_i64_field("seq", STORED);
    let f_sender = builder.add_text_field("sender", STRING | STORED);
    // ngram 只索引、**不存储原文**：撤回/删除后正文不得留在 Tantivy 磁盘。
    // 检索命中只回 conv_id/seq/sender，正文由调用方回权威存储取；
    // 权威存储取不到原文时 fail-closed（不返回明文、不静默替换成别的内容）。
    let f_text = builder.add_text_field(
        "text",
        TEXT.set_indexing_options(
            tantivy::schema::TextFieldIndexing::default().set_tokenizer(NGRAM),
        ),
    );
    // 文档级删除键 `{conv_id}:{seq}`（raw 索引、不存储），供撤回/删除墓碑精确删除。
    let f_doc_key = builder.add_text_field("doc_key", STRING);
    (builder.build(), f_conv, f_seq, f_sender, f_text, f_doc_key)
}

impl SearchIndex {
    /// 内存索引（测试/演示）：读写一体。
    pub fn in_memory() -> anyhow::Result<Self> {
        let (schema, ..) = build_schema();
        Self::assemble(Index::create_from_tempdir(schema)?, true)
    }

    /// 查询端：只读副本（无 writer，绕开目录写锁）。检索前 Manual reload，
    /// 后台索引线程一旦提交即可见。
    pub fn open_query(dir: &Path) -> anyhow::Result<Self> {
        let index = open_dir_index(dir)?;
        Self::assemble(index, false)
    }

    /// 写端：后台索引线程独占（同一目录只能有一个实例持有 writer）。
    pub fn open_writer(dir: &Path) -> anyhow::Result<Self> {
        let index = open_dir_index(dir)?;
        Self::assemble(index, true)
    }

    fn assemble(index: Index, with_writer: bool) -> anyhow::Result<Self> {
        // ngram tokenizer: char-level 1..=10；重开索引后必须重新注册
        index.tokenizers().register(
            NGRAM,
            tantivy::tokenizer::NgramTokenizer::new(1, 10, false)?,
        );
        let schema = index.schema();
        let f_conv = schema.get_field("conv_id").context("conv_id field")?;
        let f_seq = schema.get_field("seq").context("seq field")?;
        let f_sender = schema.get_field("sender").context("sender field")?;
        let f_text = schema.get_field("text").context("text field")?;
        // 旧版索引（带 stored text、无 doc_key）不可直接复用：索引是可弃可重建的
        // 投影，调用方应删除目录重建；这里显式报错而不是静默缺字段运行。
        let f_doc_key = schema.get_field("doc_key").context(
            "doc_key field missing: legacy index schema; discard and rebuild the index dir",
        )?;
        let writer = if with_writer {
            Some(index.writer(15_000_000)?)
        } else {
            None
        };
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()?;
        Ok(Self {
            reader,
            writer,
            f_conv,
            f_seq,
            f_sender,
            f_text,
            f_doc_key,
        })
    }

    /// 一条消息进索引并提交（测试/演示用；服务端走 [`IndexerHandle`] 攒批）。
    pub fn index(
        &mut self,
        conv_id: &str,
        seq: i64,
        sender: &str,
        text: &str,
    ) -> anyhow::Result<()> {
        self.stage(conv_id, seq, sender, text)?;
        self.commit()
    }

    /// 只写入 writer 缓冲，不提交（批量索引线程用）。
    pub fn stage(
        &mut self,
        conv_id: &str,
        seq: i64,
        sender: &str,
        text: &str,
    ) -> anyhow::Result<()> {
        let writer = self.writer.as_mut().context("read-only search index")?;
        writer.add_document(doc!(
            self.f_conv => conv_id,
            self.f_seq => seq,
            self.f_sender => sender,
            self.f_text => text,
            self.f_doc_key => format!("{conv_id}:{seq}"),
        ))?;
        Ok(())
    }

    /// 提交本批并刷新 reader（之后检索可见）。
    pub fn commit(&mut self) -> anyhow::Result<()> {
        if let Some(writer) = self.writer.as_mut() {
            writer.commit()?;
        }
        self.reader.reload()?;
        Ok(())
    }

    /// 撤回/删除单条消息：按 `{conv_id}:{seq}` 精确删除索引项并提交。
    /// 权威存储删除/撤回时必须调用，确保原文不残留在 Tantivy 磁盘。
    pub fn delete_message(&mut self, conv_id: &str, seq: i64) -> anyhow::Result<()> {
        self.stage_delete_message(conv_id, seq)?;
        self.commit()
    }

    /// 删除一个会话的全部索引项（会话删除/清空）并提交。
    pub fn delete_conversation(&mut self, conv_id: &str) -> anyhow::Result<()> {
        self.stage_delete_conversation(conv_id)?;
        self.commit()
    }

    /// 只把单条删除标记写入 writer 缓冲（批量索引线程攒批用），不提交。
    pub fn stage_delete_message(&mut self, conv_id: &str, seq: i64) -> anyhow::Result<()> {
        let writer = self.writer.as_mut().context("read-only search index")?;
        writer.delete_term(Term::from_field_text(
            self.f_doc_key,
            &format!("{conv_id}:{seq}"),
        ));
        Ok(())
    }

    /// 只把会话删除标记写入 writer 缓冲，不提交。
    pub fn stage_delete_conversation(&mut self, conv_id: &str) -> anyhow::Result<()> {
        let writer = self.writer.as_mut().context("read-only search index")?;
        writer.delete_term(Term::from_field_text(self.f_conv, conv_id));
        Ok(())
    }

    /// AND 语义检索，限定授权会话集。空授权集 → 空结果（防越权读索引）。
    pub fn search(
        &self,
        query: &str,
        conv_filter: &[String],
        limit: usize,
    ) -> anyhow::Result<Vec<SearchHit>> {
        if conv_filter.is_empty() {
            return Ok(Vec::new());
        }
        // 授权会话集必须有界：超大 filter 会构造巨型 BooleanQuery 并放大扫描。
        if conv_filter.len() > MAX_CONV_FILTER {
            return Err(anyhow::anyhow!(
                "conv_filter too large: {} > {MAX_CONV_FILTER}",
                conv_filter.len()
            ));
        }
        if conv_filter.iter().any(|c| c.is_empty()) {
            return Err(anyhow::anyhow!("conv_filter contains an empty conv id"));
        }
        // 统一走 NormalizedQuery::parse 做限长、控制字符拒绝、空 token 校验；
        // 但 Tantivy 的 ngram 词项按原文大小写建索引（历史行为），所以查询
        // 仍用原文切词，避免把 "AND" 小写后匹配不到既有大写词项。
        let _normalized = NormalizedQuery::parse(query).map_err(anyhow::Error::from)?;
        let tokens = crate::query::tokenize(query);
        if tokens.is_empty() {
            return Err(anyhow::anyhow!("empty search tokens rejected"));
        }

        // 查询前 reload：后台索引线程的最新提交此刻可见（无新提交时近零开销）
        self.reader.reload()?;
        let searcher = self.reader.searcher();
        // tantivy 0.27：TopDocs 结构体本身不再实现 Collector——
        // 构建器链上 order_by_score() 返回匿名 impl Collector（fruit 形状不变）
        let top = searcher.search(
            &self.boolean_query(&tokens, conv_filter),
            &TopDocs::with_limit(limit.clamp(1, 100)).order_by_score(),
        )?;
        top.into_iter()
            .map(|(score, addr)| self.hit_of(&searcher, addr, score))
            .collect()
    }

    /// 文本 token AND + 授权会话过滤（Should 组 + 外层 Must：命中必须落在授权会话内）。
    fn boolean_query(&self, tokens: &[String], conv_filter: &[String]) -> BooleanQuery {
        let mut musts: Vec<(Occur, Box<dyn Query>)> = tokens
            .iter()
            .map(|t| {
                (
                    Occur::Must,
                    Box::new(TermQuery::new(
                        Term::from_field_text(self.f_text, t),
                        IndexRecordOption::WithFreqs,
                    )) as Box<dyn Query>,
                )
            })
            .collect();
        let conv_terms: Vec<(Occur, Box<dyn Query>)> = conv_filter
            .iter()
            .map(|c| {
                (
                    Occur::Should,
                    Box::new(TermQuery::new(
                        Term::from_field_text(self.f_conv, c),
                        IndexRecordOption::Basic,
                    )) as Box<dyn Query>,
                )
            })
            .collect();
        musts.push((Occur::Must, Box::new(BooleanQuery::new(conv_terms))));
        BooleanQuery::new(musts)
    }

    /// 一条命中：只回投影索引里的四个字段，正文由调用方回权威存储取。
    fn hit_of(
        &self,
        searcher: &tantivy::Searcher,
        addr: tantivy::DocAddress,
        score: f32,
    ) -> anyhow::Result<SearchHit> {
        let hit_doc: tantivy::TantivyDocument = searcher.doc(addr)?;
        let conv_id = text_of(&hit_doc, self.f_conv)?;
        let seq = hit_doc
            .get_first(self.f_seq)
            .and_then(|v| v.as_i64())
            .context("seq field missing in indexed doc")?;
        let sender = text_of(&hit_doc, self.f_sender)?;
        Ok(SearchHit {
            conv_id,
            seq,
            sender,
            score,
        })
    }
}

fn text_of(
    doc: &tantivy::TantivyDocument,
    field: tantivy::schema::Field,
) -> anyhow::Result<String> {
    doc.get_first(field)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .context("stored text field missing in indexed doc")
}

fn unique_migration_sibling(dir: &Path, tag: &str) -> anyhow::Result<std::path::PathBuf> {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = dir
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .context("search index dir must have a UTF-8 file name")?;
    for _ in 0..1024 {
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let candidate = parent.join(format!(".{name}.{tag}-{}-{seq}", std::process::id()));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    anyhow::bail!("unable to allocate migration temp sibling for {dir:?}")
}

fn remove_migration_dir(path: &Path, label: &str) {
    if path.exists() {
        if let Err(err) = std::fs::remove_dir_all(path) {
            eprintln!("[search] failed to remove {label} at {path:?}: {err}");
        }
    }
}

/// 旧 schema 的字段句柄（`text` STORED、无 `doc_key`）。
struct LegacyFields {
    conv_id: tantivy::schema::Field,
    seq: tantivy::schema::Field,
    sender: tantivy::schema::Field,
    text: tantivy::schema::Field,
}

impl LegacyFields {
    fn from_schema(schema: &Schema) -> anyhow::Result<Self> {
        Ok(Self {
            conv_id: schema
                .get_field("conv_id")
                .context("legacy conv_id field")?,
            seq: schema.get_field("seq").context("legacy seq field")?,
            sender: schema.get_field("sender").context("legacy sender field")?,
            text: schema.get_field("text").context("legacy text field")?,
        })
    }
}

fn legacy_doc_values(
    doc: &tantivy::TantivyDocument,
    fields: &LegacyFields,
) -> anyhow::Result<(String, i64, String, String)> {
    let conv_id = text_of(doc, fields.conv_id)?;
    let seq = doc
        .get_first(fields.seq)
        .and_then(|v| v.as_i64())
        .context("legacy seq field missing in indexed doc")?;
    let sender = text_of(doc, fields.sender)?;
    let text = text_of(doc, fields.text)?;
    Ok((conv_id, seq, sender, text))
}

/// 把旧索引里的未删除文档读出，写入同父目录的新 schema 索引并提交；
/// 返回时释放全部句柄（writer/reader/searcher/legacy），调用方才能 rename。
fn rebuild_legacy_documents(dir: &Path, rebuild_dir: &Path) -> anyhow::Result<usize> {
    let legacy = Index::open_in_dir(dir).context("open legacy tantivy index")?;
    let schema = legacy.schema();
    if schema.get_field("doc_key").is_ok() {
        anyhow::bail!("search index at {dir:?} already uses current schema; refusing migration");
    }
    let fields = LegacyFields::from_schema(&schema)?;
    let reader: IndexReader = legacy
        .reader_builder()
        .reload_policy(ReloadPolicy::Manual)
        .try_into()
        .context("open legacy index reader")?;
    let searcher = reader.searcher();
    let mut rebuilt = SearchIndex::open_writer(rebuild_dir)?;
    let mut count = 0usize;
    for segment in searcher.segment_readers() {
        let store = segment
            .get_store_reader(1)
            .context("open legacy segment store reader")?;
        for doc_id in 0..segment.max_doc() {
            if segment.is_deleted(doc_id) {
                continue;
            }
            let doc: tantivy::TantivyDocument =
                store.get(doc_id).context("read legacy stored document")?;
            let (conv_id, seq, sender, text) = legacy_doc_values(&doc, &fields)?;
            rebuilt.stage(&conv_id, seq, &sender, &text)?;
            count += 1;
        }
    }
    rebuilt.commit()?;
    Ok(count)
}

/// 迁移旧 schema（`text` STORED、无 `doc_key`）的索引目录到当前 schema。
///
/// 旧目录里保存着历史消息原文（stored text），但新 schema 不再落盘原文；
/// 直接删除重建会把所有历史检索命中清空。这里先把旧文档读出写入同父目录的
/// 临时新索引，提交并释放全部文件句柄后，再用同文件系统 rename 原子切换
/// （旧目录先改名为备份，激活失败就回滚）；任何一步失败都保留旧目录并显式
/// 返回错误，绝不静默清空历史。返回回填的文档数。
pub fn migrate_legacy_index(dir: &Path) -> anyhow::Result<usize> {
    if !dir.join("meta.json").is_file() {
        anyhow::bail!("legacy search index migration requires meta.json at {dir:?}");
    }
    let rebuild_dir = unique_migration_sibling(dir, "legacy-rebuild")?;
    let migrated = match rebuild_legacy_documents(dir, &rebuild_dir) {
        Ok(count) => count,
        Err(err) => {
            remove_migration_dir(&rebuild_dir, "failed migration temp");
            return Err(err);
        }
    };
    let backup_dir = unique_migration_sibling(dir, "legacy-backup")?;
    if let Err(err) = std::fs::rename(dir, &backup_dir) {
        remove_migration_dir(&rebuild_dir, "failed migration temp");
        return Err(anyhow::anyhow!(
            "move legacy search index {dir:?} to backup {backup_dir:?}: {err}"
        ));
    }
    if let Err(err) = std::fs::rename(&rebuild_dir, dir) {
        if let Err(rollback_err) = std::fs::rename(&backup_dir, dir) {
            return Err(anyhow::anyhow!(
                "activate rebuilt search index at {dir:?}: {err}; rollback from {backup_dir:?} failed: {rollback_err}; rebuilt index remains at {rebuild_dir:?}"
            ));
        }
        remove_migration_dir(&rebuild_dir, "failed migration temp");
        return Err(anyhow::anyhow!(
            "activate rebuilt search index at {dir:?}: {err}; restored legacy index from backup"
        ));
    }
    if let Err(err) = std::fs::remove_dir_all(&backup_dir) {
        eprintln!(
            "[search] migrated legacy index but failed to remove backup {backup_dir:?}: {err}"
        );
    }
    Ok(migrated)
}

// ---------------------------------------------------------------------------
// 后台批量索引线程：把 commit/fsync 移出消息网关的关键路径（ADR-22：
// 索引经事件订阅更新，绝不阻塞投递）。
// ---------------------------------------------------------------------------

/// 一条索引操作：upsert 或撤回/删除墓碑。
pub enum IndexJob {
    Upsert {
        conv_id: String,
        seq: i64,
        sender: String,
        text: String,
    },
    /// 撤回/删除单条消息（按 conv_id+seq 精确删除）。
    DeleteMessage { conv_id: String, seq: i64 },
    /// 删除整个会话的索引项。
    DeleteConversation { conv_id: String },
}

/// 有界通道容量：满时 `submit` 显式返回错误，由调用方背压/补偿，
/// 绝不静默丢弃索引更新（撤回事件被丢会导致原文残留可搜）。
const INDEXER_CHANNEL_CAP: usize = 1024;

/// 提交失败：通道满（背压）或索引线程已退出。
#[derive(Debug)]
pub enum IndexSubmitError {
    /// 通道满：调用方必须传播错误/重试或走补偿（如撤回事件落 outbox）。
    Full,
    /// 索引线程已退出：索引更新未被接受。
    Closed,
}

impl fmt::Display for IndexSubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full => f.write_str("indexer channel full; index update rejected"),
            Self::Closed => f.write_str("indexer thread is gone; index update rejected"),
        }
    }
}

impl std::error::Error for IndexSubmitError {}

/// 后台索引线程的提交端：有界 `sync_channel`，满队列返回明确错误而非静默丢。
pub struct IndexerHandle {
    tx: std::sync::mpsc::SyncSender<IndexJob>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// 攒批上限：超过即强制 commit，防止低频流量让后台索引长期不落盘。
const INDEXER_BATCH_MAX: usize = 128;

impl IndexerHandle {
    /// 拉起后台线程：攒批（最多 128 条或通道暂空）→ 单次 commit。
    pub fn spawn(mut index: SearchIndex) -> Self {
        let (tx, rx) = std::sync::mpsc::sync_channel::<IndexJob>(INDEXER_CHANNEL_CAP);
        let thread = std::thread::spawn(move || index_loop(&mut index, &rx));
        Self {
            tx,
            thread: Some(thread),
        }
    }

    /// 关闭提交通道并等待后台线程处理完已入队任务后退出。
    pub fn shutdown(self) {
        let Self { tx, thread } = self;
        drop(tx);
        if let Some(thread) = thread {
            let _ = thread.join();
        }
    }

    /// 提交一条 upsert；通道满返回 [`IndexSubmitError::Full`]，线程退出返回 [`IndexSubmitError::Closed`]。
    pub fn submit(
        &self,
        conv_id: &str,
        seq: i64,
        sender: &str,
        text: String,
    ) -> Result<(), IndexSubmitError> {
        self.tx
            .try_send(IndexJob::Upsert {
                conv_id: conv_id.to_string(),
                seq,
                sender: sender.to_string(),
                text,
            })
            .map_err(map_submit_error)
    }

    /// 提交单条消息的撤回/删除墓碑。
    pub fn submit_delete_message(&self, conv_id: &str, seq: i64) -> Result<(), IndexSubmitError> {
        self.tx
            .try_send(IndexJob::DeleteMessage {
                conv_id: conv_id.to_string(),
                seq,
            })
            .map_err(map_submit_error)
    }

    /// 提交整个会话的删除墓碑。
    pub fn submit_delete_conversation(&self, conv_id: &str) -> Result<(), IndexSubmitError> {
        self.tx
            .try_send(IndexJob::DeleteConversation {
                conv_id: conv_id.to_string(),
            })
            .map_err(map_submit_error)
    }
}

fn map_submit_error(e: std::sync::mpsc::TrySendError<IndexJob>) -> IndexSubmitError {
    match e {
        std::sync::mpsc::TrySendError::Full(_) => IndexSubmitError::Full,
        std::sync::mpsc::TrySendError::Disconnected(_) => IndexSubmitError::Closed,
    }
}

fn index_loop(index: &mut SearchIndex, rx: &std::sync::mpsc::Receiver<IndexJob>) {
    while let Ok(first) = rx.recv() {
        let batch = collect_batch(rx, first);
        stage_batch(index, &batch);
        if let Err(err) = index.commit() {
            eprintln!("[search] commit failed ({} ops): {err}", batch.len());
        }
    }
}

/// 从通道里把这一批攒满（或攒到暂时没有为止）。
fn collect_batch(rx: &std::sync::mpsc::Receiver<IndexJob>, first: IndexJob) -> Vec<IndexJob> {
    let mut batch = vec![first];
    while batch.len() < INDEXER_BATCH_MAX {
        let Ok(more) = rx.try_recv() else { break };
        batch.push(more);
    }
    batch
}

fn stage_batch(index: &mut SearchIndex, batch: &[IndexJob]) {
    for job in batch {
        let result = match job {
            IndexJob::Upsert {
                conv_id,
                seq,
                sender,
                text,
            } => index.stage(conv_id, *seq, sender, text),
            IndexJob::DeleteMessage { conv_id, seq } => index.stage_delete_message(conv_id, *seq),
            IndexJob::DeleteConversation { conv_id } => index.stage_delete_conversation(conv_id),
        };
        if let Err(err) = result {
            eprintln!("[search] stage failed: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }
    fn fill(idx: &mut SearchIndex) {
        idx.index("d-a~b", 1, "alice", "pineapple express").unwrap();
        idx.index("d-a~b", 2, "bob", "no pineapples here").unwrap();
        idx.index("d-a~c", 3, "alice", "hello carol").unwrap();
        idx.index("d-a~b", 4, "alice", "慢速模式 slow mode")
            .unwrap();
    }

    #[test]
    fn word_query_hits_stemmed_and_prefixed_forms() {
        let mut idx = SearchIndex::in_memory().unwrap();
        fill(&mut idx);
        let hits = idx.search("pineapple", &["d-a~b".to_string()], 10).unwrap();
        assert_eq!(hits.len(), 2, "pineapple + pineapples via ngram: {hits:?}");
    }

    #[test]
    fn cjk_substring_matches_without_word_boundaries() {
        let mut idx = SearchIndex::in_memory().unwrap();
        fill(&mut idx);
        let hits = idx.search("慢速", &["d-a~b".to_string()], 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, 4);
    }

    #[test]
    fn conv_filter_is_a_hard_boundary() {
        let mut idx = SearchIndex::in_memory().unwrap();
        fill(&mut idx);
        // carol 的会话看不到 pineapple（哪怕索引里有）
        let hits = idx.search("pineapple", &["d-a~c".to_string()], 10).unwrap();
        assert!(hits.is_empty());
        // 空授权集直接短路（不看查询内容）
        assert!(idx.search("pineapple", &[], 10).unwrap().is_empty());
        // 空/纯标点查询在非空授权集下必须报错拒绝，绝不返回全表
        assert!(idx.search("", &["d-a~b".to_string()], 10).is_err());
        assert!(idx.search("!!!", &["d-a~b".to_string()], 10).is_err());
    }

    #[test]
    fn punctuation_only_query_never_exports_all_rows() {
        let mut idx = SearchIndex::in_memory().unwrap();
        fill(&mut idx);
        for bad in ["!!!", "???", "...", "   "] {
            let err = idx
                .search(bad, &["d-a~b".to_string(), "d-a~c".to_string()], 10)
                .unwrap_err();
            assert!(
                err.to_string().contains("empty") || err.to_string().contains("query"),
                "{bad}: {err}"
            );
        }
        // 正常 token 不受影响
        assert_eq!(
            idx.search("pineapple", &["d-a~b".to_string()], 10)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn conv_filter_is_bounded_and_rejects_empty_ids() {
        let mut idx = SearchIndex::in_memory().unwrap();
        fill(&mut idx);
        let too_many: Vec<String> = (0..MAX_CONV_FILTER + 1).map(|i| format!("c{i}")).collect();
        assert!(idx.search("pineapple", &too_many, 10).is_err());
        assert!(idx
            .search("pineapple", &["d-a~b".to_string(), String::new()], 10)
            .is_err());
        // 上限内正常
        let ok: Vec<String> = (0..MAX_CONV_FILTER).map(|i| format!("c{i}")).collect();
        assert!(idx.search("pineapple", &ok, 10).unwrap().is_empty());
    }

    #[test]
    fn withdrawn_message_is_deleted_from_index_and_text_not_stored() {
        let mut idx = SearchIndex::in_memory().unwrap();
        idx.index("d-a~b", 1, "alice", "secret withdrawal text")
            .unwrap();
        assert_eq!(
            idx.search("secret", &["d-a~b".to_string()], 10)
                .unwrap()
                .len(),
            1
        );
        // 撤回/删除墓碑：按 conv+seq 精确删除
        idx.delete_message("d-a~b", 1).unwrap();
        assert!(idx
            .search("secret", &["d-a~b".to_string()], 10)
            .unwrap()
            .is_empty());
        // 同会话其它消息不受影响
        idx.index("d-a~b", 2, "bob", "other message").unwrap();
        assert_eq!(
            idx.search("other", &["d-a~b".to_string()], 10)
                .unwrap()
                .len(),
            1
        );

        // f_text 只索引不存储：命中文档里取不到原文 stored 字段
        idx.commit().unwrap();
        idx.reader.reload().unwrap();
        let searcher = idx.reader.searcher();
        let q = TermQuery::new(
            Term::from_field_text(idx.f_conv, "d-a~b"),
            IndexRecordOption::Basic,
        );
        let top = searcher
            .search(&q, &TopDocs::with_limit(10).order_by_score())
            .unwrap();
        assert!(!top.is_empty());
        for (_, addr) in top {
            let doc: tantivy::TantivyDocument = searcher.doc(addr).unwrap();
            assert!(
                doc.get_first(idx.f_text).is_none(),
                "f_text 不得 stored，撤回后原文不能留在索引磁盘"
            );
        }
    }

    #[test]
    fn delete_conversation_removes_every_message_in_it() {
        let mut idx = SearchIndex::in_memory().unwrap();
        idx.index("g-1", 1, "a", "one").unwrap();
        idx.index("g-1", 2, "a", "two").unwrap();
        idx.index("g-2", 3, "b", "three").unwrap();
        idx.delete_conversation("g-1").unwrap();
        assert!(idx
            .search("one", &["g-1".to_string()], 10)
            .unwrap()
            .is_empty());
        assert!(idx
            .search("two", &["g-1".to_string()], 10)
            .unwrap()
            .is_empty());
        // 别的会话仍可搜
        assert_eq!(
            idx.search("three", &["g-2".to_string()], 10).unwrap().len(),
            1
        );
    }

    #[test]
    fn indexer_handle_channel_is_bounded_and_reports_full_and_closed() {
        // 直接构造句柄验证有界通道的错误映射（不依赖后台线程调度）
        let (tx, rx) = std::sync::mpsc::sync_channel::<IndexJob>(1);
        let handle = IndexerHandle { tx, thread: None };
        handle.submit("c", 1, "s", "t".to_string()).unwrap();
        // 容量 1 已满：第二次必须显式报错，不能静默丢弃
        let err = handle.submit("c", 2, "s", "t".to_string()).unwrap_err();
        assert!(matches!(err, IndexSubmitError::Full), "{err:?}");
        assert!(handle
            .submit_delete_message("c", 1)
            .is_err_and(|e| matches!(e, IndexSubmitError::Full)));
        // 接收端关闭后提交报 Closed
        drop(rx);
        let err = handle.submit("c", 3, "s", "t".to_string()).unwrap_err();
        assert!(matches!(err, IndexSubmitError::Closed), "{err:?}");
    }

    #[test]
    fn indexer_handle_delivers_upsert_and_delete_jobs() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-search-handle-{}-{}",
            std::process::id(),
            now()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let writer = SearchIndex::open_writer(&dir).unwrap();
        let handle = IndexerHandle::spawn(writer);
        handle
            .submit("d-a~b", 1, "alice", "async indexed text".to_string())
            .unwrap();
        // 查询端只读副本轮询等待后台线程提交可见
        let reader = SearchIndex::open_query(&dir).unwrap();
        let mut indexed = false;
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            if !reader
                .search("async", &["d-a~b".to_string()], 10)
                .unwrap()
                .is_empty()
            {
                indexed = true;
                break;
            }
        }
        assert!(indexed, "upsert 经后台线程落盘并可检索");
        // 撤回墓碑经同一通道生效
        handle.submit_delete_message("d-a~b", 1).unwrap();
        let mut deleted = false;
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(20));
            if reader
                .search("async", &["d-a~b".to_string()], 10)
                .unwrap()
                .is_empty()
            {
                deleted = true;
                break;
            }
        }
        assert!(deleted, "删除墓碑经后台线程提交后原文不可检索");
        // 先停掉后台 writer 并释放 reader，避免 Tantivy 合并/重载线程在清理时
        // 仍向目录写文件导致 remove_dir_all 与 commit 尾部竞态。
        drop(reader);
        handle.shutdown();
        let mut attempts = 0;
        while dir.exists() && attempts < 50 {
            let _ = std::fs::remove_dir_all(&dir);
            attempts += 1;
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!dir.exists(), "remove temp index dir");
    }

    #[test]
    fn multi_token_query_is_and_semantics() {
        let mut idx = SearchIndex::in_memory().unwrap();
        fill(&mut idx);
        idx.index("d-a~b", 5, "a", "100% match_").unwrap();
        idx.index("d-a~b", 6, "a", "1x0y0z% match_").unwrap();
        // tokenize("100% match_") = ["100","match"] AND → 只中第一条
        let hits = idx
            .search("100% match_", &["d-a~b".to_string()], 10)
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, 5);
    }

    #[test]
    fn index_survives_reopen_from_disk() {
        let dir =
            std::env::temp_dir().join(format!("wxlike-search-{}-{}", std::process::id(), now()));
        {
            let mut idx = SearchIndex::open_writer(&dir).unwrap();
            idx.index("d-a~b", 1, "alice", "persist this").unwrap();
        }
        let idx = SearchIndex::open_query(&dir).unwrap();
        let hits = idx.search("persist", &["d-a~b".to_string()], 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn query_syntax_is_never_interpreted() {
        let mut idx = SearchIndex::in_memory().unwrap();
        idx.index("d-a~b", 1, "a", "hello AND world").unwrap();
        idx.index("d-a~b", 2, "a", "plain text").unwrap();
        // 输入里的 AND 是字面 token，不是布尔算子
        let hits = idx.search("AND", &["d-a~b".to_string()], 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, 1);
        // field: 语法同样失效
        let hits = idx
            .search("sender:alice", &["d-a~b".to_string()], 10)
            .unwrap();
        assert!(hits.is_empty(), "no such token in any body");
    }

    fn legacy_schema() -> (
        Schema,
        tantivy::schema::Field,
        tantivy::schema::Field,
        tantivy::schema::Field,
        tantivy::schema::Field,
    ) {
        let mut builder = Schema::builder();
        let f_conv = builder.add_text_field("conv_id", STRING | STORED);
        let f_seq = builder.add_i64_field("seq", STORED);
        let f_sender = builder.add_text_field("sender", STRING | STORED);
        let f_text = builder.add_text_field(
            "text",
            TEXT.set_indexing_options(
                tantivy::schema::TextFieldIndexing::default().set_tokenizer(NGRAM),
            )
            .set_stored(),
        );
        (builder.build(), f_conv, f_seq, f_sender, f_text)
    }

    fn write_legacy_fixture(dir: &Path, docs: &[(&str, i64, &str, &str)]) {
        std::fs::create_dir_all(dir).unwrap();
        let (schema, f_conv, f_seq, f_sender, f_text) = legacy_schema();
        let index = Index::create_in_dir(dir, schema).unwrap();
        index.tokenizers().register(
            NGRAM,
            tantivy::tokenizer::NgramTokenizer::new(1, 10, false).unwrap(),
        );
        let mut writer = index.writer(15_000_000).unwrap();
        for (conv_id, seq, sender, text) in docs {
            writer
                .add_document(tantivy::doc!(
                    f_conv => *conv_id,
                    f_seq => *seq,
                    f_sender => *sender,
                    f_text => *text
                ))
                .unwrap();
        }
        writer.commit().unwrap();
    }

    #[test]
    fn legacy_migration_backfills_history_and_survives_restart() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-search-legacy-{}-{}",
            std::process::id(),
            now()
        ));
        write_legacy_fixture(
            &dir,
            &[
                ("d-a~b", 11, "alice", "pineapple legacy"),
                ("d-a~b", 12, "bob", "慢速模式 历史原文"),
            ],
        );
        assert!(SearchIndex::open_query(&dir).is_err());
        assert_eq!(migrate_legacy_index(&dir).unwrap(), 2);
        {
            let idx = SearchIndex::open_query(&dir).unwrap();
            let hits = idx.search("pineapple", &["d-a~b".to_string()], 10).unwrap();
            assert_eq!(hits.len(), 1);
            assert_eq!(hits[0].seq, 11);
            assert_eq!(hits[0].sender, "alice");
            let cjk = idx.search("慢速", &["d-a~b".to_string()], 10).unwrap();
            assert_eq!(cjk.len(), 1);
            assert_eq!(cjk[0].seq, 12);
        }
        // 重启：重新打开 query 实例，历史命中仍在且不是空索引。
        let restarted = SearchIndex::open_query(&dir).unwrap();
        let hits = restarted
            .search("pineapple", &["d-a~b".to_string()], 10)
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, 11);
        drop(restarted);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn legacy_migration_refuses_current_schema_and_preserves_data() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-search-current-{}-{}",
            std::process::id(),
            now()
        ));
        {
            let mut idx = SearchIndex::open_writer(&dir).unwrap();
            idx.index("d-a~b", 7, "alice", "keep current data").unwrap();
        }
        let err = migrate_legacy_index(&dir).unwrap_err();
        assert!(err.to_string().contains("already uses current schema"));
        let idx = SearchIndex::open_query(&dir).unwrap();
        let hits = idx.search("keep", &["d-a~b".to_string()], 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].seq, 7);
        drop(idx);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn legacy_migration_failure_leaves_legacy_dir_intact() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-search-broken-{}-{}",
            std::process::id(),
            now()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("meta.json"), b"not-json").unwrap();
        assert!(migrate_legacy_index(&dir).is_err());
        assert_eq!(std::fs::read(dir.join("meta.json")).unwrap(), b"not-json");
        std::fs::remove_dir_all(&dir).ok();
    }
}
