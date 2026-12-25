---
id: pid-kvo8
status: in_progress
deps: []
links: []
created: 2026-12-25T22:51:01Z
type: chore
priority: 1
tags: [tests, tooling, android]
---
# Run the GitHub phone checks on an emulator against a mock GitHub

The release phone checks for clone, push, pull request and force push need no phone if the emulator's app reaches a mock GitHub on the dev machine. run.cloud's connectMetroTunnel gives the emulator a 127.0.0.1 port that reaches a port on the dev machine (needs *.run.cloud allowed, and chisel run through the proxy). Add a mock GitHub (git smart HTTP over git http-backend plus the pull request API) and a debug-build-only way to reroute github.com and api.github.com to a loopback port. Release and dev builds must not be able to reroute.

## Acceptance Criteria

A debug build on an emulator runs the clone, push, open and edit pull request and force push checks against the mock; the release build cannot be pointed at another host; reviewed.

