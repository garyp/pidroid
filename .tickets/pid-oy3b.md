---
id: pid-oy3b
status: closed
deps: []
links: [pid-4lju]
created: 2026-12-21T14:22:23Z
type: task
priority: 1
parent: pid-ao7l
tags: [release-ci, android, owner, security]
---
# Create the release keystore and add it to GitHub Actions secrets

The owner creates the release key on their own machine and stores it as GitHub Actions secrets. It never enters the repo or a Claude cloud session (docs/agent-memory/signing-keys.md). Back up the .jks and its password somewhere outside GitHub: a lost key means no later APK can update an installed one.

Command (PKCS12; keytool prompts for the password, and a PKCS12 key uses the store password):

    keytool -genkeypair -v -storetype PKCS12 -keystore pidroid-release.jks -alias pidroid -keyalg RSA -keysize 4096 -validity 10000 -dname "CN=PiDroid"
    base64 -w0 pidroid-release.jks   # macOS: base64 -i pidroid-release.jks

Secrets, in a GitHub environment named 'release' (Settings > Environments) so only the release job can read them:
- PIDROID_KEYSTORE_BASE64: the base64 output
- PIDROID_KEYSTORE_PASSWORD and PIDROID_KEY_PASSWORD: the password (the same value for PKCS12)
- PIDROID_KEY_ALIAS: pidroid

The release workflow decodes the keystore to a temp file and sets PIDROID_KEYSTORE for ui/android/app/build.gradle.kts (releaseSigning).

## Acceptance Criteria

The four secrets exist in the release environment; the owner has an offline backup of the keystore and password.


## Notes

**2026-12-21T14:40:08Z**

Owner added the secrets to GitHub (2026-12-21). The Anytype bridge client comes from GitHub Packages (owner, 2026-12-21).
