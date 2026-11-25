plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

// Assets copied at build time from the Rust fixture and the JS conformance bundle
// (`cd runtime-js && npm run build:conformance`); nothing generated is committed.
val repoRoot = rootProject.projectDir.resolve("../..")
val spikeAssets = layout.buildDirectory.dir("generated/spikeAssets")

val copySpikeAssets by tasks.registering(Copy::class) {
    val conformance = repoRoot.resolve("runtime-js/dist/conformance.mjs")
    val fixture = repoRoot.resolve("core/pidroid-core/tests/fixtures/anthropic_hello.sse")
    doFirst {
        check(conformance.exists()) { "$conformance is missing: run `npm run build:conformance` in runtime-js" }
    }
    from(conformance)
    from(fixture)
    into(spikeAssets)
}

// The native library comes from Step 1 (`cargo ndk ... -o android/spike-app/app/src/main/jniLibs`).
val checkJniLibs by tasks.registering {
    val libs = listOf("arm64-v8a", "x86_64").map {
        projectDir.resolve("src/main/jniLibs/$it/libpidroid_core.so")
    }
    doLast {
        val missing = libs.filterNot { it.exists() }
        check(missing.isEmpty()) {
            "missing $missing: run cargo ndk (see task 11 / README) before building the APK"
        }
    }
}

android {
    namespace = "app.pidroid.spike"
    // SDK Platform 37 is published as `platforms;android-37.0` (API 37, minor 0), which AGP 8.13
    // only finds by its full hash string.
    compileSdkVersion("android-37.0")
    buildToolsVersion = "37.0.0"
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "app.pidroid.spike"
        minSdk = 37
        targetSdk = 37
        versionCode = 1
        versionName = "0.0.0-spike"
        ndk {
            abiFilters += listOf("arm64-v8a", "x86_64")
        }
    }

    buildTypes {
        debug {
            // Keep symbols so native crashes in logcat are readable.
            packaging.jniLibs.keepDebugSymbols += "**/libpidroid_core.so"
        }
    }

    sourceSets["main"].assets.srcDir(spikeAssets)

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

tasks.named("preBuild") {
    dependsOn(copySpikeAssets, checkJniLibs)
}
