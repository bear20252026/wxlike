//! 长任务（作业）控制：**可查、可取消、输出脱敏**。
//!
//! 这一层管的是"协议侧作业账"：谁提交的、跑到哪、有没有被取消。
//! 真正的执行仍在服务端（转码、导出、批量操作）；这里不假装能远程杀进程——
//! 取消只把本地账改成 `Cancelled` 并回一句"远端取消待 G04 的作业 API"，
//! 宁可说清边界，也不让调用方以为已经停下来了。

use std::collections::HashMap;

use serde_json::{json, Value};

/// 作业状态。终态一旦到达就不能再变（除取消外的二次变更一律拒绝）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    /// 运行中，带 0–100 的进度。
    Running { percent: u8 },
    /// 完成，带（已脱敏的）结果。
    Done,
    /// 失败，带可读原因。
    Failed { error: String },
    /// 已取消（协议侧）。
    Cancelled,
}

impl JobState {
    pub fn is_terminal(&self) -> bool {
        !matches!(self, JobState::Running { .. })
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            JobState::Running { .. } => "running",
            JobState::Done => "done",
            JobState::Failed { .. } => "failed",
            JobState::Cancelled => "cancelled",
        }
    }
}

/// 目前唯一会长时间运行的命令（转码）。新增长任务时把它加到 `LONG_RUNNING` 表。
pub const LONG_RUNNING_ACTION: &str = "video.job.create";

/// 一个作业。`operation_id` 与 `request_id` 是审计追踪用的把手（G15-05）。
#[derive(Clone, Debug)]
pub struct Job {
    pub id: String,
    pub action_id: String,
    pub operation_id: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub state: JobState,
    pub output: Option<Value>,
}

impl Job {
    pub fn to_json(&self) -> Value {
        json!({
            "job_id": self.id,
            "action_id": self.action_id,
            "operation_id": self.operation_id,
            "created_at": self.created_at,
            "updated_at": self.updated_at,
            "state": self.state.as_str(),
            "percent": match self.state {
                JobState::Running { percent } => json!(percent),
                _ => Value::Null,
            },
            "output": self.output,
        })
    }
}

/// 作业操作失败的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobError {
    Unknown(String),
    /// 已经结束：取消/更新都没意义了。
    AlreadyFinished {
        id: String,
        state: &'static str,
    },
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JobError::Unknown(id) => write!(f, "unknown job {id:?} (call jobs/list)"),
            JobError::AlreadyFinished { id, state } => {
                write!(f, "job {id} already finished ({state})")
            }
        }
    }
}

impl std::error::Error for JobError {}

/// 取消的结果：本地账一定变了，远端是否停住要如实说。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CancelOutcome {
    pub job_id: String,
    /// 服务端是否已确认停止。当前没有远端取消 API，所以恒为 false。
    pub remote_stopped: bool,
}

impl CancelOutcome {
    pub fn to_json(&self) -> Value {
        json!({
            "job_id": self.job_id,
            "cancelled": true,
            "remote_stopped": self.remote_stopped,
            "note": if self.remote_stopped {
                "服务端已确认停止"
            } else {
                "仅协议侧取消：服务端作业取消 API 待 G04 提供，结果可能仍会写入"
            },
        })
    }
}

/// 进程内作业账本的最大条目数（有界内存；权威作业状态在服务端）。
///
/// 账本只是 MCP 会话内的进度/结果缓存，无限增长会让长会话内存无界；
/// 达到上限后 [`JobRegistry::submit`] 淘汰最旧记录（优先终态），而不是
/// 静默无限插入。
const MAX_JOBS: usize = 1024;

/// 作业账本（进程内）。MCP 一次会话一个实例足够：跨进程的作业要靠服务端 API。
#[derive(Debug)]
pub struct JobRegistry {
    jobs: HashMap<String, Job>,
    seq: u64,
    max_jobs: usize,
}

impl Default for JobRegistry {
    fn default() -> Self {
        Self {
            jobs: HashMap::new(),
            seq: 0,
            max_jobs: MAX_JOBS,
        }
    }
}

