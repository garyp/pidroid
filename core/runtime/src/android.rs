//! The JNI entry of `libpidroid_runtime.so`, loaded only by Android's isolated
//! `app.pidroid.runtime.RuntimeService` process (`RuntimeNative`), as pidroid-codemode's, and by
//! the isolated `app.pidroid.trusted.TrustedService` process (`TrustedNative`).

use std::fs::File;
use std::os::fd::FromRawFd;

use jni::objects::JObject;
use jni::sys::jint;
use jni::EnvUnowned;

/// `kind` 0: one sandbox job (pidroid-core's `ChildKind::Sandbox`).
const KIND_SANDBOX: jint = 0;
/// `kind` 1: the agent's runtime (pidroid-core's `ChildKind::Runtime`, `RemoteFactory`).
const KIND_RUNTIME: jint = 1;

/// `void RuntimeNative.serve(int inFd, int outFd, int kind)`: [`crate::child::serve_sandbox`]
/// (kind 0) or [`crate::child::serve_runtime`] (kind 1) on the two pipe ends the service
/// detached for it. Never returns: the process exits when the job or the runtime ends. Any other
/// kind, or a bad descriptor, exits at once, so the core sees the child's output end.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_runtime_RuntimeNative_serve<'caller>(
    _env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    input: jint,
    output: jint,
    kind: jint,
) {
    if input < 0 || output < 0 || !matches!(kind, KIND_SANDBOX | KIND_RUNTIME) {
        crate::child::exit_now();
    }
    // SAFETY: RuntimeService detached both descriptors (`ParcelFileDescriptor.detachFd`) for
    // this call alone, so nothing else owns or closes them.
    let (input, output) = unsafe { (File::from_raw_fd(input), File::from_raw_fd(output)) };
    if kind == KIND_RUNTIME {
        crate::child::serve_runtime(input, output)
    } else {
        crate::child::serve_sandbox(input, output)
    }
}

/// `void TrustedNative.serve(int inFd, int outFd)`: [`crate::trusted_child::serve_trusted`] on
/// the two pipe ends the service detached for it. Never returns.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_trusted_TrustedNative_serve<'caller>(
    _env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    input: jint,
    output: jint,
) {
    if input < 0 || output < 0 {
        crate::child::exit_now();
    }
    // SAFETY: TrustedService detached both descriptors for this call alone.
    let (input, output) = unsafe { (File::from_raw_fd(input), File::from_raw_fd(output)) };
    crate::trusted_child::serve_trusted(input, output)
}
