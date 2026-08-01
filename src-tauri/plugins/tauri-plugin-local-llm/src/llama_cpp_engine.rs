//! The llama.cpp engine: Rust-native, every platform we ship on.
//!
//! Unlike `litertlm_engine.rs` (a forwarder to Kotlin), this one owns the
//! weights. Task 5 landed load / unload / status; `generate` is Task 6.

use std::panic::AssertUnwindSafe;
use std::thread::available_parallelism;

use tauri::ipc::Channel;

use crate::engine::{LocalLlmEngine, LLAMA_CPP_NOT_IMPLEMENTED};
use crate::llama::{self, Context, ContextParams, ContextRef, Model, ModelLoadParams, ModelRef};
use crate::models::{
    LlmEvent, LoadModelRequest, LoadModelResponse, LocalLlmRequest, Runtime, StatusResponse,
};
use crate::{Error, Result};

/// `llama-cpp-sys-2`'s default features build ggml's CPU backend only — no
/// Vulkan, no Metal, no OpenCL — so this is the honest answer for every request,
/// including `backend: "npu"`. Reported rather than rejected, matching
/// LiteRT-LM's contract: the caller asks for a preference and reads back what
/// it actually got.
const ACTIVE_BACKEND: &str = "cpu";

/// Used when the request carries no `contextSize`.
///
/// Not "whatever the model was trained with": llama.cpp reads `n_ctx == 0` as
/// "use `n_ctx_train`", and the catalog's Qwen3.5 entries train at context
/// lengths that would allocate a KV cache far larger than a phone's whole RAM
/// budget. A conservative default that a caller can raise is the safe direction
/// to be wrong in.
const DEFAULT_CONTEXT_SIZE: u32 = 4096;

pub struct LlamaCppEngine {
    /// `Option` because an engine exists before it has a model — `load_into_slot`
    /// constructs it, then calls `load`. Both handles are `Arc`s so Task 6's
    /// `generate` can clone them into a blocking task and let the dispatcher's
    /// read guard drop; see `LocalLlmEngine::generate`'s contract.
    model: Option<ModelRef>,
    context: Option<ContextRef>,
    model_path: Option<String>,
}

impl LlamaCppEngine {
    pub fn new() -> Self {
        Self { model: None, context: None, model_path: None }
    }

    /// Drops the resident model and context, in that order of declaration but
    /// context-first at runtime (the context borrows the model through the
    /// `self_cell`, so its `Arc` must go first for the model's to reach zero).
    ///
    /// The dispatcher only swaps engines when the *runtime* changes, so a
    /// same-runtime reload lands on `load` with this engine still holding the
    /// previous weights. Releasing here is what keeps two multi-gigabyte models
    /// from being resident at once — the Kotlin host does exactly the same thing
    /// in `LiteRtLmEngineHost.load`.
    fn release(&mut self) {
        self.context = None;
        self.model = None;
        self.model_path = None;
    }
}

/// Runs an FFI-heavy step with panics contained.
///
/// A panic escaping into `LocalLlm`'s `RwLock` poisons it permanently — every
/// later command then fails with "lock poisoned by an earlier panic", i.e. one
/// bad GGUF bricks the plugin until the app restarts. Model loading is the step
/// most likely to trip an assertion inside llama.cpp, so it is worth the guard.
///
/// `AssertUnwindSafe` is sound here because the caller has already emptied every
/// field it touches (see `release`), so there is no half-updated state for a
/// later call to observe.
fn guarded<T>(op: &'static str, f: impl FnOnce() -> llama::Result<T>) -> llama::Result<T> {
    match std::panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(result) => result,
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "non-string panic payload".to_string());
            Err(llama::Error::Llama { op, message })
        }
    }
}

/// Half the cores, at least one. Using every core starves the UI thread on a
/// phone, and llama.cpp's own default (`n_threads = hardware_concurrency`) is
/// tuned for a desktop with nothing else running.
fn default_n_threads() -> i32 {
    let cores = available_parallelism().map(|n| n.get()).unwrap_or(1);
    i32::try_from((cores / 2).max(1)).unwrap_or(1)
}

