//! What a script may use up.

use std::time::Duration;

#[derive(Debug, Clone)]
pub struct SandboxLimits {
    pub memory_limit_bytes: usize,
    pub stack_limit_bytes: usize,
    pub timeout: Duration,
    pub fetch_max_bytes: usize,
    pub fetch_max_calls: u32,
}

impl SandboxLimits {
    pub fn current() -> Self {
        let o = monoize_core::runtime_settings::current();
        Self {
            memory_limit_bytes: o.custom_js_memory_limit_bytes,
            stack_limit_bytes: o.custom_js_stack_limit_bytes,
            timeout: Duration::from_millis(o.custom_js_timeout_ms as u64),
            fetch_max_bytes: o.custom_js_fetch_max_bytes,
            fetch_max_calls: o.custom_js_fetch_max_calls as u32,
        }
    }
}
