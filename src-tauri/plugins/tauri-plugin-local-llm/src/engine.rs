//! The engine seam and the one place the "one engine at a time" invariant is
//! enforced.
//!
//! `LocalLlmEngine` is the contract; `LocalLlm` is the plugin state that holds
//! at most one of them and routes every command to it. The platform modules
//! (`mobile.rs` / `desktop.rs`) contribute only a factory and the device-SoC
//! lookup, so the dispatch below is written once for both platforms.

use std::sync::RwLock;

use tauri::{ipc::Channel, Runtime as TauriRuntime};

use crate::models::{
    DeviceSocResponse, LlmEvent, LoadModelRequest, LoadModelResponse, LocalLlmRequest, Runtime,
    StatusResponse,
};
use crate::{Error, Result};

#[cfg(desktop)]
use crate::desktop::Platform;
#[cfg(mobile)]
use crate::mobile::Platform;

/// Returned by every command that needs a resident engine when none has been
/// loaded. `status` and `unload_model` deliberately do NOT use it — see their
/// doc comments.
pub const NO_MODEL_LOADED: &str = "NO_MODEL_LOADED: no on-device model is loaded";

/// Returned by `LlamaCppEngine`'s `generate`/`cancel_generation` until the
/// decode loop lands. Loading, unloading and status are real already; only
/// generation is outstanding.
pub const LLAMA_CPP_NOT_IMPLEMENTED: &str = "llama-cpp runtime not yet implemented";

/// Returned by the factories on a target outside the llama.cpp dependency table
/// (in practice only iOS, which PiDroid does not ship). Distinct from
/// `LLAMA_CPP_NOT_IMPLEMENTED`: nothing about it is coming later.
#[cfg(not(llama_cpp))]
pub const LLAMA_CPP_UNSUPPORTED_TARGET: &str =
    "UNSUPPORTED_PLATFORM: the llama-cpp runtime is not built for this target";

/// The contract every on-device engine satisfies.
///
/// Implemented by `LiteRtLmEngine` (a thin forwarder to the Kotlin plugin,
/// Android only) and `LlamaCppEngine` (Rust-native, every platform). The trait
/// lives here rather than being implied by a match in mobile.rs so the
/// one-engine-at-a-time invariant has exactly one enforcement point: the
/// `Option<Box<dyn LocalLlmEngine>>` in plugin state.
pub trait LocalLlmEngine: Send + Sync {
    fn load(&mut self, req: &LoadModelRequest) -> Result<LoadModelResponse>;

    /// MUST return promptly — spawn the decode and stream through `on_event`.
    /// Blocking here for the length of a decode makes the user's cancel button
    /// do nothing; see `LocalLlm`'s "Contract for engine implementors" below
    /// for why that is a lock-ordering consequence and not a style preference.
    fn generate(&self, req: &LocalLlmRequest, on_event: Channel<LlmEvent>) -> Result<()>;
    fn cancel_generation(&self, request_id: &str) -> Result<()>;
    fn unload(&mut self) -> Result<()>;
    fn status(&self) -> Result<StatusResponse>;

    /// Which runtime this engine is, for `status()` and the swap check.
    fn runtime(&self) -> Runtime;

    /// LiteRT-LM-only introspection. Defaulted rather than mandatory: llama.cpp
    /// at the pinned version has no MTP support to report on, and forcing every
    /// engine to answer would push a LiteRT-LM-shaped question into an engine
    /// with no opinion on it.
    ///
    /// `allow(dead_code)` because nothing in Rust reads it *yet*: the value
    /// reaches JS on `LoadModelResponse`/`StatusResponse` straight from the
    /// engine, so this accessor exists only as the seam a future caller (or a
    /// second engine) asks through. If nothing has consumed it by the time the
    /// llama.cpp work is finished, delete it rather than keeping the allow.
    #[allow(dead_code)]
    fn supports_speculative_decoding(&self) -> Option<bool> {
        None
    }
}

