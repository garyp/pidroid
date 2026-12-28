---
id: pid-i1eq
status: open
deps: []
links: [pid-dkf3, pid-ditc]
created: 2026-12-28T12:03:15Z
type: feature
priority: 2
tags: [core, runtime-js, ux]
---
# Hold a scheduled run that falls due while the phone is offline until the network is back

Follow-up to pid-dkf3, for every provider. A prompt schedule that falls due with no network is delivered at once; its run fails after Durable's few request retries (or, with no stored model list, after a wait of about 10 to 20 seconds with no_model) and only a Retry by hand runs it again. pid-dkf3 covers a network that is some seconds late, not a phone offline for minutes or hours. Consider a durable sleep in the deliver phase of pidroid.schedule (runtime-js/src/core/schedule/task.ts) that tries again with growing pauses or on a connectivity change, for how long, and what the user is told meanwhile.

## Acceptance Criteria

A scheduled run due while offline runs once the network is back within a chosen window, marked late; past it the user gets one notice.


## Notes

**2026-12-28T14:00:00Z**

Wording to fix with this, in the notice and in the conversation row (NO_PROVIDER_NOTICE and the constant after it): a run that ends no_model because its list was never fetched gets pid-5ehv's notice, "Couldn't run: no model provider is set up. Add one in Settings, then retry." (NO_PROVIDER_NOTICE in core/pidroid-core/src/ui/inbox.rs; lacksProvider in runtime-js/src/scheduled-failure.ts counts any unlisted model as no provider). The provider is set up; it could not be reached. Durable retries a failed request 3 times, after 2, 4 and 8 seconds, so with a stored list a run survives a network that is about 14 seconds late.
