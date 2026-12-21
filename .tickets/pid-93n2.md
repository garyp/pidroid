---
id: pid-93n2
status: closed
deps: [pid-4lju]
links: []
created: 2026-12-21T14:22:23Z
type: chore
priority: 1
parent: pid-ao7l
tags: [release-ci, android, security]
---
# Commit the release certificate fingerprint

After the first signed CI build, set RELEASE_CERT_SHA256 in scripts/release-check.sh to the release certificate's SHA-256 (release-check prints it; or keytool -list -v -keystore pidroid-release.jks on the owner's machine) and add it to README.md, so later builds and Obtainium/AppVerifier can pin it. docs/release/checklist.md section 2.

## Acceptance Criteria

RELEASE_CERT_SHA256 is set and release-check passes on the CI-built APK with it.

