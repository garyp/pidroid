//! The trusted process on Android: the isolated `TrustedService`, which Kotlin's `TrustedClient`
//! binds (`HostBridge.trustedSpawn`), and Android's facts about PiDroid's processes
//! (`HostBridge.processFacts`, `ProcessFacts.kt`).

use super::*;

use crate::trusted_supervisor::TrustedPlatform;

/// The supervisor's platform over the `HostBridge`.
pub struct AndroidTrusted {
    vm: JavaVM,
    bridge: Arc<Global<JObject<'static>>>,
}

impl AndroidBridge {
    pub fn trusted(&self) -> AndroidTrusted {
        AndroidTrusted {
            vm: self.vm.clone(),
            bridge: self.bridge.clone(),
        }
    }
}

/// `HostBridge.trustedKill(handle)`: unbinds the service; logged, never fails the caller.
fn trusted_kill(vm: &JavaVM, bridge: &Global<JObject<'static>>, handle: i32) {
    let killed = upcall(vm, |env| {
        env.call_method(
            bridge.as_ref(),
            jni_str!("trustedKill"),
            jni_sig!("(I)V"),
            &[JValue::Int(handle)],
        )
        .map(drop)
        .map_err(|e| caught(env, e))
    });
    if let Err(e) = killed {
        log::warn!("trustedKill({handle}): {e}");
    }
}

impl TrustedPlatform for AndroidTrusted {
    /// `HostBridge.trustedSpawn()`: `[handle, readFd, writeFd, pid]`.
    fn spawn(&self) -> Result<ChildProcess, String> {
        let ids = upcall(&self.vm, |env| {
            let out = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("trustedSpawn"),
                    jni_sig!("()[I"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if out.is_null() {
                return Err("trustedSpawn returned null".to_string());
            }
            let ids = JIntArray::cast_local(env, out).map_err(|e| caught(env, e))?;
            let len = ids.len(env).map_err(|e| caught(env, e))?;
            if len != 4 {
                return Err(format!("trustedSpawn returned {len} numbers, not 4"));
            }
            let mut out = [0i32; 4];
            ids.get_region(env, 0, &mut out)
                .map_err(|e| caught(env, e))?;
            Ok(out)
        })
        .map_err(|e| format!("trustedSpawn: {e}"))?;
        let [handle, read_fd, write_fd, pid] = ids;
        if read_fd < 0 || write_fd < 0 {
            trusted_kill(&self.vm, &self.bridge, handle);
            return Err(format!("trustedSpawn returned bad descriptors {ids:?}"));
        }
        // SAFETY: Kotlin detached both descriptors for this call and keeps no copy.
        let (from_child, to_child) =
            unsafe { (File::from_raw_fd(read_fd), File::from_raw_fd(write_fd)) };
        let pid = u32::try_from(pid).ok().filter(|p| *p > 0);
        let (vm, bridge) = (self.vm.clone(), self.bridge.clone());
        Ok(crate::runtime_child::ChildProcess::new(
            to_child,
            from_child,
            pid,
            move || trusted_kill(&vm, &bridge, handle),
        ))
    }

    fn facts(&self) -> Option<String> {
        let facts = upcall(&self.vm, |env| {
            let out = env
                .call_method(
                    self.bridge.as_ref(),
                    jni_str!("processFacts"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )
                .and_then(|v| v.l())
                .map_err(|e| caught(env, e))?;
            if out.is_null() {
                return Err("processFacts returned null".to_string());
            }
            JString::cast_local(env, out)
                .and_then(|s| s.try_to_string(env))
                .map_err(|e| caught(env, e))
        });
        facts.map_err(|e| log::warn!("processFacts: {e}")).ok()
    }
}
