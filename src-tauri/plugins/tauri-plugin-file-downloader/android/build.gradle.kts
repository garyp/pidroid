import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "app.pidroid.plugins.downloader"
    compileSdk = 34

    defaultConfig {
        // UIDT (JobInfo.setUserInitiated) requires API 34+. Bumped from 28 —
        // PiDroid targets Pixel 10 Pro (API 36) only, well above this floor.
        // Must equal minSdk in the app module and ANDROID_MIN_SDK in
        // scripts/android-versions.env (enforced by
        // tests/android-versions-consistency.test.ts).
        minSdk = 34
    }

    // Mirrors the compile settings every other Tauri Android plugin in this
    // dependency tree uses (tauri-plugin-deep-link, tauri-plugin-opener) —
    // without an explicit jvmTarget, Kotlin defaults can drift from the
    // app module's (src-tauri/android/app/build.gradle.kts: jvmTarget = "1.8")
    // and fail the build with an inter-module bytecode-version mismatch.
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
        jvmTarget = JvmTarget.JVM_1_8
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.8.1")
    // Required for `Plugin.onDestroy(activity: AppCompatActivity)`. The
    // `:tauri-android` project declares appcompat with `implementation`, not `api`,
    // so it is NOT exported to plugin modules — every plugin that overrides an
    // Activity-typed Plugin callback must declare it itself. Confirmed by the first
    // real compile: "Unresolved reference: AppCompatActivity" at the onDestroy
    // override. Same version and coordinate the vendored sibling plugins use
    // (tauri-plugin-deep-link 2.4.9's android/build.gradle.kts).
    implementation("androidx.appcompat:appcompat:1.6.0")
    // Provides app.tauri.annotation.*, app.tauri.plugin.* (Plugin, Invoke,
    // Channel, JSObject, ...). Every other Tauri Android plugin under this
    // repo's dependency tree (deep-link, opener) declares the identical
    // dependency; the `:tauri-android` project name is resolved by the
    // consuming app's generated root settings.gradle (see this plugin's own
    // android/settings.gradle for the standalone-build equivalent).
    implementation(project(":tauri-android"))
    implementation("com.squareup.okhttp3:okhttp:4.12.0")
    testImplementation("junit:junit:4.13.2")
}
