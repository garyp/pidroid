//! Upcalls into Kotlin's `app.pidroid.core.HostBridge`: the Keystore that wraps the data key
//! ([`KeyWrapper`], kind 1), the platform that carries out wake plans ([`Platform`]) and the
//! Storage Access Framework trees behind `/shared` ([`SharedFs`]: `safTrees`, `safCall`), and
//! the notifications of what waits ([`Platform::asks`]: `showAsks`) and the awake cap's
//! notification ([`Platform::awake_paused`]: `awakePaused`), and the converter
//! in the isolated `ConvertService` ([`Converter`]: `convert`), and `pidroid:device`'s
//! actions ([`Device`]: `deviceCall`, Kotlin's `DeviceProvider`), and codemode's child
//! processes ([`AndroidCodemodeSpawner`]: `codemodeSpawn`, `codemodeKill`, Kotlin's
//! `CodemodeClient`), and the JS runtime's ([`AndroidRuntimeSpawner`]: `runtimeSpawn`,
//! `runtimeKill`, Kotlin's `RuntimeClient`), and the Anytype bridge ([`AnytypeHost`]:
//! `anytypeFind`, `anytypeConnect`, `anytypeClose`, Kotlin's `AnytypeHost`).
//! Every `/shared` operation is authorized by the VFS before it reaches [`SharedFs`].
//!
//! Every upcall attaches the calling thread (a tokio worker, or the Java thread of a JNI entry
//! point). `HostBridge` has no catch-all: a Java exception is cleared and converted here, in
//! [`upcall`], and nowhere else (ruling Q14).

use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
use std::sync::Arc;
use std::time::Duration;

#[cfg(feature = "test-hooks")]
use ::jni::objects::JLongArray;
use ::jni::objects::{JByteArray, JIntArray, JObject, JString, JValue};
use ::jni::refs::Global;
use ::jni::{jni_sig, jni_str, Env, JavaVM};
use zeroize::Zeroizing;

use serde_json::{json, Value};

use crate::anytype::{AnytypeHost, AnytypeReply};
use crate::codemode::{ChildProcess, CodemodeSpawner};
use crate::convert::{ConvertError, Converter, Op, StallReader};
use crate::device::Device;
use crate::disk_space::Space;
use crate::runtime_child::{ChildKind, RuntimeSpawner};
use crate::secrets::{KeyWrapper, SecretError};
use crate::vfs::{FsError, Prepared, SharedEntry, SharedFs, SharedKind, SharedStat};
use crate::waker::{Alert, Platform, WakePlan};

mod trusted;
pub use trusted::AndroidTrusted;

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

    fn backstop(&self, at_ms: u64) {
        if let Err(e) = self.backstop_call(at_ms) {
            log::error!("backstopAlarm {at_ms} failed: {e}");
        }
    }

    /// `HostBridge.showAsks(json)`, a JSON array of alerts: Kotlin only stores the list and posts
    /// the work to its main thread (we hold `App`'s Inbox lock here), so this returns at once.
    fn asks(&self, alerts: &[Alert]) {
        let json = json!(alerts).to_string();
        let res = upcall(&self.vm, |env| {
            let arg = env.new_string(&json).map_err(|e| caught(env, e))?;
            env.call_method(
                self.bridge.as_ref(),
                jni_str!("showAsks"),
                jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&arg)],
            )
            .and_then(|v| v.v())
            .map_err(|e| caught(env, e))
        });
        if let Err(e) = res {
            log::error!("showAsks ({} waiting) failed: {e}", alerts.len());
        }
    }

    /// `HostBridge.awakePaused(paused)`: posts or removes the awake cap's notification.
    fn awake_paused(&self, paused: bool) {
        let res = upcall(&self.vm, |env| {
            env.call_method(
                self.bridge.as_ref(),
                jni_str!("awakePaused"),
                jni_sig!("(Z)V"),
                &[JValue::Bool(paused)],
            )
            .and_then(|v| v.v())
            .map_err(|e| caught(env, e))
        });
        if let Err(e) = res {
            log::error!("awakePaused {paused} failed: {e}");
        }
    }
}

