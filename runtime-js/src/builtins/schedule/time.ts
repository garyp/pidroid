// Times for the `schedule` built-in. The phone's zone is Rust's (`time_*` host calls, jiff): JS never guesses an offset.
import { hostCall } from "../../host.ts";

export const MINUTE = 60_000;
export const HOUR = 60 * MINUTE;
export const DAY = 24 * HOUR;
/** The earliest and latest a schedule may be due, from now. */
export const MIN_DELAY_MS = MINUTE;
export const MAX_DELAY_MS = 366 * DAY;
/** A schedule whose due work starts more than this long after its due time was delivered late. */
export const LATE_AFTER_MS = 5 * MINUTE;

type Resolved = { ms: number; local: string; zone: string; offset: string };

const DELAY = /^\s*(\d+(?:\.\d+)?)\s*(s|sec|secs|second|seconds|m|min|mins|minute|minutes|h|hr|hrs|hour|hours|d|day|days)\s*$/i;
/** What the model is told when `at` is not a local wall time. */
export const AT_NOTICE =
  "`at` is a local date and time in the phone's time zone, such as 2027-01-05T09:00, with no Z or offset. For a delay, use `after`.";
/** An IANA zone name's shape (`America/New_York`, `Etc/GMT+5`, `UTC`); Rust checks that the zone exists. */
export const ZONE = /^[A-Za-z0-9_+\-]+(\/[A-Za-z0-9_+\-]+)*$/;
export const MAX_ZONE = 64;
export const LOCAL = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/;

/** A delay such as `"20m"`, `"2h"` or `"1d"` in milliseconds; `undefined` when it is not one. */
export function parseAfter(value: string): number | undefined {
  const match = DELAY.exec(value);
  if (!match) return undefined;
  const amount = Number(match[1]);
  if (!Number.isFinite(amount) || amount <= 0) return undefined;
  const unit = match[2].toLowerCase();
  const unitMs = unit.startsWith("s") ? 1_000 : unit.startsWith("m") ? MINUTE : unit.startsWith("h") ? HOUR : DAY;
  return Math.round(amount * unitMs);
}

/**
 * The due time (epoch ms) of `args`, or the sentence that tells the model what is wrong. `at` is a local wall time in
 * the phone's zone, or in `zone` when given (`YYYY-MM-DDTHH:MM`, no `Z` or offset; a time the clocks skip is
 * refused); `after` is a delay.
 */
export async function resolveWhen(
  args: { at?: string; after?: string; zone?: string },
  now: number,
): Promise<{ dueAt: number } | { error: string }> {
  if (args.at !== undefined && args.after !== undefined) return { error: "Give either `at` or `after`, not both." };
  let dueAt: number;
  if (args.after !== undefined) {
    const delay = parseAfter(args.after);
    if (delay === undefined) {
      return { error: 'Could not read `after`. Use a number and a unit, such as "20m", "2h" or "1d".' };
    }
    dueAt = now + delay;
  } else if (args.at !== undefined) {
    if (!LOCAL.test(args.at)) return { error: AT_NOTICE };
    let resolved: Resolved;
    try {
      resolved = await hostCall<Resolved>("time_resolve", {
        local: args.at,
        ...(args.zone === undefined ? {} : { zone: args.zone }),
      });
    } catch (e) {
      if (args.zone !== undefined && /unknown time zone/i.test(String((e as Error)?.message ?? e))) {
        return { error: `Unknown time zone \`${args.zone}\`. Use an IANA name such as America/New_York.` };
      }
      return { error: "Could not read `at`: that is not a valid date and time." };
    }
    // The host moves a time in a gap forward: the schedule would run at a time other than the one asked for. The broker
    // refuses such an `at` before the card; this stays for a time that falls into a gap between the card and the run
    // (the zone data can change in between).
    if (resolved.local !== args.at) {
      return {
        error: `${args.at.replace("T", " ")} doesn't exist in ${resolved.zone}: the clocks change that day. Use ${resolved.local.replace("T", " ")} or another time.`,
      };
    }
    dueAt = resolved.ms;
    if (!Number.isFinite(dueAt)) return { error: "Could not read `at`: that is not a valid date and time." };
  } else {
    return { error: "Give a time: `at` (a local date and time) or `after` (a delay such as \"2h\")." };
  }
  if (dueAt <= now) return { error: `That time is in the past (it is ${await localText(now)} now). Give a time in the future.` };
  if (dueAt - now < MIN_DELAY_MS) {
    return { error: `A schedule must be due at least 1 minute from now (it is ${await localText(now)} now).` };
  }
  if (dueAt - now > MAX_DELAY_MS) return { error: "A schedule can be at most 366 days away." };
  return { dueAt };
}

/** `ms` in the phone's zone, as `2027-01-05 09:00 Europe/Berlin`. */
export async function localText(ms: number): Promise<string> {
  const { local, zone } = await hostCall<Resolved>("time_local", { ms });
  return `${local.replace("T", " ")} ${zone}`;
}

/** `dueAt` in the phone's zone as `09:00` when it is on the same local date as `now`, else `2027-01-04 09:00`. */
export async function dueShort(dueAt: number, now: number): Promise<string> {
  const due = (await hostCall<Resolved>("time_local", { ms: dueAt })).local;
  const today = (await hostCall<Resolved>("time_local", { ms: now })).local;
  return due.slice(0, 10) === today.slice(0, 10) ? due.slice(11) : due.replace("T", " ");
}

function plural(n: number, unit: string): string {
  return `${n} ${unit}${n === 1 ? "" : "s"}`;
}

/** The time from `from` to `to` as `1 hour`, `2 hours`, `30 minutes`, `1 day`; at least a minute. */
export function relative(from: number, to: number): string {
  const ms = Math.max(0, to - from);
  if (ms < HOUR) return plural(Math.max(1, Math.round(ms / MINUTE)), "minute");
  if (ms < DAY) return plural(Math.round(ms / HOUR), "hour");
  return plural(Math.round(ms / DAY), "day");
}
