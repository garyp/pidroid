//! The JNI entries of `libpidroid_convert.so`, loaded only by Android's isolated
//! `app.pidroid.convert.ConvertService` process (`ConvertNative`).

use std::fs::File;
use std::io::Write as _;
use std::os::fd::FromRawFd;

use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JByteArray, JLongArray, JObject, JString, ReleaseMode};
use jni::sys::jint;
use jni::{Env, EnvUnowned};

use crate::memory::{limit, Counted};
use crate::Op;

type JniResult<T> = Result<T, jni::errors::Error>;

fn params(env: &Env, params: &JLongArray) -> JniResult<Vec<i64>> {
    let mut out = vec![0i64; params.len(env)?];
    params.get_region(env, 0, &mut out)?;
    Ok(out)
}

/// Runs `f` on `input`'s elements, borrowed (ART pins a large array rather than copying it, so
/// the input is not held twice).
fn with_bytes<T>(env: &Env, input: &JByteArray, f: impl FnOnce(&[u8]) -> T) -> JniResult<T> {
    // SAFETY: the service hands each array to one call and does not touch it meanwhile.
    let elements = unsafe { input.get_elements(env, ReleaseMode::NoCopyBack)? };
    // SAFETY: i8 and u8 have the same layout.
    let bytes =
        unsafe { std::slice::from_raw_parts(elements.as_ptr().cast::<u8>(), elements.len()) };
    Ok(f(bytes))
}

/// `byte[] ConvertNative.run(int op, long[] params, byte[] input)`: [`crate::run`], its wire
/// format. Bad arguments or a conversion error are thrown as a `RuntimeException`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_convert_ConvertNative_run<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    op: jint,
    params_array: JLongArray<'caller>,
    input: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned_env
        .with_env(|env| -> JniResult<JByteArray<'caller>> {
            let p = params(env, &params_array)?;
            let op = Op::decode(op, &p)
                .ok_or_else(|| jni::errors::Error::ParseFailed(format!("bad op {op} {p:?}")))?;
            let out = with_bytes(env, &input, |bytes| crate::run(op, bytes))?
                .map_err(jni::errors::Error::ParseFailed)?;
            env.byte_array_from_slice(&out)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// `void ConvertNative.stream(int op, long[] params, int inFd, int outFd)`: [`crate::run_stream`]
/// between two descriptors, which this call takes and closes. Bad arguments or a conversion
/// error are thrown as a `RuntimeException`, and leave the output without its status byte.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_convert_ConvertNative_stream<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    op: jint,
    params_array: JLongArray<'caller>,
    in_fd: jint,
    out_fd: jint,
) {
    // SAFETY: the service detached both descriptors for this call and keeps no copy.
    let (input, output) = unsafe { (File::from_raw_fd(in_fd), File::from_raw_fd(out_fd)) };
    unowned_env
        .with_env(|env| -> JniResult<()> {
            let p = params(env, &params_array)?;
            let op = Op::decode(op, &p)
                .ok_or_else(|| jni::errors::Error::ParseFailed(format!("bad op {op} {p:?}")))?;
            crate::set_up(op, crate::memory::limit_op, &mut &output)
                .map_err(jni::errors::Error::ParseFailed)?;
            stream(op, input, output).map_err(jni::errors::Error::ParseFailed)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

/// [`crate::run_stream`], with a build that panics or is refused saying so in its output: the
/// reader sees only the output, and one without its status byte reads as a kill, which may not
/// repeat, while these would.
fn stream(op: Op, input: File, output: File) -> Result<(), String> {
    let report = output.try_clone().map_err(|e| e.to_string())?;
    let run = std::panic::AssertUnwindSafe(|| crate::run_stream(op, input, output));
    let failed = match std::panic::catch_unwind(run) {
        Ok(Ok(())) => return Ok(()),
        Ok(Err(e @ crate::StreamError::Io(..))) => return Err(e.to_string()),
        Ok(Err(e)) => e.to_string(),
        // A build writes its output when it is made, so none is there to spoil.
        Err(panic) => format!("panicked: {}", panic_text(&*panic)),
    };
    if matches!(op, Op::Bundle { .. }) {
        let wire = pidroid_convert_wire::encode_bundle(&Err(failed.clone()));
        let _ = (&report).write_all(&wire);
    }
    Err(failed)
}

fn panic_text(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or("no message")
}

/// `String ConvertNative.limitMemory(int kind, long headroomBytes)`: lowers this process's own
/// `RLIMIT_AS` (`kind` 0) or `RLIMIT_DATA` (1) to what it holds now plus `headroomBytes`, for
/// the debug build's measurements. Returns what was set, or why it was not.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_convert_ConvertNative_limitMemory<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    kind: jint,
    headroom: jni::sys::jlong,
) -> JString<'caller> {
    unowned_env
        .with_env(|env| -> JniResult<JString<'caller>> {
            env.new_string(limit_memory(kind, u64::try_from(headroom).unwrap_or(0)))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

fn limit_memory(kind: jint, headroom: u64) -> String {
    let (name, counted) = match kind {
        0 => ("RLIMIT_AS", Counted::AddressSpace),
        1 => ("RLIMIT_DATA", Counted::Data),
        _ => return format!("no limit of kind {kind}"),
    };
    match limit(counted, headroom) {
        Ok(cap) => format!("{name} set to {cap} bytes (headroom {headroom})"),
        Err(e) => format!("{name} refused: {e}"),
    }
}
