pluginManagement {
    // The Flutter SDK: FLUTTER_ROOT, else local.properties `flutter.sdk` (both written or printed
    // by `mise run setup-flutter`).
    val flutterSdk = System.getenv("FLUTTER_ROOT")?.takeIf { it.isNotEmpty() } ?: run {
        val props = java.util.Properties()
        val local = file("local.properties")
        if (local.exists()) local.inputStream().use { props.load(it) }
        props.getProperty("flutter.sdk")
    } ?: error("Flutter SDK not found (FLUTTER_ROOT or local.properties flutter.sdk): run `mise install` and `mise run setup-flutter`")
    includeBuild("$flutterSdk/packages/flutter_tools/gradle")

    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

// AGP 9 compiles Kotlin itself ("built-in Kotlin"), so the app module does not apply
// org.jetbrains.kotlin.android. Declaring it with `apply false` only pins the Kotlin Gradle plugin
// on the build classpath: AGP 9.5.3 would otherwise bring KGP 2.2.10.
plugins {
    id("dev.flutter.flutter-plugin-loader") version "1.0.0"
    id("com.android.application") version "9.5.3" apply false
    id("org.jetbrains.kotlin.android") version "2.4.21" apply false
}

dependencyResolutionManagement {
    // PREFER_SETTINGS, not FAIL_ON_PROJECT_REPOS: the Flutter Gradle plugin adds the engine's
    // repository to each project, which FAIL_ON_PROJECT_REPOS refuses (C14). It is declared
    // here too, so these repositories are the ones used.
    repositoriesMode.set(RepositoriesMode.PREFER_SETTINGS)
    repositories {
        google()
        mavenCentral()
        maven("https://storage.googleapis.com/download.flutter.io")

        // Robolectric (the `-Ppidroid.robolectric` tests, ui/android/TESTING.md) from Google's mirror of Maven Central:
        // Central answers 429 to its large jars (nativeruntime-dist-compat is 165 MB) in the cloud session. The same
        // mirror serves Robolectric's run-time `android-all-instrumented` jars (app/build.gradle.kts).
        exclusiveContent {
            forRepository { maven("https://gcp.mirrors.maven.org/maven2") }
            filter { includeGroup("org.robolectric") }
        }

        // The Anytype bridge client (io.anytype.apibridge), from GitHub Packages, which answers only
        // with a token: `gpr.key` (and `gpr.user`) in ~/.gradle/gradle.properties or as a Gradle
        // property, else GITHUB_TOKEN (CI). In a cloud session the proxy injects the credential, so
        // any value works. exclusiveContent keeps the group out of every other repository.
        val gpr = java.util.Properties().also { props ->
            val f = file("${System.getProperty("user.home")}/.gradle/gradle.properties")
            if (f.exists()) f.inputStream().use { props.load(it) }
        }
        fun gprProp(name: String): String? =
            providers.gradleProperty(name).orNull ?: gpr.getProperty(name)
        val githubToken = System.getenv("GITHUB_TOKEN")?.takeIf { it.isNotEmpty() }
        exclusiveContent {
            forRepository {
                maven("https://maven.pkg.github.com/garyp/anytype-kotlin") {
                    credentials {
                        username = gprProp("gpr.user") ?: "pidroid"
                        password = gprProp("gpr.key") ?: githubToken ?: "proxy-injected"
                    }
                }
            }
            filter { includeGroup("io.anytype.apibridge") }
        }
    }
}

rootProject.name = "pidroid"
include(":app")
