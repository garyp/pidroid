// `Runtime` is aliased because `models::Runtime` (the engine selector) is
// re-exported from this module by the glob below — two unrelated meanings of
// the same word, kept apart by name rather than by import precedence.
use tauri::{
    ipc::Channel,
    plugin::{Builder, TauriPlugin},
    AppHandle, Manager, Runtime as TauriRuntime,
};

mod engine;
mod models;

#[cfg(desktop)]
mod desktop;
#[cfg(mobile)]
mod litertlm_engine;
#[cfg(mobile)]
mod mobile;

// `llama_cpp` is emitted by build.rs for every target_os in the llama.cpp
// dependency table (android/linux/macos/windows — everywhere we ship). One cfg
// instead of repeating that four-way `cfg(any(…))` at each use site, and one
// place where it can drift.
#[cfg(llama_cpp)]
mod llama;
#[cfg(llama_cpp)]
mod llama_cpp_engine;

pub use models::*;

use engine::LocalLlm;

/// Plugin-local error type. The rest of this codebase's Tauri commands
/// return `Result<T, String>` directly (see `src/fs_bridge.rs`,
/// `src/llm_request.rs`); this type exists only so the `run_mobile_plugin`
/// call sites in `litertlm_engine.rs` get a `?`/`Into`-friendly conversion
/// from `tauri::plugin::mobile::PluginInvokeError` before every command below
/// converts back to that plain-`String` convention at the outer boundary.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error("{0}")]
    Message(String),
    #[cfg(mobile)]
    #[error(transparent)]
    PluginInvoke(#[from] tauri::plugin::mobile::PluginInvokeError),
}

impl From<Error> for String {
    fn from(err: Error) -> String {
        err.to_string()
    }
}

pub(crate) type Result<T> = std::result::Result<T, Error>;

/// Accessor for the `LocalLlm` dispatcher `init()` stashes in Tauri's state
/// container via `.manage()`. It owns the at-most-one resident engine; the
/// platform-specific half is the `Platform` it wraps.
trait LocalLlmExt<R: TauriRuntime> {
    fn local_llm(&self) -> &LocalLlm<R>;
}

impl<R: TauriRuntime, T: Manager<R>> LocalLlmExt<R> for T {
    fn local_llm(&self) -> &LocalLlm<R> {
        self.state::<LocalLlm<R>>().inner()
    }
}

#[tauri::command]
async fn load_model<R: TauriRuntime>(
    app: AppHandle<R>,
    model_path: String,
    backend: String,
    cache_dir: Option<String>,
    speculative_decoding: Option<String>,
    runtime: String,
    context_size: Option<u32>,
) -> std::result::Result<LoadModelResponse, String> {
    let payload = LoadModelRequest {
        model_path,
        backend,
        cache_dir,
        speculative_decoding,
        runtime,
        context_size,
    };
    app.local_llm().load_model(payload).map_err(Into::into)
}

#[tauri::command]
async fn generate<R: TauriRuntime>(
    app: AppHandle<R>,
    request_id: String,
    messages: Vec<LlmMessage>,
    system_prompt: Option<String>,
    tools: Option<Vec<LlmToolDecl>>,
    max_tokens: Option<u32>,
    temperature: Option<f64>,
    enable_thinking: Option<bool>,
    constrained_decoding: Option<String>,
    on_event: Channel<LlmEvent>,
) -> std::result::Result<(), String> {
    let payload = LocalLlmRequest {
        request_id,
        messages,
        system_prompt,
        tools,
        max_tokens,
        temperature,
        enable_thinking,
        constrained_decoding,
    };
    app.local_llm().generate(payload, on_event).map_err(Into::into)
}

#[tauri::command]
async fn cancel_generation<R: TauriRuntime>(
    app: AppHandle<R>,
    request_id: String,
) -> std::result::Result<(), String> {
    app.local_llm().cancel_generation(request_id).map_err(Into::into)
}

#[tauri::command]
async fn unload_model<R: TauriRuntime>(app: AppHandle<R>) -> std::result::Result<(), String> {
    app.local_llm().unload_model().map_err(Into::into)
}

#[tauri::command]
async fn status<R: TauriRuntime>(app: AppHandle<R>) -> std::result::Result<StatusResponse, String> {
    app.local_llm().status().map_err(Into::into)
}

#[tauri::command]
async fn get_device_soc<R: TauriRuntime>(
    app: AppHandle<R>,
) -> std::result::Result<DeviceSocResponse, String> {
    app.local_llm().get_device_soc().map_err(Into::into)
}

/// Initializes the local-llm plugin.
pub fn init<R: TauriRuntime>() -> TauriPlugin<R> {
    Builder::new("local-llm")
        .invoke_handler(tauri::generate_handler![
            load_model,
            generate,
            cancel_generation,
            unload_model,
            status,
            get_device_soc,
        ])
        .setup(|app, api| {
            #[cfg(mobile)]
            let platform = mobile::init(app, api)?;
            #[cfg(desktop)]
            let platform = desktop::init(app, api)?;
            app.manage(LocalLlm::new(platform));
            Ok(())
        })
        .build()
}
