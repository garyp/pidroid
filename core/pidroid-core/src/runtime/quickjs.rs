//! The QuickJS side of the actor: one `AsyncRuntime` + `AsyncContext`, the loaded module
//! namespaces, host-function installation and boundary (de)serialisation of call values.
//!
//! Everything here lives on the actor thread; nothing is shared across threads.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rquickjs::function::{Rest, This};
use rquickjs::promise::MaybePromise;
use rquickjs::{
    qjs, AsyncContext, AsyncRuntime, Coerced, Ctx, Exception, FromJs, Function, Module, Object,
    Persistent, Promise, TypedArray, Value,
};

use super::{HostFn, RuntimeError, RuntimeLimits};
use crate::boundary::{self, B64_TAG, BIGINT_TAG};

/// Start of the current CPU slice, as nanoseconds since `base`.
///
/// A slice starts every time Rust hands control to JS, before any JS runs, so time spent
/// awaiting the host never counts. Reset points:
/// - [`Engine::load_module`] (declaration and module evaluation) and [`Engine::call`];
/// - host-promise resolution, in [`host_function`] just before the promise settles;
/// - timer callbacks (Task 4) and `fetch_read` resolution (Task 6) must call
///   [`SliceClock::start`] the same way before resuming JS.
///
/// The interrupt handler installed by [`Engine::new`] reads it.
#[derive(Clone)]
pub(super) struct SliceClock {
    base: Instant,
    start_ns: Arc<AtomicU64>,
}

impl SliceClock {
    fn new() -> Self {
        Self {
            base: Instant::now(),
            start_ns: Arc::new(AtomicU64::new(0)),
        }
    }

