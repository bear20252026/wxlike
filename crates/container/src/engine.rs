//! Boa-backed engine with the `wxhost` bridge installed.
//!
//! Bridge state is **per engine instance** and held in a thread-local registry
//! keyed by a process-wide engine id. Boa `NativeFunction` only accepts `Copy`
//! closures / fn pointers in 0.20, so the native `wxhost` functions route to
//! the currently-active engine's state through an active-id stack. This fixes
//! the old single `thread_local!` slot being shared (and reset) by multiple
//! engines on the same thread, which cross-contaminated logs/title/storage
//! (issue #638 P1-8).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

use boa_engine::object::ObjectInitializer;
use boa_engine::property::Attribute;
use boa_engine::{Context, JsResult, JsValue, NativeFunction, Source};

use crate::bridge::BridgeState;

static NEXT_ENGINE_ID: AtomicU64 = AtomicU64::new(1);

/// 同一线程上所有存活引擎的桥状态，以及当前正在执行 JS 的引擎 id 栈。
#[derive(Default)]
struct EngineRegistry {
    states: HashMap<u64, BridgeState>,
    active: Vec<u64>,
}

thread_local! {
    static REGISTRY: RefCell<EngineRegistry> = RefCell::new(EngineRegistry::default());
}

/// 一次 `eval`/`call_global` 期间把本引擎 id 压入活动栈，结束（含 panic 展开）弹出。
struct ActiveGuard {
    id: u64,
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        REGISTRY.with(|r| {
            let mut reg = r.borrow_mut();
            if reg.active.last() == Some(&self.id) {
                reg.active.pop();
            }
        });
    }
}

pub struct BoaEngine {
    ctx: Context,
    id: u64,
    /// 桥安装失败时保留原因，后续 `eval`/`call_global` fail-closed；
    /// 构造器不 panic，让调用方能按普通页面错误处理。
    bridge_error: Option<String>,
}

impl Drop for BoaEngine {
    fn drop(&mut self) {
        REGISTRY.with(|r| {
            r.borrow_mut().states.remove(&self.id);
        });
    }
}

/// AR-4/H-7 (audit round 4): page packages are untrusted code. Without a
/// loop bound, `while (true) {}` in any page freezes the host thread
/// forever — the desktop app, or whatever process embeds this container.
/// The budget is per loop; pages that legitimately iterate a data grid stay
/// far below it. Recursion/stack caps are Boa's defaults (512 / 10k frames).
pub const LOOP_ITERATION_LIMIT: u64 = 1_000_000;

/// Maximum retained log lines per bridge.
pub const MAX_LOG_LINES: usize = 256;
/// Maximum UTF-8 bytes retained for a log line, including separators.
pub const MAX_LOG_LINE_BYTES: usize = 4 * 1024;
/// 单引擎 wxhost 存储的键数上限（防 guest 无限写内存，issue #638 P1-8）。
pub const MAX_STORAGE_KEYS: usize = 512;
/// 单个存储值的 UTF-8 字节上限。
pub const MAX_STORAGE_VALUE_BYTES: usize = 64 * 1024;
/// 单引擎存储总字节上限（远低于宿主 8–16 MiB 持久化预算）。
pub const MAX_STORAGE_TOTAL_BYTES: usize = 1024 * 1024;
/// 单个页面标题的 UTF-8 字节上限（防 guest 借 `setTitle` 无限占用宿主内存）。
pub const MAX_TITLE_BYTES: usize = 1024;
/// 显式递归深度上限：循环迭代限制不覆盖深层递归，这里兜底防栈溢出。
pub const RECURSION_LIMIT: usize = 512;
/// 显式 VM 栈大小上限（Boa 默认 10k，显式设置以防默认值漂移）。
pub const STACK_SIZE_LIMIT: usize = 10_000;

/// Host/native globals that must never be reachable from guest JS. The
/// engine only installs the `wxhost` bridge (log/title/storage/now); there is
/// deliberately no filesystem passthrough, no Node/Deno/Bun runtime and no
/// raw native handle. The list is the fail-closed assertion run at
/// construction: if a future Boa default or dependency injects one of these,
/// the engine marks itself unusable instead of silently exposing it.
pub const FORBIDDEN_GLOBALS: &[&str] = &[
    "require",
    "module",
    "exports",
    "process",
    "Deno",
    "Bun",
    "NodeJS",
    "fs",
    "child_process",
    "nativeHandle",
    "__wxNative",
    "wxNative",
];