impl AndroidBridge {
    /// `HostBridge.backstopAlarm(at)`.
    fn backstop_call(&self, at_ms: u64) -> Result<(), String> {
        upcall(&self.vm, |env| {
            env.call_method(
                self.bridge.as_ref(),
                jni_str!("backstopAlarm"),
                jni_sig!("(J)V"),
                &[JValue::Long(i64::try_from(at_ms).unwrap_or(i64::MAX))],
            )
            .and_then(|v| v.v())
            .map_err(|e| caught(env, e))
        })
    }

    /// `HostBridge.safTrees()`: the JSON array of tree names.
    fn saf_trees(&self) -> Result<Vec<String>, String> {
        let json = upcall(&self.vm, |env| {
            let out = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("safTrees"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            let out = env.cast_local::<JString>(out).map_err(|e| caught(env, e))?;
            out.try_to_string(env).map_err(|e| caught(env, e))
        })?;
        serde_json::from_str(&json).map_err(|e| format!("safTrees: {e}"))
    }

    /// `HostBridge.safCall(op, tree, args, fd)`: the reply's `value` and descriptor, or its error.
    /// A JNI failure or an exception is `unknown`.
    fn saf_call(
        &self,
        op: &str,
        tree: &str,
        args: Value,
        from: Option<&File>,
    ) -> Result<(Value, Option<File>), FsError> {
        let shown = format!("/shared/{tree}");
        let from = from.map_or(-1, |f| f.as_raw_fd());
        let reply = upcall(&self.vm, |env| {
            let op = env.new_string(op).map_err(|e| caught(env, e))?;
            let tree = env.new_string(tree).map_err(|e| caught(env, e))?;
            let args = env
                .new_string(args.to_string())
                .map_err(|e| caught(env, e))?;
            let res = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("safCall"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;I)Lapp/pidroid/core/SafResult;"),
                    &[
                        JValue::Object(&op),
                        JValue::Object(&tree),
                        JValue::Object(&args),
                        JValue::Int(from),
                    ],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if res.is_null() {
                return Err("safCall returned null".to_string());
            }
            let json = env
                .get_field(&res, jni_str!("json"), jni_sig!("Ljava/lang/String;"))
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            let json = env.cast_local::<JString>(json).map_err(|e| caught(env, e))?;
            let json = json.try_to_string(env).map_err(|e| caught(env, e))?;
            let fd = env
                .get_field(&res, jni_str!("fd"), jni_sig!("I"))
                .and_then(|v| v.i())
                .map_err(|e| caught(env, e))?;
            // SAFETY: Kotlin detached the descriptor for this reply (`ParcelFileDescriptor.detachFd`) and keeps no
            // copy, so this file owns it.
            let file = (fd >= 0).then(|| unsafe { File::from_raw_fd(fd) });
            Ok((json, file))
        })
        .map_err(|e| FsError::new("unknown", format!("{shown}: SAF call failed: {e}")))?;
        let (json, file) = reply;
        let v: Value = serde_json::from_str(&json)
            .map_err(|e| FsError::new("unknown", format!("{shown}: bad SAF reply: {e}")))?;
        if v["ok"] == json!(true) {
            return Ok((v["value"].clone(), file));
        }
        let message = v["message"]
            .as_str()
            .unwrap_or("SAF call failed")
            .to_string();
        Err(FsError::new(
            saf_code(v["code"].as_str().unwrap_or("")),
            message,
        ))
    }
}

/// A Durable `FileErrorCode` named by Kotlin; anything else is `unknown`.
fn saf_code(code: &str) -> &'static str {
    match code {
        "not_found" => "not_found",
        "permission_denied" => "permission_denied",
        "not_directory" => "not_directory",
        "is_directory" => "is_directory",
        "invalid" => "invalid",
        "not_supported" => "not_supported",
        _ => "unknown",
    }
}

