//! The JNI entries of `libpidroid_convert.so`, loaded only by Android's isolated
//! `app.pidroid.convert.ConvertService` process (`ConvertNative`).

use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JByteArray, JLongArray, JObject, ReleaseMode};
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