    fn now_ns(&self) -> u64 {
        u64::try_from(self.base.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }

    /// Starts a new slice now.
    pub(super) fn start(&self) {
        self.start_ns.store(self.now_ns(), Ordering::Relaxed);
    }

    /// Time spent in the current slice.
    fn elapsed(&self) -> Duration {
        let start = self.start_ns.load(Ordering::Relaxed);
        Duration::from_nanos(self.now_ns().saturating_sub(start))
    }
}

/// A module namespace kept alive across `async_with` scopes.
#[derive(Clone)]
struct Namespace(Persistent<Object<'static>>);

// SAFETY: a `Persistent` holds a raw runtime pointer and is therefore `!Send`. The `parallel`
// feature makes `async_with` demand `Send` closures, but every `Namespace` is created, moved
// and dropped on the single actor thread that owns the runtime; it never crosses threads.
unsafe impl Send for Namespace {}

pub(super) struct Engine {
    // Field order is drop order: namespaces must go before the context and runtime.
    modules: RefCell<HashMap<String, Namespace>>,
    ctx: AsyncContext,
    rt: AsyncRuntime,
    slice: SliceClock,
    heap_bytes: usize,
}

impl Engine {
    /// Creates the runtime with `limits.heap_bytes` as its heap cap and an interrupt handler
    /// that stops JS once the current slice exceeds `limits.cpu_slice` (setting `poisoned`
    /// itself, so a trip inside a job run by [`Engine::drive`] poisons too), and stops it
    /// as soon as JS runs again after `poisoned` is set.
    pub(super) async fn new(
        limits: RuntimeLimits,
        host: HashMap<String, HostFn>,
        poisoned: Arc<AtomicBool>,
    ) -> Result<Self, RuntimeError> {
        let rt = AsyncRuntime::new().map_err(|e| RuntimeError::Js(e.to_string()))?;
        rt.set_memory_limit(limits.heap_bytes).await;
        let slice = SliceClock::new();
        let watchdog = slice.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            if poisoned.load(Ordering::Relaxed) {
                return true;
            }
            // Only the watchdog raises the (uncatchable) interrupt, so tripping it always
            // leaves JS state killed midway.
            let tripped = watchdog.elapsed() > limits.cpu_slice;
            if tripped {
                poisoned.store(true, Ordering::Relaxed);
            }
            tripped
        })))
        .await;
        let ctx = AsyncContext::full(&rt)
            .await
            .map_err(|e| RuntimeError::Js(e.to_string()))?;
        let host_slice = slice.clone();
        ctx.with(move |ctx| -> Result<(), RuntimeError> {
            install_host(&ctx, host, host_slice).map_err(|e| js_error(&ctx, e))
        })
        .await?;
        Ok(Self {
            modules: RefCell::new(HashMap::new()),
            ctx,
            rt,
            slice,
            heap_bytes: limits.heap_bytes,
        })
    }

    /// Whether the heap is at or near the cap: QuickJS cannot allocate another 1/16 of it.
    /// QuickJS's "out of memory" is a catchable `InternalError` and can also be raised inside
    /// a job run by [`Engine::drive`], so the actor checks this around every command instead
    /// of relying on the error reaching a command result. The check is a single probe
    /// allocation through QuickJS's accounting (O(1)); `memory_usage()` walks the whole heap.
    pub(super) async fn heap_at_cap(&self) -> bool {
        let probe = (self.heap_bytes / 16).max(1);
        self.ctx
            .with(move |ctx| {
                // SAFETY: we hold the runtime lock inside `with`; the probe is freed at once
                // and never touched.
                unsafe {
                    let rt = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
                    let ptr = qjs::js_malloc_rt(rt, probe as _);
                    if ptr.is_null() {
                        return true;
                    }
                    qjs::js_free_rt(rt, ptr);
                    false
                }
            })
            .await
    }

    /// Future that drives spawned JS futures (host promises, later timers) between calls.
    pub(super) fn drive(&self) -> rquickjs::runtime::DriveFuture {
        self.rt.drive()
    }

    pub(super) async fn load_module(
        &self,
        name: String,
        source: String,
    ) -> Result<(), RuntimeError> {
        self.slice.start();
        let key = name.clone();
        let ns = self
            .ctx
            .async_with(async move |ctx| -> Result<Namespace, RuntimeError> {
                let res: rquickjs::Result<Namespace> = async {
                    let (module, done) = Module::declare(ctx.clone(), name, source)?.eval()?;
                    done.into_future::<Value>().await?;
                    Ok(Namespace(Persistent::save(&ctx, module.namespace()?)))
                }
                .await;
                res.map_err(|e| js_error(&ctx, e))
            })
            .await?;
        self.modules.borrow_mut().insert(key, ns);
        Ok(())
    }

    pub(super) async fn call(
        &self,
        module: &str,
        export: &str,
        args_json: String,
    ) -> Result<String, RuntimeError> {
        let ns = self
            .modules
            .borrow()
            .get(module)
            .cloned()
            .ok_or_else(|| RuntimeError::Js(format!("module not loaded: {module}")))?;
        let export = export.to_string();
        self.slice.start();
        self.ctx
            .async_with(async move |ctx| -> Result<String, RuntimeError> {
                // Capture the whole `Send` wrapper, not just its `!Send` field.
                let ns = ns;
                let res: rquickjs::Result<String> = async {
                    let ns = ns.0.restore(&ctx)?;
                    let f: Function = ns.get(export.as_str())?;
                    let args = decode_json(&ctx, &args_json)?;
                    let args = args.into_array().ok_or_else(|| {
                        Exception::throw_type(&ctx, "call arguments must be a JSON array")
                    })?;
                    let args: Vec<Value> = args.iter().collect::<rquickjs::Result<_>>()?;
                    let ret: Value = f.call((Rest(args),))?;
                    let ret: Value = MaybePromise::from_value(ret).into_future().await?;
                    encode_json(&ctx, ret)
                }
                .await;
                res.map_err(|e| js_error(&ctx, e))
            })
            .await
    }

    /// Drops module namespaces while holding the runtime lock, before the runtime goes away.
    pub(super) async fn shutdown(&self) {
        let modules = std::mem::take(&mut *self.modules.borrow_mut());
        let modules: Vec<Namespace> = modules.into_values().collect();
        self.ctx.with(move |_ctx| drop(modules)).await;
    }
}

/// Installs `globalThis.__host` with one `(json: string) => Promise<string>` per host function.
fn install_host<'js>(
    ctx: &Ctx<'js>,
    host: HashMap<String, HostFn>,
    slice: SliceClock,
) -> rquickjs::Result<()> {
    let obj = Object::new(ctx.clone())?;
    for (name, f) in host {
        obj.set(name, host_function(ctx, f, slice.clone())?)?;
    }
    ctx.globals().set("__host", obj)
}

fn host_function<'js>(
    ctx: &Ctx<'js>,
    f: HostFn,
    slice: SliceClock,
) -> rquickjs::Result<Function<'js>> {
    Function::new(
        ctx.clone(),
        move |ctx: Ctx<'js>, json: String| -> rquickjs::Result<Promise<'js>> {
            let fut = f(json);
            let slice = slice.clone();
            let rctx = ctx.clone();
            Promise::wrap_future(&ctx, async move {
                let res = fut.await;
                // Resolving the promise hands control back to JS: a new slice starts.
                slice.start();
                res.map_err(|msg| Exception::throw_message(&rctx, &msg))
            })
        },
    )
}