/// `{"kind":"file"|"directory","size","mtimeMs"}` as a [`SharedStat`].
fn saf_stat(v: &Value) -> Result<SharedStat, FsError> {
    let kind = match v["kind"].as_str() {
        Some("file") => SharedKind::File,
        Some("directory") => SharedKind::Dir,
        other => return Err(FsError::new("unknown", format!("bad SAF kind {other:?}"))),
    };
    Ok(SharedStat {
        kind,
        size: v["size"].as_u64().unwrap_or(0),
        mtime_ms: v["mtimeMs"].as_u64().unwrap_or(0),
    })
}

fn rel_json(rel: &[&str]) -> Value {
    json!({ "rel": rel })
}

/// `/shared` over the trees the user picked (`SafTrees` and `SafFs` in Kotlin). Names are matched
/// byte-exact there; a name two children share is `invalid` (`ambiguous name`).
impl SharedFs for AndroidBridge {
    fn trees(&self) -> Vec<String> {
        self.saf_trees().unwrap_or_else(|e| {
            log::error!("safTrees failed: {e}");
            Vec::new()
        })
    }

    fn stat(&self, tree: &str, rel: &[&str]) -> Result<SharedStat, FsError> {
        let (v, _) = self.saf_call("stat", tree, rel_json(rel), None)?;
        saf_stat(&v)
    }

    fn list(&self, tree: &str, rel: &[&str]) -> Result<Vec<SharedEntry>, FsError> {
        let (v, _) = self.saf_call("list", tree, rel_json(rel), None)?;
        let entries = v
            .as_array()
            .ok_or_else(|| FsError::new("unknown", "bad SAF listing"))?;
        entries
            .iter()
            .map(|e| {
                Ok(SharedEntry {
                    name: e["name"]
                        .as_str()
                        .ok_or_else(|| FsError::new("unknown", "bad SAF entry name"))?
                        .to_string(),
                    stat: saf_stat(e)?,
                })
            })
            .collect()
    }

    fn open(&self, tree: &str, rel: &[&str]) -> Result<File, FsError> {
        let (_, file) = self.saf_call("open", tree, rel_json(rel), None)?;
        file.ok_or_else(|| FsError::new("unknown", "SAF gave no descriptor"))
    }

    fn prepare(&self, tree: &str, rel: &[&str]) -> Result<Prepared, FsError> {
        let (v, storage) = self.saf_call("prepare", tree, rel_json(rel), None)?;
        Ok(Prepared {
            created: v["created"].as_bool().unwrap_or(false),
            size: v["size"].as_u64().unwrap_or(0),
            // A descriptor that is no file on a storage reports no size.
            space: storage
                .and_then(|f| Space::of(&f).ok())
                .filter(|s| s.total > 0),
        })
    }

    fn fill(&self, tree: &str, rel: &[&str], from: &File) -> Result<(), FsError> {
        self.saf_call("fill", tree, rel_json(rel), Some(from))
            .map(|_| ())
    }

    fn mkdir(&self, tree: &str, rel: &[&str]) -> Result<(), FsError> {
        self.saf_call("mkdir", tree, rel_json(rel), None)
            .map(|_| ())
    }

    fn remove(&self, tree: &str, rel: &[&str], recursive: bool) -> Result<(), FsError> {
        let args = json!({ "rel": rel, "recursive": recursive });
        self.saf_call("remove", tree, args, None).map(|_| ())
    }
}

/// `HostBridge.convert(op, params, input, readLimit, timeoutMs)`: Kotlin's `ConvertClient`
/// converts in the isolated `ConvertService` process and kills it at the deadline. The reply's
/// `status`: 0 done (`bytes`, the converter's wire format, its status byte checked by the
/// caller), 1 timeout, 2 crashed, 3 failed (`message`), 4 busy (an earlier call held the
/// converter until the deadline).
impl Converter for AndroidBridge {
    /// `HostBridge.freeMemory()`: what Android has free before it starts killing. A phone that
    /// does not answer is an error, so no build runs unlimited.
    fn free_memory(&self) -> Result<Option<u64>, String> {
        let free = upcall(&self.vm, |env| {
            env.call_method(
                self.bridge.as_ref(),
                jni_str!("freeMemory"),
                jni_sig!("()J"),
                &[],
            )
            .and_then(|v| v.j())
            .map_err(|e| caught(env, e))
        });
        free.map(|bytes| Some(u64::try_from(bytes).unwrap_or(0)))
            .map_err(|e| {
                log::warn!("freeMemory: {e}");
                e
            })
    }