impl Default for BoaEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl BoaEngine {
    /// New engine whose guest storage starts from a snapshot. Relaunches use
    /// this to restore the app's saved data; the engine still owns the only
    /// writable copy while guest code runs.
    pub fn with_seed_storage(storage: BTreeMap<String, String>) -> Self {
        let engine = Self::new();
        engine.set_storage(storage);
        engine
    }

    pub fn new() -> Self {
        let id = NEXT_ENGINE_ID.fetch_add(1, Ordering::Relaxed);
        REGISTRY.with(|r| {
            r.borrow_mut().states.insert(id, BridgeState::default());
        });
        let mut ctx = Context::default();
        ctx.runtime_limits_mut()
            .set_loop_iteration_limit(LOOP_ITERATION_LIMIT);
        ctx.runtime_limits_mut()
            .set_recursion_limit(RECURSION_LIMIT);
        ctx.runtime_limits_mut()
            .set_stack_size_limit(STACK_SIZE_LIMIT);
        let bridge_error = install_bridge(&mut ctx).err().map(|e| e.to_string());
        let mut engine = Self {
            ctx,
            id,
            bridge_error,
        };
        // Fail closed: a forbidden host global present at construction makes
        // the engine unusable rather than exposing a filesystem/native handle.
        if let Err(err) = engine.ensure_converged() {
            engine.bridge_error = Some(err.to_string());
        }
        engine
    }

    fn set_storage(&self, storage: BTreeMap<String, String>) {
        REGISTRY.with(|r| {
            if let Some(state) = r.borrow_mut().states.get_mut(&self.id) {
                state.storage = storage;
            }
        });
    }

    /// 把本引擎压入活动栈；返回的 guard 结束时弹出。
    fn push_active(&self) -> ActiveGuard {
        REGISTRY.with(|r| r.borrow_mut().active.push(self.id));
        ActiveGuard { id: self.id }
    }

    /// Names of forbidden host/native globals currently reachable from guest
    /// JS. Empty means the capability surface is converged to `wxhost`.
    pub fn forbidden_globals(&mut self) -> Vec<String> {
        let mut found = Vec::new();
        for name in FORBIDDEN_GLOBALS {
            let Ok(value) = self
                .ctx
                .global_object()
                .get(boa_engine::JsString::from(*name), &mut self.ctx)
            else {
                continue;
            };
            if !value.is_undefined() {
                found.push((*name).to_string());
            }
        }
        found
    }

    /// Assert the sandbox exposes no filesystem passthrough or native handle.
    pub fn ensure_converged(&mut self) -> anyhow::Result<()> {
        let found = self.forbidden_globals();
        if found.is_empty() {
            Ok(())
        } else {
            Err(anyhow::anyhow!(
                "sandbox capability convergence failed: forbidden globals present: {}",
                found.join(", ")
            ))
        }
    }

    pub fn eval(&mut self, code: &str) -> anyhow::Result<String> {
        self.ensure_bridge()?;
        let _guard = self.push_active();
        let value = self
            .ctx
            .eval(Source::from_bytes(code.as_bytes()))
            .map_err(|e| anyhow::Error::msg(e.to_string()))?;
        Ok(dump(&value, &mut self.ctx))
    }

    fn ensure_bridge(&self) -> anyhow::Result<()> {
        if let Some(err) = &self.bridge_error {
            anyhow::bail!("wxhost bridge unavailable: {err}");
        }
        Ok(())
    }

    pub fn call_global(
        &mut self,
        name: &str,
        args_json: &[serde_json::Value],
    ) -> anyhow::Result<String> {
        self.ensure_bridge()?;
        // 必须先把本引擎压入活动栈，再取全局属性/调用：属性访问（可能触发
        // getter）与函数调用期间，wxhost 桥都要路由到本引擎（issue #653 问题 8）。
        let _guard = self.push_active();
        // AR-4/M-3 (audit round 4): never build JS source from the name or
        // the args. `format!("{name}({args})")` + eval meant a crafted name
        // (or an arg containing `)` / quotes) executed attacker-controlled
        // JS. The name is now only a property lookup; the args are values,
        // never code.
        let func = self
            .ctx
            .global_object()
            .get(boa_engine::JsString::from(name), &mut self.ctx)
            .map_err(|e| anyhow::Error::msg(e.to_string()))?;
        let callable = func
            .as_callable()
            .ok_or_else(|| anyhow::anyhow!("global '{name}' is not a function"))?;
        let mut js_args = Vec::with_capacity(args_json.len());
        for a in args_json {
            js_args.push(
                JsValue::from_json(a, &mut self.ctx)
                    .map_err(|e| anyhow::Error::msg(e.to_string()))?,
            );
        }
        let value = callable
            .call(&JsValue::undefined(), &js_args, &mut self.ctx)
            .map_err(|e| anyhow::Error::msg(e.to_string()))?;
        Ok(dump(&value, &mut self.ctx))
    }

