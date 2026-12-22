# Sourced by the scripts that need the Android SDK or NDK (not run on its own); the caller defines ROOT first.
#
# The SDK location always comes from the environment, never from a path in the repository:
#   ANDROID_HOME, else ANDROID_SDK_ROOT (Android's older name for it).
# ANDROID_NDK_HOME is used as given. When it is unset, it is derived as $ANDROID_HOME/ndk/<version>, with the
# version from ui/android/gradle/libs.versions.toml, if that directory exists.
# Both are left unset when nothing is found; each script then reports what it needs.

# Prints a version from the Android version catalog (`android_version android-ndk`), or nothing when it is absent.
android_version() {
  sed -n "s/^$1 = \"\([^\"]*\)\".*/\1/p" "$ROOT/ui/android/gradle/libs.versions.toml" 2>/dev/null || true
}

if [ -z "${ANDROID_HOME:-}" ] && [ -n "${ANDROID_SDK_ROOT:-}" ]; then
  ANDROID_HOME="$ANDROID_SDK_ROOT"
fi
if [ -n "${ANDROID_HOME:-}" ]; then
  export ANDROID_HOME
  if [ -z "${ANDROID_NDK_HOME:-}" ]; then
    _ndk_version="$(android_version android-ndk)"
    if [ -n "$_ndk_version" ] && [ -d "$ANDROID_HOME/ndk/$_ndk_version" ]; then
      export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$_ndk_version"
    fi
    unset _ndk_version
  fi
fi
