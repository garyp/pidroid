# PiDroid v2 phase 2h: rulings

## Pre-flight rulings (2026-12-07)

The controller accepted every ruling of the pre-flight scan
(`.superpowers/sdd/2026-12-07-pidroid-v2-phase2h-sign-in/preflight.md`), F1–F19, with F3 refined: the refresh is
spawned on the core runtime's handle, and `refresh_survives_agent_close` (Task 7) checks it. Each ruling is written
into the plan task it affects. Owner-visible ones are plan Decisions 5 (F4: the debug APK binds 1455), 15 (F19:
audit outcome `started`), 18 (F10: Copy additions `the network failed` and `too many requests reached the sign-in`),
19 (F16: the replace dialog on an API-key save while signed in) and 20 (F19: a restore regenerates `install_id`;
spec C17 corrected).
