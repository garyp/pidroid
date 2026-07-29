# R8/ProGuard keep rules for PiDroid.
#
# Picked up automatically by the `fileTree(".") { include("**/*.pro") }` glob in
# app/build.gradle.kts, which is applied only to the `release` build type
# (`isMinifyEnabled = true`). Debug builds — including the one CI builds and the
# emulator suite installs — are not minified, so nothing here is exercised by
# any automated test. Treat it as load-bearing anyway.
#
# ## Why these are needed
#
# Every method below is called from Rust via JNI and has no Java/Kotlin caller.
# R8 does not model JNI call sites, so it sees them as unreachable and is free to
# rename or remove them. The default `proguard-android-optimize.txt` keeps
# `native <methods>` (the Java -> native direction) but nothing for Java methods
# reached *from* native.
#
# The failure mode is quiet rather than loud: `call_static_method` returns
# NoSuchMethodError, jni_util clears the pending exception (so no crash), and the
# caller falls back — a share sheet that never opens, a foreground service that
# never starts, with nothing in logcat but a Rust-side eprintln that does not
# reliably reach it on Android.

# MainActivity.shareFile — invoked from share.rs to open the Android share sheet.
-keep class app.pidroid.MainActivity {
    public static <methods>;
}

# MainWebViewHolder.startAgentService/stopAgentService/openOverlaySettings —
# invoked from service_lifecycle.rs.
-keep class app.pidroid.MainWebViewHolder {
    public static <methods>;
}

# AgentService.onDirectIpcResult/updateNotification — invoked from service_ipc.rs
# and service_lifecycle.rs. Also keep the JNI entry points Kotlin declares as
# `external fun`, whose native counterparts are named after the class + method.
-keep class app.pidroid.AgentService {
    public static <methods>;
    native <methods>;
}

# @JavascriptInterface methods — called from JavaScript by name, never from
# Kotlin, so R8 keeps the classes (they are `new`'d) but is free to RENAME the
# members. The default proguard-android-optimize.txt does not cover them; that
# is why the Android new-project template ships this rule commented out.
#
# Renaming any of these breaks a release build silently and completely:
#   AgentService.TauriIpcBridge.invoke  — JS calls window.__tauriBridge.invoke(),
#     which is the ONLY IPC path for the foreground-service agent worker. Every
#     fs_*, stronghold and LLM call from the service goes through it.
#   MainActivity.DeepLinkBridge.notifyReady — cold-start deep-link replay.
-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}