    pub fn title(&self) -> String {
        REGISTRY.with(|r| {
            r.borrow()
                .states
                .get(&self.id)
                .map(|s| s.title.clone())
                .unwrap_or_default()
        })
    }

    pub fn logs(&self) -> Vec<String> {
        REGISTRY.with(|r| {
            r.borrow()
                .states
                .get(&self.id)
                .map(|s| s.logs.iter().cloned().collect())
                .unwrap_or_default()
        })
    }

    /// Consume pending log lines without cloning their contents.
    pub fn drain_logs(&self) -> Vec<String> {
        REGISTRY.with(|r| {
            r.borrow_mut()
                .states
                .get_mut(&self.id)
                .map(|s| s.logs.drain(..).collect())
                .unwrap_or_default()
        })
    }

    pub fn storage(&self) -> BTreeMap<String, String> {
        REGISTRY.with(|r| {
            r.borrow()
                .states
                .get(&self.id)
                .map(|s| s.storage.clone())
                .unwrap_or_default()
        })
    }
}

/// 路由到当前活动引擎的桥状态；JS 执行期间活动栈必非空。
fn active_state<R>(f: impl FnOnce(&mut BridgeState) -> R) -> Option<R> {
    REGISTRY.with(|r| {
        let mut reg = r.borrow_mut();
        let id = *reg.active.last()?;
        reg.states.get_mut(&id).map(f)
    })
}

fn log_line(args: &[JsValue], ctx: &mut Context) -> String {
    let mut line = String::with_capacity(MAX_LOG_LINE_BYTES);
    for arg in args {
        if !line.is_empty() && line.len() < MAX_LOG_LINE_BYTES {
            line.push(' ');
        }
        let remaining = MAX_LOG_LINE_BYTES - line.len();
        if remaining == 0 {
            break;
        }
        let text = dump(arg, ctx);
        let mut end = remaining.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        line.push_str(&text[..end]);
    }
    line
}

fn install_bridge(ctx: &mut Context) -> JsResult<()> {
    let obj = ObjectInitializer::new(ctx)
        .function(
            NativeFunction::from_fn_ptr(wx_log),
            boa_engine::js_string!("log"),
            0,
        )
        .function(
            NativeFunction::from_fn_ptr(wx_set_title),
            boa_engine::js_string!("setTitle"),
            1,
        )
        .function(
            NativeFunction::from_fn_ptr(wx_store_set),
            boa_engine::js_string!("storeSet"),
            2,
        )
        .function(
            NativeFunction::from_fn_ptr(wx_store_get),
            boa_engine::js_string!("storeGet"),
            1,
        )
        .function(
            NativeFunction::from_fn_ptr(wx_now_ms),
            boa_engine::js_string!("nowMs"),
            0,
        )
        .build();
    ctx.register_global_property(boa_engine::js_string!("wxhost"), obj, Attribute::all())?;
    Ok(())
}

fn wx_log(_this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let line = log_line(args, ctx);
    active_state(|state| {
        if state.logs.len() >= MAX_LOG_LINES {
            state.logs.pop_front();
        }
        state.logs.push_back(line);
    });
    Ok(JsValue::undefined())
}

fn wx_set_title(_this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    if let Some(v) = args.first() {
        let t = v.to_string(ctx)?.to_std_string_escaped();
        // 超长标题 fail-closed：不写入（保留旧标题），避免无界字符串进入宿主状态。
        if t.len() <= MAX_TITLE_BYTES {
            active_state(|state| state.title = t);
        }
    }
    Ok(JsValue::undefined())
}

/// 计算写入 `key/val` 后存储的总字节数（**key 与 value 都计入**）；算术溢出返回 `None`。
///
/// 旧实现只累加 `val.len()`，超长 key（配极小 value）可绕过 1 MiB 总上限
/// （issue #653 问题 8）。更新已有 key 时 key 字节不变、仅替换旧 value；
/// 新增 key 时把 key 与 value 一并加入。
fn projected_storage_total(
    storage: &BTreeMap<String, String>,
    key: &str,
    val_len: usize,
) -> Option<usize> {
    let mut total: usize = 0;
    for (k, v) in storage {
        let entry = k.len().checked_add(v.len())?;
        total = total.checked_add(entry)?;
    }
    if let Some(old_val) = storage.get(key) {
        total.checked_sub(old_val.len())?.checked_add(val_len)
    } else {
        total.checked_add(key.len())?.checked_add(val_len)
    }
}

