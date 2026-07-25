use tauri::{ipc::Channel, plugin::PluginApi, AppHandle, Runtime};

use crate::models::*;
use crate::{Error, Result};

/// v1 has no desktop on-device LLM runtime — the plugin is Android-only for
/// now (see `AGENTS.md`'s foreground-service architecture note and the brief
/// this crate was scaffolded from). Every operation other than `status`
/// returns a typed "unsupported" error a caller can pattern-match on;
/// `status` returns a real (always-unloaded) response so callers can query
/// it unconditionally without special-casing the platform.
pub const UNSUPPORTED_PLATFORM: &str = "UNSUPPORTED_PLATFORM: local-llm is Android-only in v1";

pub struct LocalLlm<R: Runtime> {
    #[allow(dead_code)]
    app: AppHandle<R>,
}

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<LocalLlm<R>> {
    Ok(LocalLlm { app: app.clone() })
}

impl<R: Runtime> LocalLlm<R> {
    pub fn load_model(&self, _payload: LoadModelRequest) -> Result<LoadModelResponse> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn generate(&self, _payload: LocalLlmRequest, _on_event: Channel<LlmEvent>) -> Result<()> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn cancel_generation(&self, _request_id: String) -> Result<()> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    pub fn unload_model(&self) -> Result<()> {
        Err(Error::Message(UNSUPPORTED_PLATFORM.into()))
    }

    /// Real on desktop (unlike the operations above) so callers can poll
    /// status unconditionally — always reports "not loaded".
    pub fn status(&self) -> Result<StatusResponse> {
        Ok(StatusResponse {
            loaded: false,
            model_path: None,
            active_backend: None,
            supports_speculative_decoding: None,
        })
    }

    /// Real on desktop (like `status`) — SoC identifiers are an Android-only
    /// concept, so this always reports all-null, letting per-SoC
    /// model-selection logic fall back to a portable default without
    /// special-casing the platform.
    pub fn get_device_soc(&self) -> Result<DeviceSocResponse> {
        Ok(DeviceSocResponse {
            soc_manufacturer: None,
            soc_model: None,
            hardware: None,
            board: None,
        })
    }
}
