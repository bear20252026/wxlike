//! Mini-app host: one lifecycle and one budget ledger per launched app.
//!
//! The host owns *policy*; the platform shell owns the actual WebView/iframe.
//! Desktop and mobile receive a per-app data directory and custom scheme,
//! the web target receives a unique origin plus a sandboxed iframe. Guest
//! code never receives the host session token or the main IPC surface.

pub mod budget;
pub mod profile;

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use wxlike_dpage::Page;

use crate::engine::{EngineLimits, BRIDGE_BUDGET_ERROR_MARKER};
use crate::Container;
use budget::{BudgetLedger, BudgetLimits};
use profile::{DeviceTarget, IsolationProfile};

#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
pub enum HostError {
    #[error("invalid app id")]
    BadAppId,
    #[error("invalid storage key")]
    BadStorageKey,
    #[error("host is {0}, expected {1}")]
    InvalidState(&'static str, &'static str),
    #[error("budget exceeded: {0}")]
    BudgetExceeded(&'static str),
    #[error("guest error: {0}")]
    Guest(String),
    #[error("wasm version {0} is not on the patched allowlist")]
    WasmVersionNotAllowed(String),
    #[error("page could not be loaded: {0}")]
    Load(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostState {
    Running,
    Paused,
    Terminated,
}

impl HostState {
    pub fn as_str(self) -> &'static str {
        match self {
            HostState::Running => "running",
            HostState::Paused => "paused",
            HostState::Terminated => "terminated",
        }
    }
}

#[derive(Debug)]
pub struct MiniHost {
    profile: IsolationProfile,
    budgets: BudgetLedger,
    state: HostState,
    session_id: String,
}

impl MiniHost {
    pub fn launch(
        target: DeviceTarget,
        app_id: &str,
        limits: BudgetLimits,
    ) -> Result<Self, HostError> {
        let profile = IsolationProfile::new(target, app_id)?;
        Ok(Self {
            profile,
            budgets: BudgetLedger::new(limits),
            state: HostState::Running,
            session_id: new_session_id(),
        })
    }

    pub fn launch_default(target: DeviceTarget, app_id: &str) -> Result<Self, HostError> {
        Self::launch(target, app_id, default_limits(target))
    }

    pub fn state(&self) -> HostState {
        self.state
    }

    pub fn profile(&self) -> &IsolationProfile {
        &self.profile
    }

    pub fn budgets(&self) -> &BudgetLedger {
        &self.budgets
    }

    pub fn budgets_mut(&mut self) -> &mut BudgetLedger {
        &mut self.budgets
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn pause(&mut self) -> Result<(), HostError> {
        self.require_state(HostState::Running)?;
        self.state = HostState::Paused;
        Ok(())
    }

    pub fn resume(&mut self) -> Result<(), HostError> {
        self.require_state(HostState::Paused)?;
        self.state = HostState::Running;
        Ok(())
    }

    pub fn terminate(&mut self) -> Result<(), HostError> {
        if self.state == HostState::Terminated {
            return Err(HostError::InvalidState("terminated", "running"));
        }
        self.state = HostState::Terminated;
        Ok(())
    }

    /// Run the page lifecycle under the launch budget.
    ///
    /// * an infinite loop trips Boa's iteration limit **during execution** and
    ///   terminates the host; deep recursion/stack limits likewise fire in-engine;
    /// * wxhost bridge calls are metered **during execution** and trip the
    ///   `bridge calls` budget;
    /// * a payload/page larger than the memory budget is refused before eval;
    /// * the wall-clock duration budget is enforced by a watchdog worker thread
    ///   (`recv_timeout`): the caller is released at the deadline with
    ///   `duration` instead of blocking until the script finishes;
    /// * CPU/duration ledger charges remain as defense-in-depth after the call.
    pub fn run(&mut self, page: &Page, payload: &str) -> Result<String, HostError> {
        let mut storage = std::collections::BTreeMap::new();
        self.run_persisted(page, payload, &mut storage)
    }

    /// Run the page lifecycle with the app's saved storage restored before
    /// the run and snapshotted back afterwards, so a relaunch sees data the
    /// previous run wrote.
    pub fn run_persisted(
        &mut self,
        page: &Page,
        payload: &str,
        storage: &mut std::collections::BTreeMap<String, String>,
    ) -> Result<String, HostError> {
        self.require_state(HostState::Running)?;
        // 执行前预留：页面文件 + 本次 payload（旧实现只计页面文件，payload 可无限大）。
        let page_bytes: u64 = page.files.values().map(|f| f.len() as u64).sum();
        let payload_bytes = payload.len() as u64;
        let reserved = page_bytes.saturating_add(payload_bytes);
        if let Err(err) = self.budgets.reserve_memory(reserved) {
            self.state = HostState::Terminated;
            return Err(err);
        }
        let limits = self.budgets.limits();
        let engine_limits = EngineLimits {
            // 桥调用预算从宿主 BudgetLimits 接线到引擎 native 入口（执行期硬中断）。
            bridge_calls: Some(limits.bridge_calls),
            ..EngineLimits::default()
        };
        let started = Instant::now();
        let page = page.clone();
        let payload = payload.to_string();
        let seed_storage = storage.clone();
        // 看门狗：guest 在独立工作线程执行，调用方按墙钟预算等待；超时立即返回
        // `duration` 并终止 host。Rust 无法安全杀死线程，超时后线程 detach，但其
        // 纯 JS 循环由 Boa loop/recursion/stack 上限与桥调用预算在执行期中断，
        // 不会无限占用 CPU（#669 MEDIUM #16 诚实方案：隔离执行线程 + 可计量预算）。
        let outcome = run_with_watchdog(
            move || -> Result<(String, std::collections::BTreeMap<String, String>), HostError> {
                let mut container = Container::load_with_limits(page, seed_storage, engine_limits)
                    .map_err(|e| HostError::Load(e.to_string()))?;
                let result = container.start(&payload);
                let final_storage = container.storage();
                match result {
                    Ok(title) => Ok((title, final_storage)),
                    Err(err) => {
                        // 完整错误链，使 "loop iteration limit" 能穿过
                        // Container::start 加的 "eval entry script" 上下文。
                        let message = format!("{err:#}");
                        let lower = message.to_lowercase();
                        if lower.contains("iteration") {
                            Err(HostError::BudgetExceeded("cpu"))
                        } else if message.contains(BRIDGE_BUDGET_ERROR_MARKER) {
                            Err(HostError::BudgetExceeded("bridge calls"))
                        } else {
                            Err(HostError::Guest(message))
                        }
                    }
                }
            },
            Duration::from_millis(limits.duration_millis.max(1)),
        );
        let elapsed = started.elapsed().as_millis().max(1) as u64;
        match outcome {
            Ok((title, final_storage)) => {
                *storage = final_storage;
                if let Err(err) = self.budgets.charge_cpu(elapsed) {
                    self.state = HostState::Terminated;
                    return Err(err);
                }
                if let Err(err) = self.budgets.charge_duration(elapsed) {
                    self.state = HostState::Terminated;
                    return Err(err);
                }
                Ok(title)
            }
            Err(HostError::BudgetExceeded("duration")) => {
                self.state = HostState::Terminated;
                Err(HostError::BudgetExceeded("duration"))
            }
            Err(err) => {
                // 与旧实现一致：先记 CPU/时长账（记账超限显式上抛，不吞错），
                // 再按 guest/预算错误类型决定是否终止宿主。
                if let Err(charge_err) = self.budgets.charge_cpu(elapsed) {
                    self.state = HostState::Terminated;
                    return Err(charge_err);
                }
                if let Err(charge_err) = self.budgets.charge_duration(elapsed) {
                    self.state = HostState::Terminated;
                    return Err(charge_err);
                }
                if matches!(err, HostError::BudgetExceeded(_)) {
                    self.state = HostState::Terminated;
                }
                Err(err)
            }
        }
    }

    fn require_state(&self, expected: HostState) -> Result<(), HostError> {
        if self.state == expected {
            Ok(())
        } else {
            Err(HostError::InvalidState(
                self.state.as_str(),
                expected.as_str(),
            ))
        }
    }
}

fn default_limits(target: DeviceTarget) -> BudgetLimits {
    match target {
        DeviceTarget::Desktop => BudgetLimits::desktop(),
        DeviceTarget::Web => BudgetLimits::web(),
        DeviceTarget::Ios | DeviceTarget::Android => BudgetLimits::mobile(),
    }
}

fn new_session_id() -> String {
    use rand::RngCore as _;
    let mut nonce = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut nonce);
    hex::encode(nonce)
}

/// 在独立工作线程执行 guest 运行，调用方按墙钟预算等待（#669 MEDIUM #16）。
///
/// * 工作线程在超时前完成 → 返回其 `Result`；
/// * `recv_timeout` 超时 → `HostError::BudgetExceeded("duration")`，调用方立即
///   释放，不被挂起脚本拖垮；
/// * 工作线程 panic / 通道断开 → `HostError::Load`（显式失败，不静默成功）。
///
/// 超时后不 join 工作线程（Rust 无安全杀线程手段）：线程 detach，guest 纯 JS
/// 循环由 Boa loop/recursion/stack 与桥调用预算在执行期中断；这是依赖冻结下
/// 诚实的"隔离执行线程 + 可计量预算"方案。
fn run_with_watchdog<F, T>(work: F, timeout: Duration) -> Result<T, HostError>
where
    F: FnOnce() -> Result<T, HostError> + Send + 'static,
    T: Send + 'static,
{
    let (tx, rx) = mpsc::channel();
    let _worker = thread::spawn(move || {
        // 调用方可能已在超时后返回并 drop 接收端；此时结果无处投递，属预期的
        // detach 丢弃，显式 match 记录而非静默 `let _ =` 吞错。
        match tx.send(work()) {
            Ok(()) => {}
            Err(_) => {
                // 接收端已随超时调用方释放；看门狗线程正常结束，无需上抛。
            }
        }
    });
    match rx.recv_timeout(timeout) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(HostError::BudgetExceeded("duration")),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(HostError::Load(
            "guest worker exited without a result".to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watchdog_releases_caller_after_wall_clock_budget() {
        // 确定性验证看门狗：工作线程 sleep 远超超时，调用方在超时点被释放，
        // 而不是阻塞到工作线程结束。
        let result = run_with_watchdog(
            || {
                std::thread::sleep(Duration::from_millis(200));
                Ok(())
            },
            Duration::from_millis(20),
        );
        assert_eq!(result.unwrap_err(), HostError::BudgetExceeded("duration"));
    }

    #[test]
    fn watchdog_returns_worker_result_when_fast() {
        let result = run_with_watchdog(|| Ok(42u32), Duration::from_secs(5)).unwrap();
        assert_eq!(result, 42);
    }

    #[test]
    fn lifecycle_transitions_are_strict() {
        let mut host = MiniHost::launch_default(DeviceTarget::Desktop, "app.one").unwrap();
        assert_eq!(host.state(), HostState::Running);
        host.pause().unwrap();
        assert_eq!(host.state(), HostState::Paused);
        assert_eq!(
            host.pause().unwrap_err(),
            HostError::InvalidState("paused", "running")
        );
        host.resume().unwrap();
        host.terminate().unwrap();
        assert_eq!(
            host.terminate().unwrap_err(),
            HostError::InvalidState("terminated", "running")
        );
    }

    #[test]
    fn sessions_are_unique_per_launch() {
        let a = MiniHost::launch_default(DeviceTarget::Web, "app.one").unwrap();
        let b = MiniHost::launch_default(DeviceTarget::Web, "app.one").unwrap();
        assert_ne!(a.session_id(), b.session_id());
        assert_eq!(a.session_id().len(), 32);
    }

    #[test]
    fn invalid_app_ids_are_refused() {
        for bad in ["", "../evil", "-app", ".app", "app/one"] {
            assert_eq!(
                MiniHost::launch_default(DeviceTarget::Desktop, bad).unwrap_err(),
                HostError::BadAppId
            );
        }
    }
}
