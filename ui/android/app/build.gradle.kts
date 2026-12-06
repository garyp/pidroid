plugins {
    id("com.android.application")
    id("dev.flutter.flutter-gradle-plugin")
}

// The Gradle root is ui/android.
val repoRoot = rootProject.projectDir.resolve("../..")

/** The ABIs built and packaged: `-Ppidroid.abis=x86_64` builds one (scripts/test.sh does). */
val pidroidAbis: List<String> = (findProperty("pidroid.abis") as String? ?: "arm64-v8a,x86_64")
    .split(',').map { it.trim() }.filter { it.isNotEmpty() }

/**
 * Builds `libpidroid_core.so`, `libpidroid_convert.so` (the isolated converter) and `libpidroid_codemode.so`
 * (codemode's isolated VM processes) for each ABI into [outputDir] with `scripts/build-android-libs.sh`
 * (the JS bundles, then `cargo ndk ... build --release`). Never up to date: cargo and npm decide
 * what to rebuild, and a no-change run is quick.
 */
abstract class BuildRustLibs : DefaultTask() {
    @get:Input
    abstract val abis: ListProperty<String>

    /** Builds with the `test-hooks` feature (the debug APK only). */
    @get:Input
    abstract val testHooks: Property<Boolean>

    @get:Internal
    abstract val script: RegularFileProperty

    @get:Internal
    abstract val ndkDir: DirectoryProperty

    @get:OutputDirectory
    abstract val outputDir: DirectoryProperty

    @get:Inject
    abstract val exec: ExecOperations

    init {
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        val out = outputDir.get().asFile
        out.deleteRecursively()
        exec.exec {
            val args = mutableListOf(out.absolutePath, abis.get().joinToString(","))
            if (testHooks.get()) args += "test-hooks"
            commandLine(listOf("bash", script.get().asFile.absolutePath) + args)
            environment("ANDROID_NDK_HOME", System.getenv("ANDROID_NDK_HOME") ?: ndkDir.get().asFile.absolutePath)
        }
    }
}

// Assets for the debug APK only: Durable's conformance bundle and the mock's SSE fixtures.
// Nothing generated is committed.
abstract class CopyDebugAssets : DefaultTask() {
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

android {
    namespace = "app.pidroid"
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
        applicationId = "app.pidroid"
        minSdk = 36 // run.cloud emulators run Android 16 (API 36); owner decision 2026-11-25
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0-dev"
        ndk {
            abiFilters += pidroidAbis
        }
    }

    buildTypes {
        debug {
            // Test hooks, the self-tests and the in-app mock; installs next to the device build.
            applicationIdSuffix = ".debug"
            manifestPlaceholders["appLabel"] = "PiDroid debug"
            // Native symbols are kept in this build only: see `androidComponents` below.
        }
        release {
            // The device build: production code only. `.dev` installs it next to the current
            // PiDroid (app.pidroid); signed with the debug key until release signing (Phase 4).
            applicationIdSuffix = ".dev"
            manifestPlaceholders["appLabel"] = "PiDroid dev"
            isMinifyEnabled = false
            // The Flutter Gradle plugin turns resource shrinking on for release builds, which
            // needs minification.
            isShrinkResources = false
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    buildFeatures {
        // IConvert and ICodemode (src/main/aidl): the isolated converter's interface (Tasks 8b,
        // 11b) and codemode's (plan 2c Task 1b).
        aidl = true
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

dependencies {
    // RestoreActivity: ComponentActivity, OnBackPressedCallback and its ViewModel (J1).
    implementation("androidx.activity:activity:1.13.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel:2.11.1")
    // ApprovalNotifier: whether the app process is in the foreground (ProcessLifecycleOwner, J4).
    implementation("androidx.lifecycle:lifecycle-process:2.11.1")
    // ApprovalNotifier: NotificationCompat (setSilent). Pinned, not left to what activity pulls in.
    implementation("androidx.core:core:1.19.1")
    testImplementation("junit:junit:4.13.2")
    // The real org.json for JVM unit tests: android.jar's is a stub that throws (MockApiTest). Owner-approved.
    testImplementation("org.json:json:20250517")
}

// The Flutter project (ui/).
flutter {
    source = "../.."
}

fun buildRust(name: String, hooks: Boolean) = tasks.register<BuildRustLibs>(name) {
    abis.set(pidroidAbis)
    testHooks.set(hooks)
    script.set(repoRoot.resolve("scripts/build-android-libs.sh"))
    ndkDir.set(androidComponents.sdkComponents.ndkDirectory)
}

val buildRustDebug = buildRust("buildRustDebug", hooks = true)
val buildRustRelease = buildRust("buildRustRelease", hooks = false)

val copyDebugAssets = tasks.register<CopyDebugAssets>("copyDebugAssets") {
    sources.from(
        repoRoot.resolve("runtime-js/dist/conformance.mjs"),
        repoRoot.resolve("core/pidroid-core/tests/fixtures/anthropic_hello.sse"),
        repoRoot.resolve("core/pidroid-core/tests/fixtures/anthropic_tool_write.sse"),
        repoRoot.resolve("core/pidroid-core/tests/fixtures/anthropic_render_ui.sse"),
        repoRoot.resolve("core/pidroid-core/tests/fixtures/anthropic_tool_grep.sse"),
        // 4000x3000 stills for the platform HEIF/AVIF decode (suite images). Generated for
        // PiDroid (a synthetic gradient with circles; Pillow + pillow-heif, ffmpeg libaom), no
        // third-party image content.
        repoRoot.resolve("core/pidroid-core/tests/fixtures/photo-12mp.heic"),
        repoRoot.resolve("core/pidroid-core/tests/fixtures/photo-12mp.avif"),
    )
    // The Rust build's script writes the bundle (npm run build:conformance).
    dependsOn(buildRustDebug)
}

androidComponents {
    onVariants { variant ->
        val debug = variant.buildType == "debug"
        variant.sources.jniLibs?.addGeneratedSourceDirectory(
            if (debug) buildRustDebug else buildRustRelease,
            BuildRustLibs::outputDir,
        )
        if (debug) {
            variant.sources.assets?.addGeneratedSourceDirectory(copyDebugAssets, CopyDebugAssets::outputDir)
            // Keep symbols so native crashes in logcat are readable. Per variant (AGP's variant
            // `JniLibsPackaging.keepDebugSymbols`): `packaging` inside a `buildTypes` block is the
            // module-wide DSL, which kept them in the release build too. The release build's
            // libraries are stripped by AGP (`strip<Variant>DebugSymbols`).
            variant.packaging.jniLibs.keepDebugSymbols.addAll(
                "**/libpidroid_core.so",
                "**/libpidroid_convert.so",
                "**/libpidroid_codemode.so",
            )
        }
    }
}