impl JobRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 测试用：自定义容量上限，避免为覆盖淘汰逻辑提交上千条作业。
    #[cfg(test)]
    fn with_capacity(max_jobs: usize) -> Self {
        Self {
            jobs: HashMap::new(),
            seq: 0,
            max_jobs,
        }
    }

    /// 登记一个新作业。`id` 递增且带时间戳，避免不同进程撞号。
    ///
    /// 容量达到 `MAX_JOBS` 时先淘汰最旧记录（优先已终态的作业，没有终态
    /// 可淘汰时才淘汰最旧的运行中作业），保证账本有界。被淘汰作业的
    /// `get`/`progress` 返回 [`JobError::Unknown`]——账本是进程内诊断，
    /// 权威状态以服务端为准；`submit` 本身不因容量失败（保持公开签名）。
    pub fn submit(&mut self, action_id: &str, operation_id: &str, now: i64) -> Job {
        self.seq += 1;
        let id = format!("job-{now}-{:04}", self.seq);
        let job = Job {
            id: id.clone(),
            action_id: action_id.to_string(),
            operation_id: operation_id.to_string(),
            created_at: now,
            updated_at: now,
            state: JobState::Running { percent: 0 },
            output: None,
        };
        if self.jobs.len() >= self.max_jobs {
            self.evict_oldest();
        }
        self.jobs.insert(id, job.clone());
        job
    }

    /// 淘汰最旧的一条作业记录：优先终态（Done/Failed/Cancelled），
    /// 否则淘汰全局最旧。按 `(created_at, id)` 确定性排序。
    fn evict_oldest(&mut self) {
        let oldest = oldest_job_key(&self.jobs, true)
            .or_else(|| oldest_job_key(&self.jobs, false))
            .cloned();
        if let Some(id) = oldest {
            self.jobs.remove(&id);
        }
    }

    /// 更新进度。进度只增不减，且被夹在 0–100：倒退的进度条没有意义。
    pub fn progress(&mut self, id: &str, percent: u8, now: i64) -> Result<(), JobError> {
        let job = self.job_mut(id)?;
        let current = match job.state {
            JobState::Running { percent: p } => p,
            _ => 0,
        };
        job.state = JobState::Running {
            percent: percent.clamp(current, 100),
        };
        job.updated_at = now;
        Ok(())
    }

    /// 完成并附结果（结果在入库前先脱敏）。
    pub fn finish(&mut self, id: &str, output: Value, now: i64) -> Result<(), JobError> {
        let job = self.job_mut(id)?;
        job.output = Some(redact(&output));
        job.state = JobState::Done;
        job.updated_at = now;
        Ok(())
    }

    pub fn fail(&mut self, id: &str, error: &str, now: i64) -> Result<(), JobError> {
        let job = self.job_mut(id)?;
        job.state = JobState::Failed {
            error: redact_text(error),
        };
        job.updated_at = now;
        Ok(())
    }

    /// 取消。已经结束的作业再取消会被拒——静默成功会让调用方以为它停了。
    pub fn cancel(&mut self, id: &str, now: i64) -> Result<CancelOutcome, JobError> {
        let job = self.job_mut(id)?;
        job.state = JobState::Cancelled;
        job.updated_at = now;
        Ok(CancelOutcome {
            job_id: id.to_string(),
            remote_stopped: false,
        })
    }

    pub fn get(&self, id: &str) -> Option<&Job> {
        self.jobs.get(id)
    }

    /// 按创建顺序列出，方便人从上到下读。
    pub fn list(&self) -> Vec<&Job> {
        let mut jobs: Vec<&Job> = self.jobs.values().collect();
        jobs.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        jobs
    }

    pub fn running(&self) -> usize {
        self.jobs
            .values()
            .filter(|j| !j.state.is_terminal())
            .count()
    }

    fn job_mut(&mut self, id: &str) -> Result<&mut Job, JobError> {
        let job = self
            .jobs
            .get_mut(id)
            .ok_or_else(|| JobError::Unknown(id.to_string()))?;
        if job.state.is_terminal() {
            return Err(JobError::AlreadyFinished {
                id: id.to_string(),
                state: job.state.as_str(),
            });
        }
        Ok(job)
    }
}

/// 找到最旧的作业 id。`terminal_only=true` 时只在终态作业里选
/// （淘汰优先删历史记录，保留仍在跑的账本）；否则在全部作业里选。
fn oldest_job_key(jobs: &HashMap<String, Job>, terminal_only: bool) -> Option<&String> {
    jobs.iter()
        .filter(|(_, job)| !terminal_only || job.state.is_terminal())
        .min_by(|(a, ja), (b, jb)| (ja.created_at, a.as_str()).cmp(&(jb.created_at, b.as_str())))
        .map(|(id, _)| id)
}