    fn run(
        &self,
        op: Op,
        input: &[u8],
        read_limit: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        let (code, params) = op.encode();
        let limit = i32::try_from(read_limit).unwrap_or(i32::MAX);
        let ms = i64::try_from(timeout.as_millis()).unwrap_or(i64::MAX);
        let (status, bytes, message) = upcall(&self.vm, |env| {
            let arg = env
                .byte_array_from_slice(input)
                .map_err(|e| caught(env, e))?;
            let p = env
                .new_long_array(params.len())
                .map_err(|e| caught(env, e))?;
            p.set_region(env, 0, &params).map_err(|e| caught(env, e))?;
            let res = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("convert"),
                    jni_sig!("(I[J[BIJ)Lapp/pidroid/convert/ConvertReply;"),
                    &[
                        JValue::Int(code),
                        JValue::Object(&p),
                        JValue::Object(&arg),
                        JValue::Int(limit),
                        JValue::Long(ms),
                    ],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if res.is_null() {
                return Err("convert returned null".to_string());
            }
            let status = env
                .get_field(&res, jni_str!("status"), jni_sig!("I"))
                .and_then(|v| v.i())
                .map_err(|e| caught(env, e))?;
            let bytes = env
                .get_field(&res, jni_str!("bytes"), jni_sig!("[B"))
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            let bytes = if bytes.is_null() {
                Vec::new()
            } else {
                let arr = JByteArray::cast_local(env, bytes).map_err(|e| caught(env, e))?;
                env.convert_byte_array(&arr).map_err(|e| caught(env, e))?
            };
            let message = env
                .get_field(&res, jni_str!("message"), jni_sig!("Ljava/lang/String;"))
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            let message = if message.is_null() {
                String::new()
            } else {
                let s = env
                    .cast_local::<JString>(message)
                    .map_err(|e| caught(env, e))?;
                s.try_to_string(env).map_err(|e| caught(env, e))?
            };
            Ok((status, bytes, message))
        })
        .map_err(|e| ConvertError::Failed(format!("convert: {e}")))?;
        match status {
            0 => Ok(bytes),
            1 => Err(ConvertError::Timeout),
            2 => Err(ConvertError::Crashed(message)),
            4 => Err(ConvertError::Busy),
            _ => Err(ConvertError::Failed(message)),
        }
    }

    /// `HostBridge.convertStream(op, params, inputFd)`: `[handle, readFd]`, in a service process
    /// of the call's own. A failure of the converter shows as output without its status byte.
    fn open(
        &self,
        op: Op,
        mut input: Box<dyn Read + Send>,
        stall: Duration,
    ) -> Result<Box<dyn Read + Send>, ConvertError> {
        let failed = |e: String| ConvertError::Failed(format!("convert: {e}"));
        let (code, params) = op.encode();
        let (read, mut write) = std::io::pipe().map_err(|e| failed(e.to_string()))?;
        let ids = upcall(&self.vm, move |env| {
            let p = env
                .new_long_array(params.len())
                .map_err(|e| caught(env, e))?;
            p.set_region(env, 0, &params).map_err(|e| caught(env, e))?;
            // Kotlin adopts the descriptor and closes it.
            let fd = OwnedFd::from(read).into_raw_fd();
            let out = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("convertStream"),
                    jni_sig!("(I[JI)[I"),
                    &[JValue::Int(code), JValue::Object(&p), JValue::Int(fd)],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if out.is_null() {
                return Err("convertStream returned null".to_string());
            }
            let ids = JIntArray::cast_local(env, out).map_err(|e| caught(env, e))?;
            let mut out = [0i32; 2];
            ids.get_region(env, 0, &mut out)
                .map_err(|e| caught(env, e))?;
            Ok(out)
        })
        .map_err(failed)?;
        let [handle, read_fd] = ids;
        // SAFETY: Kotlin detached the descriptor for this call and keeps no copy.
        let output = unsafe { File::from_raw_fd(read_fd) };
        let stream = AndroidStream {
            out: StallReader::new(output, stall),
            vm: self.vm.clone(),
            bridge: self.bridge.clone(),
            handle,
        };
        // A dead service closes its end: the copy fails and the thread ends. What cannot be
        // read is for the reader given to note.
        std::thread::Builder::new()
            .name("convert-write".into())
            .spawn(move || {
                let _ = std::io::copy(&mut input, &mut write);
            })
            .map_err(|e| failed(e.to_string()))?;
        Ok(Box::new(stream))
    }
}

