use serde::de::DeserializeOwned;
use tauri::{
    plugin::{PluginApi, PluginHandle},
    AppHandle, Runtime as TauriRuntime,
};

use crate::engine::LocalLlmEngine;
use crate::litertlm_engine::LiteRtLmEngine;
use crate::models::{DeviceSocResponse, Runtime};
use crate::Result;

#[cfg(llama_cpp)]
use crate::llama_cpp_engine::LlamaCppEngine;
#[cfg(not(llama_cpp))]
use crate::{engine::LLAMA_CPP_UNSUPPORTED_TARGET, Error};

const PLUGIN_IDENTIFIER: &str = "app.pidroid.plugins.localllm";

pub fn init<R: TauriRuntime, C: DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<Platform<R>> {
    let handle = api.register_android_plugin(PLUGIN_IDENTIFIER, "LocalLlmPlugin")?;
    Ok(Platform { handle })
}

/// Android-side platform seam. Holds the Kotlin plugin handle and hands out
/// engines; the commands themselves are dispatched by `engine::LocalLlm`.
pub struct Platform<R: TauriRuntime> {
    handle: PluginHandle<R>,
}

impl<R: TauriRuntime> Platform<R> {
    /// Both runtimes are constructible on mobile — the platform asymmetry
    /// (there is no Kotlin on desktop) lives in the factories, not in the
    /// `LocalLlmEngine` trait.
    pub fn new_engine(&self, runtime: Runtime) -> Result<Box<dyn LocalLlmEngine>> {
        match runtime {
            Runtime::LitertLm => Ok(Box::new(LiteRtLmEngine::new(self.handle.clone()))),
            // The `mobile` cfg also covers iOS, which is outside the llama.cpp
            // dependency table; PiDroid does not ship there, hence the arm
            // rather than an unconditional constructor.
            #[cfg(llama_cpp)]
            Runtime::LlamaCpp => Ok(Box::new(LlamaCppEngine::new())),
            #[cfg(not(llama_cpp))]
            Runtime::LlamaCpp => Err(Error::Message(LLAMA_CPP_UNSUPPORTED_TARGET.into())),
        }
    }

    /// Off the engine trait on purpose: a device question, answerable with
    /// nothing loaded.
    pub fn get_device_soc(&self) -> Result<DeviceSocResponse> {
        self.handle.run_mobile_plugin("getDeviceSoc", ()).map_err(Into::into)
    }
}
