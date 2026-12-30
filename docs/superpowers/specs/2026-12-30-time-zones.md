# Time zones in the JavaScript runtime (pid-g4yv)

## 1. What was measured

A debug build of main (fa03c1df) with a temporary probe, on a run.cloud emulator set to Europe/Berlin,
read from the agent runtime (the isolated `:runtime` process), 2026-12-30:

| Expression | Got | Right |
|---|---|---|
| `getTimezoneOffset()` now, and in July 2027 | -60, -120 | yes |
| `String(new Date())` | `... 04:17:42 GMT+0100` | yes |
| `new Date().toLocaleString()` | `12/30/2026, 04:17:42 AM` | yes |
| `new Intl.DateTimeFormat().resolvedOptions().timeZone` | `UTC` | no |
| `new Intl.DateTimeFormat("en-US", {timeZone: "Asia/Tokyo", hour: "2-digit"}).format(d)` | `4:17 AM` | no: the option is ignored |
| `Intl.DateTimeFormat()` (no `new`) | throws `TypeError` | no |
| jiff in the runtime process: system zone, `Asia/Tokyo` | `Europe/Berlin`, +9 h | yes |

So `Date` is already right: quickjs-ng reads local time with `localtime_r`, and Android's libc gives an
isolated process the phone's zone and its rules. The ticket's premise that `Date` is UTC does not hold (the
extension guide says the same and is wrong). Only `Intl` (our own polyfill, `runtime-js/src/intl-polyfill.ts`)
is wrong. The codemode VM is UTC on purpose (upstream's deterministic mode) and does not change.

Not yet measured: a zone change while the app runs. The device check in section 5 covers it.

## 2. Change

**Commitments that apply** (`docs/architecture.md`): OD-39 (web standards for extension APIs), OD-13 (all
JavaScript is untrusted), OD-35 (lean core), OD-40 (limits).

**Engine natives** (`core/runtime/src/shims`, not host calls: `Intl` is synchronous, and nothing here needs the
core or a permission):

- `systemZone()`: the phone's IANA zone name. On Android it reads the `persist.sys.timezone` property on each
  call, as bionic does for `Date`, so the two agree at once after a change (jiff's system zone is cached for five
  minutes). Elsewhere jiff's system zone. No name gives `UTC`.
- `zoneInfo(name, ms)`: the canonical name and the UTC offset in seconds at `ms`; unknown names throw
  `RangeError`. jiff reads the platform's tzdata, so zone rules update with Android.
- `zoneNames()`: for `Intl.supportedValuesOf("timeZone")`.

The nearest existing mechanism is `time_local`/`time_resolve` (`core/pidroid-core/src/zone.rs`). Not reused: they
are asynchronous host calls to the core, and `Intl`'s methods are synchronous.

**How the polyfill reaches them.** They are on the natives object `globals.js` uses (`globalThis.__native`, which any
JavaScript can read). The polyfill takes them when the agent bundle starts, keeps them to itself and deletes them from
that object, before any extension loads, so no extension can come to depend on them: the new surface is `Intl` alone.

The bundle needs natives the engine provides, so `INTERFACE_VERSION` goes to 13.

**Polyfill** (`intl-polyfill.ts`), still en-US only:

- `resolvedOptions().timeZone` is the phone's zone, or the canonical requested one.
- `timeZone` takes any IANA name (`RangeError` for an unknown one, never a silent fallback).
- `formatToParts` returns real parts (date and time fields, `dayPeriod`, `era`, `timeZoneName`, literals), and
  `format` is their join. Date libraries (luxon, date-fns-tz, dayjs) convert zones through these.
- `DateTimeFormat`, `NumberFormat` and `Collator` can be called without `new`, as the standard says.
- `Date.prototype.toLocaleString`, `toLocaleDateString` and `toLocaleTimeString` given arguments go through
  `DateTimeFormat` (the engine's ignore them). Without arguments they stay as they are.

**Not changed:** `Date`; the codemode VM; `pidroid:time` (see section 4).

## 3. Replay

`Date`'s local methods and `Intl` read the zone at the time of the call, which the harness does not record. A
durable run replayed after a zone change can format an `api.now()` instant differently. The extension guide will
say to compute local date or time inside a recorded step when the value steers what the run does next. This is
what holds for `pidroid:time` today, whose host calls are also not recorded.

## 4. `pidroid:time` and Temporal

- `pidroid:time` stays in 2.6.0. `resolve(local, zone)` (wall time to instant) has no standard equivalent
  without `Temporal`, and quickjs-ng has none. The guide stops saying that the runtime has no zone data, and
  points to `Date` and `Intl` for everything but `resolve`.
- `Temporal` is a later ticket, with removing `pidroid:time` (a deprecated alias first): take it from quickjs-ng if upstream adds it, else
  size a polyfill (it needs this `Intl`).

## 5. Tests

- Node tests of the polyfill against Node's own `Intl` on both sides of daylight-saving changes, with
  luxon, date-fns-tz and dayjs (dev dependencies) converting into a named zone, and one runtime test with `TZ` set.
- Emulator: the table in section 1 again, plus a zone change in Android's settings while the app runs.

## New surface

- Three engine natives, `systemZone`, `zoneInfo` and `zoneNames`, taken by the `Intl` polyfill and removed.
- `jiff` as a dependency of `pidroid-runtime` (already in the workspace).
- `INTERFACE_VERSION` 13.

No stored format, permission, manifest key, host function or `pidroid:*` export changes.
