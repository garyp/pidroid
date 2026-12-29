import java.util.Properties
import org.gradle.api.artifacts.result.ResolvedComponentResult
import org.gradle.api.artifacts.result.ResolvedDependencyResult

plugins {
    id("com.android.application")
    id("dev.flutter.flutter-gradle-plugin")
}

// The Gradle root is ui/android.
val repoRoot = rootProject.projectDir.resolve("../..")

/**
 * The ABIs built and packaged: `-Ppidroid.abis=x86_64` builds one (scripts/test.sh and the
 * emulator scripts do). Without it the release build is `arm64-v8a` only (Decision 32: the Pixel)
 * and the debug build has both.
 */
fun abisOr(default: String): List<String> = (findProperty("pidroid.abis") as String? ?: default)
    .split(',').map { it.trim() }.filter { it.isNotEmpty() }
val debugAbis = abisOr("arm64-v8a,x86_64")
val releaseAbis = abisOr("arm64-v8a")

/**
 * The unit-test kind (ui/android/TESTING.md). Without `-Ppidroid.robolectric`, `:app:testDebugUnitTest` runs the
 * plain JVM tests in `src/test`: Robolectric is not on their classpath. With it, the same task runs only the
 * Robolectric tests in `src/testRobolectric` (the test source set's directories are replaced, so the plain tests do
 * not run twice), with Robolectric, androidx.test and the merged Android resources (robolectric.org "Getting
 * Started", "Configuring Robolectric").
 */
val robolectric = findProperty("pidroid.robolectric") != null

/**
 * The release signing key (W2; Phase 4b Task 1): `PIDROID_KEYSTORE`, `PIDROID_KEYSTORE_PASSWORD`,
 * `PIDROID_KEY_ALIAS` and `PIDROID_KEY_PASSWORD` from the environment, else `storeFile`,
 * `storePassword`, `keyAlias` and `keyPassword` from an uncommitted `ui/android/keystore.properties`
 * (developer.android.com "Sign your app", "Remove signing information from your build files").
 * With neither, the release build is unsigned (`app-release-unsigned.apk`): never the debug key.
 * Partial settings fail the build rather than fall back.
 */
val releaseSigning: Map<String, String>? = run {
    val env = mapOf(
        "storeFile" to System.getenv("PIDROID_KEYSTORE"),
        "storePassword" to System.getenv("PIDROID_KEYSTORE_PASSWORD"),
        "keyAlias" to System.getenv("PIDROID_KEY_ALIAS"),
        "keyPassword" to System.getenv("PIDROID_KEY_PASSWORD"),
    ).filterValues { !it.isNullOrEmpty() }.mapValues { it.value!! }
    val file = rootProject.file("keystore.properties")
    val values = if (env.isNotEmpty() || !file.exists()) {
        env
    } else {
        val props = Properties()
        file.inputStream().use { props.load(it) }
        props.stringPropertyNames().associateWith { props.getProperty(it) }.filterValues { it.isNotEmpty() }
    }
    val needed = listOf("storeFile", "storePassword", "keyAlias", "keyPassword")
    when {
        values.isEmpty() -> null
        needed.all { it in values } -> values
        else -> throw GradleException(
            "release signing is half configured: set all of PIDROID_KEYSTORE, PIDROID_KEYSTORE_PASSWORD, " +
                "PIDROID_KEY_ALIAS and PIDROID_KEY_PASSWORD (or storeFile, storePassword, keyAlias and keyPassword " +
                "in ui/android/keystore.properties), or none for an unsigned build; missing: " +
                needed.filterNot { it in values }.joinToString(),
        )
    }
}

/**
 * Builds `libpidroid_core.so`, `libpidroid_convert.so` (the isolated converter), `libpidroid_codemode.so`
 * (codemode's isolated VM processes) and `libpidroid_runtime.so` (the JS runtime's isolated processes) for each ABI into [outputDir] with `scripts/build-android-libs.sh`
 * (PiDroid's JS as source and its prefilled bytecode cache, then `cargo ndk ... build --release`). Never up to date: cargo and npm decide
 * what to rebuild, and a no-change run is quick.
 */
abstract class BuildRustLibs : DefaultTask() {
    @get:Input
    abstract val abis: ListProperty<String>

    /** Builds with the `test-hooks` feature (the debug APK only). */
    @get:Input
    abstract val testHooks: Property<Boolean>

