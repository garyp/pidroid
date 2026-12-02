//! The JNI entry of `libpidroid_codemode.so`, loaded only by Android's isolated
//! `app.pidroid.codemode.CodemodeService` process (`CodemodeNative`).

use std::fs::File;
use std::os::fd::FromRawFd;

use jni::objects::JObject;
use jni::sys::jint;
use jni::EnvUnowned;

/// `void CodemodeNative.serve(int inFd, int outFd)`: [`crate::child::serve`] on the two pipe
/// ends the service detached for it. Never returns: the process exits when the run ends.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_pidroid_codemode_CodemodeNative_serve<'caller>(
    _env: EnvUnowned<'caller>,
    _class: JObject<'caller>,
    input: jint,
    output: jint,
) {
    if input < 0 || output < 0 {
        crate::child::exit_now();
    }
    // SAFETY: CodemodeService detached both descriptors (`ParcelFileDescriptor.detachFd`) for
    // this call alone, so nothing else owns or closes them.
    let (input, output) = unsafe { (File::from_raw_fd(input), File::from_raw_fd(output)) };
    crate::child::serve(input, output)
}
