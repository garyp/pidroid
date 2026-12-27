---
id: pid-bj3d
status: closed
deps: []
links: []
created: 2026-12-11T20:34:20Z
type: chore
priority: 2
tags: [tests, flaky, release-2-5]
---
# Flaky anytype tests under full-suite load

lifecycle::collision_http_server_off (60 s timeout), port_change and tier_change_while_ready_moves_endpoint: fail under full-suite load, pass alone. Find whether they assert wall-clock bounds; if so give them the timing group or num-cpus (core/.config/nextest.toml), otherwise find the race.


## Notes

**2026-12-15T03:01:23Z**

2026-12-15: tests that sleep and then expect an event can wait for it instead: core/pidroid-core/tests/common/gate.rs has Gate (a host function that parks JS until released and says when JS has reached it) and eventually (retry a probe until it reports). See runtime_limits.rs and runtime_basic.rs. Consider before adding the test to the timing group.

**2026-12-15T03:12:33Z**

2026-12-15: not reproduced (the three tests): 25 stress iterations at -j96, and 12 with 48 busy-loop processes running. The earlier note about gate.rs was a suggestion; whether it applies is not established.

**2026-12-15T17:41:29Z**

2026-12-15 stress (anytype binary, 48 busy-loop processes, -j96): 40+70 iterations of the whole binary and 150 of tier_change_while_ready_moves_endpoint alone. collision_http_server_off and port_change_keeps_grants_and_pins never failed. tier_change failed once (1/40, whole binary) at 'large.requests() all /mcp/large' (the paths were not printed; the assertion now prints them), 0/150 alone. At that 8x oversubscription other anytype tests failed once each on product wall-clock limits (approval_done_always_asks_bridge: tools not observed in 60 s; unauthorized_is_not_a_sign_in_need: 'Anytype is not connected: Reconnecting'; concurrent_initialize_one_port_check: 120 s), likely the 5 s PORT_CHECK_TIMEOUT_MS / backoff under starvation, not realistic suite load. The full workspace run at PR 125 passed these tests. Left open: if tier_change fails again the panic now lists the paths the large server saw.

**2026-12-18T23:05:39Z**

2026-12-18 phase-end test.sh (Phase 8 branch, full workspace run): tier_change_while_ready_moves_endpoint failed once at 'large.requests() all /mcp/large' with paths ["/mcp/small", "/mcp/large", "/mcp/large", "/mcp/large"]: the large tier's server got one request on the small tier's path, so a request built from the old endpoint path reached the new origin. Passed on the rerun with test.sh's settings.

**2026-12-26T23:35:14Z**

2.3.0 full run (2026-12-26): anytype::lifecycle::reinstall_same_endpoint_restarts_runtime_session (core/pidroid-core/tests/anytype.rs, ~line 1633) failed once. The server stayed state "failed" with "CapabilityDenied: Anytype is not connected: Reconnecting…" while anytype_state was ready, and had no tools for 20 s. It then passed 3/3 and 40/40 in stress runs. Root cause not established; it might be a real reconnect race.

**2026-12-27T21:41:14Z**

2026-12-27: (1) app bug, in 2.3.0 and 2.4.0: mcp_config listed the Anytype server once the link was Ready, before the endpoint was published, and the runtime kept the refused session (reinstall_same_endpoint_restarts_runtime_session; fixed in mcp/host.rs). (2) tier_change: the opt-in's reconnect checked the port after the fake bridge switched origins (test fixed). Both reproduced with injected delays. collision_http_server_off and port_change_keeps_grants_and_pins were not reproduced: they wait for a connection, so (1) may explain them, but that is not shown.
