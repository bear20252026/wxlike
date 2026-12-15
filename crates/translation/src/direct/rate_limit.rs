//! 本地简单限流（滑动窗口，防误触上游 429）。

use std::collections::VecDeque;
use std::sync::Mutex;

use super::error::{DirectErrorCode, DirectTranslationError};

/// 进程内滑动窗口限流器。默认 30 次/分钟；窗口与上限可配，测试注入 `now_ms`。
pub struct LocalRateLimiter {
    max_per_window: u32,
    window_ms: i64,
    hits: Mutex<VecDeque<i64>>,
}

impl LocalRateLimiter {
    pub fn new(max_per_window: u32, window_ms: i64) -> Self {
        Self {
            max_per_window: max_per_window.max(1),
            window_ms: window_ms.max(1),
            hits: Mutex::new(VecDeque::new()),
        }
    }

    /// 记录一次请求；超过窗口上限返回 [`DirectErrorCode::RateLimited`]。
    pub fn check_at(&self, now_ms: i64) -> Result<(), DirectTranslationError> {
        let mut hits = self
            .hits
            .lock()
            .map_err(|_| DirectTranslationError::internal("rate limiter lock poisoned"))?;
        let cutoff = now_ms.saturating_sub(self.window_ms);
        while hits.front().is_some_and(|ts| *ts <= cutoff) {
            hits.pop_front();
        }
        if hits.len() >= self.max_per_window as usize {
            return Err(DirectTranslationError::new(
                DirectErrorCode::RateLimited,
                "local translation rate limit exceeded",
            ));
        }
        hits.push_back(now_ms);
        Ok(())
    }

    /// 当前窗口内剩余配额（测试/UI 展示用）。
    pub fn remaining_at(&self, now_ms: i64) -> u32 {
        let mut hits = match self.hits.lock() {
            Ok(g) => g,
            Err(_) => return 0,
        };
        let cutoff = now_ms.saturating_sub(self.window_ms);
        while hits.front().is_some_and(|ts| *ts <= cutoff) {
            hits.pop_front();
        }
        self.max_per_window.saturating_sub(hits.len() as u32)
    }

    pub fn reset(&self) {
        if let Ok(mut hits) = self.hits.lock() {
            hits.clear();
        }
    }
}
