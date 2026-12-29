# Leaner release checks (pid-hyyl, pid-2pdz)

For 2.5.0 the whole round ran again after late commits, and one failed journey reran its shard. Owner, 2026-12-29:
fewer reruns, only failed tests rerun, and the published build stays the one tested.

- `scripts/release-retest.sh <tested> <released>` names the parts of the round a later commit reruns. It reads the PR
  checks' filters (`scripts/pr-checks.sh --filters`), so a document a test starts reading is picked up once CI watches
  it, and a file it cannot place reruns everything. The upgrade test and audits always run on the released commit.
  - The APK carries the whole repository as data, so "unchanged APK" is no rule; the rule is that no test depends on
    what a ticket or document says.
  - Given up: a change to `runtime-js/` or `core/` other than their tests reruns every part, whatever it touches.
- `scripts/emulator-selftest.sh ui` carries on past a failed journey or drive, keeps its test APK, and prints the
  rerun of the journeys that did not pass. The list reaches the app in the `ui-go` link rather than a dart-define, so
  that one APK runs any subset.
- `docs/release/checklist.md`: the above; a second thread asked of the coordinator for the second session; a split
  core suite (`--partition`) as an option; check times recorded; new extension APIs sent with the release notes.
