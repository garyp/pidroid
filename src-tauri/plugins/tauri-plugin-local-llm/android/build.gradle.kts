plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "app.pidroid.plugins.localllm"
    compileSdk = 34

    defaultConfig {
        // Matches the consuming app (src-tauri/android/app/build.gradle.kts).
        // litertlm-android's own AAR manifest declares minSdkVersion 23, so 24
        // is compatible. Note the GPU `<uses-native-library>` entries in this
        // module's AndroidManifest.xml are an API-28 feature — on API 24-27 the
        // platform ignores them, which is exactly the desired degradation (the
        // GPU backend simply fails to initialize and `load()` falls back).
        minSdk = 24
    }

    // Mirrors the compile settings every other Tauri Android plugin in this
    // dependency tree uses (tauri-plugin-deep-link, tauri-plugin-opener,
    // tauri-plugin-file-downloader) — without an explicit jvmTarget, Kotlin
    // defaults can drift from the app module's (jvmTarget = "1.8") and fail the
    // build with an inter-module bytecode-version mismatch.
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
    kotlinOptions {
        jvmTarget = "1.8"

        // ---------------------------------------------------------------
        // TOOLCHAIN MISMATCH MITIGATION — read before removing.
        //
        // litertlm-android's classes are compiled by Kotlin 2.3.x: every class
        // in the 0.14.0 AAR carries `@Metadata(mv = [2, 3, 0])` (verified with
        // `javap -v` against the published AAR's classes.jar). Tauri's
        // generated Android project pins an OLDER Kotlin Gradle plugin —
        // `classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:1.9.25")` in
        // the root build.gradle.kts produced from tauri-cli's
        // templates/mobile/android/build.gradle.kts — and a Kotlin 1.9
        // compiler refuses to read 2.x metadata:
        //
        //   error: class 'com/google/ai/edge/litertlm/Engine' was compiled with
        //   an incompatible version of Kotlin. The binary version of its
        //   metadata is 2.3.0, expected version is 1.9.0.
        //
        // No published litertlm-android version avoids this: even the oldest
        // (0.8.0) is mv = [2, 2, 0]. So the options are (a) tell this module's
        // compiler to skip the check, or (b) raise the whole project's Kotlin
        // version. (a) is module-local and is what we do here; if it turns out
        // the 1.9 frontend still cannot model litertlm's declarations, do (b):
        // bump kotlin-gradle-plugin to >= 2.3.0 in the generated root
        // build.gradle.kts (patch it from scripts/sync-android-sources.sh, which
        // already runs after `tauri android init` and before every build).
        //
        // Harmless once the project is on Kotlin >= 2.3: the flag becomes a
        // no-op rather than an error.
        // ---------------------------------------------------------------
        freeCompilerArgs = freeCompilerArgs + listOf("-Xskip-metadata-version-check")
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.1")

    // LiteRT-LM Kotlin engine. Pinned exactly (no `latest.release`) so a
    // Google Maven publish can never silently change the API this module is
    // written against.
    //
    // Version: 0.14.0 — latest on Google Maven as of 2026-07-24
    //   (dl.google.com/android/maven2/com/google/ai/edge/litertlm/
    //    litertlm-android/maven-metadata.xml).
    // Sources read at: github.com/google-ai-edge/LiteRT-LM tag `v0.14.0`,
    //   kotlin/java/com/google/ai/edge/litertlm/*.kt — and cross-checked
    //   against the published AAR's classes.jar with `javap`.
    // Native ABIs in the AAR: arm64-v8a, x86_64 (jni/*/liblitertlm_jni.so).
    //   No armeabi-v7a — 32-bit ARM devices cannot run this plugin, and the
    //   x86_64 emulator CAN (which is what the Task 5 emulator spec relies on).
    //
    // kotlin-reflect is excluded on purpose. litertlm pulls it in
    // (compile-scope in its POM) only for the `ToolSet`/`@Tool` reflection
    // path (`ReflectionTool`, Tool.kt) — this module never calls
    // `tool(toolSet)`, only `tool(openApiTool)`, which is pure JSON and touches
    // no reflection. Keeping it out also stops its transitive
    // `kotlin-stdlib:2.2.21` from winning Gradle's version conflict against
    // the Kotlin plugin's own stdlib and breaking compilation of *every*
    // module (see the jvmTarget block above for the toolchain story).
    implementation("com.google.ai.edge.litertlm:litertlm-android:0.14.0") {
        exclude(group = "org.jetbrains.kotlin", module = "kotlin-reflect")
    }

    // Gson is already a compile-scope dependency of litertlm-android (it is
    // part of its public API: `ToolCall.arguments` values and
    // `Content.ToolResponse.response` are handed to Gson's `JsonElement`
    // machinery internally). Declared explicitly and pinned to the same
    // version its POM requests so this module's use of JsonParser/Gson does
    // not depend on a transitive.
    implementation("com.google.code.gson:gson:2.13.2")

    // Provides app.tauri.annotation.*, app.tauri.plugin.* (Plugin, Invoke,
    // Channel, JSObject, ...). Every other Tauri Android plugin under this
    // repo's dependency tree (deep-link, opener, file-downloader) declares the
    // identical dependency; the `:tauri-android` project name is resolved by
    // the consuming app's generated root settings.gradle (see this plugin's own
    // android/settings.gradle for the standalone-build equivalent).
    implementation(project(":tauri-android"))
}
