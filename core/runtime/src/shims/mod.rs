//! PiDroid's own Web API globals for the agent runtime (`llrt_modules` is not used: its only
//! release depends on rquickjs ^0.11).
//!
//! [`install_shims`] installs the Rust natives as `globalThis.__native` ([`natives`]) and then
//! evaluates `globals.js`, which defines the JS-facing globals on top of them. QuickJS-ng
//! already provides `queueMicrotask`, `performance`, `atob` and `btoa`; `globals.js` keeps
//! those (wrapping `queueMicrotask` so a throwing callback is reported instead of failing the
//! job) and fills in the rest.
//!
//! `fetch` (with `Headers`, `Request`, `Response`, `Blob` and a small `ReadableStream`, `WritableStream` and `TransformStream`) runs over the
//! `fetch_open` / `fetch_read` / `fetch_abort` host functions of `pidroid_core::egress::Egress`,
//! which `globals.js` captures from `globalThis.__host` (installed before the shims). Without
//! them `fetch` rejects with a `TypeError`. All egress policy lives in Rust.

mod bytes;
mod natives;
mod timezone;
mod webcrypto;

use std::sync::Arc;

use rquickjs::{context::EvalOptions, Ctx, JsLifetime};

const GLOBALS_JS: &str = include_str!("globals.js");

/// Called just before a native promise that resumes JS (a timer) settles. The runtime stores
/// one in the context's userdata to start a new CPU slice there; without one it is skipped.
/// It returns `false` when JS must not resume (the CPU watchdog has tripped): the timer then
/// settles as cancelled, so its callback never runs.
#[derive(Clone)]
pub(crate) struct ResumeHook(pub(crate) Arc<dyn Fn() -> bool + Send + Sync>);

// SAFETY: `ResumeHook` holds no `'js` data, so changing its lifetime changes nothing.
unsafe impl<'js> JsLifetime<'js> for ResumeHook {
    type Changed<'to> = ResumeHook;
}

/// How much of the runtime's heap is free and how large it is, in bytes. The runtime stores one in the
/// context's userdata for `heapHasRoom`; without one there is always room.
#[derive(Clone)]
pub(crate) struct HeapRoom(pub(crate) Arc<dyn Fn() -> (usize, usize) + Send + Sync>);

// SAFETY: `HeapRoom` holds no `'js` data, so changing its lifetime changes nothing.
unsafe impl<'js> JsLifetime<'js> for HeapRoom {
    type Changed<'to> = HeapRoom;
}

/// Installs the Web API globals into `ctx`. Call it once per context, before any module loads.
pub async fn install_shims<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    natives::install(ctx)?;
    let mut opts = EvalOptions::default();
    opts.global = true;
    opts.strict = true;
    opts.filename = Some("pidroid:globals.js".into());
    ctx.eval_with_options::<(), _>(GLOBALS_JS, opts)
}
