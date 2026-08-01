use serde::de::DeserializeOwned;
use tauri::{
    plugin::{PluginApi, PluginHandle},
    AppHandle, Runtime as TauriRuntime,
};

use crate::engine::{LocalLlmEngine, LLAMA_CPP_NOT_IMPLEMENTED};
use crate::litertlm_engine::LiteRtLmEngine;
use crate::models::{DeviceSocResponse, Runtime};
use crate::{Error, Result};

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
            Runtime::LlamaCpp => Err(Error::Message(LLAMA_CPP_NOT_IMPLEMENTED.into())),
        }
    }

    /// Off the engine trait on purpose: a device question, answerable with
    /// nothing loaded.
    pub fn get_device_soc(&self) -> Result<DeviceSocResponse> {
        self.handle.run_mobile_plugin("getDeviceSoc", ()).map_err(Into::into)
    }
}
