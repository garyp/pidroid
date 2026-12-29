// The `calendar` built-in (design "The calendar extension: four read tools"; Phase 6b Task 6; B25, B45, B47; P5, P29,
// P30): `calendar_list`, `calendar_events`, `calendar_search` and `calendar_event` read the calendars the user allowed
// through `pidroid:device`'s generated `calendar` wrapper (`read /device/calendar`, core/schema/device-sources.json).
// Rust validates the arguments, authorizes each request against the user's grants (the picker of `list`, P7), runs the
// fixed Android query and checks the reply against the op's JSCalendar result schema; this file holds no permission
// code and writes no text into results.
//
// Each tool's request is its op's builder's (`permissions`, `calendar.events.request(args)`), so the approval card
// shows it before the call runs. Each returns the op's value as data (`toolResult`): the value as
// `structuredOutput` and its JSON for the model (a list one entry a line, by the op's `listPointer`, so a cut keeps
// whole entries), a typed `DeviceError` as `{error: {code, …}}`, both checked by Durable against the op's
// `toolSchema`; and `details {count, truncated}`, never event text.
//
// Results hold what other people wrote (titles, descriptions, invitations), so each tool is marked `untrustedContent`
// (B45): the approvals extension frames what the model sees, once; a nested call (a code mode script) gets the clean
// value. Fitting the model's context is Durable's `outputLimits` (64 KiB, head kept; pi-durable 1.8.0
// `dist/harness/types.d.ts` L377–L381, `harness/tool.js` `outputLimits`): the JSON text is cut for the model and the
// cut reported, while `structuredOutput` stays whole. All four only read, so they are `replay: "safe"` (pi-durable
// README "Tools"). The `namespace` (`Extension.namespace`, types L431–L442) groups them for code mode.
//
// Times are the phone's. A date-time with no offset is a wall time in the phone's zone: Rust resolves it, DST
// included, with jiff before Kotlin queries (`device::kinds::local_in_zone`), so the approval card, which shows the
// text as given, and the query agree; a date is that local day (a date `to` includes the day), and an offset
// date-time is an instant. Results keep JSCalendar's own times: a timed event's `start` is a local time in its
// `timeZone`, and `utcStart` is the same instant in UTC. A `section` names the phone's zone and today's date to the
// model: that text changes once a day at most, so the prompt cache holds.
//
// Built as an installed extension would be: it imports only the import map (pi-durable, pi-schema, `pidroid:device`,
// `pidroid:extension`, `pidroid:permissions`, `pidroid:time`).
import { defineExtension, defineTool, section } from "@earendil-works/pi-durable";
import type { Context } from "@earendil-works/chord/context";
import { arr, bool, int, obj, opt, str } from "@earendil-works/pi-schema";
import { calendar, toolResult } from "pidroid:device";
import { definePiDroidExtension } from "pidroid:extension";
import type { Declarations } from "pidroid:permissions";
import { now } from "pidroid:time";

/** The model's output cap of each tool (P30, B29). */
const MAX_OUTPUT_BYTES = 65_536;

/** What every calendar tool's description ends with (Copy): the result format, how errors come and the card's No. */
const CALENDAR_NOTES =
  "Results are JSCalendar (RFC 8984) Event objects with JMAP's id, baseEventId, calendarIds and utcStart, and " +
  "pidroid.app: vendor properties for Android fields with no standard name. Times are ISO 8601: start is local to the event's " +
  "timeZone, and utcStart is UTC. truncated: true means narrow the range or lower limit. A refusal by the device comes as {error: {code, …}}: " +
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
export const permissions: Declarations = {
  calendar_list: {
    requests: args => [calendar.list.request(args as ArgsOf<typeof calendar.list>)],
    untrustedContent: true,
  },
  calendar_events: {
    requests: args => [calendar.events.request(args as ArgsOf<typeof calendar.events>)],
    untrustedContent: true,
  },
  calendar_search: {
    requests: args => [calendar.search.request(args as ArgsOf<typeof calendar.search>)],
    untrustedContent: true,
  },
  calendar_event: {
    requests: args => [calendar.event.request(args as ArgsOf<typeof calendar.event>)],
    untrustedContent: true,
  },
};

/** The details of an events result: how many, and whether it was cut. */
const eventsDetails = ({ events, truncated }: { events: unknown[]; truncated: boolean }) => ({
  count: events.length,
  truncated,
});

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
    toolResult(() => calendar.list(args, context), {
      details: ({ calendars, truncated }) => ({ count: calendars.length, truncated }),
      listPointer: calendar.list.listPointer,
    }),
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
    toolResult(() => calendar.events(args, context), { details: eventsDetails, listPointer: calendar.events.listPointer }),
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
    toolResult(() => calendar.search(args, context), { details: eventsDetails, listPointer: calendar.search.listPointer }),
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
    toolResult(() => calendar.event(args, context), { details: () => ({ count: 1, truncated: false }) }),
});

export const Calendar = defineExtension({
  name: "calendar",
  namespace: { name: "calendar", description: "Read the phone's calendars the user allowed" },
  tools: [calendarList, calendarEvents, calendarSearch, calendarEvent],
  sections: [
    section("calendar", async () => {
      // A section that throws is reported and keeps its last text; with none, say what holds without the zone's name.
      try {
        const today = await now();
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

export default definePiDroidExtension({ ...Calendar, permissions });
