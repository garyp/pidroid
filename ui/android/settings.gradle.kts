pluginManagement {
    // The Flutter SDK: FLUTTER_ROOT, else local.properties `flutter.sdk` (both written or printed
    // by scripts/install-flutter.sh).
    val flutterSdk = System.getenv("FLUTTER_ROOT")?.takeIf { it.isNotEmpty() } ?: run {
        val props = java.util.Properties()
        val local = file("local.properties")
        if (local.exists()) local.inputStream().use { props.load(it) }
        props.getProperty("flutter.sdk")
    } ?: error("Flutter SDK not found (FLUTTER_ROOT or local.properties flutter.sdk): run scripts/install-flutter.sh")
    includeBuild("$flutterSdk/packages/flutter_tools/gradle")

    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

// AGP 9 compiles Kotlin itself ("built-in Kotlin"), so the app module does not apply
// org.jetbrains.kotlin.android. Declaring it with `apply false` only pins the Kotlin Gradle plugin
// on the build classpath: AGP 9.5.2 would otherwise bring KGP 2.2.10.
plugins {
    id("dev.flutter.flutter-plugin-loader") version "1.0.0"
    id("com.android.application") version "9.5.2" apply false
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
    }
}

rootProject.name = "pidroid"
include(":app")