/// `JSON.parse` with a reviver that turns `$b64` / `$bigint` tags into `Uint8Array` / `bigint`.
fn decode_json<'js>(ctx: &Ctx<'js>, text: &str) -> rquickjs::Result<Value<'js>> {
    let reviver = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>, _key: Value<'js>, v: Value<'js>| revive(&ctx, v),
    )?;
    let parse: Function = ctx.globals().get::<_, Object>("JSON")?.get("parse")?;
    parse.call((text, reviver))
}

fn revive<'js>(ctx: &Ctx<'js>, v: Value<'js>) -> rquickjs::Result<Value<'js>> {
    let Some(obj) = v.as_object().filter(|_| !v.is_array()) else {
        return Ok(v);
    };
    let keys: Vec<String> = obj.keys().collect::<rquickjs::Result<_>>()?;
    let [key] = keys.as_slice() else {
        return Ok(v);
    };
    let inner: Value = obj.get(key.as_str())?;
    let Some(text) = inner.as_string() else {
        return Ok(v);
    };
    match key.as_str() {
        B64_TAG => {
            let bytes = boundary::b64_decode(&text.to_string()?)
                .ok_or_else(|| Exception::throw_message(ctx, "invalid base64"))?;
            Ok(TypedArray::<u8>::new(ctx.clone(), bytes)?.into_value())
        }
        BIGINT_TAG => ctx.globals().get::<_, Function>("BigInt")?.call((inner,)),
        _ => Ok(v),
    }
}

/// `JSON.stringify` with a replacer that turns `Uint8Array` / `ArrayBuffer` / `bigint` into tags.
/// A top-level `undefined` encodes as `null`.
fn encode_json<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> rquickjs::Result<String> {
    let replacer = Function::new(
        ctx.clone(),
        |ctx: Ctx<'js>,
         holder: This<Value<'js>>,
         key: String,
         v: Value<'js>|
         -> rquickjs::Result<Value<'js>> {
            // Like boundary.ts: inspect the raw value, before any toJSON conversion.
            let raw: Value = match holder.0.as_object() {
                Some(h) => h.get(key.as_str())?,
                None => v.clone(),
            };
            replace(&ctx, raw, v)
        },
    )?;
    match ctx.json_stringify_replacer(value, replacer)? {
        Some(s) => s.to_string(),
        None => Ok("null".to_string()),
    }
}

fn replace<'js>(ctx: &Ctx<'js>, raw: Value<'js>, v: Value<'js>) -> rquickjs::Result<Value<'js>> {
    let tag = |tag: &str, text: String| -> rquickjs::Result<Value<'js>> {
        let o = Object::new(ctx.clone())?;
        o.set(tag, text)?;
        Ok(o.into_value())
    };
    if raw.type_of() == rquickjs::Type::BigInt {
        let text = Coerced::<String>::from_js(ctx, raw)?.0;
        return tag(BIGINT_TAG, text);
    }
    if let Some(obj) = raw.as_object() {
        if let Ok(arr) = TypedArray::<u8>::from_object(obj.clone()) {
            // SAFETY: the slice is copied into base64 before any JS runs again.
            let text = boundary::b64_encode(unsafe { arr.as_bytes() }.unwrap_or_default());
            return tag(B64_TAG, text);
        }
        if let Some(buf) = rquickjs::ArrayBuffer::from_object(obj.clone()) {
            // SAFETY: as above.
            let text = boundary::b64_encode(unsafe { buf.as_bytes() }.unwrap_or_default());
            return tag(B64_TAG, text);
        }
    }
    Ok(v)
}

/// QuickJS's uncatchable exception raised when the interrupt handler returns `true`.
const INTERRUPTED: &str = "InternalError: interrupted";
/// QuickJS's exception for an allocation that would exceed the memory limit.
const OUT_OF_MEMORY: &str = "InternalError: out of memory";

/// Converts an rquickjs error into a [`RuntimeError`], taking the pending exception if any.
/// QuickJS's "interrupted" and "out of memory" `InternalError`s map to `CpuBudgetExceeded`
/// and `HeapExhausted`; everything else is `Js`.
fn js_error(ctx: &Ctx<'_>, e: rquickjs::Error) -> RuntimeError {
    if matches!(e, rquickjs::Error::Allocation) {
        return RuntimeError::HeapExhausted;
    }
    if !e.is_exception() {
        return RuntimeError::Js(e.to_string());
    }
    let exc = ctx.catch();
    let text = match Coerced::<String>::from_js(ctx, exc) {
        Ok(s) => s.0,
        Err(_) => "<unprintable exception>".to_string(),
    };
    match text.as_str() {
        INTERRUPTED => RuntimeError::CpuBudgetExceeded,
        OUT_OF_MEMORY => RuntimeError::HeapExhausted,
        _ => RuntimeError::Js(text),
    }
}