    /** Builds libraries that start the idle trusted process (the debug and dev APKs). */
    @get:Input
    abstract val trustedProcess: Property<Boolean>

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
            if (trustedProcess.get()) args += "trusted-process"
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
    // The SDK versions are in gradle/libs.versions.toml, which the setup and release scripts read too.
    // AGP 9's DSL addresses a minor platform directly (a bare `compileSdk = 37` resolves to android-37.0).
    compileSdk {
        version = release(libs.versions.android.compileSdk.get().toInt()) {
            minorApiLevel = libs.versions.android.compileSdkMinor.get().toInt()
        }
    }
    buildToolsVersion = libs.versions.android.buildTools.get()
    ndkVersion = libs.versions.android.ndk.get()

    defaultConfig {
        applicationId = "app.pidroid"
        minSdk = 36 // run.cloud emulators run Android 16 (API 36); owner decision 2026-11-25
        targetSdk = 37
        // A push to main that changes versionName drafts the release v<versionName>
        // (.github/workflows/release.yml). versionCode is
        // derived from it, major * 10000 + minor * 100 + patch (2.0.0 is 20000, 2.1.3 is 20103), so it
        // rises with every release (Decision 32: 20000 and up). -Ppidroid.versionCode overrides it.
        versionName = "2.5.0"
        versionCode = (findProperty("pidroid.versionCode") as String?)?.toInt()
            ?: versionName!!.split('.').map { it.toInt() }.let { (major, minor, patch) ->
                check(minor < 100 && patch < 100) { "versionName $versionName: minor and patch must be below 100" }
                major * 10000 + minor * 100 + patch
            }
    }

    signingConfigs {
        create("release") {
            releaseSigning?.let {
                storeFile = file(it.getValue("storeFile"))
                storePassword = it.getValue("storePassword")
                keyAlias = it.getValue("keyAlias")
                keyPassword = it.getValue("keyPassword")
            }
            // minSdk 36: APK Signature Scheme v2 and v3 only, no JAR signing (DESIGN "Release
            // signing and package id" step 2; AGP 9 `ApkSigningConfig`).
            enableV1Signing = false
            enableV2Signing = true
            enableV3Signing = true
        }
    }

    buildTypes {
        debug {
            // Test hooks, the self-tests and the in-app mock; installs next to the device build.
            applicationIdSuffix = ".debug"
            manifestPlaceholders["appLabel"] = "PiDroid debug"
            ndk {
                abiFilters += debugAbis
            }
            // Native symbols are kept in this build only: see `androidComponents` below.
        }
        release {
            // The device build: production code only, as `app.pidroid` (OD-10, W2). Signed only
            // with the release key (releaseSigning above), else unsigned; scripts/release-check.sh
            // checks the result.
            manifestPlaceholders["appLabel"] = "PiDroid"
            ndk {
                abiFilters += releaseAbis
            }
            isMinifyEnabled = false
            // The Flutter Gradle plugin turns resource shrinking on for release builds, which
            // needs minification.
            isShrinkResources = false
            signingConfig = if (releaseSigning != null) signingConfigs.getByName("release") else null
        }
        // The owner's phone-test build (ui/android/README.md): the release build's production code
        // (its native libraries also start the idle trusted process, buildRustDev below),
        // as `app.pidroid.dev`, signed with the debug key and never the release key. `initWith`
        // copies the release settings (not debuggable, so the Flutter plugin builds Dart in
        // release mode: FlutterPluginUtils.buildModeFor).
        create("dev") {
            initWith(getByName("release"))
            applicationIdSuffix = ".dev"
            manifestPlaceholders["appLabel"] = "PiDroid dev"
            signingConfig = signingConfigs.getByName("debug")
            matchingFallbacks += "release"
            ndk {
                abiFilters.clear() // initWith may or may not copy the release filters: set them exactly
                abiFilters += releaseAbis
            }
        }
    }

    // `dev` is the release build's code: it reads src/release (DebugHooks no-op), not src/dev.
    sourceSets.getByName("dev") {
        java.srcDir("src/release/java")
        kotlin.srcDir("src/release/java")
    }