/// Plugin state: the platform factory plus the at-most-one resident engine.
///
/// `RwLock` rather than `Mutex` so `generate`/`cancel_generation`/`status`
/// (all `&self` on the trait) stay concurrent with each other. Only
/// `load`/`unload` (`&mut self`) take the write lock, which is exactly the
/// pair that must be serialized. Concretely, what the read/write split buys is
/// that `tests/android/local-llm.spec.ts`'s "status() stays responsive during
/// a generation" canary keeps passing *without depending on `generate` being
/// brief* — under a plain `Mutex` that canary would only pass by accident of
/// the Kotlin side resolving `generate` instantly.
///
/// The one behaviour it does change: a `status` call that overlaps an
/// in-flight `load` waits for it (LiteRT-LM's `Engine.initialize()` is
/// documented at up to ~10 s) instead of answering immediately. That is the
/// price of a single resident-engine slot, and it is bounded by the load — no
/// command ever waits on `status`, so there is no cycle.
///
/// # Contract for engine implementors: `generate` MUST return promptly
///
/// `LocalLlm::generate` holds the READ lock for the whole `engine.generate()`
/// call. The Kotlin engine satisfies this by construction — `LocalLlmPlugin`'s
/// `generate` resolves as soon as it has `scope.launch`ed the decode, and the
/// tokens arrive on the `Channel`. A Rust-native engine (llama.cpp) must do the
/// same: spawn the decode and stream through the `Channel`, or clone an `Arc`
/// handle and drop the read guard before decoding. It must NOT block for the
/// duration of the decode.
///
/// This is not a style preference. `std::sync::RwLock` on Linux is
/// **writer-preferring**: its `is_read_lockable` refuses new readers while
/// `has_writers_waiting` is set. So a `generate` that held the read lock for a
/// whole decode would let one queued `unload_model`/`load_model` (a writer)
/// block every subsequent `cancel_generation` — itself only a *reader* —
/// behind it, and the user's cancel button would do nothing until the
/// generation finished on its own. The read-lock hold time is therefore part
/// of the engine contract, not an implementation detail of this struct.
pub struct LocalLlm<R: TauriRuntime> {
    platform: Platform<R>,
    engine: RwLock<Option<Box<dyn LocalLlmEngine>>>,
}

impl<R: TauriRuntime> LocalLlm<R> {
    pub(crate) fn new(platform: Platform<R>) -> Self {
        Self { platform, engine: RwLock::new(None) }
    }

    pub fn load_model(&self, payload: LoadModelRequest) -> Result<LoadModelResponse> {
        // Parsed before anything else so an unrecognized runtime cannot unload
        // a perfectly good resident engine on its way to failing.
        let requested = Runtime::parse(&payload.runtime).map_err(Error::Message)?;
        let mut slot = self.engine.write().map_err(|_| poisoned())?;
        load_into_slot(&mut slot, requested, &payload, |runtime| {
            self.platform.new_engine(runtime)
        })
    }

    pub fn generate(&self, payload: LocalLlmRequest, on_event: Channel<LlmEvent>) -> Result<()> {
        let slot = self.engine.read().map_err(|_| poisoned())?;
        let engine = slot.as_ref().ok_or_else(no_model_loaded)?;
        engine.generate(&payload, on_event)
    }

    pub fn cancel_generation(&self, request_id: String) -> Result<()> {
        let slot = self.engine.read().map_err(|_| poisoned())?;
        let engine = slot.as_ref().ok_or_else(no_model_loaded)?;
        engine.cancel_generation(&request_id)
    }

    /// Idempotent: unloading when nothing is resident succeeds rather than
    /// erroring, because callers use it as a "make sure nothing holds this
    /// file" barrier before touching the model file on disk.
    pub fn unload_model(&self) -> Result<()> {
        let mut slot = self.engine.write().map_err(|_| poisoned())?;
        match slot.as_mut() {
            Some(engine) => engine.unload(),
            None => Ok(()),
        }
    }

    /// Never errors for "nothing loaded" — callers poll this unconditionally
    /// (including on desktop, where no engine can ever be constructed), so an
    /// empty slot reports a real always-unloaded response instead.
    pub fn status(&self) -> Result<StatusResponse> {
        let slot = self.engine.read().map_err(|_| poisoned())?;
        let Some(engine) = slot.as_ref() else {
            return Ok(StatusResponse {
                loaded: false,
                model_path: None,
                active_backend: None,
                supports_speculative_decoding: None,
                runtime: None,
            });
        };
        let mut response = engine.status()?;
        // Stamped here rather than in each engine so no engine can misreport
        // its own identity. Absent when nothing is loaded, per the field's
        // contract — a resident engine with no model is still "nothing loaded".
        response.runtime = response.loaded.then(|| engine.runtime().as_str().to_string());
        Ok(response)
    }

    /// Deliberately NOT on `LocalLlmEngine`: it answers a question about the
    /// device, not about a loaded engine, and has to work with nothing loaded
    /// (the download UI calls it at boot to pick a variant).
    pub fn get_device_soc(&self) -> Result<DeviceSocResponse> {
        self.platform.get_device_soc()
    }
}

