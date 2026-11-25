plugins {
    id("com.android.application")
}

// Assets copied at build time from the Rust fixture and the JS conformance bundle
// (`cd runtime-js && npm run build:conformance`); nothing generated is committed.
val repoRoot = rootProject.projectDir.resolve("../..")

// AGP 9 rejects Provider-backed `sourceSets[...].assets.srcDir(...)`, so the assets are
// registered as a generated directory through the Variant API (see androidComponents below).
abstract class CopySpikeAssets : DefaultTask() {
    @get:InputFiles
    @get:PathSensitive(PathSensitivity.NAME_ONLY)
    abstract val sources: ConfigurableFileCollection

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @get:Inject
    abstract val fs: FileSystemOperations

    @TaskAction
    fun copy() {
        val missing = sources.files.filterNot { it.exists() }
        check(missing.isEmpty()) {
            "missing $missing: run `npm run build:conformance` in runtime-js"
        }
        fs.sync {
            from(sources)
            into(outputDir)
        }
    }
}

val copySpikeAssets = tasks.register<CopySpikeAssets>("copySpikeAssets") {
    sources.from(
        repoRoot.resolve("runtime-js/dist/conformance.mjs"),
        repoRoot.resolve("core/pidroid-core/tests/fixtures/anthropic_hello.sse"),
    )
}

// The native library comes from Step 1 (`cargo ndk ... -o android/spike-app/app/src/main/jniLibs`).
val checkJniLibs = tasks.register("checkJniLibs") {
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
    // API 37 ships as minor platforms (`platforms;android-37.0/.1/.2`); 37.2 is the newest stable.
    // AGP 9's DSL addresses them directly (a bare `compileSdk = 37` resolves to android-37.0).
    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }
    buildToolsVersion = "37.0.0"
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "app.pidroid.spike"
        minSdk = 36 // run.cloud emulators run Android 16 (API 36); owner decision 2026-11-25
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

androidComponents {
    onVariants { variant ->
        variant.sources.assets?.addGeneratedSourceDirectory(copySpikeAssets, CopySpikeAssets::outputDir)
    }
}

tasks.named("preBuild") {
    dependsOn(checkJniLibs)
}
