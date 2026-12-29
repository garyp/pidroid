//! The JNI entries of `libpidroid_convert.so`, loaded only by Android's isolated
//! `app.pidroid.convert.ConvertService` process (`ConvertNative`).

use std::fs::File;
use std::os::fd::FromRawFd;

use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JByteArray, JLongArray, JObject, JString, ReleaseMode};
use jni::sys::jint;
use jni::{Env, EnvUnowned};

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
            crate::run_stream(op, input, output)
                .map_err(|e| jni::errors::Error::ParseFailed(e.to_string()))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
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
    use rustix::process::{setrlimit, Resource, Rlimit};

    let (name, field, resource) = match kind {
        0 => ("RLIMIT_AS", "VmSize:", Resource::As),
        1 => ("RLIMIT_DATA", "VmData:", Resource::Data),
        _ => return format!("no limit of kind {kind}"),
    };
    let held = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix(field))
                .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        });
    let Some(held_kb) = held else {
        return format!("{field} cannot be read");
    };
    let cap = held_kb * 1024 + headroom;
    let limit = Rlimit {
        current: Some(cap),
        maximum: Some(cap),
    };
    match setrlimit(resource, limit) {
        Ok(()) => format!("{name} set to {cap} bytes ({field} {held_kb} kB, headroom {headroom})"),
        Err(e) => format!("{name} refused: {e}"),
    }
}