/// 需要脱敏的键名（小写比较，包含即命中）。
const SENSITIVE_KEYS: [&str; 13] = [
    "token",
    "secret",
    "password",
    "passwd",
    "authorization",
    "cookie",
    "private_key",
    "id_card",
    "api_key",
    "apikey",
    "api-key",
    "access_key",
    "credential",
];

/// 键名（已小写）是否敏感：命中内置表，或 `x-*-key` 形态的自定义密钥头
/// （如 `x-api-key`、`x-auth-key`、`x-custom-key`）。子串匹配宁可多遮不可漏遮。
fn is_sensitive_key_name(lower: &str) -> bool {
    SENSITIVE_KEYS.iter().any(|s| lower.contains(s))
        || (lower.starts_with("x-") && lower.ends_with("-key"))
}

/// 输出脱敏：默认脱敏，只有明确不需要的例子才逐条豁免。
///
/// 对象键按 [`is_sensitive_key_name`] 整值遮蔽；字符串值也过一遍
/// [`redact_text`]，覆盖嵌在 JSON 字符串里的 `Authorization: Basic ...`、
/// `Cookie: ...` 等错误文本；数组递归。
pub fn redact(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let key = k.to_lowercase();
                    let masked = is_sensitive_key_name(&key);
                    (k.clone(), if masked { json!("***") } else { redact(v) })
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        Value::String(s) => Value::String(redact_text(s)),
        other => other.clone(),
    }
}