impl LocalLlmEngine for LlamaCppEngine {
    fn load(&mut self, req: &LoadModelRequest) -> Result<LoadModelResponse> {
        // Before anything expensive: if the cdylib linked without the
        // `common_chat_*` shim, say so here — at load time, with a clear
        // message — rather than letting Task 6's first tool call fail somewhere
        // deep in the decode loop. See `llama::chat_shim`.
        llama::verify_chat_shim_linkage().map_err(to_plugin_error)?;

        // Released BEFORE the new load, not after: two resident models is the
        // OOM this plugin exists to avoid. Also means a failed load leaves
        // nothing loaded, which is the same contract the Kotlin host documents.
        self.release();

        // NOTE: this runs inline on the caller's thread, NOT on
        // `spawn_blocking`. A `spawn_blocking` here would have to be awaited,
        // and `LocalLlmEngine::load` is a synchronous trait method invoked from
        // inside Tauri's async runtime — `block_on` from a runtime worker
        // thread panics. Blocking here is acceptable and bounded: `LocalLlm`'s
        // doc already states that a `status` overlapping a `load` waits for it,
        // and an mmap'd GGUF load is sub-second to a few seconds.
        //
        // Task 6's `generate` is the opposite case and MUST use
        // `spawn_blocking`: it has no result to await (tokens stream over the
        // `Channel`), so it can spawn the decode with cloned `Arc`s and return
        // immediately, which is what `LocalLlmEngine::generate`'s contract
        // requires.
        let (model, context) = guarded("Failed to load model", || {
            let model = Model::load(ModelLoadParams {
                model_path: req.model_path.clone(),
                // CPU-only build: offloading layers to a GPU backend that was
                // never compiled in is a no-op at best.
                n_gpu_layers: None,
                use_mmap: None,
                use_mlock: None,
            })?;
            let context = Context::new(
                &model,
                ContextParams {
                    context_size: Some(req.context_size.unwrap_or(DEFAULT_CONTEXT_SIZE)),
                    n_threads: Some(default_n_threads()),
                },
            )?;
            Ok((model, context))
        })
        .map_err(to_plugin_error)?;

        self.model = Some(model);
        self.context = Some(context);
        self.model_path = Some(req.model_path.clone());

        Ok(LoadModelResponse {
            active_backend: ACTIVE_BACKEND.to_string(),
            // llama.cpp at 0.1.153 has no MTP head introspection to report, and
            // the field is documented as absent rather than false when the
            // question does not apply.
            supports_speculative_decoding: None,
        })
    }

    fn generate(&self, _req: &LocalLlmRequest, _on_event: Channel<LlmEvent>) -> Result<()> {
        Err(Error::Message(LLAMA_CPP_NOT_IMPLEMENTED.into()))
    }

    fn cancel_generation(&self, _request_id: &str) -> Result<()> {
        // Deliberately an error and not a silent `Ok(())`: nothing can be
        // generating, so reporting success would be a lie the UI cannot see
        // through.
        Err(Error::Message(LLAMA_CPP_NOT_IMPLEMENTED.into()))
    }

    fn unload(&mut self) -> Result<()> {
        // Infallible, unlike the LiteRT-LM forwarder: the weights are ours, and
        // dropping the `Arc`s frees them. There is no other party that could
        // refuse.
        self.release();
        Ok(())
    }

    fn status(&self) -> Result<StatusResponse> {
        let loaded = self.model.is_some();
        Ok(StatusResponse {
            loaded,
            model_path: self.model_path.clone(),
            active_backend: loaded.then(|| ACTIVE_BACKEND.to_string()),
            supports_speculative_decoding: None,
            // Stamped by `LocalLlm::status` from `runtime()` so no engine can
            // misreport its own identity.
            runtime: None,
        })
    }

    fn runtime(&self) -> Runtime {
        Runtime::LlamaCpp
    }
}

