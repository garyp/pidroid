use tauri::{
    ipc::Channel,
    plugin::{Builder, TauriPlugin},
    AppHandle, Manager, Runtime,
};

mod models;

// SPIKE ONLY (2026-07-31 llama.cpp backend evaluation) — not for merge.
#[cfg(target_os = "android")]
mod llama_probe;

#[cfg(desktop)]
mod desktop;
#[cfg(mobile)]
mod mobile;

pub use models::*;

#[cfg(desktop)]
use desktop::LocalLlm;
#[cfg(mobile)]
use mobile::LocalLlm;

/// Plugin-local error type. The rest of this codebase's Tauri commands
/// return `Result<T, String>` directly (see `src/fs_bridge.rs`,
/// `src/llm_request.rs`); this type exists only so the `run_mobile_plugin`
/// call sites in `mobile.rs` get a `?`/`Into`-friendly conversion from
/// `tauri::plugin::mobile::PluginInvokeError` before every command below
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

/// Accessor for the platform-specific `LocalLlm` handle `init()` stashes in
/// Tauri's state container via `.manage()`.
trait LocalLlmExt<R: Runtime> {
    fn local_llm(&self) -> &LocalLlm<R>;
}

impl<R: Runtime, T: Manager<R>> LocalLlmExt<R> for T {
    fn local_llm(&self) -> &LocalLlm<R> {
        self.state::<LocalLlm<R>>().inner()
    }
}

#[tauri::command]
async fn load_model<R: Runtime>(
    app: AppHandle<R>,
    model_path: String,
    backend: String,
    cache_dir: Option<String>,
    speculative_decoding: Option<String>,
) -> std::result::Result<LoadModelResponse, String> {
    let payload = LoadModelRequest { model_path, backend, cache_dir, speculative_decoding };
    app.local_llm().load_model(payload).map_err(Into::into)
}

#[tauri::command]
async fn generate<R: Runtime>(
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
async fn cancel_generation<R: Runtime>(
    app: AppHandle<R>,
    request_id: String,
) -> std::result::Result<(), String> {
    app.local_llm().cancel_generation(request_id).map_err(Into::into)
}

#[tauri::command]
async fn unload_model<R: Runtime>(app: AppHandle<R>) -> std::result::Result<(), String> {
    app.local_llm().unload_model().map_err(Into::into)
}

#[tauri::command]
async fn status<R: Runtime>(app: AppHandle<R>) -> std::result::Result<StatusResponse, String> {
    app.local_llm().status().map_err(Into::into)
}

#[tauri::command]
async fn get_device_soc<R: Runtime>(
    app: AppHandle<R>,
) -> std::result::Result<DeviceSocResponse, String> {
    app.local_llm().get_device_soc().map_err(Into::into)
}

/// Initializes the local-llm plugin.
pub fn init<R: Runtime>() -> TauriPlugin<R> {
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
            // SPIKE ONLY (2026-07-31 llama.cpp backend evaluation) — not for merge.
            // The env read is opaque to the optimizer, so this call site keeps
            // llama.cpp reachable from the final cdylib without ever running at
            // boot in practice.
            #[cfg(target_os = "android")]
            if let Ok(model_path) = std::env::var("PIDROID_LLAMA_PROBE") {
                eprintln!(
                    "[pidroid-spike] {}",
                    llama_probe::probe(std::path::Path::new(&model_path))
                );
            }
            #[cfg(mobile)]
            let local_llm = mobile::init(app, api)?;
            #[cfg(desktop)]
            let local_llm = desktop::init(app, api)?;
            app.manage(local_llm);
            Ok(())
        })
        .build()
}
