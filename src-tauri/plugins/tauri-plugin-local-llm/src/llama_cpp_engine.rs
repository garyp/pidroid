//! The llama.cpp engine: Rust-native, every platform we ship on.
//!
//! Unlike `litertlm_engine.rs` (a forwarder to Kotlin), this one owns the
//! weights — which is what makes `release` here a real memory operation rather
//! than a message to somebody else, and why it has to reckon with an in-flight
//! decode holding `Arc`s to the very model it is about to free.

use std::collections::HashMap;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::available_parallelism;
use std::time::Duration;

use tauri::ipc::Channel;

use crate::engine::LocalLlmEngine;
use crate::llama::{
    self, ChatTemplates, Context, ContextParams, ContextRef, GenerationInputs, Model,
    ModelLoadParams, ModelRef,
};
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

/// How long `release` waits for in-flight decodes to notice their cancel flag.
///
/// The flag is polled once per token, so the real bound is one token — tens of
/// milliseconds on a phone, worst case a few hundred on a large prompt's first
/// token. Anything approaching this timeout means a decode is wedged inside
/// llama.cpp, which is a bug rather than slowness, and the right answer then is
/// to report a failed release (see `release`) rather than to free the weights
/// out from under it.
const RELEASE_JOIN_TIMEOUT: Duration = Duration::from_secs(30);

/// The in-flight generations, and the barrier `release` waits on.
///
/// # Why a barrier and not just a flag
///
/// `generate` clones `Arc<Context>`/`Arc<ChatTemplates>` into a decode thread
/// and returns immediately, as `LocalLlmEngine::generate`'s contract requires.
/// That makes `release` a *refcount decrement*, not a free: a `load_model`
/// issued mid-decode would drop the engine's handles, construct and load the
/// next model, and only then would the finishing decode drop the last reference
/// to the previous one — two multi-gigabyte models resident at once, which is
/// precisely the OOM this plugin exists to prevent.
///
/// So `release` must cancel **and join**. A job is registered before the decode
/// thread is spawned and deregistered only after that thread has dropped every
/// engine handle, so "no jobs" really does mean "nothing holds the model".
///
/// Keyed by an internal `JobId`, not by the wire `request_id`. Keying by
/// `request_id` looks natural and has a hole: a duplicate id would displace the
/// earlier entry, and the displaced job then becomes invisible not only to
/// `cancel` but to `cancel_all_and_join` — which would wait out its full
/// timeout and report a failed release for a job it never even signalled. Ids
/// come off the wire, so "the TS layer never reuses one" is an assumption, not
/// an invariant.
#[derive(Default)]
struct JobsState {
    next_id: u64,
    /// Every registered decode. `is_empty()` is the join condition; a cancelled
    /// job stays here until its thread notices and lets go.
    jobs: HashMap<u64, Job>,
}

struct Job {
    request_id: String,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Jobs {
    state: Mutex<JobsState>,
    idle: Condvar,
}

/// Deregisters a job when the decode thread's stack unwinds, however it
/// unwinds.
///
/// A manual `jobs.finish()` at the end of the thread body is not enough: a
/// panic anywhere it does not cover — in `Channel::send`, say, which runs
/// outside the decode's own `catch_unwind` — would leave the job registered
/// forever. Every later `release()` would then wait out `RELEASE_JOIN_TIMEOUT`
/// and fail, and since a failed release aborts the swap in `load_into_slot`,
/// **the engine could never load a model again**. A `Drop` guard closes that.
///
/// Declared *first* in the thread body so it drops *last* — after the cloned
/// `Arc<Context>`/`Arc<ChatTemplates>`, which is what makes "no jobs" mean "no
/// decode holds the model" rather than "no decode is executing".
struct JobGuard {
    jobs: Arc<Jobs>,
    id: u64,
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        self.jobs.finish(self.id);
    }
}

impl Jobs {
    /// Registers a generation and hands back its id and cancel flag.
    ///
    /// Called on the caller's thread *before* the decode thread is spawned, so
    /// a `cancel_generation` issued the instant `generate` returns can never
    /// race ahead of the registration.
    fn begin(&self, request_id: &str) -> (u64, Arc<AtomicBool>) {
        let flag = Arc::new(AtomicBool::new(false));
        let mut state = llama::lock(&self.state);
        let id = state.next_id;
        state.next_id += 1;
        state.jobs.insert(id, Job { request_id: request_id.to_string(), cancel: Arc::clone(&flag) });
        (id, flag)
    }

    /// Called from `JobGuard::drop`, once the thread has dropped every engine
    /// handle.
    fn finish(&self, id: u64) {
        let mut state = llama::lock(&self.state);
        state.jobs.remove(&id);
        drop(state);
        self.idle.notify_all();
    }

