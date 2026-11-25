// AGP 9 compiles Kotlin itself ("built-in Kotlin"), so the app module no longer applies
// org.jetbrains.kotlin.android. Declaring it here with `apply false` only pins the Kotlin Gradle
// plugin on the build classpath: AGP 9.5.2 would otherwise bring KGP 2.2.10.
plugins {
    id("com.android.application") version "9.5.2" apply false
    id("org.jetbrains.kotlin.android") version "2.4.21" apply false
}