fn wx_store_set(_this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = match args.first() {
        Some(v) => v.to_string(ctx)?.to_std_string_escaped(),
        None => return Ok(JsValue::undefined()),
    };
    let val = match args.get(1) {
        Some(v) => v.to_string(ctx)?.to_std_string_escaped(),
        None => return Ok(JsValue::undefined()),
    };
    active_state(|state| {
        // 容量守卫：键数、单值字节、总字节任一超限即拒绝写入（fail-closed，不插入），
        // 防止 guest 借 wxhost 桥无限占用宿主内存（issue #638 P1-8）。
        if !state.storage.contains_key(&key) && state.storage.len() >= MAX_STORAGE_KEYS {
            return;
        }
        if val.len() > MAX_STORAGE_VALUE_BYTES {
            return;
        }
        // 总字节必须把 key.len() 一并计入（旧实现只计 val.len()，超长 key 可绕过
        // 1 MiB 上限）；checked_add 防溢出，溢出即拒绝（fail-closed）。
        let Some(new_total) = projected_storage_total(&state.storage, &key, val.len()) else {
            return;
        };
        if new_total > MAX_STORAGE_TOTAL_BYTES {
            return;
        }
        state.storage.insert(key, val);
    });
    Ok(JsValue::undefined())
}

fn wx_store_get(_this: &JsValue, args: &[JsValue], ctx: &mut Context) -> JsResult<JsValue> {
    let key = match args.first() {
        Some(v) => v.to_string(ctx)?.to_std_string_escaped(),
        None => return Ok(JsValue::undefined()),
    };
    let stored = active_state(|state| state.storage.get(&key).cloned()).flatten();
    Ok(match stored {
        Some(v) => JsValue::from(boa_engine::JsString::from(v)),
        None => JsValue::undefined(),
    })
}

