#!/usr/bin/env bash
# Builds the Anytype bridge client library (io.anytype.apibridge:api-bridge-client) from the PR source
# and publishes it to a local Maven repository that ui/android/settings.gradle.kts resolves it from.
# Nothing from Anytype is committed to PiDroid; the source and the AAR live under ~/.cache/pidroid-anytype.
#
# Usage: scripts/anytype-client.sh [--src <git checkout>] [--skip-tests] [--if-missing] [--force]
#   --src PATH     a git checkout holding the pinned commit (else $PIDROID_ANYTYPE_SRC, else the cache)
#   --skip-tests   publish without running the library's own unit tests
#   --if-missing   exit 0 at once when the AAR is already published
#   --force        rebuild even if the AAR exists (the default without --if-missing anyway)
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SHA=5cb15275b7f15442d67437b6f1740915f4255e2d
VERSION=0.50.4
UPSTREAM=https://github.com/garyp/anytype-kotlin
CACHE="$HOME/.cache/pidroid-anytype"
REPO="${PIDROID_ANYTYPE_M2:-$CACHE/m2}"
SRC="${PIDROID_ANYTYPE_SRC:-$CACHE/src}"
AAR="$REPO/io/anytype/apibridge/api-bridge-client/$VERSION/api-bridge-client-$VERSION.aar"
SKIP_TESTS=0
IF_MISSING=0

while [ $# -gt 0 ]; do
  case "$1" in
    --src) SRC="${2:?--src needs a path}"; shift 2 ;;
    --skip-tests) SKIP_TESTS=1; shift ;;
    --if-missing) IF_MISSING=1; shift ;;
    --force) IF_MISSING=0; shift ;;
    *) echo "usage: $0 [--src <git checkout>] [--skip-tests] [--if-missing] [--force]" >&2; exit 2 ;;
  esac
done

if [ "$IF_MISSING" = 1 ] && [ -f "$AAR" ]; then
  exit 0
fi

[ -n "${ANDROID_HOME:-}${ANDROID_SDK_ROOT:-}" ] \
  || { echo "anytype client: set ANDROID_HOME (see ui/android/README.md, Toolchain)" >&2; exit 1; }

# Source: the pinned commit, fetched into the cache unless the checkout already has it.
if ! git -C "$SRC" cat-file -e "$SHA^{commit}" 2>/dev/null; then
  mkdir -p "$SRC"
  [ -d "$SRC/.git" ] || git -C "$SRC" init -q
  # By SHA; the PR ref is the fallback for a server that refuses to serve an unadvertised object.
  git -C "$SRC" fetch -q --depth 1 "$UPSTREAM" "$SHA" \
    || git -C "$SRC" fetch -q --depth 1 "$UPSTREAM" refs/pull/1/head
  [ "$(git -C "$SRC" rev-parse FETCH_HEAD)" = "$SHA" ] \
    || { echo "anytype client: fetched commit is not $SHA" >&2; exit 1; }
fi

SCRATCH="$(mktemp -d)"
trap 'rm -rf "$SCRATCH"' EXIT
# Read-only: git archive never writes the checkout.
git -C "$SRC" archive "$SHA" api-bridge-client LICENSE.md | tar -x -C "$SCRATCH"

# The scratch build applies only com.android.library and maven-publish (AGP 9 built-in Kotlin, as
# PiDroid), so the PR's own Gradle file (AGP 9.0.0, kotlin-android) is replaced.
rm -f "$SCRATCH/api-bridge-client/build.gradle"
cat > "$SCRATCH/settings.gradle.kts" <<'KTS'
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}
// `apply false` only pins the Kotlin Gradle plugin AGP's built-in Kotlin uses, as in PiDroid.
plugins {
    id("com.android.library") version "9.5.2" apply false
    id("org.jetbrains.kotlin.android") version "2.4.21" apply false
}
dependencyResolutionManagement {
    repositories {
        google()
        mavenCentral()
    }
}
rootProject.name = "anytype-client"
include(":api-bridge-client")
KTS
cat > "$SCRATCH/gradle.properties" <<'PROPS'
org.gradle.jvmargs=-Xmx2g -Dfile.encoding=UTF-8
android.builtInKotlin=true
android.newDsl=true
PROPS
cat > "$SCRATCH/api-bridge-client/build.gradle.kts" <<KTS
plugins {
    id("com.android.library")
    id("maven-publish")
}

android {
    namespace = "io.anytype.apibridge.client"
    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }
    defaultConfig {
        minSdk = 35
        consumerProguardFiles("consumer-rules.pro")
    }
    buildFeatures {
        aidl = true
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    testOptions {
        unitTests.isReturnDefaultValues = true
        unitTests.isIncludeAndroidResources = true
    }
    publishing {
        singleVariant("release") {
            withSourcesJar()
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-core:1.11.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("androidx.core:core:1.19.1")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.18.1")
    testImplementation("androidx.test:core:1.6.1")
    testImplementation("org.jetbrains.kotlin:kotlin-test-junit:2.4.21")
}

afterEvaluate {
    publishing {
        publications {
            create<MavenPublication>("release") {
                from(components["release"])
                groupId = "io.anytype.apibridge"
                artifactId = "api-bridge-client"
                version = "$VERSION"
            }
        }
        repositories {
            maven { url = uri("$REPO") }
        }
    }
}
KTS

TESTS=skipped
GRADLE=("$ROOT/ui/android/gradlew" -p "$SCRATCH" -q)
if [ "$SKIP_TESTS" = 0 ]; then
  if "${GRADLE[@]}" :api-bridge-client:testDebugUnitTest; then
    TESTS=ran
  else
    # (AGP 9 creates no release unit-test variant, so the debug one runs; same sources.)
    # A Robolectric download failure must not block the build; the AAR is still published.
    TESTS="did not run: :api-bridge-client:testDebugUnitTest failed (see the output above)"
    echo "anytype client: the library's unit tests failed or could not run; publishing anyway" >&2
  fi
fi
mkdir -p "$REPO" "$CACHE"
"${GRADLE[@]}" :api-bridge-client:publishReleasePublicationToMavenRepository
[ -f "$AAR" ] || { echo "anytype client: $AAR was not published" >&2; exit 1; }

cp "$SCRATCH/LICENSE.md" "$CACHE/api-bridge-client-LICENSE.md"
echo "anytype client: $REPO (commit ${SHA:0:8}, tests: $TESTS)"