    /// Cancels every job carrying this request id. Plural on purpose — see the
    /// note on `JobsState` about duplicate ids; signalling all of them is both
    /// cheap and the only answer that cannot strand one.
    fn cancel(&self, request_id: &str) {
        for job in llama::lock(&self.state).jobs.values() {
            if job.request_id == request_id {
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    /// Cancels everything in flight and waits for the threads to let go.
    /// Returns false on timeout, which the caller must treat as a failed
    /// release rather than as a slow one.
    fn cancel_all_and_join(&self, timeout: Duration) -> bool {
        let mut state = llama::lock(&self.state);
        for job in state.jobs.values() {
            job.cancel.store(true, Ordering::Relaxed);
        }
        let deadline = std::time::Instant::now() + timeout;
        while !state.jobs.is_empty() {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let (next, wait) = self
                .idle
                .wait_timeout(state, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = next;
            if wait.timed_out() && !state.jobs.is_empty() {
                return false;
            }
        }
        true
    }
}

pub struct LlamaCppEngine {
    /// `Option` because an engine exists before it has a model — `load_into_slot`
    /// constructs it, then calls `load`. Every handle is an `Arc` so `generate`
    /// can clone them into a decode thread and let the dispatcher's read guard
    /// drop; see `LocalLlmEngine::generate`'s contract.
    model: Option<ModelRef>,
    context: Option<ContextRef>,
    /// Parsed once per model, not per turn: `common_chat_templates_init` lexes
    /// and parses the Jinja source.
    templates: Option<Arc<ChatTemplates>>,
    model_path: Option<String>,
    jobs: Arc<Jobs>,
}

impl LlamaCppEngine {
    pub fn new() -> Self {
        Self {
            model: None,
            context: None,
            templates: None,
            model_path: None,
            jobs: Arc::new(Jobs::default()),
        }
    }

    /// Cancels every in-flight decode, waits for it, then drops the resident
    /// model and context — context first at runtime (the context borrows the
    /// model through the `self_cell`, so its `Arc` must go first for the
    /// model's to reach zero).
    ///
    /// The dispatcher only swaps engines when the *runtime* changes, so a
    /// same-runtime reload lands on `load` with this engine still holding the
    /// previous weights. Releasing here is what keeps two multi-gigabyte models
    /// from being resident at once — the Kotlin host does exactly the same thing
    /// in `LiteRtLmEngineHost.load`.
    ///
    /// **The join is the load-bearing part.** Since `generate` clones the
    /// handles into a decode thread, clearing these fields on its own is only a
    /// refcount decrement; a decode still running would keep the old weights
    /// alive right through the next model's load. Failing here is deliberately
    /// preferred to freeing anyway: `load_into_slot` aborts the swap on a failed
    /// unload and leaves the slot empty, which is the outcome that does not
    /// double-allocate.
    fn release(&mut self) -> Result<()> {
        let joined = self.jobs.cancel_all_and_join(RELEASE_JOIN_TIMEOUT);
        self.context = None;
        self.model = None;
        self.templates = None;
        self.model_path = None;
        if joined {
            Ok(())
        } else {
            Err(Error::Message(format!(
                "a llama.cpp generation did not stop within {}s; refusing to report the model as \
                 released while a decode may still hold it",
                RELEASE_JOIN_TIMEOUT.as_secs(),
            )))
        }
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
        // A release that could not join an in-flight decode aborts the load
        // outright — see `release`.
        self.release()?;

        // NOTE: this runs inline on the caller's thread, NOT on a worker. A
        // worker here would have to be awaited, and `LocalLlmEngine::load` is a
        // synchronous trait method invoked from inside Tauri's async runtime —
        // `block_on` from a runtime worker thread panics. Blocking here is
        // acceptable and bounded: `LocalLlm`'s doc already states that a
        // `status` overlapping a `load` waits for it, and an mmap'd GGUF load is
        // sub-second to a few seconds.
        //
        // `generate` is the opposite case: it has no result to await (tokens
        // stream over the `Channel`), so it spawns the decode with cloned `Arc`s
        // and returns immediately, which is what `LocalLlmEngine::generate`'s
        // contract requires.
        let (model, context, templates) = guarded("Failed to load model", || {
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
            let templates = ChatTemplates::new(model.model())?;
            Ok((model, context, templates))
        })
        .map_err(to_plugin_error)?;

        self.model = Some(model);
        self.context = Some(context);
        self.templates = Some(Arc::new(templates));
        self.model_path = Some(req.model_path.clone());

        Ok(LoadModelResponse {
            active_backend: ACTIVE_BACKEND.to_string(),
            // llama.cpp at 0.1.153 has no MTP head introspection to report, and
            // the field is documented as absent rather than false when the
            // question does not apply.
            supports_speculative_decoding: None,
        })
    }

    /// Spawns the decode and returns.
    ///
    /// Returning promptly is a hard requirement, not a preference:
    /// `LocalLlm::generate` holds the dispatcher's RwLock **read** guard for the
    /// duration of this call, and `std::sync::RwLock` on Linux is
    /// writer-preferring — so a decode-long hold would let one queued
    /// `load_model`/`unload_model` park every subsequent `cancel_generation`
    /// (itself only a reader) behind it, and the user's cancel button would do
    /// nothing until the generation finished on its own. See the "Contract for
    /// engine implementors" section on `LocalLlm`.
    ///
    /// A dedicated `std::thread` rather than a runtime worker: this is a
    /// CPU-bound loop that can run for minutes, it must be *joinable* (see
    /// `release`), and it must not depend on a Tokio runtime being present —
    /// the same engine is exercised from plain `cargo test`.
    fn generate(&self, req: &LocalLlmRequest, on_event: Channel<LlmEvent>) -> Result<()> {
        let (Some(context), Some(templates)) = (self.context.as_ref(), self.templates.as_ref())
        else {
            return Err(Error::Message(crate::engine::NO_MODEL_LOADED.into()));
        };
        let context = Arc::clone(context);
        let templates = Arc::clone(templates);
        let jobs = Arc::clone(&self.jobs);
        let request = req.clone();

        // Registered on THIS thread, before the spawn: a `cancel_generation`
        // issued the instant this function returns must find the job.
        let (job_id, cancel) = jobs.begin(&req.request_id);
        let guard = JobGuard { jobs: Arc::clone(&jobs), id: job_id };

        let spawned = std::thread::Builder::new()
            // Linux caps thread names at 15 bytes and silently drops longer
            // ones, so this is short enough to actually show up in a trace.
            .name("pidroid-decode".into())
            .spawn(move || {
                // Declared first so it drops LAST, after `context`/`templates`
                // below — `release` reads "no jobs" as "no decode holds the
                // model", and a handle outliving the deregistration would make
                // that a lie. Being a guard rather than a call at the end is
                // what keeps a panic in `Channel::send` from stranding the job
                // and bricking every future load.
                let _guard = guard;
                let context = context;
                let templates = templates;

                let terminal = {
                    let outcome = std::panic::catch_unwind(AssertUnwindSafe(|| {
                        llama::generate(
                            GenerationInputs {
                                context: &context,
                                templates: &templates,
                                request: &request,
                                cancel: &cancel,
                            },
                            &mut |event| {
                                // A send failure means the webview dropped the
                                // channel; the decode is then pointless, so ask
                                // it to stop rather than burning CPU into a
                                // closed pipe.
                                if on_event.send(event).is_err() {
                                    cancel.store(true, Ordering::Relaxed);
                                }
                            },
                        )
                    }));
                    match outcome {
                        Ok(Ok(())) => LlmEvent::Done,
                        Ok(Err(err)) => LlmEvent::Error { message: err.to_string() },
                        Err(_) => {
                            // The KV cache and the token cache may disagree
                            // after a panic; the next turn must not reuse it.
                            context.invalidate_cache();
                            LlmEvent::Error { message: llama::Error::Panicked.to_string() }
                        }
                    }
                };
                // Exactly one terminal event per generation, on every path
                // including a panic — `local-model-provider.ts` settles the
                // stream on it and would otherwise hang forever.
                let _ = on_event.send(terminal);
            });

        if let Err(err) = spawned {
            // The guard was moved into the closure, which was never built, so
            // it has already been dropped along with the closure's captures and
            // the job is deregistered. Nothing to unwind by hand.
            return Err(Error::Message(format!("could not start the decode thread: {err}")));
        }
        Ok(())
    }

    /// Idempotent and never an error for an unknown id.
    ///
    /// Cancellation races completion by nature — the UI aborts a stream at the
    /// same moment the last token arrives — and reporting that race as a
    /// failure would surface a spurious error on a generation that in fact
    /// succeeded.
    fn cancel_generation(&self, request_id: &str) -> Result<()> {
        self.jobs.cancel(request_id);
        Ok(())
    }

    fn unload(&mut self) -> Result<()> {
        // Fallible, unlike a plain drop: the weights are ours, but an in-flight
        // decode holds `Arc`s to them, so releasing means cancelling and
        // joining. See `release`.
        self.release()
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

    /// The release-before-load OOM invariant, **with no GGUF anywhere** — so
    /// this runs in CI, unlike the same check inside
    /// `loads_a_real_gguf_when_one_is_configured` below, which is gated on
    /// `PIDROID_GGUF_TEST_MODEL` that nothing in CI sets.
    ///
    /// # Why this needs no weights
    ///
    /// `release` is the only thing in the engine that (a) clears `model_path`
    /// and (b) cancels-and-joins the in-flight decodes registered in `jobs`.
    /// Both are observable without a model: the test occupies the slot by
    /// writing `model_path` directly (private field, same module) and
    /// registers a job with a real thread holding its `JobGuard`, exactly as
    /// `generate` leaves one.
    ///
    /// The new load is then pointed at a path that does not exist, so it
    /// FAILS. That is what makes this an *ordering* test rather than a
    /// state-after-load test: nothing that runs after `Model::load` can
    /// possibly have produced the observed effects, so seeing them at all
    /// proves `release` ran first. Deleting `self.release()?`, or moving it
    /// below the load, leaves both assertions red.
    ///
    /// The join half is the part that actually prevents the OOM: `generate`
    /// clones `Arc<Context>` into its decode thread, so clearing the engine's
    /// own fields is a refcount decrement, not a free. Two multi-gigabyte
    /// models resident at once is what this invariant exists to stop.
    #[test]
    fn load_releases_the_previous_model_before_attempting_the_new_one() {
        let mut engine = LlamaCppEngine::new();

        // Occupy the slot the way a successful load leaves it. `model_path`
        // is written only by `load` (on success) and cleared only by
        // `release`, so it is an honest stand-in for "something is resident".
        engine.model_path = Some("/previously/loaded/model.gguf".into());

        // A decode in flight, registered exactly as `generate` registers one:
        // in `jobs`, with a `JobGuard` that deregisters it when the thread's
        // stack unwinds.
        let (job_id, cancel) = engine.jobs.begin("in-flight-request");
        let guard = JobGuard { jobs: Arc::clone(&engine.jobs), id: job_id };
        let observed_cancel = Arc::clone(&cancel);
        // Bounded so a regression is a clean FAILURE rather than a hung test
        // run: if `release` never signals the flag, this thread still exits
        // and `join` below still returns.
        let decode = std::thread::spawn(move || {
            let _guard = guard;
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while !cancel.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
        });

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

        assert!(
            observed_cancel.load(Ordering::Relaxed),
            "the in-flight decode was never cancelled, so `release` did not run before the new \
             load was attempted — a decode holding an Arc to the previous model would keep those \
             weights resident while the next model allocates its own",
        );
        assert_eq!(
            engine.model_path, None,
            "the previous model is still recorded as resident after a FAILED load — `release` \
             must run BEFORE the new load is attempted, not after",
        );
        assert!(
            !engine.status().expect("status never fails").loaded,
            "a failed load must leave nothing loaded",
        );

        decode.join().expect("the decode thread must not panic");
        assert!(
            engine.jobs.cancel_all_and_join(Duration::from_secs(5)),
            "the job registry must be empty once the decode thread has let go",
        );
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

    const MODEL_ENV: &str = "PIDROID_GGUF_TEST_MODEL";

    /// Loads a real GGUF end to end — the one test here that exercises
    /// llama.cpp's loader rather than our guards around it.
    ///
    /// Env-gated because CI has no model cache. Point
    /// `PIDROID_GGUF_TEST_MODEL` at any GGUF to run it, e.g.
    /// `~/.cache/pidroid-test-models/SmolLM2-135M-Instruct-Q8_0.gguf` (139 MB;
    /// see that directory's `gguf-manifest.json` for the pinned revisions).
    #[test]
    fn loads_a_real_gguf_when_one_is_configured() {
        let Some(path) = model_from_env(MODEL_ENV, "loads_a_real_gguf_when_one_is_configured")
        else {
            return;
        };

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

        engine.unload().expect("nothing is in flight, so the release must join immediately");
        assert!(!engine.status().expect("status never fails").loaded);
    }

    /// The release-before-load invariant on the path it actually exists for:
    /// a SUCCESSFUL load over a model that is already resident.
    ///
    /// # Why the unconditional test above is not enough
    ///
    /// Fix round 1 of the Task 11 review ran three mutations against
    /// `load_releases_the_previous_model_before_attempting_the_new_one`.
    /// Deleting `self.release()?` and moving it below the load both went red,
    /// but making it conditional —
    /// `if !Path::new(&req.model_path).exists() { self.release()?; }` —
    /// SURVIVED, because that test's load deliberately fails. So it pins "a
    /// failed load releases first" and says nothing about the case the
    /// invariant is named for: two multi-gigabyte models resident at once
    /// because the second one loaded successfully on top of the first.
    ///
    /// # What "only one is resident" means here, exactly
    ///
    /// `ModelRef`/`ContextRef` are plain `Arc`s (`llama/model.rs`,
    /// `llama/context.rs`), so a `Weak` downgraded from the FIRST model's
    /// handle is a precise, deterministic witness — but on its own it is not
    /// enough, and finding out why is the whole design of this test. `load`
    /// ends with `self.model = Some(model)`, and that assignment DROPS the
    /// previous handle. So after a load that skipped `release`, the first
    /// model is freed anyway — just late, after the second one was already
    /// allocated, which is exactly the double-residency being tested and is
    /// invisible to a `Weak` checked once the call has returned.
    ///
    /// What makes it visible is reproducing the real scenario: a DECODE THREAD
    /// holding its own clones of the first model's handles, the way `generate`
    /// leaves one. Then the engine's own assignment is only a refcount
    /// decrement, and the first model stays alive unless `release` cancelled
    /// AND JOINED that thread — which is the half of the invariant that
    /// actually prevents the OOM (see `Jobs`' doc comment). With release
    /// skipped on the success path, the thread is never signalled, its clones
    /// outlive the second load, and the `Weak` upgrades.
    ///
    /// Env-gated on both model vars because it needs two DIFFERENT real GGUFs;
    /// loading the same path twice would not distinguish "released and
    /// reloaded" from "kept". CI runs neither, which is why the unconditional
    /// test above stays: that one holds the CI floor, this one closes the
    /// semantic gap.
    #[test]
    fn loading_a_second_model_frees_the_first_rather_than_holding_both() {
        let Some(first) = model_from_env(
            MODEL_ENV,
            "loading_a_second_model_frees_the_first_rather_than_holding_both",
        ) else {
            return;
        };
        let Some(second) = model_from_env(
            TOOL_MODEL_ENV,
            "loading_a_second_model_frees_the_first_rather_than_holding_both",
        ) else {
            return;
        };
        assert_ne!(
            first, second,
            "this test needs two DIFFERENT GGUFs — with one path it cannot tell a release \
             followed by a reload from no release at all",
        );

        let mut engine = load(&first, Some(512));
        let first_model = Arc::downgrade(engine.model.as_ref().expect("a loaded engine holds a model"));
        let first_context =
            Arc::downgrade(engine.context.as_ref().expect("a loaded engine holds a context"));
        assert!(first_model.upgrade().is_some(), "sanity: the first model is resident");

        // A decode in flight over the FIRST model, exactly as `generate`
        // leaves one: registered in `jobs`, holding its own `Arc` clones of
        // that model's handles, and letting go only when it sees the cancel
        // flag. This is what turns the `Weak` checks below into a real test —
        // see this test's doc comment.
        let (job_id, cancel) = engine.jobs.begin("decode-over-the-first-model");
        let guard = JobGuard { jobs: Arc::clone(&engine.jobs), id: job_id };
        let held_model = Arc::clone(engine.model.as_ref().expect("a loaded engine holds a model"));
        let held_context = Arc::clone(engine.context.as_ref().expect("a loaded engine holds a context"));
        let observed_cancel = Arc::clone(&cancel);
        // Bounded, so a regression is a clean failure and never a hung run.
        let decode = std::thread::spawn(move || {
            let _guard = guard;
            let _model = held_model;
            let _context = held_context;
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while !cancel.load(Ordering::Relaxed) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
        });

        // The swap the invariant is about: same runtime, so the dispatcher
        // does NOT construct a fresh engine — this lands on `load` with the
        // previous weights still held.
        engine
            .load(&LoadModelRequest {
                model_path: second.clone(),
                backend: "auto".into(),
                cache_dir: None,
                speculative_decoding: None,
                runtime: Runtime::LlamaCpp.as_str().into(),
                context_size: Some(512),
            })
            .expect("the second GGUF must load");

        assert!(
            observed_cancel.load(Ordering::Relaxed),
            "the decode over the first model was never cancelled, so a SUCCESSFUL load did not \
             release first — the previous weights stayed resident while the next model allocated",
        );
        assert!(
            first_model.upgrade().is_none(),
            "the FIRST model's weights are still alive after the second model loaded — both are \
             resident, which is the OOM this plugin exists to prevent",
        );
        assert!(
            first_context.upgrade().is_none(),
            "the first model's context (and its KV cache) is still alive after the second load",
        );

        // And the second model really is the one loaded, so the assertions
        // above cannot be satisfied by a load that quietly did nothing.
        let status = engine.status().expect("status never fails");
        assert!(status.loaded);
        assert_eq!(status.model_path.as_deref(), Some(second.as_str()));

        decode.join().expect("the decode thread must not panic");
        engine.unload().expect("nothing is in flight, so the release must join immediately");
    }

    // -----------------------------------------------------------------------
    // End-to-end generation against real GGUFs.
    //
    // These are the closest thing to the on-device gate (task brief Step 8)
    // that can run without an emulator: the same Rust decode loop, the same
    // shim, the same models, on the host. What they do NOT cover is the Android
    // WebView/JNI hop and the Tauri IPC that carries `LlmEvent` to JS — see the
    // task report's "what remains unverified" section.
    //
    // Two env vars because the four criteria need two different models:
    //
    //   PIDROID_GGUF_TEST_MODEL        any GGUF. Used for load and plain text
    //                                  streaming. SmolLM2-135M-Instruct-Q8_0 is
    //                                  the cheap one (139 MB, plain `llama`
    //                                  arch, NO tool support in its template).
    //   PIDROID_GGUF_TEST_MODEL_TOOLS  a TOOL-TUNED, THINKING model. Qwen3.5-0.8B
    //                                  -Q4_K_M (550 MB, hybrid-recurrent, and
    //                                  MTP-bundled since 2026-08-03 — the head is
    //                                  resident but no MTP context is built). This
    //                                  one is not interchangeable with the
    //                                  first: SmolLM2's template has no tool
    //                                  section at all, so it cannot exercise
    //                                  tool calls, and it is not
    //                                  hybrid-recurrent, so a KV-reuse result
    //                                  from it says nothing about the
    //                                  architecture `n_rs_seq` exists for
    //                                  (decision doc §7 trap T6-E).
    //
    // Both live in ~/.cache/pidroid-test-models with a gguf-manifest.json
    // pinning the revisions and sha256s from
    // docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md.
    // -----------------------------------------------------------------------

    const TOOL_MODEL_ENV: &str = "PIDROID_GGUF_TEST_MODEL_TOOLS";

    /// Resolves a model env var, announcing a skip if it is unset.
    fn model_from_env(var: &str, test: &str) -> Option<String> {
        let Some(path) = std::env::var_os(var) else {
            announce_skip(&format!("SKIP {test}: {var} is not set"));
            return None;
        };
        let path = path.to_string_lossy().into_owned();
        assert!(
            std::path::Path::new(&path).is_file(),
            "{var}={path} does not exist — unset it or point it at a GGUF",
        );
        Some(path)
    }

    fn load(path: &str, context_size: Option<u32>) -> LlamaCppEngine {
        let mut engine = LlamaCppEngine::new();
        engine
            .load(&LoadModelRequest {
                model_path: path.to_string(),
                backend: "auto".into(),
                cache_dir: None,
                speculative_decoding: None,
                runtime: Runtime::LlamaCpp.as_str().into(),
                context_size,
            })
            .expect("a real GGUF must load");
        engine
    }

    fn user_message(text: &str) -> crate::models::LlmMessage {
        crate::models::LlmMessage {
            role: "user".into(),
            text: Some(text.into()),
            tool_call_id: None,
            tool_name: None,
            args_json: None,
            result_json: None,
        }
    }

    fn assistant_message(text: &str) -> crate::models::LlmMessage {
        crate::models::LlmMessage { role: "assistant".into(), ..user_message(text) }
    }

    fn request(id: &str, messages: Vec<crate::models::LlmMessage>) -> LocalLlmRequest {
        LocalLlmRequest {
            request_id: id.into(),
            messages,
            system_prompt: None,
            tools: None,
            // Small on purpose: these tests are about the plumbing, not about
            // the model's prose, and every token costs wall-clock CPU time.
            max_tokens: Some(64),
            // Greedy. A sampled turn would make the tool-call and thinking
            // assertions below flaky for no benefit.
            temperature: Some(0.0),
            enable_thinking: None,
            constrained_decoding: None,
        }
    }

    /// Drives one generation to its terminal event and returns everything the
    /// engine emitted, in order.
    ///
    /// `generate` is asynchronous by contract (it spawns and returns), so the
    /// harness has to wait for the terminal event rather than for the call.
    /// That is also what makes "exactly one terminal event" assertable.
    fn run_generation(engine: &LlamaCppEngine, req: LocalLlmRequest) -> Vec<LlmEvent> {
        let (tx, rx) = std::sync::mpsc::channel::<LlmEvent>();
        let channel = Channel::new(move |body: tauri::ipc::InvokeResponseBody| {
            let json = match body {
                tauri::ipc::InvokeResponseBody::Json(json) => json,
                tauri::ipc::InvokeResponseBody::Raw(bytes) => {
                    String::from_utf8(bytes).expect("an LlmEvent is always JSON text")
                }
            };
            let event: LlmEvent = serde_json::from_str(&json).expect("LlmEvent must round-trip");
            let _ = tx.send(event);
            Ok(())
        });

        engine.generate(&req, channel).expect("generate must return promptly");

        let mut events = Vec::new();
        loop {
            let event = rx
                .recv_timeout(Duration::from_secs(300))
                .expect("the generation must produce a terminal event");
            let terminal = matches!(event, LlmEvent::Done | LlmEvent::Error { .. });
            events.push(event);
            if terminal {
                break;
            }
        }
        // Nothing may follow the terminal event.
        assert!(
            rx.recv_timeout(Duration::from_millis(250)).is_err(),
            "an event arrived after the terminal one",
        );
        events
    }

    fn text_of(events: &[LlmEvent]) -> String {
        events
            .iter()
            .filter_map(|e| match e {
                LlmEvent::TextDelta { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn thinking_of(events: &[LlmEvent]) -> String {
        events
            .iter()
            .filter_map(|e| match e {
                LlmEvent::ThinkingDelta { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn assert_settled_once(events: &[LlmEvent]) {
        let terminals =
            events.iter().filter(|e| matches!(e, LlmEvent::Done | LlmEvent::Error { .. })).count();
        assert_eq!(terminals, 1, "exactly one terminal event is required: {events:?}");
        if let Some(LlmEvent::Error { message }) = events.iter().find_map(|e| match e {
            LlmEvent::Error { .. } => Some(e.clone()),
            _ => None,
        }) {
            panic!("generation failed: {message}");
        }
    }

    /// Step 8 criterion (1): text streams.
    #[test]
    fn streams_text_from_a_real_gguf() {
        let Some(path) = model_from_env(MODEL_ENV, "streams_text_from_a_real_gguf") else {
            return;
        };
        let engine = load(&path, Some(1024));

        let events =
            run_generation(&engine, request("t1", vec![user_message("Say hello in one word.")]));
        assert_settled_once(&events);

        let text = text_of(&events);
        assert!(!text.trim().is_empty(), "no text streamed: {events:?}");
        assert!(
            events.iter().any(|e| matches!(e, LlmEvent::Usage { .. })),
            "a Usage event must precede Done: {events:?}",
        );
        // Streaming, not one lump: a single delta carrying the whole answer
        // would mean the decoder was only flushed at the end.
        let deltas = events.iter().filter(|e| matches!(e, LlmEvent::TextDelta { .. })).count();
        assert!(deltas > 1, "expected incremental deltas, got {deltas}: {events:?}");
    }

    /// Step 8 criterion (4), on the plain-`llama` model. Necessary but NOT
    /// sufficient — see the Qwen3.5 twin below, which is the one that matters
    /// (decision doc §7 trap T6-E).
    #[test]
    fn a_second_turn_reuses_the_kv_prefix() {
        let Some(path) = model_from_env(MODEL_ENV, "a_second_turn_reuses_the_kv_prefix") else {
            return;
        };
        let (engine, context) = run_two_turns(&path);
        let keep = context.last_kv_reuse();
        announce_skip(&format!(
            "[smollm2] kv-prefix reuse on turn 2: keep={keep} tokens, n_rs_seq={}",
            context.effective_n_rs_seq(),
        ));
        drop(engine);
        assert!(keep > 0, "the second turn reused nothing; the KV prefix path is not working");
    }

    /// Step 8 criterion (4) on a HYBRID-RECURRENT model — decision doc §7 trap
    /// T6-E, the case the plain-`llama` test above cannot speak for.
    ///
    /// Named for what it actually pins down: **this template plus this reuse
    /// strategy**. It is not a statement about hybrid-recurrent architectures
    /// in general — a hybrid model whose template re-rendered history
    /// identically to its generation prompt would reuse fine.
    ///
    /// # This is a characterization test. It asserts what is TRUE today, and
    /// what is true today is that reuse does not happen.
    ///
    /// Two things are measured:
    ///
    /// 1. **The rollback mechanism behaves exactly as `N_RS_SEQ` says**, at
    ///    whatever `N_RS_SEQ` currently is: a truncation of exactly that many
    ///    tokens succeeds, one token further fails. Both probes are written
    ///    against the constant, so they hold at 0 (a 0-token truncation removes
    ///    an empty range and trivially succeeds; a 1-token one has no snapshot
    ///    to rewind to) and equally at any non-zero value, and none of this
    ///    needs editing if MTP later derives the depth per request.
    ///
    ///    This was verified at `N_RS_SEQ = 2` as well, when the constant still
    ///    was 2: 2 succeeded, 3 failed, and llama.cpp allocated
    ///    `CPU RS buffer size = 57.80 MiB` = 3 x 19.27 MiB, confirming both the
    ///    `1 + n_rs_seq` cost formula and that the value was genuinely
    ///    unclamped for this architecture.
    ///
    /// 2. **And yet `keep` is 0 on the second turn.** Qwen3.5's template
    ///    appends `<think>\n\n</think>\n\n` to the **generation prompt** and
    ///    does not reproduce it when it re-renders that same turn as history.
    ///    So turn 2's prompt diverges from the cache at the position where turn
    ///    1's generation prompt ended — a rollback of the empty-think block
    ///    (~5 tokens) plus every token the model generated. For any turn longer
    ///    than a word that is tens to hundreds of tokens, and covering it would
    ///    need an `n_rs_seq` in the same range: ~69 for a 64-token turn, which
    ///    is ~1.2 GB on the 0.8B at 19.27 MiB a snapshot. No affordable setting
    ///    of that knob makes cross-turn reuse work for this template.
    ///
    /// `append_only_prefix_len` returning 0 here is therefore correct, not a
    /// bug: it declines a reuse that `seq_rm` would refuse anyway, and the
    /// fallback (full reprocess) is slower but never wrong.
    ///
    /// **If this test starts failing, that is good news** — something changed
    /// such that Qwen3.5 can reuse a prefix, and the finding recorded in
    /// `.superpowers/sdd/2026-07-31-local-llm-llama-cpp/task-6-report.md` needs
    /// revisiting rather than the test being edited back to green.
    #[test]
    fn append_only_reuse_declines_a_qwen35_second_turn() {
        let Some(path) = model_from_env(
            TOOL_MODEL_ENV,
            "append_only_reuse_declines_a_qwen35_second_turn",
        ) else {
            return;
        };
        let (engine, context) = run_two_turns(&path);

        let keep = context.last_kv_reuse();
        let n_rs_seq = context.effective_n_rs_seq();
        announce_skip(&format!(
            "[qwen3.5] kv-prefix reuse on turn 2: keep={keep} tokens, n_rs_seq={n_rs_seq}"
        ));

        // `n_rs_seq` is reported above but deliberately not asserted against
        // `N_RS_SEQ`: it is a diagnostic that makes a silent clamp visible, and
        // coupling to the constant would make this test an obstacle the next
        // time that value changes (it has already changed once, 2 -> 0).

        // (1): the mechanism itself. Each probe consumes the snapshot it uses,
        // so the boundary is measured on a fresh cache each time.
        assert_eq!(
            rollback_probe(&path, crate::llama::N_RS_SEQ as usize),
            Some(true),
            "a rollback of exactly n_rs_seq ({}) tokens must succeed",
            crate::llama::N_RS_SEQ,
        );
        assert_eq!(
            rollback_probe(&path, crate::llama::N_RS_SEQ as usize + 1),
            Some(false),
            "a rollback longer than n_rs_seq ({}) must fail gracefully, not silently succeed",
            crate::llama::N_RS_SEQ,
        );

        drop(engine);
        assert_eq!(
            keep, 0,
            "Qwen3.5 reused a KV prefix across turns — see this test's doc comment; the finding \
             in the task-6 report needs updating rather than this assertion",
        );
    }

    /// Runs turn 1, feeds its reply back as history, runs turn 2. Returns the
    /// engine (so the caller controls when the model is freed) and its context,
    /// whose `last_kv_reuse` then describes turn 2.
    fn run_two_turns(path: &str) -> (LlamaCppEngine, ContextRef) {
        let engine = load(path, Some(2048));
        let context = engine.context.as_ref().expect("loaded").clone();

        // Thinking off for both turns: a thinking model's reasoning is dropped
        // when the template re-renders the assistant turn, which would break
        // the prefix for a second, unrelated reason and muddle the measurement.
        let mut first = request("kv-1", vec![user_message("Say hello.")]);
        first.enable_thinking = Some(false);
        first.max_tokens = Some(16);
        let events = run_generation(&engine, first);
        assert_settled_once(&events);
        let reply = text_of(&events);
        assert_eq!(context.last_kv_reuse(), 0, "the first turn has nothing to reuse");

        let mut second = request(
            "kv-2",
            vec![
                user_message("Say hello."),
                assistant_message(&reply),
                user_message("Now say goodbye."),
            ],
        );
        second.enable_thinking = Some(false);
        second.max_tokens = Some(16);
        let events = run_generation(&engine, second);
        assert_settled_once(&events);

        (engine, context)
    }

    /// Loads the model, generates one short turn, then asks the memory to
    /// truncate the last `back` tokens. `Some(true)`/`Some(false)` is
    /// `llama_memory_seq_rm`'s answer; `None` means the call could not be made
    /// at all.
    ///
    /// A fresh load per probe on purpose: a successful rollback consumes the
    /// snapshot it rewinds to, so two probes against one context would not be
    /// independent.
    fn rollback_probe(path: &str, back: usize) -> Option<bool> {
        let engine = load(path, Some(1024));
        let context = engine.context.as_ref().expect("loaded").clone();
        let mut req = request("probe", vec![user_message("Say hello.")]);
        req.enable_thinking = Some(false);
        req.max_tokens = Some(8);
        assert_settled_once(&run_generation(&engine, req));

        context.with_context_and_cache_mut(|ctx, cached| {
            let p0 = u32::try_from(cached.len().checked_sub(back)?).ok()?;
            ctx.clear_kv_cache_seq(Some(0), Some(p0), None).ok()
        })
    }

    // -----------------------------------------------------------------------
    // llama.cpp log capture.
    //
    // The only externally observable proof that a *lazy* grammar actually
    // activated is llama.cpp's own `Grammar triggered on regex: '...'`
    // (llama-grammar.cpp:1420) — its counterpart `Grammar still awaiting
    // trigger` (:1424) is what a never-armed grammar prints forever, and that
    // is exactly how the dropped-WORD-trigger bug hid. Both are
    // LLAMA_LOG_DEBUG, so they are redirected here rather than read off stderr.
    //
    // The callback is process-global; the buffer is append-only and the
    // assertions are `contains`, so a concurrently-running test can only add
    // lines it never looks at.
    // -----------------------------------------------------------------------

    static LLAMA_LOG: Mutex<String> = Mutex::new(String::new());

    unsafe extern "C" fn capture_llama_log(
        _level: llama_cpp_sys_2::ggml_log_level,
        text: *const std::os::raw::c_char,
        _user_data: *mut std::os::raw::c_void,
    ) {
        if text.is_null() {
            return;
        }
        // SAFETY: llama.cpp always passes a NUL-terminated string.
        let text = unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned();
        // Tee rather than swallow: llama.cpp's default sink is stderr, and a
        // capture that silently removed its output would make every other
        // model-backed test harder to debug for the benefit of one.
        eprint!("{text}");
        if let Ok(mut buffer) = LLAMA_LOG.lock() {
            buffer.push_str(&text);
        }
    }

    fn capture_llama_logs() {
        // SAFETY: the callback is a plain `extern "C" fn` with no captured
        // state and it outlives the process.
        unsafe { llama_cpp_sys_2::llama_log_set(Some(capture_llama_log), std::ptr::null_mut()) };
    }

    fn llama_log_contains(needle: &str) -> bool {
        LLAMA_LOG.lock().map(|buffer| buffer.contains(needle)).unwrap_or(false)
    }

    /// Step 8 criterion (3): a tool call arrives as a structured event, not as
    /// tool-call syntax pasted into the answer text — **and** the lazy grammar
    /// that was supposed to constrain it actually armed and fired.
    ///
    /// The second half is a regression guard for a Critical found in review:
    /// `WORD` grammar triggers were being dropped, and Qwen3.5's only trigger
    /// is a `WORD`, so `grammar_lazy_patterns` was installed with an empty
    /// pattern list and could never activate. Nothing failed — the parse still
    /// worked — llama.cpp just printed `Grammar still awaiting trigger` for
    /// every token of every turn. Asserting on the *positive* log line is the
    /// only way to tell "constrained" from "unconstrained but lucky".
    ///
    /// If the tool-call half fails, the PEG-arena round trip in
    /// `shim/chat_shim.cpp` is the first thing to check — an arena that never
    /// makes it back into `common_chat_parser_params` degrades every parse to
    /// content-only with no error of any kind (decision doc §7 T5-D landmine 2).
    #[test]
    fn a_tool_tuned_model_emits_a_structured_tool_call() {
        let Some(path) =
            model_from_env(TOOL_MODEL_ENV, "a_tool_tuned_model_emits_a_structured_tool_call")
        else {
            return;
        };
        capture_llama_logs();
        let engine = load(&path, Some(2048));

        let mut req = request(
            "tool-1",
            vec![user_message("What is the weather in Paris? Call the tool.")],
        );
        req.max_tokens = Some(256);
        req.enable_thinking = Some(false);
        req.constrained_decoding = Some("on".into());
        req.tools = Some(vec![crate::models::LlmToolDecl {
            name: "get_weather".into(),
            description: "Get the current weather in a given city".into(),
            parameters_json_schema:
                r#"{"type":"object","properties":{"city":{"type":"string","description":"City name"}},"required":["city"]}"#
                    .into(),
        }]);

        let events = run_generation(&engine, req);
        assert_settled_once(&events);

        let call = events
            .iter()
            .find_map(|e| match e {
                LlmEvent::ToolCall { id, name, args_json } => Some((id, name, args_json)),
                _ => None,
            })
            .unwrap_or_else(|| {
                panic!(
                    "no structured tool_call event; check the PEG arena round trip first.\n\
                     text was: {:?}\nevents: {events:?}",
                    text_of(&events)
                )
            });
        let (id, name, args_json) = call;
        assert_eq!(name, "get_weather");
        assert!(!id.is_empty(), "a tool call needs an id for the result to be attributable");
        let args: serde_json::Value =
            serde_json::from_str(args_json).unwrap_or_else(|e| panic!("argsJson {args_json:?}: {e}"));
        assert!(args.is_object(), "argsJson must be a JSON object: {args_json}");

        // The other half of "structured": the tool-call syntax must not ALSO
        // have been streamed as visible answer text.
        let text = text_of(&events);
        assert!(
            !text.contains("get_weather"),
            "the tool call leaked into the answer text: {text:?}",
        );

        // And the grammar half.
        assert!(
            llama_log_contains("Grammar triggered on regex"),
            "the lazy grammar never activated — its triggers were not converted into sampler \
             patterns, so constrained decoding was inert (see \
             `grammar_triggers_to_sampler_inputs`). llama.cpp log:\n{}",
            LLAMA_LOG.lock().map(|b| b.clone()).unwrap_or_default(),
        );
    }

    /// Step 8 criterion (2): reasoning lands in the thinking channel, not in
    /// the answer.
    #[test]
    fn a_thinking_model_routes_reasoning_to_thinking_deltas() {
        let Some(path) = model_from_env(
            TOOL_MODEL_ENV,
            "a_thinking_model_routes_reasoning_to_thinking_deltas",
        ) else {
            return;
        };
        let engine = load(&path, Some(2048));

        let mut req = request("think-1", vec![user_message("What is 17 * 23? Think it through.")]);
        req.max_tokens = Some(256);
        req.enable_thinking = Some(true);
        let events = run_generation(&engine, req);
        assert_settled_once(&events);

        let thinking = thinking_of(&events);
        let text = text_of(&events);
        announce_skip(&format!(
            "[qwen3.5] thinking on: thinking={} chars, answer={} chars",
            thinking.len(),
            text.len()
        ));

        assert!(!thinking.is_empty(), "no ThinkingDelta was emitted: {events:?}");
        for marker in ["<think>", "</think>"] {
            assert!(
                !text.contains(marker),
                "raw {marker} leaked into the answer text: {text:?}",
            );
        }
        // Note: Qwen3.5-0.8B routinely spends more than this 256-token budget
        // thinking, so `text` is often empty here. That is why the answer
        // channel is proven separately below rather than by asserting on this
        // turn — an assertion that the answer is non-empty would be a
        // budget-dependent flake, not a check of the routing.

        // The other direction, and the cheap half: thinking off must produce
        // an answer and NO thinking. Without this, a bug that routed every
        // token into the thinking channel would still pass the assertions
        // above.
        let mut req = request("think-2", vec![user_message("Say hello in one word.")]);
        req.enable_thinking = Some(false);
        let events = run_generation(&engine, req);
        assert_settled_once(&events);
        let thinking = thinking_of(&events);
        let text = text_of(&events);
        announce_skip(&format!(
            "[qwen3.5] thinking off: thinking={} chars, answer={} chars",
            thinking.len(),
            text.len()
        ));
        assert!(!text.trim().is_empty(), "no answer text with thinking off: {events:?}");
        assert!(thinking.is_empty(), "thinking was emitted with thinking off: {thinking:?}");
    }

    /// A cancel must land within a token or so, and must still settle the
    /// stream — `local-model-provider.ts` waits for a terminal event and would
    /// otherwise hang.
    #[test]
    fn a_cancelled_generation_settles_with_an_error() {
        let Some(path) = model_from_env(MODEL_ENV, "a_cancelled_generation_settles_with_an_error")
        else {
            return;
        };
        let engine = load(&path, Some(1024));

        let (tx, rx) = std::sync::mpsc::channel::<LlmEvent>();
        let channel = Channel::new(move |body: tauri::ipc::InvokeResponseBody| {
            if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                let _ = tx.send(serde_json::from_str(&json).expect("LlmEvent"));
            }
            Ok(())
        });

        let mut req = request("cancel-1", vec![user_message("Write a long story.")]);
        req.max_tokens = Some(4096);
        engine.generate(&req, channel).expect("generate must return promptly");

        // Wait for the decode to be genuinely under way before cancelling, so
        // this exercises the in-loop poll rather than a pre-start short circuit.
        let first = rx.recv_timeout(Duration::from_secs(120)).expect("some event must arrive");
        assert!(!matches!(first, LlmEvent::Error { .. }), "unexpected error: {first:?}");
        engine.cancel_generation("cancel-1").expect("cancel is idempotent");

        let mut settled = None;
        while let Ok(event) = rx.recv_timeout(Duration::from_secs(60)) {
            if matches!(event, LlmEvent::Done | LlmEvent::Error { .. }) {
                settled = Some(event);
                break;
            }
        }
        match settled {
            Some(LlmEvent::Error { message }) => {
                assert!(message.contains("cancel"), "expected a cancellation error, got {message}")
            }
            other => panic!("a cancelled generation must settle with an Error, got {other:?}"),
        }

        // And cancelling something that is no longer running is a no-op.
        engine.cancel_generation("cancel-1").expect("cancelling a finished job is not an error");
    }

    /// LANDMINE 3: `release` must cancel AND JOIN. With `generate` holding
    /// cloned `Arc`s in a decode thread, clearing the engine's fields is only a
    /// refcount decrement — a load issued mid-decode would otherwise keep two
    /// models resident, which is the OOM this plugin exists to prevent.
    ///
    /// The observable proxy for "joined" is the model's `Arc` strong count
    /// dropping back to 1 (the test's own handle) by the time `unload` returns.
    #[test]
    fn unload_joins_an_in_flight_decode_before_freeing_the_model() {
        let Some(path) =
            model_from_env(MODEL_ENV, "unload_joins_an_in_flight_decode_before_freeing_the_model")
        else {
            return;
        };
        let mut engine = load(&path, Some(1024));
        let model = engine.model.as_ref().expect("loaded").clone();
        assert_eq!(
            Arc::strong_count(&model),
            3,
            "expected the engine's handle, the context's self_cell owner, and this test's",
        );

        let (tx, rx) = std::sync::mpsc::channel::<LlmEvent>();
        let channel = Channel::new(move |body: tauri::ipc::InvokeResponseBody| {
            if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                let _ = tx.send(serde_json::from_str(&json).expect("LlmEvent"));
            }
            Ok(())
        });
        let mut req = request("join-1", vec![user_message("Write a long story.")]);
        req.max_tokens = Some(4096);
        engine.generate(&req, channel).expect("generate must return promptly");
        rx.recv_timeout(Duration::from_secs(120)).expect("the decode must actually start");

        engine.unload().expect("unload must cancel and join");

        assert_eq!(
            Arc::strong_count(&model),
            1,
            "a decode thread still holds the model after unload returned — release() did not join",
        );
    }
}