fn wx_now_ms(_this: &JsValue, _args: &[JsValue], _ctx: &mut Context) -> JsResult<JsValue> {
    Ok(JsValue::from(now_ms() as f64))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn dump(value: &JsValue, ctx: &mut Context) -> String {
    match value {
        JsValue::Undefined => "undefined".into(),
        JsValue::Null => "null".into(),
        _ => value
            .to_string(ctx)
            .map(|s| s.to_std_string_escaped())
            .unwrap_or_else(|_| "<unprintable>".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_bursts_keep_only_the_latest_bounded_lines() {
        let mut eng = BoaEngine::new();
        eng.eval("for (let i = 0; i < 10000; i++) { wxhost.log(i); }")
            .unwrap();
        let logs = eng.logs();
        assert_eq!(logs.len(), MAX_LOG_LINES);
        assert_eq!(logs.first().unwrap(), "9744");
        assert_eq!(logs.last().unwrap(), "9999");
        assert_eq!(eng.drain_logs(), logs);
        assert!(eng.logs().is_empty());
    }

    #[test]
    fn long_unicode_log_lines_are_truncated_on_character_boundaries() {
        let mut eng = BoaEngine::new();
        eng.eval("wxhost.log('汉'.repeat(10000), 'must not grow');")
            .unwrap();
        let logs = eng.logs();
        assert_eq!(logs.len(), 1);
        assert!(logs[0].len() <= MAX_LOG_LINE_BYTES);
        assert!(logs[0].starts_with('汉'));
        assert!(!logs[0].contains("must not grow"));
    }

    #[test]
    fn bridge_log_and_title() {
        let mut eng = BoaEngine::new();
        eng.eval("wxhost.log('a', 1, true);").unwrap();
        eng.eval("wxhost.setTitle('My Page');").unwrap();
        assert_eq!(eng.logs(), vec!["a 1 true"]);
        assert_eq!(eng.title(), "My Page");
    }

    #[test]
    fn storage_roundtrip() {
        let mut eng = BoaEngine::new();
        eng.eval("wxhost.storeSet('k','v');").unwrap();
        let got: String = eng.eval("wxhost.storeGet('k')").unwrap();
        assert_eq!(got, "v");
    }

    #[test]
    fn fresh_engine_resets_state() {
        let _ = BoaEngine::new(); // pollute
        let mut eng = BoaEngine::new();
        eng.eval("wxhost.log('only this');").unwrap();
        assert_eq!(eng.logs(), vec!["only this"]);
    }

    #[test]
    fn lifecycle_call() {
        let mut eng = BoaEngine::new();
        eng.eval(
            "globalThis.onLoad = function(p){ wxhost.log('load', p); };
             globalThis.onShow = function(){ wxhost.log('show'); };",
        )
        .unwrap();
        eng.call_global("onLoad", &[serde_json::Value::String("payload".into())])
            .unwrap();
        eng.call_global("onShow", &[]).unwrap();
        assert_eq!(eng.logs(), vec!["load payload", "show"]);
    }

    #[test]
    fn multiple_engines_on_one_thread_are_isolated() {
        let mut a = BoaEngine::new();
        let mut b = BoaEngine::new();
        a.eval("wxhost.log('from-a');").unwrap();
        b.eval("wxhost.log('from-b');").unwrap();
        assert_eq!(a.logs(), vec!["from-a"]);
        assert_eq!(b.logs(), vec!["from-b"]);

        a.eval("wxhost.setTitle('A');").unwrap();
        assert_eq!(a.title(), "A");
        assert_eq!(b.title(), "");

        b.eval("wxhost.storeSet('k','v');").unwrap();
        assert!(!a.storage().contains_key("k"), "a 的存储不被 b 污染");
        assert_eq!(b.storage().get("k").map(String::as_str), Some("v"));
    }

    #[test]
    fn storage_is_bounded_by_key_count_and_value_bytes() {
        let mut eng = BoaEngine::new();
        for i in 0..MAX_STORAGE_KEYS + 10 {
            eng.eval(&format!("wxhost.storeSet('k{i}', 'v');")).unwrap();
        }
        assert_eq!(eng.storage().len(), MAX_STORAGE_KEYS);

        // 超过单值字节上限的写入必须被拒绝（不插入）。
        let big = "x".repeat(MAX_STORAGE_VALUE_BYTES + 1);
        eng.eval(&format!("wxhost.storeSet('big', '{big}');"))
            .unwrap();
        assert!(!eng.storage().contains_key("big"));
    }

    /// 总字节上限必须把 key.len() 计入：超长 key 配极小 value 也不能绕过 1 MiB。
    #[test]
    fn storage_total_counts_key_bytes_toward_limit() {
        let mut eng = BoaEngine::new();
        let key_len = MAX_STORAGE_TOTAL_BYTES - 10;
        let expected_key = "k".repeat(key_len);
        // key ≈ 1 MiB - 10，value 100 字节：合计超过 1 MiB；旧实现只计 value 会放行。
        eng.eval(&format!(
            "wxhost.storeSet('k'.repeat({key_len}), 'v'.repeat(100));"
        ))
        .unwrap();
        assert!(
            !eng.storage().contains_key(&expected_key),
            "key 字节必须计入总上限，超长 key 不得写入"
        );

        // 短 key + 小 value 在预算内正常写入。
        eng.eval("wxhost.storeSet('ok', 'v');").unwrap();
        assert_eq!(eng.storage().get("ok").map(String::as_str), Some("v"));
    }

    /// setTitle 必须有长度上限：超长拒绝并保留旧标题，恰好上限接受。
    #[test]
    fn title_is_bounded_by_max_bytes() {
        let mut eng = BoaEngine::new();
        eng.eval("wxhost.setTitle('before');").unwrap();

        let too_long = "x".repeat(MAX_TITLE_BYTES + 1);
        eng.eval(&format!("wxhost.setTitle('{too_long}');"))
            .unwrap();
        assert_eq!(eng.title(), "before", "超长标题必须被拒绝且保留旧标题");

        let exact = "y".repeat(MAX_TITLE_BYTES);
        eng.eval(&format!("wxhost.setTitle('{exact}');"))
            .unwrap();
        assert_eq!(eng.title(), exact, "恰好上限的标题应被接受");
    }

    /// call_global 必须在取全局属性之前压入活动引擎栈：属性 getter 内调用
    /// wxhost 桥时也必须路由到本引擎（issue #653 问题 8）。
    #[test]
    fn call_global_pushes_active_before_property_lookup() {
        let mut eng = BoaEngine::new();
        eng.eval(
            "Object.defineProperty(globalThis, 'probe', { \
             get() { wxhost.log('getter-ran'); return 1; }, configurable: true });",
        )
        .unwrap();

        // getter 在属性读取阶段同步执行；返回值非函数，call_global 随后报错，
        // 但 getter 内的 wxhost.log 必须已经落到本引擎。
        assert!(eng.call_global("probe", &[]).is_err());
        assert!(
            eng.logs().iter().any(|l| l.contains("getter-ran")),
            "getter 内的 wxhost 桥调用必须路由到本引擎: {:?}",
            eng.logs()
        );
    }
}
