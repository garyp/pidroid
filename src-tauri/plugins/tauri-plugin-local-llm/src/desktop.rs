use tauri::{plugin::PluginApi, AppHandle, Runtime as TauriRuntime};

use crate::engine::LocalLlmEngine;
use crate::models::{DeviceSocResponse, Runtime};
use crate::{Error, Result};

#[cfg(llama_cpp)]
use crate::llama_cpp_engine::LlamaCppEngine;
#[cfg(not(llama_cpp))]
use crate::engine::LLAMA_CPP_UNSUPPORTED_TARGET;

/// There is no Kotlin on desktop, so the LiteRT-LM engine cannot exist here and
/// its factory arm reports this. Callers pattern-match on the prefix (see
/// `src/extensions-default/local-model-provider.ts`), so the wording is part of
/// the contract. `status` and `get_device_soc` stay real (always-unloaded /
/// all-null) so callers can query them unconditionally without special-casing
/// the platform.
pub const UNSUPPORTED_PLATFORM: &str = "UNSUPPORTED_PLATFORM: local-llm is Android-only in v1";

pub struct Platform<R: TauriRuntime> {
    #[allow(dead_code)]
    app: AppHandle<R>,
}

pub fn init<R: TauriRuntime, C: serde::de::DeserializeOwned>(
    app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<Platform<R>> {
    Ok(Platform { app: app.clone() })
}

impl<R: TauriRuntime> Platform<R> {
    /// `LitertLm` is unconstructible here (no Kotlin); `LlamaCpp` is
    /// Rust-native and works, which makes desktop the only place the llama.cpp
    /// engine can be exercised without an emulator.
    pub fn new_engine(&self, runtime: Runtime) -> Result<Box<dyn LocalLlmEngine>> {
        match runtime {
            Runtime::LitertLm => Err(Error::Message(UNSUPPORTED_PLATFORM.into())),
            #[cfg(llama_cpp)]
            Runtime::LlamaCpp => Ok(Box::new(LlamaCppEngine::new())),
            #[cfg(not(llama_cpp))]
            Runtime::LlamaCpp => Err(Error::Message(LLAMA_CPP_UNSUPPORTED_TARGET.into())),
        }
    }

    /// Real on desktop — SoC identifiers are an Android-only concept, so this
    /// always reports all-null, letting per-SoC model-selection logic fall back
    /// to a portable default without special-casing the platform.
    pub fn get_device_soc(&self) -> Result<DeviceSocResponse> {
        Ok(DeviceSocResponse {
            soc_manufacturer: None,
            soc_model: None,
            hardware: None,
            board: None,
        })
    }
}