/// A streamed conversion's output. Dropping it unbinds its service, which kills the process.
struct AndroidStream {
    out: StallReader<File>,
    vm: JavaVM,
    bridge: Arc<Global<JObject<'static>>>,
    handle: i32,
}

impl Read for AndroidStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.out.read(buf)
    }
}

impl Drop for AndroidStream {
    fn drop(&mut self) {
        let handle = self.handle;
        let closed = upcall(&self.vm, |env| {
            env.call_method(
                self.bridge.as_ref(),
                jni_str!("convertStreamClose"),
                jni_sig!("(I)V"),
                &[JValue::Int(handle)],
            )
            .map(drop)
            .map_err(|e| caught(env, e))
        });
        if let Err(e) = closed {
            log::warn!("convertStreamClose({handle}): {e}");
        }
    }
}

/// `HostBridge.deviceCall(source, op, argsJson)`: Kotlin runs op `op` of device source `source`
/// (Task 5 moves it onto declared handlers), already validated and authorized by Rust
/// ([`crate::device`]). The raw reply is checked by [`crate::device::result::check_reply`]; a
/// failed upcall is an `{"error": …}` reply, so it is checked the same way.
impl Device for AndroidBridge {
    /// `HostBridge.isOnline()`; `true` if the upcall fails, so a run is never held on a fault.
    fn online(&self) -> bool {
        upcall(&self.vm, |env| {
            env.call_method(
                self.bridge.as_ref(),
                jni_str!("isOnline"),
                jni_sig!("()Z"),
                &[],
            )
            .and_then(|v| v.z())
            .map_err(|e| caught(env, e))
        })
        .unwrap_or_else(|e| {
            log::warn!("isOnline failed: {e}");
            true
        })
    }

    fn call(&self, source: &str, op: &str, args: &Value) -> String {
        let reply = upcall(&self.vm, |env| {
            let source = env.new_string(source).map_err(|e| caught(env, e))?;
            let op = env.new_string(op).map_err(|e| caught(env, e))?;
            let args = env
                .new_string(args.to_string())
                .map_err(|e| caught(env, e))?;
            let out = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("deviceCall"),
                    jni_sig!(
                        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"
                    ),
                    &[
                        JValue::Object(&source),
                        JValue::Object(&op),
                        JValue::Object(&args),
                    ],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if out.is_null() {
                return Err("deviceCall returned null".to_string());
            }
            let out = env.cast_local::<JString>(out).map_err(|e| caught(env, e))?;
            out.try_to_string(env).map_err(|e| caught(env, e))
        });
        reply.unwrap_or_else(|e| serde_json::json!({ "error": e }).to_string())
    }
}

