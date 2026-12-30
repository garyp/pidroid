// `pidroid:time`: the phone's clock and time zone. Only the core turns a wall time into an instant, so each function is a host call
// (core/pidroid-core/src/zone.rs), and a host error's text is the rejection's.
import { hostCall } from "../host.ts";

/** An instant and its wall time in `zone`. */
export type LocalTime = {
  /** Milliseconds since 1970-01-01T00:00Z. */
  ms: number;
  /** The wall time, `YYYY-MM-DDTHH:MM`. */
  local: string;
  /** The IANA zone name, `UTC` when the zone has none. */
  zone: string;
  /** The zone's offset from UTC at this instant, `+HH:MM` or `-HH:MM`. */
  offset: string;
};

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /** The current time in the phone's zone, with its `date` (`YYYY-MM-DD`) and English `weekday` (`Monday`). */
  now(): Promise<LocalTime & { date: string; weekday: string }>;
  /** The instant `ms` as a wall time in the phone's zone. Rejects for an `ms` that is not an integer or is out of range. */
  local(ms: number): Promise<LocalTime>;
  /**
   * The instant of the wall time `local` (`YYYY-MM-DDTHH:MM`) in the IANA zone `zone`, or the phone's. A time the
   * clocks skip is shifted forward by the length of the gap (02:30 becomes 03:30 where they jump from 02:00 to 03:00),
   * so the result's `local` differs from the one asked for; a time that happens twice resolves to the first. Rejects
   * for another format or an unknown zone.
   */
  resolve(local: string, zone?: string): Promise<LocalTime>;
} {
  return {
    ext,
    now: () => hostCall("time_now", {}),
    local: ms => hostCall("time_local", { ms }),
    resolve: (local, zone) => hostCall("time_resolve", zone === undefined ? { local } : { local, zone }),
  };
}
