use serde::{de::DeserializeOwned, Serialize};
use tauri::{
    ipc::Channel,
    plugin::{PluginApi, PluginHandle},
    AppHandle, Runtime,
};

use crate::models::*;
use crate::Result;

const PLUGIN_IDENTIFIER: &str = "app.pidroid.plugins.localllm";

pub fn init<R: Runtime, C: DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<LocalLlm<R>> {
    let handle = api.register_android_plugin(PLUGIN_IDENTIFIER, "LocalLlmPlugin")?;
    Ok(LocalLlm(handle))
}

/// Android-side handle. The Kotlin plugin class (`LocalLlmPlugin`, added in a
/// later task) is what actually owns the LiteRT-LM engine; every method here
/// is a thin `run_mobile_plugin` forward using the same camelCase command
/// names the guest-js bindings invoke, so the wire shape stays one name in
/// two places instead of three.
pub struct LocalLlm<R: Runtime>(PluginHandle<R>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoadModelArgs {
    model_path: String,
    backend: String,
    cache_dir: Option<String>,
    speculative_decoding: Option<String>,
}

// A locally-Serialize'd mirror of `LocalLlmRequest` (which is Deserialize-only
// — it models the shape the *guest-js* command args deserialize from, not
// something this crate re-serializes) plus the event channel, sent as one
// payload to `run_mobile_plugin`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GenerateArgs {
    request_id: String,
    messages: Vec<LlmMessage>,
    system_prompt: Option<String>,
    tools: Option<Vec<LlmToolDecl>>,
    max_tokens: Option<u32>,
    temperature: Option<f64>,
    enable_thinking: Option<bool>,
    constrained_decoding: Option<String>,
    on_event: Channel<LlmEvent>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CancelGenerationArgs {
    request_id: String,
}

impl<R: Runtime> LocalLlm<R> {
    pub fn load_model(&self, payload: LoadModelRequest) -> Result<LoadModelResponse> {
        let LoadModelRequest { model_path, backend, cache_dir, speculative_decoding } = payload;
        self.0
            .run_mobile_plugin(
                "loadModel",
                LoadModelArgs { model_path, backend, cache_dir, speculative_decoding },
            )
            .map_err(Into::into)
    }

    pub fn generate(&self, payload: LocalLlmRequest, on_event: Channel<LlmEvent>) -> Result<()> {
        let LocalLlmRequest { request_id, messages, system_prompt, tools, max_tokens, temperature, enable_thinking, constrained_decoding } = payload;
        self.0
            .run_mobile_plugin(
                "generate",
                GenerateArgs { request_id, messages, system_prompt, tools, max_tokens, temperature, enable_thinking, constrained_decoding, on_event },
            )
            .map_err(Into::into)
    }

    pub fn cancel_generation(&self, request_id: String) -> Result<()> {
        self.0
            .run_mobile_plugin("cancelGeneration", CancelGenerationArgs { request_id })
            .map_err(Into::into)
    }

    pub fn unload_model(&self) -> Result<()> {
        self.0.run_mobile_plugin("unloadModel", ()).map_err(Into::into)
    }

    pub fn status(&self) -> Result<StatusResponse> {
        self.0.run_mobile_plugin("status", ()).map_err(Into::into)
    }

    pub fn get_device_soc(&self) -> Result<DeviceSocResponse> {
        self.0.run_mobile_plugin("getDeviceSoc", ()).map_err(Into::into)
    }
}