/// The Anytype bridge (`DESIGN` "Kotlin host"): Kotlin's `AnytypeHost` binds and reports; Rust
/// decides. Each call blocks and runs on a blocking thread, never the main one (Kotlin refuses a
/// connect there: the bridge client works on the main looper, preflight F7). The key crosses
/// once per connect, as the reply's `apiKey` string, into a [`Zeroizing`] here, and is never
/// logged: an upcall's error text is an exception's class and message, which holds no key.
impl AnytypeHost for AndroidBridge {
    /// `HostBridge.anytypeFind(pinsJson)`: the answer JSON ([`crate::anytype::decode_found`]).
    fn find(&self, pins_json: &str) -> Result<String, String> {
        upcall(&self.vm, |env| {
            let pins = env.new_string(pins_json).map_err(|e| caught(env, e))?;
            let out = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("anytypeFind"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&pins)],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if out.is_null() {
                return Err("anytypeFind returned null".to_string());
            }
            let out = env.cast_local::<JString>(out).map_err(|e| caught(env, e))?;
            out.try_to_string(env).map_err(|e| caught(env, e))
        })
        .map_err(|e| format!("anytypeFind: {e}"))
    }

    /// `HostBridge.anytypeConnect(pkg, pin, timeoutMs)`: the reply's `code`, `baseUrl` and
    /// `apiKey`.
    fn connect(&self, package: &str, pin: &str, timeout_ms: u64) -> Result<AnytypeReply, String> {
        let ms = i64::try_from(timeout_ms).unwrap_or(i64::MAX);
        upcall(&self.vm, |env| {
            let pkg = env.new_string(package).map_err(|e| caught(env, e))?;
            let pin = env.new_string(pin).map_err(|e| caught(env, e))?;
            let res = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("anytypeConnect"),
                    jni_sig!(
                        "(Ljava/lang/String;Ljava/lang/String;J)Lapp/pidroid/anytype/AnytypeReply;"
                    ),
                    &[JValue::Object(&pkg), JValue::Object(&pin), JValue::Long(ms)],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if res.is_null() {
                return Err("anytypeConnect returned null".to_string());
            }
            let code = env
                .get_field(&res, jni_str!("code"), jni_sig!("I"))
                .and_then(|v| v.i())
                .map_err(|e| caught(env, e))?;
            let base_url = string_field(env, &res, jni_str!("baseUrl"))?;
            let api_key = string_field(env, &res, jni_str!("apiKey"))?.map(Zeroizing::new);
            Ok(AnytypeReply {
                code,
                base_url,
                api_key,
            })
        })
        .map_err(|e| format!("anytypeConnect: {e}"))
    }

    /// `HostBridge.anytypeClose(pkg)`: logged, never fails the caller.
    fn close(&self, package: &str) {
        let res = upcall(&self.vm, |env| {
            let pkg = env.new_string(package).map_err(|e| caught(env, e))?;
            env.call_method(
                self.bridge.as_ref(),
                jni_str!("anytypeClose"),
                jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&pkg)],
            )
            .and_then(|v| v.v())
            .map_err(|e| caught(env, e))
        });
        if let Err(e) = res {
            log::warn!("anytypeClose({package}): {e}");
        }
    }
}

/// The `String` field `name` of `obj`, `None` when null.
fn string_field(
    env: &mut Env,
    obj: &JObject,
    name: impl AsRef<::jni::strings::JNIStr>,
) -> Result<Option<String>, String> {
    let v = env
        .get_field(obj, name, jni_sig!("Ljava/lang/String;"))
        .and_then(|v| v.l())
        .map_err(|e| caught(env, e))?;
    if v.is_null() {
        return Ok(None);
    }
    let s = env.cast_local::<JString>(v).map_err(|e| caught(env, e))?;
    s.try_to_string(env).map(Some).map_err(|e| caught(env, e))
}

/// Codemode's child processes on Android (plan 2c Task 1b): each spawn is a fresh isolated
/// `CodemodeService` process (`HostBridge.codemodeSpawn`, Kotlin's `CodemodeClient`), whose two
/// pipe ends Kotlin detaches for Rust. Killing one closes Rust's write end first (the child
/// exits at the end of its input), then unbinds it (`HostBridge.codemodeKill`), and the system
/// kills the isolated process.
pub struct AndroidCodemodeSpawner {
    vm: JavaVM,
    bridge: Arc<Global<JObject<'static>>>,
}

impl AndroidBridge {
    /// The codemode spawner over the same `HostBridge` (`AgentConfig::codemode_spawner`).
    pub fn codemode_spawner(&self) -> AndroidCodemodeSpawner {
        AndroidCodemodeSpawner {
            vm: self.vm.clone(),
            bridge: self.bridge.clone(),
        }
    }
}

