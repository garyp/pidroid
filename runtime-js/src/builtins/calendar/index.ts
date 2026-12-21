// The `calendar` built-in (design "The calendar extension: four read tools"; Phase 6b Task 6; B25, B45, B47; P5, P29,
// P30): `calendar_list`, `calendar_events`, `calendar_search` and `calendar_event` read the calendars the user allowed
// through `pidroid:device`'s generated `calendar` wrapper (`read /device/calendar`, core/schema/device-sources.json).
// Rust validates the arguments, authorizes each request against the user's grants (the picker of `list`, P7), runs the
// fixed Android query and checks the reply against the op's JSCalendar result schema; this file holds no permission
// code and writes no text into results.
//
// Each tool declares its request with the op's builder (`calendar.events.request(args)`), so the approval card shows
// it before the call runs; returns the op's value as data (`deviceToolResult`, src/device-tool.ts, P5): the value as
// `structuredOutput` and its JSON for the model (a list one entry a line, by the op's `listPointer`, so a cut keeps
// whole entries), a typed `DeviceError` as `{error: {code, …}}`, both checked by Durable against the op's
// `toolSchema`; and `details {count, truncated}`, never event text.
//
// Results hold what other people wrote (titles, descriptions, invitations), so each tool declares `untrustedContent`
// (B45): the approvals extension frames what the model sees, once; a nested call (a code mode script) gets the clean
// value. Fitting the model's context is Durable's `outputLimits` (64 KiB, head kept; pi-durable 1.8.0
// `dist/harness/types.d.ts` L377–L381, `harness/tool.js` `outputLimits`): the JSON text is cut for the model and the
// cut reported, while `structuredOutput` stays whole. All four only read, so they are `replay: "safe"` (pi-durable
// README "Tools"). The `namespace` (`Extension.namespace`, types L431–L442) groups them for code mode.
//
// Times are the phone's. A date-time with no offset is a wall time in the phone's zone: Rust resolves it, DST
// included, with jiff before Kotlin queries (`device::kinds::local_in_zone`), so the approval card, which shows the
// text as given, and the query agree; a date is that local day (a date `to` includes the day), and an offset
// date-time is an instant. The JS runtime has no zone data, so a timed event in `events` and `search` results also
// gets `pidroid.app:localStart`, its start in the phone's zone with the offset then, from the `time_local` host
// call. A `section` names the zone and today's date to the model: that text changes once a day at most, so the
// prompt cache holds.
//
// Imports: pi-durable, pi-schema, `pidroid:device`, `declareCapabilities` and `declareToolTraits`, and the internal
// `deviceToolResult` (P5, a design defect: an installed extension copies the helper; P29: it cannot frame).
import { defineExtension, defineTool, section } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { arr, bool, int, obj, opt, str } from "@earendil-works/pi-schema";
import { calendar } from "pidroid:device";
import { declareCapabilities, declareToolTraits } from "../../approvals.ts";
import { deviceToolResult } from "../../device-tool.ts";
import { hostCall } from "../../host.ts";

/** The model's output cap of each tool (P30, B29). */
const MAX_OUTPUT_BYTES = 65_536;

/** What every calendar tool's description ends with (Copy): the result format, how errors come and the card's No. */
const CALENDAR_NOTES =
  "Results are JSCalendar (RFC 8984) Event objects with JMAP's id, baseEventId, calendarIds and utcStart, and " +
  "pidroid.app: vendor properties for Android fields with no standard name. Times are ISO 8601; utcStart is UTC, and " +
  "pidroid.app:localStart is a timed event's start to the minute in the phone's time zone (pidroid.app:phoneTimeZone). " +
  "truncated: true means narrow the range or lower limit. A refusal by the device comes as {error: {code, …}}: " +
  "permission_off means ask the user to turn on Calendar in PiDroid's Settings → Device access; none_allowed means " +
  "the user allowed none of the calendars named; rate_limited means wait retryAfterMs. If the user says No on the " +
  'approval card, the call does not run and the result is the text "CapabilityDenied: Denied by the user: …" (in ' +
  "code mode, the call throws).";

/** The `from`/`to` parameter descriptions. */
const WHEN =
  "A date (2027-01-04), a date-time in the phone's time zone (2027-01-04T09:00), or a date-time with an offset " +
  "(2027-01-04T09:00:00+01:00); from and to use the same form.";
const calendarsParam = () =>
  opt(arr(str(), { maxItems: 50, description: "Calendar ids from calendar_list; omitted means every allowed calendar." }));
const limitParam = () =>
  opt(int({ minimum: 1, maximum: 200, description: "The most events to return (default 50)." }));

/** The shared registration of a calendar tool (P30). */
const READ = { replay: "safe", outputLimits: { maxBytes: MAX_OUTPUT_BYTES } } as const;

// Each call's request is the op's, with the call's arguments as given (the Harness validated them against the tool's
// parameters; Rust checks them again).
type ArgsOf<Op extends (args: never) => unknown> = Parameters<Op>[0];
declareCapabilities("calendar_list", args => [calendar.list.request(args as ArgsOf<typeof calendar.list>)]);
declareCapabilities("calendar_events", args => [calendar.events.request(args as ArgsOf<typeof calendar.events>)]);
declareCapabilities("calendar_search", args => [calendar.search.request(args as ArgsOf<typeof calendar.search>)]);
declareCapabilities("calendar_event", args => [calendar.event.request(args as ArgsOf<typeof calendar.event>)]);
for (const name of ["calendar_list", "calendar_events", "calendar_search", "calendar_event"]) {
  declareToolTraits(name, { untrustedContent: true });
}