/// The one-engine-at-a-time invariant, in one place.
///
/// This is a memory constraint, not tidiness: each engine holds multi-gigabyte
/// weights and having a second one live before the first is released is an OOM
/// kill on a phone. Releasing the resident engine BEFORE constructing the new
/// one is the whole invariant, and it lives here and nowhere else. It is also
/// the concrete reason llama.cpp is in THIS plugin rather than a second one —
/// two plugins would mean two independent locks and no shared view of what is
/// resident.
///
/// Split out of `LocalLlm::load_model` (which just supplies the lock and the
/// platform factory) so the highest-risk logic in this file is reachable from
/// unit tests with a fake engine and a fake factory.
///
/// Ordering, and why each step is where it is:
/// 1. `take()` empties the slot *first*, so a factory failure at step 3 leaves
///    the slot EMPTY rather than holding a stale engine.
/// 2. The old engine's `unload` is the ONLY thing that frees its model, and a
///    failure aborts the swap. For `LiteRtLmEngine` this is not belt-and-braces:
///    it owns a `PluginHandle`, not the weights — the engine lives in Kotlin
///    (`LiteRtLmEngineHost`) and is released solely by the `unloadModel`
///    forward, which can genuinely reject (see `LocalLlmPlugin.unloadModel`,
///    including its "plugin has been destroyed" arm). Dropping the Rust struct
///    frees nothing. Proceeding past a failed unload would construct and load
///    the second engine while the first still holds its weights — exactly the
///    OOM this function exists to prevent.
/// 3. The slot stays EMPTY on that abort. The old engine is dropped without a
///    second unload attempt and is deliberately NOT put back: we cannot know
///    what state it is in, and a slot holding an engine whose weights may or
///    may not have been freed is worse than an empty slot, which at least makes
///    the next `load_model` construct something known-fresh.
fn load_into_slot(
    slot: &mut Option<Box<dyn LocalLlmEngine>>,
    requested: Runtime,
    payload: &LoadModelRequest,
    new_engine: impl FnOnce(Runtime) -> Result<Box<dyn LocalLlmEngine>>,
) -> Result<LoadModelResponse> {
    if slot.as_ref().map(|engine| engine.runtime()) != Some(requested) {
        if let Some(mut old) = slot.take() {
            let resident = old.runtime();
            old.unload().map_err(|err| {
                // Attributable on purpose: a caller must be able to tell "could
                // not release the previous model" apart from "could not load
                // the new one", because only the former means memory is still
                // held by something we no longer have a handle to.
                Error::Message(format!(
                    "could not release the resident {} model before switching to {}: {err}",
                    resident.as_str(),
                    requested.as_str(),
                ))
            })?;
        }
        *slot = Some(new_engine(requested)?);
    }
    // Same runtime as the resident engine: the engine's own `load` is
    // responsible for releasing its previous model first (the Kotlin host
    // already does; a Rust-native engine must too).
    slot.as_mut().expect("engine slot populated above").load(payload)
}

fn no_model_loaded() -> Error {
    Error::Message(NO_MODEL_LOADED.into())
}