    buildFeatures {
        // IConvert, ICodemode and IRuntime (src/main/aidl): the isolated converter's interface
        // (Tasks 8b, 11b), codemode's (plan 2c Task 1b) and the JS runtime's (Phase 4).
        aidl = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    if (robolectric) {
        sourceSets.getByName("test") {
            // AGP 9's built-in Kotlin compiles the `kotlin` directories, which include `java`'s defaults.
            java.setSrcDirs(listOf("src/testRobolectric/java"))
            kotlin.setSrcDirs(listOf("src/testRobolectric/java"))
            resources.setSrcDirs(listOf("src/testRobolectric/resources"))
        }
        testOptions {
            unitTests {
                isIncludeAndroidResources = true
                all {
                    // robolectric.org "Running with Java 17 and higher": Robolectric reaches into these JDK internals.
                    it.jvmArgs(
                        "--add-opens=java.base/java.lang=ALL-UNNAMED",
                        "--add-opens=java.base/java.util=ALL-UNNAMED",
                        "--add-opens=java.base/java.io=ALL-UNNAMED",
                        "--add-opens=java.base/java.net=ALL-UNNAMED",
                        "--add-opens=java.base/java.security=ALL-UNNAMED",
                        "--add-opens=java.base/java.text=ALL-UNNAMED",
                        "--add-opens=java.base/jdk.internal.access=ALL-UNNAMED",
                        "--add-opens=java.desktop/java.awt.font=ALL-UNNAMED",
                        "--add-opens=jdk.compiler/com.sun.tools.javac.api=ALL-UNNAMED",
                    )
                    // Robolectric fetches `android-all-instrumented` (about 220 MB, once, into ~/.m2) at run time, from
                    // Maven Central by default, which answered 429 in the cloud session; Google's mirror of Central
                    // serves the same files ("Configuring Robolectric", System properties). Override with
                    // -Ppidroid.robolectricRepo=<url>.
                    it.systemProperty(
                        "robolectric.dependency.repo.url",
                        findProperty("pidroid.robolectricRepo") as String? ?: "https://gcp.mirrors.maven.org/maven2",
                    )
                    it.systemProperty("robolectric.dependency.repo.id", "central-mirror")
                }
            }
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    // RestoreActivity: ComponentActivity, OnBackPressedCallback and its ViewModel (J1).
    implementation("androidx.activity:activity:1.13.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel:2.11.1")
    // AskNotifier: whether the app process is in the foreground (ProcessLifecycleOwner, J4).
    implementation("androidx.lifecycle:lifecycle-process:2.11.1")
    // AskNotifier: NotificationCompat (setSilent). Pinned, not left to what activity pulls in.
    implementation("androidx.core:core:1.20.0")
    // Provider sign-in: the Custom Tab (HostChannel.openSignIn).
    implementation("androidx.browser:browser:1.10.0")
    // Anytype MCP: the bridge client (AnytypeBridge), from GitHub Packages (settings.gradle.kts;
    // owner approvals 2026-12-08; license Any Source Available License 1.0).
    implementation("io.anytype.apibridge:api-bridge-client:0.50.7")
    // The client's public API is suspend functions and flows; pinned to the version it was built against (owner approval 2026-12-08).
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")
    // Dispatchers.Main for the client's callbacks (owner approval 2026-12-08).
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    testImplementation("junit:junit:4.13.2")
    if (!robolectric) {
        // The real org.json for the plain unit tests, whose android.jar `org.json` is a throwing stub (owner approval
        // 2026-12-11, replacing the hand-written JsonText reader). Not on the Robolectric classpath, which has Android's own.
        testImplementation("org.json:json:20261213")
    }
    if (robolectric) {
        // Robolectric tests only (owner approval 2026-12-11); 4.18.1 is the newest stable and runs API 24-37.
        testImplementation("org.robolectric:robolectric:4.18.1")
        // ApplicationProvider, the documented way to get the test Context.
        testImplementation("androidx.test:core:1.7.0")
    }
}

// integration_test is a Flutter dev dependency, which the Flutter plugin adds to every build type but
// `release`; `dev` is the release build's code, so it drops it too (PluginHandler.kt, "dev_dependency").
afterEvaluate {
    configurations.findByName("devApi")?.dependencies?.removeAll { it.name == "integration_test" }
}

// The Flutter project (ui/).
flutter {
    source = "../.."
}

fun buildRust(name: String, hooks: Boolean, trusted: Boolean, abiList: List<String>) = tasks.register<BuildRustLibs>(name) {
    abis.set(abiList)
    testHooks.set(hooks)
    trustedProcess.set(trusted)
    script.set(repoRoot.resolve("scripts/build-android-libs.sh"))
    ndkDir.set(androidComponents.sdkComponents.ndkDirectory)
}

// The idle trusted process starts in the debug and dev builds only; this is the switch. The dev build's libraries are
// the release build's but for it.
val buildRustDebug = buildRust("buildRustDebug", hooks = true, trusted = true, abiList = debugAbis)
val buildRustDev = buildRust("buildRustDev", hooks = false, trusted = true, abiList = releaseAbis)
val buildRustRelease = buildRust("buildRustRelease", hooks = false, trusted = false, abiList = releaseAbis)

val copyDebugAssets = tasks.register<CopyDebugAssets>("copyDebugAssets") {
    sources.from(
        repoRoot.resolve("runtime-js/dist/conformance.mjs"),
        // 4000x3000 stills for the platform HEIF/AVIF decode (suite images). Generated for
        // PiDroid (a synthetic gradient with circles; Pillow + pillow-heif, ffmpeg libaom), no
        // third-party image content.
        repoRoot.resolve("core/pidroid-core/tests/fixtures/photo-12mp.heic"),
        repoRoot.resolve("core/pidroid-core/tests/fixtures/photo-12mp.avif"),
    )
    // The Rust build's script writes the bundle (npm run build:conformance).
    dependsOn(buildRustDebug)
}

// The About page's third-party notices, known limits and changelog (scripts/gen-notices.mjs), Flutter assets that
// are not committed: written before Flutter bundles the assets. Ordered after the Rust builds, which may run `npm ci`
// too, without depending on them.
val generateNotices = tasks.register<Exec>("generateNotices") {
    // The libraries the release APK is built from, transitive ones included: each needs a license notice.
    val libraries = configurations.named("releaseRuntimeClasspath")
        .flatMap { it.incoming.resolutionResult.rootComponent }
        .map { root ->
            val seen = mutableSetOf<ResolvedComponentResult>()
            val queue = ArrayDeque(listOf(root))
            while (queue.isNotEmpty()) {
                val component = queue.removeFirst()
                if (!seen.add(component)) continue
                component.dependencies.filterIsInstance<ResolvedDependencyResult>()
                    .filterNot { it.isConstraint }
                    .forEach { queue.add(it.selected) }
            }
            seen.mapNotNull { it.id as? ModuleComponentIdentifier }
                .map { "${it.group}:${it.module}:${it.version}" }
                .sorted()
                .joinToString("\n")
        }
    val list = layout.buildDirectory.file("notices/android-libraries.txt")
    inputs.property("libraries", libraries)
    doFirst {
        list.get().asFile.apply { parentFile.mkdirs() }.writeText(libraries.get() + "\n")
    }
    argumentProviders.add { listOf("--android-libraries", list.get().asFile.absolutePath) }
    commandLine("node", repoRoot.resolve("scripts/gen-notices.mjs").absolutePath)
    mustRunAfter(buildRustDebug, buildRustDev, buildRustRelease)
}

// A `-Ppidroid.robolectric` build compiles the Dart app but packages nothing: it needs none of them.
if (!robolectric) {
    tasks.matching { it.name.startsWith("compileFlutterBuild") }.configureEach { dependsOn(generateNotices) }
}

androidComponents {
    onVariants { variant ->
        val debug = variant.buildType == "debug"
        variant.sources.jniLibs?.addGeneratedSourceDirectory(
            when (variant.buildType) {
                "debug" -> buildRustDebug
                "dev" -> buildRustDev
                else -> buildRustRelease
            },
            BuildRustLibs::outputDir,
        )
        if (debug) {
            // The Robolectric tests read no assets: without this, their merged Android resources would build the Rust
            // libraries and JS bundles first (copyDebugAssets depends on buildRustDebug).
            if (!robolectric) variant.sources.assets?.addGeneratedSourceDirectory(copyDebugAssets, CopyDebugAssets::outputDir)
            // Keep symbols so native crashes in logcat are readable. Per variant (AGP's variant
            // `JniLibsPackaging.keepDebugSymbols`): `packaging` inside a `buildTypes` block is the
            // module-wide DSL, which kept them in the release build too. The release build's
            // libraries are stripped by AGP (`strip<Variant>DebugSymbols`).
            variant.packaging.jniLibs.keepDebugSymbols.addAll(
                "**/libpidroid_core.so",
                "**/libpidroid_convert.so",
                "**/libpidroid_codemode.so",
                "**/libpidroid_runtime.so",
            )
        }
    }
}

// The debug APK of a `-Ppidroid.robolectric` build would lack its assets (above): that build runs unit tests only.
if (robolectric) {
    gradle.taskGraph.whenReady {
        val packaging = allTasks.filter { it.project == project && it.name in setOf("packageDebug", "packageRelease", "packageDev") }
        if (packaging.isNotEmpty()) {
            throw GradleException("-Ppidroid.robolectric runs the Robolectric tests only; build ${packaging.map { it.name }} without it")
        }
    }
}
