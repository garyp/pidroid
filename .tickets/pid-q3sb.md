---
id: pid-q3sb
status: closed
deps: [pid-6j0f]
links: []
created: 2026-12-19T11:08:55Z
type: feature
priority: 2
external-ref: gh-146
tags: [runtime-js, ux]
---
# Make the calendar built-in time-zone aware

The calendar built-in (runtime-js/src/builtins/calendar/index.ts) asks the model for dates or date-times with an explicit UTC offset (WHEN: "2027-01-04T09:00:00+01:00"), but nothing tells the model the phone's time zone, and the JS runtime has no time-zone data (QuickJS, runtime-js/src/intl-polyfill.ts is UTC/en-US only). So "what's on tomorrow morning?" depends on the model guessing the offset, and DST boundaries are wrong even when it guesses right for today. How date-only from/to bounds are resolved should be checked too.

Once the schedule built-in in PR #146 (depends on pid-6j0f) adds the Rust time-zone host calls (local date-time to instant and instant to local, using jiff with the phone's zone), use them here: accept local date-times without an offset, tell the model the phone's current local time and zone, and show event times in local time with the zone. Owner request, 2026-12-19, while reviewing PR #146.

## Acceptance Criteria

calendar_events/calendar_search accept a local date-time with no offset and resolve it in the phone's zone (DST-correct, via the Rust host calls); results show local times; the model is told the phone's zone; focused tests cover a DST boundary.


## Notes

**2026-12-21T15:56:58Z**

Done: Rust resolves local date-times (jiff, Clock zone) before Kotlin; calendar section names zone and date; events/search results gain pidroid.app:localStart. Date-only bounds already resolved to local midnight in Kotlin (a date to includes the day).

**2026-12-21T22:55:32Z**

2026-12-21: results no longer gain pidroid.app:localStart or pidroid.app:phoneTimeZone. Each event's JSCalendar start/timeZone/utcStart already gives its full time, and the section tells the model the phone's zone (owner review on PR #150).