/// A poisoned lock means an engine call panicked while holding it. There is no
/// safe way to know what state the engine is in after that, so every subsequent
/// call fails loudly rather than silently operating on a half-torn-down engine.
fn poisoned() -> Error {
    Error::Message("local-llm engine lock poisoned by an earlier panic".into())
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use super::*;

    /// Counts what the swap did to it. `generate`/`cancel_generation`/`status`
    /// are unreachable here on purpose — `load_into_slot` must never touch
    /// them, and a panic is a louder failure than a recorded call.
    struct FakeEngine {
        runtime: Runtime,
        unload_result: Result<()>,
        loads: Arc<AtomicUsize>,
        unloads: Arc<AtomicUsize>,
    }

    impl FakeEngine {
        fn new(runtime: Runtime) -> Self {
            Self {
                runtime,
                unload_result: Ok(()),
                loads: Arc::new(AtomicUsize::new(0)),
                unloads: Arc::new(AtomicUsize::new(0)),
            }
        }

        fn failing_unload(mut self) -> Self {
            self.unload_result = Err(Error::Message("kotlin refused the unload".into()));
            self
        }
    }

    impl LocalLlmEngine for FakeEngine {
        fn load(&mut self, _req: &LoadModelRequest) -> Result<LoadModelResponse> {
            self.loads.fetch_add(1, Ordering::SeqCst);
            Ok(LoadModelResponse {
                active_backend: "cpu".into(),
                supports_speculative_decoding: None,
            })
        }

        fn generate(&self, _req: &LocalLlmRequest, _on_event: Channel<LlmEvent>) -> Result<()> {
            unreachable!("the swap path must not call generate")
        }

        fn cancel_generation(&self, _request_id: &str) -> Result<()> {
            unreachable!("the swap path must not call cancel_generation")
        }

        fn unload(&mut self) -> Result<()> {
            self.unloads.fetch_add(1, Ordering::SeqCst);
            match &self.unload_result {
                Ok(()) => Ok(()),
                Err(err) => Err(Error::Message(err.to_string())),
            }
        }

        fn status(&self) -> Result<StatusResponse> {
            unreachable!("the swap path must not call status")
        }

        fn runtime(&self) -> Runtime {
            self.runtime
        }
    }

    fn request(runtime: Runtime) -> LoadModelRequest {
        LoadModelRequest {
            model_path: "/models/model".into(),
            backend: "auto".into(),
            cache_dir: None,
            speculative_decoding: None,
            runtime: runtime.as_str().into(),
            context_size: None,
        }
    }

    #[test]
    fn loads_into_an_empty_slot() {
        let engine = FakeEngine::new(Runtime::LitertLm);
        let loads = Arc::clone(&engine.loads);
        let mut slot: Option<Box<dyn LocalLlmEngine>> = None;

        let response = load_into_slot(
            &mut slot,
            Runtime::LitertLm,
            &request(Runtime::LitertLm),
            |_| Ok(Box::new(engine)),
        )
        .expect("load should succeed");

        assert_eq!(response.active_backend, "cpu");
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        assert_eq!(slot.as_ref().map(|e| e.runtime()), Some(Runtime::LitertLm));
    }

    #[test]
    fn same_runtime_load_reuses_the_resident_engine() {
        let engine = FakeEngine::new(Runtime::LitertLm);
        let loads = Arc::clone(&engine.loads);
        let unloads = Arc::clone(&engine.unloads);
        let mut slot: Option<Box<dyn LocalLlmEngine>> = Some(Box::new(engine));

        load_into_slot(&mut slot, Runtime::LitertLm, &request(Runtime::LitertLm), |_| {
            panic!("a same-runtime load must not construct a second engine")
        })
        .expect("load should succeed");

        assert_eq!(loads.load(Ordering::SeqCst), 1, "reload goes to the resident engine");
        assert_eq!(unloads.load(Ordering::SeqCst), 0, "resident engine must not be torn down");
        assert_eq!(slot.as_ref().map(|e| e.runtime()), Some(Runtime::LitertLm));
    }

    #[test]
    fn cross_runtime_swap_unloads_the_old_engine_before_constructing_the_new_one() {
        let old = FakeEngine::new(Runtime::LitertLm);
        let unloads = Arc::clone(&old.unloads);
        let mut slot: Option<Box<dyn LocalLlmEngine>> = Some(Box::new(old));

        let unloads_seen_by_factory = Cell::new(usize::MAX);
        load_into_slot(&mut slot, Runtime::LlamaCpp, &request(Runtime::LlamaCpp), |runtime| {
            unloads_seen_by_factory.set(unloads.load(Ordering::SeqCst));
            Ok(Box::new(FakeEngine::new(runtime)))
        })
        .expect("load should succeed");

        assert_eq!(
            unloads_seen_by_factory.get(),
            1,
            "the old engine must be released BEFORE the new one is constructed",
        );
        assert_eq!(slot.as_ref().map(|e| e.runtime()), Some(Runtime::LlamaCpp));
    }

    #[test]
    fn factory_failure_leaves_the_slot_empty() {
        let old = FakeEngine::new(Runtime::LitertLm);
        let unloads = Arc::clone(&old.unloads);
        let mut slot: Option<Box<dyn LocalLlmEngine>> = Some(Box::new(old));

        let err = load_into_slot(&mut slot, Runtime::LlamaCpp, &request(Runtime::LlamaCpp), |_| {
            Err(Error::Message(LLAMA_CPP_NOT_IMPLEMENTED.into()))
        })
        .expect_err("factory failure must propagate");

        assert_eq!(err.to_string(), LLAMA_CPP_NOT_IMPLEMENTED);
        assert_eq!(unloads.load(Ordering::SeqCst), 1, "the old engine was still released");
        assert!(slot.is_none(), "a failed factory must not leave a stale engine resident");
    }

    #[test]
    fn failed_unload_aborts_the_swap_and_leaves_the_slot_empty() {
        let old = FakeEngine::new(Runtime::LitertLm).failing_unload();
        let mut slot: Option<Box<dyn LocalLlmEngine>> = Some(Box::new(old));

        let err = load_into_slot(&mut slot, Runtime::LlamaCpp, &request(Runtime::LlamaCpp), |_| {
            panic!("a failed unload must abort the swap before the new engine is constructed")
        })
        .expect_err("a failed unload must propagate");

        let message = err.to_string();
        assert!(
            message.contains("could not release the resident litert-lm model"),
            "the error must be attributable to the release, not the load: {message}",
        );
        assert!(message.contains("kotlin refused the unload"), "underlying cause kept: {message}");
        assert!(
            slot.is_none(),
            "an engine whose weights may or may not be freed must not stay resident",
        );
    }
}
