// Times for the `schedule` built-in. The phone's zone is Rust's (`time_*` host calls, jiff): JS never guesses an offset.
import { hostCall } from "../../host.ts";

export const MINUTE = 60_000;
export const HOUR = 60 * MINUTE;
export const DAY = 24 * HOUR;
/** The earliest and latest a schedule may be due, from now. */
export const MIN_DELAY_MS = MINUTE;
export const MAX_DELAY_MS = 366 * DAY;

type Resolved = { ms: number; local: string; zone: string; offset: string };

const DELAY = /^\s*(\d+(?:\.\d+)?)\s*(s|sec|secs|second|seconds|m|min|mins|minute|minutes|h|hr|hrs|hour|hours|d|day|days)\s*$/i;
const LOCAL = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/;
const WITH_OFFSET = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})(?::(\d{2})(?:\.\d+)?)?(?:Z|([+-])(\d{2}):(\d{2}))$/;

/** An ISO 8601 date-time with `Z` or an offset (seconds optional) in epoch ms; `NaN` when it is not one. Parsed by hand: engines differ on a missing seconds field. */
function parseWithOffset(value: string): number {
  const m = WITH_OFFSET.exec(value);
  if (!m) return NaN;
  const [, y, mo, d, h, mi, sec, sign, oh, om] = m;
  if (Number(h) > 23 || Number(mi) > 59 || Number(sec ?? 0) > 59) return NaN;
  if (Number(oh ?? 0) > 23 || Number(om ?? 0) > 59) return NaN;
  const utc = Date.UTC(Number(y), Number(mo) - 1, Number(d), Number(h), Number(mi), Number(sec ?? 0));
  // Date.UTC rolls an impossible date over (February 30 becomes March 2): the date must read back as given.
  const back = new Date(utc);
  if (back.getUTCFullYear() !== Number(y) || back.getUTCMonth() !== Number(mo) - 1 || back.getUTCDate() !== Number(d)) return NaN;
  const offset = sign === undefined ? 0 : (sign === "-" ? -1 : 1) * (Number(oh) * 60 + Number(om)) * MINUTE;
  return utc - offset;
}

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
 * the phone's zone (`YYYY-MM-DDTHH:MM`) or carries `Z` or an offset; `after` is a delay.
 */
export async function resolveWhen(
  args: { at?: string; after?: string },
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
    if (WITH_OFFSET.test(args.at)) {
      dueAt = parseWithOffset(args.at);
    } else if (LOCAL.test(args.at)) {
      try {
        dueAt = (await hostCall<Resolved>("time_resolve", { local: args.at })).ms;
      } catch {
        return { error: "Could not read `at`: that is not a valid date and time." };
      }
    } else {
      return {
        error: "Could not read `at`. Use a local time such as 2027-01-05T09:00, or one with Z or an offset.",
      };
    }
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