/// `llama::Error`'s `Display` is already the user-facing wording (it is what the
/// TS layer surfaces), so the conversion is deliberately lossy in one direction
/// only: structure in, string out, at the plugin boundary.
fn to_plugin_error(err: llama::Error) -> Error {
    Error::Message(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_default_to_half_the_cores_and_never_zero() {
        let cores = available_parallelism().map(|n| n.get()).unwrap_or(1);
        let expected = i32::try_from((cores / 2).max(1)).unwrap_or(1);
        let actual = default_n_threads();

        // Exact match against the same formula the implementation uses,
        // rather than only a `>= 1` floor — a `>= 1` assertion alone is
        // satisfied by returning `cores` unhalved, which is exactly the "runs
        // on every core and starves the UI thread" bug this default exists to
        // avoid.
        assert_eq!(
            actual, expected,
            "expected half of {cores} detected core(s) (min 1), got {actual}"
        );
        assert!(actual >= 1, "must never be zero");
        if cores >= 2 {
            assert!(
                (actual as usize) < cores,
                "did not actually halve: {actual} threads for {cores} cores"
            );
        }
    }

    #[test]
    fn a_missing_model_file_is_reported_as_not_found() {
        let mut engine = LlamaCppEngine::new();
        let err = engine
            .load(&LoadModelRequest {
                model_path: "/definitely/not/a/model.gguf".into(),
                backend: "auto".into(),
                cache_dir: None,
                speculative_decoding: None,
                runtime: Runtime::LlamaCpp.as_str().into(),
                context_size: None,
            })
            .expect_err("a missing file must not load");
        assert!(err.to_string().contains("Model file not found"), "{err}");
    }

    #[test]
    fn a_non_gguf_file_is_rejected_before_llama_cpp_sees_it() {
        let mut path = std::env::temp_dir();
        path.push("pidroid-not-a-gguf.bin");
        std::fs::write(&path, b"\x00asm\x01\x00\x00\x00").expect("write the fake artifact");

        let mut engine = LlamaCppEngine::new();
        let err = engine
            .load(&LoadModelRequest {
                model_path: path.to_string_lossy().into_owned(),
                backend: "auto".into(),
                cache_dir: None,
                speculative_decoding: None,
                runtime: Runtime::LlamaCpp.as_str().into(),
                context_size: None,
            })
            .expect_err("a non-GGUF file must not load");
        assert!(err.to_string().contains("bad magic"), "{err}");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn status_reports_nothing_loaded_before_a_load() {
        let engine = LlamaCppEngine::new();
        let status = engine.status().expect("status never fails");
        assert!(!status.loaded);
        assert_eq!(status.model_path, None);
        assert_eq!(status.active_backend, None);
    }

    /// `eprintln!` is captured by `cargo test`'s default output capture just
    /// like `println!` — verified empirically, not folklore: a filtered
    /// single-test run with an `eprintln!` skip message and no `--nocapture`
    /// prints only `test ... ok`, nothing else. That is exactly how the skip
    /// below used to go invisible in CI (a model-less run reports "ok" and
    /// nobody can tell it did nothing).
    ///
    /// Opening `/dev/stderr` directly and writing to that file handle bypasses
    /// the harness: the capture mechanism only intercepts the `io::stdout()`/
    /// `io::stderr()` handles that the `print!`/`eprintln!` macros go through,
    /// not an independently opened fd. Also verified empirically against a
    /// throwaway crate. `/dev/stderr` is POSIX-only, which is fine — every
    /// place this crate's tests run (dev machine, CI) is Linux or macOS; if
    /// the open fails for any reason this falls back to `eprintln!` rather
    /// than panicking, so the test itself never breaks over a cosmetic miss.
    fn announce_skip(message: &str) {
        use std::io::Write;
        match std::fs::OpenOptions::new().write(true).open("/dev/stderr") {
            Ok(mut f) => {
                let _ = writeln!(f, "{message}");
            }
            Err(_) => eprintln!("{message}"),
        }
    }

    /// Loads a real GGUF end to end — the one test here that exercises
    /// llama.cpp's loader rather than our guards around it.
    ///
    /// Env-gated because CI has no model cache. Point
    /// `PIDROID_GGUF_TEST_MODEL` at any GGUF to run it, e.g.
    /// `~/.cache/pidroid-test-models/SmolLM2-135M-Instruct-Q8_0.gguf` (139 MB;
    /// see that directory's `gguf-manifest.json` for the pinned revisions).
    #[test]
    fn loads_a_real_gguf_when_one_is_configured() {
        const ENV: &str = "PIDROID_GGUF_TEST_MODEL";
        let Some(path) = std::env::var_os(ENV) else {
            announce_skip(&format!(
                "SKIP loads_a_real_gguf_when_one_is_configured: {ENV} is not set"
            ));
            return;
        };
        let path = path.to_string_lossy().into_owned();
        assert!(
            std::path::Path::new(&path).is_file(),
            "{ENV}={path} does not exist — unset it or point it at a GGUF",
        );

        let mut engine = LlamaCppEngine::new();
        let response = engine
            .load(&LoadModelRequest {
                model_path: path.clone(),
                backend: "auto".into(),
                cache_dir: None,
                speculative_decoding: None,
                runtime: Runtime::LlamaCpp.as_str().into(),
                context_size: None,
            })
            .expect("a real GGUF must load");
        assert_eq!(response.active_backend, ACTIVE_BACKEND);

        let status = engine.status().expect("status never fails");
        assert!(status.loaded);
        assert_eq!(status.model_path.as_deref(), Some(path.as_str()));

        // Regression guard for the release-before-load invariant
        // (`llama_cpp_engine.rs`'s `load`): the OLD model must be released
        // BEFORE the new load is attempted, not after — two resident models
        // is the OOM this plugin exists to avoid on a phone.
        //
        // Proof: load a bogus path on top of the model we just loaded above.
        // If release happens first (correct), the failed load leaves NOTHING
        // resident, because `self.release()` already cleared the slot before
        // `Model::load` ever saw the bogus path — `status().loaded` reads
        // false. If release were moved to after the load attempt, or deleted,
        // the still-resident first model would make this read true, and the
        // assertion below would catch it.
        let reload_err = engine
            .load(&LoadModelRequest {
                model_path: "/definitely/not/a/model.gguf".into(),
                backend: "auto".into(),
                cache_dir: None,
                speculative_decoding: None,
                runtime: Runtime::LlamaCpp.as_str().into(),
                context_size: None,
            })
            .expect_err("a bogus path must not load");
        assert!(reload_err.to_string().contains("Model file not found"), "{reload_err}");
        assert!(
            !engine.status().expect("status never fails").loaded,
            "the previous model is still reported as loaded after a failed reload — \
             release() must run BEFORE the new load is attempted, not after"
        );

        engine.unload().expect("unload is infallible");
        assert!(!engine.status().expect("status never fails").loaded);
    }
}
