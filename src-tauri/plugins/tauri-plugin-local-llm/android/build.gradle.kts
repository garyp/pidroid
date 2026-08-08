import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "app.pidroid.plugins.localllm"
    compileSdk = 34

    defaultConfig {
        // Must equal minSdk in the app module and ANDROID_MIN_SDK in
        // scripts/android-versions.env (enforced by
        // tests/android-versions-consistency.test.ts).
        //
        // Now 34 because the app requires UIDT (User-Initiated Data Transfer)
        // support to prioritize critical downloads while backgrounded. That
        // sets the app-wide floor (see app/build.gradle.kts). This module's
        // litertlm-android AAR declares a lower minSdkVersion (23) so there is
        // no conflict — the app module's value is what matters.
        //
        // Historically, this module targeted 28 because that was the first API
        // level where the GPU `<uses-native-library>` entries in this module's
        // AndroidManifest.xml actually bind and activate. Below 28 the platform
        // ignores those entries and the GPU backend fails to initialize,
        // silently falling back to CPU. That rationale is now superseded by the
        // app-wide UIDT floor (34 > 28), so the GPU-binding constraint no
        // longer controls the floor.
        minSdk = 34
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
}

kotlin {
    compilerOptions {
        // K2 (KGP 2.4) removed the String-typed `kotlinOptions.jvmTarget` DSL;
        // this is its replacement. 1.8 matches `compileOptions` above and the
        // app / sibling-plugin modules, avoiding an inter-module bytecode mismatch.
        //
        // No -Xskip-metadata-version-check anywhere (deliberately): the project is
        // on K2 (KGP 2.4, pinned in scripts/sync-android-sources.sh), so litert-lm
        // 0.14.0's Kotlin-2.3 metadata (`@Metadata(mv = [2, 3, 0])`) and the
        // K2-built coroutines 1.11.0 / kotlin-stdlib are read natively. That flag
        // used to live here as a KGP-1.9.25 workaround; it only ever suppressed
        // the compile-time version gate and never fixed the runtime ABI mismatch
        // (litert-lm's `SendChannel.close$default` call — see the coroutines
        // dependency comment below) that ultimately forced the K2 move.
        jvmTarget = JvmTarget.JVM_1_8
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")

    // Required for `Plugin.onDestroy(activity: AppCompatActivity)`. The
    // `:tauri-android` project declares appcompat with `implementation`, not `api`,
    // so it is NOT exported to plugin modules — every plugin that overrides an
    // Activity-typed Plugin callback must declare it itself. Confirmed by the first
    // real compile: "Unresolved reference: AppCompatActivity" at the onDestroy
    // override. Same version and coordinate the vendored sibling plugins use
    // (tauri-plugin-deep-link 2.4.9's android/build.gradle.kts).
    implementation("androidx.appcompat:appcompat:1.6.0")

    // 1.11.0, NOT litertlm's declared 1.9.0 — a RUNTIME ABI requirement, verified
    // on-device (an emulator `generate` crashed without it):
    //
    //   java.lang.NoSuchMethodError: No static method close$default(
    //     Lkotlinx/coroutines/channels/SendChannel;Ljava/lang/Throwable;ILjava/lang/Object;)Z
    //     in class Lkotlinx/coroutines/channels/SendChannel;
    //     at com.google.ai.edge.litertlm.Conversation$JniMessageCallbackImpl.onDone(Conversation.kt:384)
    //
    // litert-lm 0.14.0 is compiled with Kotlin 2.3, which emits the default-arg
    // synthetic for an interface method as a STATIC METHOD ON THE INTERFACE
    // (`invokestatic InterfaceMethod SendChannel.close$default`). coroutines
    // <= 1.10.2 were built with older Kotlin and place `close$default` in
    // `SendChannel$DefaultImpls` instead, so litert-lm's call resolves to nothing
    // and the process dies the moment a generation completes. coroutines 1.11.0
    // is the first release built with K2 in `-Xjvm-default=all-compatibility`
    // mode: `close$default` exists BOTH on the interface (what litert-lm needs)
    // AND in `DefaultImpls` (so older-Kotlin callers on the merged classpath —
    // file-downloader, androidx — keep resolving). Verified with `javap`.
    //
    // Requires the project on K2 (the KGP bump in scripts/sync-android-sources.sh):
    // 1.11.0's transitive kotlin-stdlib carries Kotlin-2.2 metadata a 1.9 compiler
    // can't model. The app depends on this plugin, so 1.11.0 wins Gradle's
    // highest-version resolution for the whole APK at runtime.
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")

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
    // kotlin-reflect is excluded on purpose, but NOT as a toolchain workaround —
    // it does not keep a 2.x kotlin-stdlib off the compile classpath, because
    // coroutines-android:1.9.0 drags one in regardless (see the jvmTarget block
    // above). The reason is narrower: litertlm declares kotlin-reflect at compile
    // scope only for the `ToolSet`/`@Tool` reflection path (`ReflectionTool`,
    // Tool.kt), and this module never calls `tool(toolSet)` — only
    // `tool(openApiTool)`, which is pure JSON and touches no reflection. So this
    // drops ~1.5 MB of unreachable code from the APK.
    //
    // Safe because nothing on the OpenApiTool path loads `ReflectionTool`:
    // `tool(OpenApiTool)` builds its own anonymous `InternalJsonTool`, and
    // `ToolManager`/`ToolProvider` reference only that interface.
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