/// 文本脱敏：错误消息里常见的 `key=value` / `Bearer xxx` 形态。
///
/// 旧实现按空格切词：`Authorization: Bearer eyJ...` 只遮住含 `authorization`
/// 的第一段，`Bearer` 与 JWT 下一词原样泄露；`token: abc123` 同理（值在
/// 下一个词）。这里改为字符扫描的精确规则（#655 问题 3 与残余项 2）：
/// 1. 裸 `Bearer <val>`（大小写不敏感）**整段**遮蔽；
/// 2. `Authorization`/`Proxy-Authorization` 覆盖**任意 scheme**
///    （Basic/Digest/Token/Bearer/Negotiate/…）整段值；`Cookie`/`Set-Cookie`
///    遮蔽整条头值（所有分号分隔对）；二者消费到行尾/串尾，fail-closed；
/// 3. 其余敏感键（[`SENSITIVE_KEYS`] 与 `x-*-key`，大小写不敏感）后接 `:` 或
///    `=`（两侧允许空白）时遮蔽其 value：引号值连引号整体遮蔽，裸值遮蔽到
///    空白/分隔符；
/// 4. 键名、分隔符与其余非敏感文本原样保留。
///
/// 键名匹配是子串匹配（`access_token` 也命中 `token`），宁可多遮不可漏遮。
fn redact_text(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < n {
        if let Some((next, replacement)) = redact_at(&chars, i) {
            out.push_str(&replacement);
            i = next;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// 若从 `i` 开始是一段敏感内容，返回 `(消费到的下标, 替换文本)`。
fn redact_at(chars: &[char], i: usize) -> Option<(usize, String)> {
    // 1) 独立的 `Bearer <token>` 方案（无键名前缀，如错误文本里裸出现的 Bearer）。
    if let Some(end) = match_bearer(chars, i) {
        return Some((end, "***".to_string()));
    }
    // 2) 敏感键赋值：`key[:=]\s*value`。
    let (key_end, _key_len) = match_sensitive_key(chars, i)?;
    let n = chars.len();
    let mut j = key_end;
    while j < n && chars[j].is_whitespace() {
        j += 1;
    }
    if j >= n || (chars[j] != ':' && chars[j] != '=') {
        return None;
    }
    let sep_pos = j;
    j += 1;
    while j < n && chars[j].is_whitespace() {
        j += 1;
    }
    if j >= n {
        return None;
    }
    let key_lower: String = chars[i..key_end]
        .iter()
        .collect::<String>()
        .to_ascii_lowercase();
    // 结构化头值：Authorization/Proxy-Authorization 覆盖任意 scheme
    // （Basic/Digest/Token/Bearer/Negotiate/…）整段值；Cookie/Set-Cookie 遮蔽
    // 整条头值（所有分号分隔对）。二者内部空格/逗号/分号都属于值，消费到行尾，
    // fail-closed 不残留凭据；换行符留给外层原样保留。
    if key_lower.contains("authorization") || key_lower.contains("cookie") {
        let value_end = consume_header_value_to_eol(chars, j);
        let prefix: String = chars[i..=sep_pos].iter().collect();
        let between: String = chars[sep_pos + 1..j].iter().collect();
        return Some((value_end, format!("{prefix}{between}***")));
    }
    // 3) 普通敏感键值（token/secret/x-api-key/…）：引号值或裸值精确消费。
    let value_end = consume_secret_value(chars, j)?;
    // 保留 `key` 原文、分隔符与值前空白，只把 value 换成 `***`。
    let prefix: String = chars[i..=sep_pos].iter().collect();
    let between: String = chars[sep_pos + 1..j].iter().collect();
    Some((value_end, format!("{prefix}{between}***")))
}

/// 在 `i` 处匹配大小写不敏感的 `bearer` 关键字 + 空白 + token。
fn match_bearer(chars: &[char], i: usize) -> Option<usize> {
    let n = chars.len();
    let kw = "bearer";
    if i + kw.len() > n {
        return None;
    }
    let candidate: String = chars[i..i + kw.len()].iter().collect();
    if !candidate.eq_ignore_ascii_case(kw) {
        return None;
    }
    let mut j = i + kw.len();
    // 关键字后必须是空白，避免把 `bearerToken` 这类普通标识符误判。
    if j >= n || !chars[j].is_whitespace() {
        return None;
    }
    while j < n && chars[j].is_whitespace() {
        j += 1;
    }
    if j >= n {
        return None; // 只有关键字没有值：不遮蔽，避免误伤
    }
    consume_secret_value(chars, j)
}

/// 在 `i` 处匹配一个敏感键名 token（字母数字/`_`/`-` 组成，如 `X-API-Key`），
/// 返回 `(键结束下标, 键长度)`。键名整体交给 [`is_sensitive_key_name`] 判定，
/// 因此内置表与 `x-*-key` 形态都能命中；非敏感 token 返回 `None`。
fn match_sensitive_key(chars: &[char], i: usize) -> Option<(usize, usize)> {
    let n = chars.len();
    let mut j = i;
    while j < n && (chars[j].is_ascii_alphanumeric() || chars[j] == '_' || chars[j] == '-') {
        j += 1;
    }
    if j == i {
        return None;
    }
    let token: String = chars[i..j].iter().collect();
    if is_sensitive_key_name(&token.to_ascii_lowercase()) {
        Some((j, j - i))
    } else {
        None
    }
}

/// 消费一个密钥值：引号值（含内部空白与转义引号）、`Bearer <token>`、
/// 或裸值（到空白/常见分隔符为止）。返回值结束下标。
fn consume_secret_value(chars: &[char], start: usize) -> Option<usize> {
    let n = chars.len();
    if start >= n {
        return None;
    }
    // 引号形式：`"x y"` / `'x y'`，连引号整体遮蔽。
    if chars[start] == '"' || chars[start] == '\'' {
        let quote = chars[start];
        let mut j = start + 1;
        while j < n {
            if chars[j] == quote && (j == start + 1 || chars[j - 1] != '\\') {
                return Some(j + 1);
            }
            j += 1;
        }
        // 没有闭合引号：消费到末尾（fail-closed，不残留密钥）。
        return Some(n);
    }
    // 值本身以 `Bearer ` 开头（`Authorization: Bearer eyJ...`）：整段消费。
    let kw = "bearer";
    if start + kw.len() <= n {
        let candidate: String = chars[start..start + kw.len()].iter().collect();
        if candidate.eq_ignore_ascii_case(kw)
            && start + kw.len() < n
            && chars[start + kw.len()].is_whitespace()
        {
            let mut j = start + kw.len();
            while j < n && chars[j].is_whitespace() {
                j += 1;
            }
            if j < n {
                return consume_bare_token(chars, j);
            }
            return Some(j);
        }
    }
    consume_bare_token(chars, start)
}

/// 裸值：消费到空白或 `, ; ) ] }` 等分隔符为止；至少消费一个字符。
fn consume_bare_token(chars: &[char], start: usize) -> Option<usize> {
    let n = chars.len();
    let mut j = start;
    while j < n && !chars[j].is_whitespace() && !matches!(chars[j], ',' | ';' | ')' | ']' | '}') {
        j += 1;
    }
    if j == start {
        None
    } else {
        Some(j)
    }
}

/// 结构化头值（Authorization/Cookie/Set-Cookie）消费到行尾或串尾：
/// 头值内部的空格、逗号、分号（Digest 参数、多对 Cookie）都属于值，
/// 一律消费，fail-closed 不残留凭据；换行符（`\n`/`\r`）留给外层原样保留。
fn consume_header_value_to_eol(chars: &[char], start: usize) -> usize {
    let n = chars.len();
    let mut j = start;
    while j < n && chars[j] != '\n' && chars[j] != '\r' {
        j += 1;
    }
    j
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_lifecycle_is_append_only() {
        let mut reg = JobRegistry::new();
        let job = reg.submit("video.job.create", "op-1", 100);
        assert_eq!(job.state, JobState::Running { percent: 0 });

        reg.progress(&job.id, 30, 101).expect("progress");
        assert_eq!(
            reg.get(&job.id).expect("job").state,
            JobState::Running { percent: 30 }
        );

        reg.finish(&job.id, json!({"job_id": "j-1"}), 102)
            .expect("finish");
        let done = reg.get(&job.id).expect("job");
        assert_eq!(done.state, JobState::Done);
        assert_eq!(done.output.as_ref().expect("output")["job_id"], "j-1");
        assert_eq!(done.updated_at, 102);
    }

    /// 进度只增不减，且被夹在 0–100。
    #[test]
    fn progress_never_goes_backwards_or_past_100() {
        let mut reg = JobRegistry::new();
        let job = reg.submit("video.job.create", "op-1", 100);
        reg.progress(&job.id, 60, 101).expect("progress");
        reg.progress(&job.id, 20, 102).expect("progress");
        assert_eq!(
            reg.get(&job.id).expect("job").state,
            JobState::Running { percent: 60 }
        );
        reg.progress(&job.id, 250, 103).expect("progress");
        assert_eq!(
            reg.get(&job.id).expect("job").state,
            JobState::Running { percent: 100 }
        );
    }

    #[test]
    fn cancelling_finished_work_is_refused_loudly() {
        let mut reg = JobRegistry::new();
        let job = reg.submit("video.job.create", "op-1", 100);
        reg.cancel(&job.id, 101).expect("cancel");
        assert_eq!(reg.get(&job.id).expect("job").state, JobState::Cancelled);

        let err = reg.cancel(&job.id, 102).unwrap_err();
        assert!(
            matches!(err, JobError::AlreadyFinished { .. }),
            "重复取消不该假装成功：{err:?}"
        );
        assert_eq!(reg.running(), 0);
    }

    /// 取消要如实说"远端没停"：不能让调用方以为作业已经终止。
    #[test]
    fn cancel_reports_that_remote_side_is_not_stopped() {
        let mut reg = JobRegistry::new();
        let job = reg.submit("video.job.create", "op-1", 100);
        let outcome = reg.cancel(&job.id, 101).expect("cancel");
        assert!(!outcome.remote_stopped);
        let payload = outcome.to_json();
        assert_eq!(payload["cancelled"], true);
        assert_eq!(payload["remote_stopped"], false);
        assert!(payload["note"].as_str().expect("note").contains("G04"));
    }

    #[test]
    fn unknown_jobs_are_reported_as_such() {
        let mut reg = JobRegistry::new();
        let err = reg.cancel("job-nope", 1).unwrap_err();
        assert_eq!(err, JobError::Unknown("job-nope".into()));
        assert!(err.to_string().contains("jobs/list"), "{err}");
    }

    /// 输出默脱敏：令牌、密码、Authorization 一律星号。
    #[test]
    fn outputs_are_redacted_before_being_stored() {
        let mut reg = JobRegistry::new();
        let job = reg.submit("video.job.create", "op-1", 100);
        reg.finish(
            &job.id,
            json!({
                "download_url": "https://x/y.mp4",
                "access_token": "wxlike-secret",
                "nested": {"Authorization": "Bearer abc", "ok": 1},
                "items": [{"password": "p"}],
            }),
            101,
        )
        .expect("finish");
        let out = reg.get(&job.id).expect("job").output.clone().expect("out");
        assert_eq!(out["access_token"], "***");
        assert_eq!(out["nested"]["Authorization"], "***");
        assert_eq!(out["items"][0]["password"], "***");
        assert_eq!(out["download_url"], "https://x/y.mp4", "非敏感字段要保留");
        assert_eq!(out["nested"]["ok"], 1);
    }

    #[test]
    fn failure_messages_are_redacted_too() {
        let mut reg = JobRegistry::new();
        let job = reg.submit("video.job.create", "op-1", 100);
        reg.fail(&job.id, "auth failed: token=abc123 expired", 101)
            .expect("fail");
        let state = reg.get(&job.id).expect("job").state.clone();
        let JobState::Failed { error } = state else {
            panic!("expected failed");
        };
        assert!(!error.contains("abc123"), "{error}");
        assert!(error.contains("***"), "{error}");
    }

    /// #655 问题 3：`Bearer <jwt>` 必须整段遮蔽，`key: value` / `key=value`
    /// 必须精确遮蔽 value（含引号形式），不能再按空格切词泄露下一词。
    #[test]
    fn bearer_and_key_value_text_are_redacted_precisely() {
        let cases: &[(&str, &[&str])] = &[
            (
                "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig",
                &["eyJ", "payload.sig"],
            ),
            ("Bearer abc.def.ghi", &["abc.def.ghi"]),
            ("token: abc123", &["abc123"]),
            ("password = \"x y\"", &["x y"]),
            ("secret=shh-value", &["shh-value"]),
            ("api_key: k-12345", &["k-12345"]),
            ("TOKEN=zzz-secret", &["zzz-secret"]),
            (
                "cookie: session=abc123; Path=/",
                &["session=abc123", "abc123"],
            ),
            ("authorization=Bearer eyJabc", &["eyJabc"]),
        ];
        for (input, leaked) in cases {
            let out = redact_text(input);
            assert!(out.contains("***"), "应被遮蔽：{input:?} → {out:?}");
            for secret in *leaked {
                assert!(
                    !out.contains(secret),
                    "敏感值泄露：{input:?} → {out:?}（含 {secret:?}）"
                );
            }
        }
        // 键名与非敏感上下文保留
        let out = redact_text("token: abc123 expired");
        assert!(out.contains("token"), "键名保留：{out}");
        assert!(out.contains("expired"), "非敏感文本保留：{out}");
        let out = redact_text("password = \"x y\"");
        assert!(out.contains("password"), "键名保留：{out}");
    }

    /// 非敏感字段（如 video_id）不得被脱敏误伤。
    #[test]
    fn non_sensitive_text_is_preserved() {
        let out = redact_text("job failed: video_id=v-123 not found");
        assert!(out.contains("v-123"), "{out}");
        assert!(out.contains("video_id"), "{out}");
        assert!(out.contains("job failed"), "{out}");
        // 裸 Bearer 关键字但无值：不 panic、不改动原文
        assert_eq!(redact_text("Bearer"), "Bearer");
    }

    /// #655 残余项 2：Authorization 任意 scheme、Cookie/Set-Cookie 整条、
    /// x-api-key/x-*-key 都必须完整脱敏；键名、分隔符与换行周边文本保留。
    #[test]
    fn auth_schemes_cookies_and_api_keys_are_fully_redacted() {
        let cases: &[(&str, &[&str])] = &[
            ("Authorization: Basic dXNlcjpwYXNz", &["dXNlcjpwYXNz"]),
            (
                "authorization: Digest username=\"u\", response=\"abc123resp\", nonce=\"n\"",
                &["abc123resp", "username=\"u\""],
            ),
            ("AUTHORIZATION: Token tok-999", &["tok-999"]),
            ("Proxy-Authorization: Negotiate YIIJg...", &["YIIJg"]),
            ("Authorization: Bearer eyJabc.def", &["eyJabc.def"]),
            (
                "Cookie: a=1; b=2; session=xyz",
                &["a=1", "b=2", "session=xyz"],
            ),
            (
                "Set-Cookie: session=abc; Path=/; HttpOnly; Expires=Wed, 21 Oct 2026 07:28:00 GMT",
                &["session=abc", "abc", "21 Oct 2026"],
            ),
            ("set-cookie: sid=zzz; Path=/", &["sid=zzz", "zzz"]),
            ("x-api-key: k-12345", &["k-12345"]),
            ("X-API-Key: \"quoted-key-9\"", &["quoted-key-9"]),
            ("X-Custom-Key: custom-secret", &["custom-secret"]),
            ("api-key: plain-key", &["plain-key"]),
            ("Authorization:   Basic   dXNl", &["dXNl"]),
            ("X-API-Key: \"k with spaces\"", &["k with spaces"]),
            // 错误文本以逗号/分号分隔时，Cookie 内部多对仍整条遮蔽。
            ("Cookie: a=1; b=2, next-field=keep", &["a=1", "b=2"]),
        ];
        for (input, leaked) in cases {
            let out = redact_text(input);
            assert!(out.contains("***"), "应被遮蔽：{input:?} → {out:?}");
            for secret in *leaked {
                assert!(
                    !out.contains(secret),
                    "敏感值泄露：{input:?} → {out:?}（含 {secret:?}）"
                );
            }
        }
        // 键名与分隔符保留。
        let out = redact_text("Authorization: Basic dXNl");
        assert!(out.contains("Authorization"), "键名保留：{out}");
        assert!(out.contains(':'), "分隔符保留：{out}");
        let out = redact_text("Cookie: a=1; b=2");
        assert!(out.contains("Cookie"), "键名保留：{out}");
        // 换行边界：Cookie 值消费到行尾，下一行非敏感文本保留。
        let out = redact_text("Cookie: a=1; b=2\nnext-line: keep");
        assert!(!out.contains("a=1"), "{out}");
        assert!(
            out.contains("next-line: keep"),
            "换行后的非敏感文本保留：{out}"
        );
        // 既有裸 Bearer 回归。
        assert_eq!(redact_text("Bearer eyJabc"), "***");
        // 非敏感文本回归：video_id 等不得误伤。
        let out = redact_text("job failed: video_id=v-123 not found");
        assert!(out.contains("v-123") && out.contains("video_id"), "{out}");
    }

    /// JSON Value 脱敏同步覆盖新键名与嵌在字符串值里的头文本。
    #[test]
    fn json_redaction_covers_api_keys_and_embedded_header_text() {
        let value = json!({
            "X-API-Key": "k-1",
            "x-custom-key": "k-2",
            "Proxy-Authorization": "Basic dXNl",
            "Set-Cookie": "a=1; b=2",
            "nested": {"Authorization": "Bearer eyJ"},
            "error": "Authorization: Basic dXNlcjpwYXNz",
            "ok": 1,
            "download_url": "https://x/y.mp4",
        });
        let out = redact(&value);
        assert_eq!(out["X-API-Key"], "***");
        assert_eq!(out["x-custom-key"], "***");
        assert_eq!(out["Proxy-Authorization"], "***");
        assert_eq!(out["Set-Cookie"], "***");
        assert_eq!(out["nested"]["Authorization"], "***");
        let err = out["error"].as_str().expect("error 字符串");
        assert!(!err.contains("dXNlcjpwYXNz"), "{err}");
        assert!(err.contains("***"), "{err}");
        assert_eq!(out["ok"], 1, "非敏感字段保留");
        assert_eq!(out["download_url"], "https://x/y.mp4", "非敏感字符串保留");
    }

    /// 账本有界：超过容量淘汰最旧记录，submit 不失败。
    #[test]
    fn job_registry_is_bounded_and_evicts_oldest() {
        let mut reg = JobRegistry::with_capacity(3);
        let j1 = reg.submit("video.job.create", "op-1", 100);
        let j2 = reg.submit("video.job.create", "op-2", 101);
        let j3 = reg.submit("video.job.create", "op-3", 102);
        assert_eq!(reg.list().len(), 3);

        let j4 = reg.submit("video.job.create", "op-4", 103);
        assert_eq!(reg.list().len(), 3, "账本必须有界");
        assert!(reg.get(&j1.id).is_none(), "最旧作业应被淘汰");
        assert!(reg.get(&j2.id).is_some());
        assert!(reg.get(&j3.id).is_some());
        assert!(reg.get(&j4.id).is_some());
    }

    /// 淘汰优先选已终态作业，保留仍在运行的账本记录。
    #[test]
    fn job_registry_prefers_evicting_terminal_jobs() {
        let mut reg = JobRegistry::with_capacity(2);
        let running = reg.submit("video.job.create", "op-r", 100);
        let done = reg.submit("video.job.create", "op-d", 101);
        reg.finish(&done.id, json!({"ok": 1}), 102).expect("finish");

        let third = reg.submit("video.job.create", "op-3", 103);
        assert!(reg.get(&done.id).is_none(), "优先淘汰终态作业");
        assert!(reg.get(&running.id).is_some(), "运行中作业保留");
        assert!(reg.get(&third.id).is_some());
        assert_eq!(reg.list().len(), 2);
    }
}
