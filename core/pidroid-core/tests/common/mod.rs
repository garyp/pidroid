//! Shared helpers for the integration tests.

#![allow(dead_code)]

use std::path::Path;

use pidroid_core::agent::AgentConfig;

/// The config every integration test boots an [`pidroid_core::agent::Agent`] with: data under
/// `dir`, a dummy key, requests for the Anthropic origin rewritten to `mock_origin` (a loopback
/// mock) and fast retries.
pub fn test_config(dir: &Path, mock_origin: &str) -> AgentConfig {
    let mut cfg = AgentConfig::new(dir.to_path_buf(), "test-key".into());
    cfg.anthropic_origin_rewrite = Some(mock_origin.to_string());
    cfg.retry_base_delay_ms = Some(100);
    cfg
}