/// `HostBridge.codemodeKill(handle)`: unbinds the service; logged, never fails the caller.
fn codemode_kill(vm: &JavaVM, bridge: &Global<JObject<'static>>, handle: i32) {
    let killed = upcall(vm, |env| {
        env.call_method(
            bridge.as_ref(),
            jni_str!("codemodeKill"),
            jni_sig!("(I)V"),
            &[JValue::Int(handle)],
        )
        .map(drop)
        .map_err(|e| caught(env, e))
    });
    if let Err(e) = killed {
        log::warn!("codemodeKill({handle}): {e}");
    }
}

impl CodemodeSpawner for AndroidCodemodeSpawner {
    /// `HostBridge.codemodeSpawn()`: `[handle, readFd, writeFd]`. Blocks while the service binds.
    fn spawn(&self) -> Result<ChildProcess, String> {
        let ids = upcall(&self.vm, |env| {
            let out = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("codemodeSpawn"),
                    jni_sig!("()[I"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if out.is_null() {
                return Err("codemodeSpawn returned null".to_string());
            }
            let ids = JIntArray::cast_local(env, out).map_err(|e| caught(env, e))?;
            let len = ids.len(env).map_err(|e| caught(env, e))?;
            if len != 3 {
                return Err(format!("codemodeSpawn returned {len} numbers, not 3"));
            }
            let mut out = [0i32; 3];
            ids.get_region(env, 0, &mut out)
                .map_err(|e| caught(env, e))?;
            Ok(out)
        })
        .map_err(|e| format!("codemodeSpawn: {e}"))?;
        let [handle, read_fd, write_fd] = ids;
        if read_fd < 0 || write_fd < 0 {
            codemode_kill(&self.vm, &self.bridge, handle);
            return Err(format!("codemodeSpawn returned bad descriptors {ids:?}"));
        }
        // SAFETY: Kotlin detached both descriptors for this call (`ParcelFileDescriptor.detachFd`)
        // and keeps no copy, so these files own them.
        let (from_child, to_child) =
            unsafe { (File::from_raw_fd(read_fd), File::from_raw_fd(write_fd)) };
        let (vm, bridge) = (self.vm.clone(), self.bridge.clone());
        Ok(ChildProcess::new(to_child, from_child, None, move || {
            codemode_kill(&vm, &bridge, handle)
        }))
    }
}

/// The JS runtime's child processes on Android (Phase 4 Tasks 7 and 11): each spawn binds a new
/// isolated `RuntimeService` process (`HostBridge.runtimeSpawn`, Kotlin's `RuntimeClient.spawn`,
/// instance `sandbox_<n>` for a sandbox job, `runtime_<n>` for an agent runtime, one per runtime
/// generation), which serves the child over two pipes Kotlin detaches for Rust. Killing one
/// closes Rust's write end first (the child exits at the end of its input), then unbinds it
/// (`HostBridge.runtimeKill`), and the system kills the isolated process. The pid Kotlin returns
/// is the child's own report (`IRuntime.probe`): test evidence only, never signalled.
pub struct AndroidRuntimeSpawner {
    vm: JavaVM,
    bridge: Arc<Global<JObject<'static>>>,
}

impl AndroidBridge {
    /// The runtime spawner over the same `HostBridge` (`AgentConfig::sandbox`'s `ProcessSandbox`).
    pub fn runtime_spawner(&self) -> AndroidRuntimeSpawner {
        AndroidRuntimeSpawner {
            vm: self.vm.clone(),
            bridge: self.bridge.clone(),
        }
    }
}

/// `kind` as `IRuntime.serve` takes it.
fn runtime_kind(kind: ChildKind) -> i32 {
    match kind {
        ChildKind::Sandbox => 0,
        ChildKind::Runtime => 1,
    }
}

/// `HostBridge.runtimeKill(handle)`: unbinds the service; logged, never fails the caller.
///
/// Safe to call synchronously on any thread, a tokio worker included (`RemoteRuntime`'s drop
/// kills its child there, Phase 4 Task 11 carry). The upcall attaches the thread, cheaply if it
/// is already attached; jni 0.22's `attach_current_thread` leaves a new attachment in place
/// until the thread exits. That is harmless: back in Rust the thread is in ART's native state,
/// so a GC's thread suspension never waits on it. There is no deadlock because nothing on the
/// path waits on another thread: `RuntimeClient.kill` takes no lock held while waiting, and
/// `Context.unbindService` is one synchronous binder call to the system, which tells the
/// isolated process one-way and calls nothing back synchronously. The binding's callbacks run on
/// `RuntimeClient`'s own executor, never the main looper, so nothing waits on this process's
/// main thread or on the core.
fn runtime_kill(vm: &JavaVM, bridge: &Global<JObject<'static>>, handle: i32) {
    let killed = upcall(vm, |env| {
        env.call_method(
            bridge.as_ref(),
            jni_str!("runtimeKill"),
            jni_sig!("(I)V"),
            &[JValue::Int(handle)],
        )
        .map(drop)
        .map_err(|e| caught(env, e))
    });
    if let Err(e) = killed {
        log::warn!("runtimeKill({handle}): {e}");
    }
}

/// Test-only (the `perf` self-test, M4): `HostBridge.runtimeMemory()`, `[child, main]` PSS in KiB.
/// The child's is its own report (`IRuntime.memory`, from the newest runtime child still bound,
/// -1 when none): a hostile number, for the perf record only. The main process's is
/// `Debug.getMemoryInfo`'s total PSS.
#[cfg(feature = "test-hooks")]
impl AndroidBridge {
    pub fn runtime_memory(&self) -> Result<(i64, i64), String> {
        upcall(&self.vm, |env| {
            let out = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("runtimeMemory"),
                    jni_sig!("()[J"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if out.is_null() {
                return Err("runtimeMemory returned null".to_string());
            }
            let a = JLongArray::cast_local(env, out).map_err(|e| caught(env, e))?;
            let mut kb = [0i64; 2];
            a.get_region(env, 0, &mut kb).map_err(|e| caught(env, e))?;
            Ok((kb[0], kb[1]))
        })
    }
}

impl RuntimeSpawner for AndroidRuntimeSpawner {
    /// `HostBridge.runtimeSpawn(kind)`: `[handle, readFd, writeFd, pid]` (pid -1 when the child
    /// did not report one). Blocks while the service binds.
    fn spawn(&self, kind: ChildKind) -> Result<ChildProcess, String> {
        let ids = upcall(&self.vm, |env| {
            let out = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("runtimeSpawn"),
                    jni_sig!("(I)[I"),
                    &[JValue::Int(runtime_kind(kind))],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if out.is_null() {
                return Err("runtimeSpawn returned null".to_string());
            }
            let ids = JIntArray::cast_local(env, out).map_err(|e| caught(env, e))?;
            let len = ids.len(env).map_err(|e| caught(env, e))?;
            if len != 4 {
                return Err(format!("runtimeSpawn returned {len} numbers, not 4"));
            }
            let mut out = [0i32; 4];
            ids.get_region(env, 0, &mut out)
                .map_err(|e| caught(env, e))?;
            Ok(out)
        })
        .map_err(|e| format!("runtimeSpawn: {e}"))?;
        let [handle, read_fd, write_fd, pid] = ids;
        if read_fd < 0 || write_fd < 0 {
            runtime_kill(&self.vm, &self.bridge, handle);
            return Err(format!("runtimeSpawn returned bad descriptors {ids:?}"));
        }
        // SAFETY: Kotlin detached both descriptors for this call (`ParcelFileDescriptor.detachFd`)
        // and keeps no copy, so these files own them.
        let (from_child, to_child) =
            unsafe { (File::from_raw_fd(read_fd), File::from_raw_fd(write_fd)) };
        let pid = u32::try_from(pid).ok().filter(|p| *p > 0);
        let (vm, bridge) = (self.vm.clone(), self.bridge.clone());
        Ok(ChildProcess::new(to_child, from_child, pid, move || {
            runtime_kill(&vm, &bridge, handle)
        }))
    }
}
