//! Upcalls into Kotlin's `app.pidroid.core.HostBridge`: the Keystore that wraps the data key
//! ([`KeyWrapper`], kind 1) and the platform that carries out wake plans ([`Platform`]).
//!
//! Every upcall attaches the calling thread (a tokio worker, or the Java thread of a JNI entry
//! point). `HostBridge` has no catch-all: a Java exception is cleared and converted here, in
//! [`upcall`], and nowhere else (ruling Q14).

use std::sync::Arc;

use ::jni::objects::{JByteArray, JObject, JValue};
use ::jni::refs::Global;
use ::jni::{jni_sig, jni_str, Env, JavaVM};
use zeroize::Zeroizing;

use crate::secrets::{KeyWrapper, SecretError};
use crate::waker::{Platform, WakePlan};

/// The wrapper kind stored in the key file for a key wrapped by the Android Keystore.
pub const KEYSTORE_KIND: u8 = 1;

pub struct AndroidBridge {
    vm: JavaVM,
    bridge: Arc<Global<JObject<'static>>>,
    /// The Keystore alias of the key that wraps the data key.
    alias: String,
}

impl AndroidBridge {
    pub fn new(env: &mut Env, bridge: &JObject, alias: &str) -> ::jni::errors::Result<Self> {
        Ok(Self {
            vm: env.get_java_vm()?,
            bridge: Arc::new(env.new_global_ref(bridge)?),
            alias: alias.to_string(),
        })
    }

    /// The same `HostBridge`, wrapping with Keystore key `alias` (the self-tests' probe
    /// alias, ruling Q1).
    #[cfg(feature = "test-hooks")]
    pub fn with_alias(&self, alias: &str) -> Self {
        Self {
            vm: self.vm.clone(),
            bridge: self.bridge.clone(),
            alias: alias.to_string(),
        }
    }

    /// Calls `byte[] method(String alias, byte[] input)` on the bridge and returns the result.
    /// Both Java arrays are zeroed before returning: `input` may be the plain key (`wrapKey`)
    /// and the result may be the unwrapped key (`unwrapKey`: Keystore `doFinal`'s own array).
    fn bytes_call(&self, unwrap: bool, input: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        upcall(&self.vm, |env| {
            let alias = env.new_string(&self.alias).map_err(|e| caught(env, e))?;
            let arg = env
                .byte_array_from_slice(input)
                .map_err(|e| caught(env, e))?;
            let name = if unwrap {
                jni_str!("unwrapKey")
            } else {
                jni_str!("wrapKey")
            };
            let res = env
                .call_method(
                    self.bridge.as_ref(),
                    name,
                    jni_sig!("(Ljava/lang/String;[B)[B"),
                    &[JValue::Object(&alias), JValue::Object(&arg)],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e));
            // Cleared above, so the array can be written again.
            zero_array(env, &arg, input.len())?;
            let out = JByteArray::cast_local(env, res?).map_err(|e| caught(env, e))?;
            let bytes = env
                .convert_byte_array(&out)
                .map(Zeroizing::new)
                .map_err(|e| caught(env, e));
            zero_array(env, &out, bytes.as_ref().map_or(0, |b| b.len()))?;
            bytes
        })
    }
}

/// Overwrites the first `len` bytes of `array` with zeros.
fn zero_array(env: &mut Env, array: &JByteArray, len: usize) -> Result<(), String> {
    array
        .set_region(env, 0, &vec![0i8; len])
        .map_err(|e| caught(env, e))
}

/// Describes the JNI failure `e`. A pending Java exception is cleared here (the one place
/// Rust clears them) and described as `"<class>: <message>"`.
fn caught(env: &mut Env, e: ::jni::errors::Error) -> String {
    match env.exception_catch() {
        Err(::jni::errors::Error::CaughtJavaException { name, msg, .. }) => {
            format!("{name}: {msg}")
        }
        _ => e.to_string(),
    }
}

/// Runs `f` with the current thread attached. `f` clears any exception it causes ([`caught`]);
/// one left pending anyway is cleared on the way out.
fn upcall<T>(vm: &JavaVM, f: impl FnOnce(&mut Env) -> Result<T, String>) -> Result<T, String> {
    vm.attach_current_thread(|env| -> ::jni::errors::Result<Result<T, String>> {
        let out = f(env);
        if env.exception_check() {
            let e = caught(env, ::jni::errors::Error::JavaException);
            return Ok(out.and(Err(e)));
        }
        Ok(out)
    })
    .unwrap_or_else(|e| Err(format!("JNI attach: {e}")))
}

impl KeyWrapper for AndroidBridge {
    fn kind(&self) -> u8 {
        KEYSTORE_KIND
    }

    fn wrap(&self, key: &[u8]) -> Result<Vec<u8>, SecretError> {
        self.bytes_call(false, key)
            .map(|wrapped| wrapped.to_vec())
            .map_err(|e| SecretError::Cipher(format!("Keystore wrap: {e}")))
    }

    fn unwrap(&self, wrapped: &[u8]) -> Result<Zeroizing<Vec<u8>>, SecretError> {
        self.bytes_call(true, wrapped)
            .map_err(|e| SecretError::Cipher(format!("Keystore unwrap: {e}")))
    }
}

impl Platform for AndroidBridge {
    fn apply(&self, plan: &WakePlan) {
        let ms = |v: Option<u64>| v.map_or(-1, |v| i64::try_from(v).unwrap_or(i64::MAX));
        let res = upcall(&self.vm, |env| {
            env.call_method(
                self.bridge.as_ref(),
                jni_str!("applyWake"),
                jni_sig!("(ZJJ)V"),
                &[
                    JValue::Bool(plan.service),
                    JValue::Long(ms(plan.wakelock_ms)),
                    JValue::Long(ms(plan.alarm_at_ms)),
                ],
            )
            .and_then(|v| v.v())
            .map_err(|e| caught(env, e))
        });
        if let Err(e) = res {
            log::error!("applyWake {plan:?} failed: {e}");
        }
    }
}
