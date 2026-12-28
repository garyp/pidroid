---
id: pid-i1eq
status: closed
deps: []
links: [pid-dkf3, pid-ditc, pid-v21k]
created: 2026-12-28T12:03:15Z
type: feature
priority: 2
parent: pid-brni
tags: [core, runtime-js, ux, release-2-5]
---
# Hold a scheduled run that falls due while the phone is offline until the network is back

Follow-up to pid-dkf3, for every provider. A prompt schedule that falls due with no network is delivered at once; its run fails after Durable's few request retries (or, with no stored model list, after a wait of about 10 to 20 seconds with no_model) and only a Retry by hand runs it again. pid-dkf3 covers a network that is some seconds late, not a phone offline for minutes or hours. Consider a durable sleep in the deliver phase of pidroid.schedule (runtime-js/src/core/schedule/task.ts) that tries again with growing pauses or on a connectivity change, for how long, and what the user is told meanwhile.

## Acceptance Criteria

A scheduled run due while offline runs once the network is back within a chosen window, marked late; past it the user gets one notice.


## Notes

**2026-12-28T14:00:00Z**

Wording to fix with this, in the notice and in the conversation row (NO_PROVIDER_NOTICE and the constant after it): a run that ends no_model because its list was never fetched gets pid-5ehv's notice, "Couldn't run: no model provider is set up. Add one in Settings, then retry." (NO_PROVIDER_NOTICE in core/pidroid-core/src/ui/inbox.rs; lacksProvider in runtime-js/src/scheduled-failure.ts counts any unlisted model as no provider). The provider is set up; it could not be reached. Durable retries a failed request 3 times, after 2, 4 and 8 seconds, so with a stored list a run survives a network that is about 14 seconds late.

**2026-12-28T19:43:00Z**

2026-12-28: moved into 2.5.0 (the owner asked what from 2.6.0 could run in parallel now; this touches nothing the open 2.5.0 work touches). Product decisions for it. Window: a run due while offline is held and runs when the network is back, if that is within 24 hours of its due time and before the same schedule's next due time, whichever comes first. A held run runs once: missed repeats are not made up. The run is marked late in its conversation with the time it was due. Past the window the run is skipped with one Inbox notice and notification per schedule, saying it was skipped because the phone was offline and when the next run is due; no notice per missed repeat. While held, the schedule's row says it is waiting for a connection. A run that could not reach its provider never says no provider is set up.

**2026-12-28T21:04:12Z**

Built: held up to 24 h in ScheduleTask's deliver phase (hold.ts), skipped past it with one Retry-able notice; new host function device_online (interface 12) and ACCESS_NETWORK_STATE. No recurrence yet, so the next-due limit is on pid-1427.