/** The details of an events result: how many, and whether it was cut. */
const eventsDetails = ({ events, truncated }: { events: unknown[]; truncated: boolean }) => ({
  count: events.length,
  truncated,
});

/** What `time_local` answers: the instant in the phone's zone. */
type Local = { local: string; zone: string; offset: string };

/**
 * `value` with `pidroid.app:localStart` on each timed event (its `utcStart` in the phone's zone, with the offset then)
 * and `pidroid.app:phoneTimeZone`. All-day events have no time of day. If the host cannot convert any event, `value` is
 * returned as it came: no event has `pidroid.app:localStart`, so the model falls back on `utcStart` and the section.
 */
async function withLocalTimes<T extends { events: unknown[] }>(value: T): Promise<T> {
  try {
    let zone: string | undefined;
    const events = await Promise.all(
      value.events.map(async event => {
        const e = event as { utcStart?: unknown; showWithoutTime?: unknown };
        if (e.showWithoutTime === true || typeof e.utcStart !== "string") return event;
        const ms = Date.parse(e.utcStart);
        if (!Number.isFinite(ms)) return event;
        const at = await hostCall<Local>("time_local", { ms });
        zone = at.zone;
        return { ...e, "pidroid.app:localStart": `${at.local}${at.offset}` };
      }),
    );
    return zone === undefined ? value : { ...value, events, "pidroid.app:phoneTimeZone": zone };
  } catch {
    return value;
  }
}

const calendarList = defineTool({
  name: "calendar_list",
  description:
    "List the phone's calendars the user allowed (JMAP Calendar objects) and notAllowed, how many others exist. " +
    `With askUser: true the user is shown a picker to allow more. ${CALENDAR_NOTES}`,
  structuredOutputSchema: calendar.list.toolSchema,
  parameters: obj({
    askUser: opt(bool({ description: "Show the user a picker to allow more calendars (default false)." })),
  }),
  ...READ,
  execute: async (args, _api, context: Context) =>
    deviceToolResult(
      () => calendar.list(args, context),
      ({ calendars, truncated }) => ({ count: calendars.length, truncated }),
      calendar.list.listPointer,
    ),
});

const calendarEvents = defineTool({
  name: "calendar_events",
  description:
    "Events between from and to (dates or date-times; a date to includes that whole day; at most 366 days), each " +
    "occurrence of a recurring event separately (with recurrenceId and baseEventId; its series' rules are in " +
    "pidroid.app:seriesRecurrenceRules), from the allowed calendars or the calendars named (ids from calendar_list). " +
    CALENDAR_NOTES,
  structuredOutputSchema: calendar.events.toolSchema,
  parameters: obj({
    from: str({ description: `The start. ${WHEN}` }),
    to: str({ description: `The end; a date includes that whole day. ${WHEN}` }),
    calendars: calendarsParam(),
    limit: limitParam(),
  }),
  ...READ,
  execute: async (args, _api, context: Context) =>
    deviceToolResult(
      async () => withLocalTimes(await calendar.events(args, context)),
      eventsDetails,
      calendar.events.listPointer,
    ),
});

const calendarSearch = defineTool({
  name: "calendar_search",
  description:
    "Events whose text matches query, between from and to (give both or neither; neither means the next 90 days). " +
    CALENDAR_NOTES,
  structuredOutputSchema: calendar.search.toolSchema,
  parameters: obj({
    query: str({ minLength: 1, maxLength: 200, description: "The text to find in events." }),
    from: opt(str({ description: `The start. ${WHEN}` })),
    to: opt(str({ description: `The end; a date includes that whole day. ${WHEN}` })),
    calendars: calendarsParam(),
    limit: limitParam(),
  }),
  ...READ,
  execute: async (args, _api, context: Context) =>
    deviceToolResult(
      async () => withLocalTimes(await calendar.search(args, context)),
      eventsDetails,
      calendar.search.listPointer,
    ),
});

const calendarEvent = defineTool({
  name: "calendar_event",
  description:
    "One event in full, with participants, alerts and extended properties: pass the key of its calendarIds as " +
    `calendarId, its baseEventId (or id when it has none) as eventId and its utcStart as begin. ${CALENDAR_NOTES}`,
  structuredOutputSchema: calendar.event.toolSchema,
  parameters: obj({
    calendarId: str({ description: "The event's calendar: the key of its calendarIds." }),
    eventId: str({ description: "The event's baseEventId, or its id when it has none." }),
    begin: str({ description: "The occurrence's utcStart." }),
  }),
  ...READ,
  execute: async (args, _api, context: Context) =>
    deviceToolResult(() => calendar.event(args, context), () => ({ count: 1, truncated: false })),
});

export const Calendar = defineExtension({
  name: "calendar",
  namespace: { name: "calendar", description: "Read the phone's calendars the user allowed" },
  tools: [calendarList, calendarEvents, calendarSearch, calendarEvent],
  sections: [
    section("calendar", async () => {
      // A section that throws is reported and keeps its last text; with none, say what holds without the zone's name.
      try {
        const today = await hostCall<{ date: string; weekday: string; zone: string }>("time_now", {});
        return (
          `The phone's time zone is ${today.zone}. Today is ${today.weekday}, ${today.date}. Calendar times without an ` +
          "offset are in that zone."
        );
      } catch {
        return "Calendar times without an offset are in the phone's time zone.";
      }
    }),
  ],
});
