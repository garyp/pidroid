// Minimal en-US-only Intl for QuickJS-ng, which ships no `Intl` object.
// Installed only for members that are missing. Not a spec implementation: it covers the
// constructor/method shapes the audit (scripts/intl-audit.mjs) looks for, in en-US.

type Opts = Record<string, any>;
const g = globalThis as any;

function locale(l: unknown): string {
  const v = Array.isArray(l) ? l[0] : l;
  if (v === undefined) return "en-US";
  return canon(String(v));
}

function canon(tag: string): string {
  const p = tag.replace(/_/g, "-").split("-");
  if (!p[0] || !/^[A-Za-z]{2,8}$/.test(p[0])) throw new RangeError(`Incorrect locale information provided: ${tag}`);
  return p
    .map((s, i) => (i === 0 ? s.toLowerCase() : s.length === 4 ? s[0].toUpperCase() + s.slice(1).toLowerCase() : s.length === 2 ? s.toUpperCase() : s.toLowerCase()))
    .join("-");
}

const group = (s: string) => s.replace(/\B(?=(\d{3})+(?!\d))/g, ",");

class NumberFormat {
  #o: Opts;
  #l: string;
  constructor(l?: unknown, o: Opts = {}) {
    this.#l = locale(l);
    this.#o = { style: "decimal", useGrouping: true, ...o };
  }
  format = (n: number | bigint): string => {
    const o = this.#o;
    let v = Number(n);
    if (Number.isNaN(v)) return "NaN";
    const neg = v < 0 || Object.is(v, -0);
    v = Math.abs(v);
    if (o.style === "percent") v *= 100;
    if (!Number.isFinite(v)) return (neg ? "-" : "") + "∞";
    const cur = o.style === "currency";
    const minF = o.minimumFractionDigits ?? (cur ? 2 : 0);
    const maxF = Math.max(minF, o.maximumFractionDigits ?? (cur ? 2 : o.style === "percent" ? 0 : 3));
    let [i, f = ""] = v.toFixed(maxF).split(".");
    while (f.length > minF && f.endsWith("0")) f = f.slice(0, -1);
    const minI = o.minimumIntegerDigits ?? 1;
    i = i.padStart(minI, "0");
    let s = (o.useGrouping === false ? i : group(i)) + (f ? "." + f : "");
    if (o.style === "percent") s += "%";
    if (cur) s = (o.currency === "USD" || !o.currency ? "$" : String(o.currency).toUpperCase() + " ") + s;
    return (neg && Number(s.replace(/[^0-9.]/g, "")) !== 0 ? "-" : "") + s;
  };
  formatToParts(n: number) {
    return [{ type: "literal", value: this.format(n) }];
  }
  resolvedOptions() {
    return { locale: this.#l, numberingSystem: "latn", ...this.#o };
  }
  static supportedLocalesOf(l: unknown) {
    return [l].flat().filter(Boolean).map(String).filter((x) => /^en\b/i.test(x)).map(canon);
  }
}

// ---- time zones ----

// The engine's zone natives (core/runtime/src/shims/timezone.rs), held here and taken off the natives object, which
// any code can read, so that no extension comes to use them. Without them (outside the runtime) every zone is UTC.
type Zones = {
  systemZone(): string;
  /** The canonical name and the offset in seconds east of UTC; `RangeError` for an unknown name. */
  zoneInfo(name: string, ms: number): [string, number];
  zoneNames(): string[];
};
const zones: Zones = (() => {
  const n = g.__native;
  if (!n?.zoneInfo) return { systemZone: () => "UTC", zoneInfo: () => ["UTC", 0] as [string, number], zoneNames: () => ["UTC"] };
  const { systemZone, zoneInfo, zoneNames } = n;
  delete n.systemZone;
  delete n.zoneInfo;
  delete n.zoneNames;
  return { systemZone, zoneInfo, zoneNames };
})();

// ---- DateTimeFormat ----

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const DATE_FIELDS = ["weekday", "era", "year", "month", "day"];
const TIME_FIELDS = ["hour", "minute", "second", "fractionalSecondDigits"];
const DATE_STYLES: Record<string, Opts> = {
  full: { weekday: "long", year: "numeric", month: "long", day: "numeric" },
  long: { year: "numeric", month: "long", day: "numeric" },
  medium: { year: "numeric", month: "short", day: "numeric" },
  short: { year: "2-digit", month: "numeric", day: "numeric" },
};
const TIME_STYLES: Record<string, Opts> = {
  full: { hour: "numeric", minute: "2-digit", second: "2-digit", timeZoneName: "long" },
  long: { hour: "numeric", minute: "2-digit", second: "2-digit", timeZoneName: "short" },
  medium: { hour: "numeric", minute: "2-digit", second: "2-digit" },
  short: { hour: "numeric", minute: "2-digit" },
};

type Part = { type: string; value: string };

/** The length of the Gregorian calendar's 400-year cycle. */
const CYCLE_MS = 146_097 * 86_400_000;

/** en-US's flexible day periods. */
function flexiblePeriod(hour: number, minute: number, style: string): string {
  if (hour === 12 && minute === 0) return style === "narrow" ? "n" : "noon";
  if (hour < 12) return "in the morning";
  if (hour >= 12 && hour < 18) return "in the afternoon";
  if (hour >= 18 && hour < 21) return "in the evening";
  return "at night";
}

const pad = (n: number, width = 2) => String(n).padStart(width, "0");

/** A `timeZoneName`: the offset from UTC, since the runtime has no table of zone abbreviations. */
function offsetName(zone: string, seconds: number, style: string): string {
  if (zone === "UTC" && (style === "short" || style === "shortGeneric")) return "UTC";
  const sign = seconds < 0 ? "-" : "+";
  const total = Math.round(Math.abs(seconds) / 60);
  const h = Math.floor(total / 60);
  const m = total % 60;
  if (style.startsWith("long")) return total ? `GMT${sign}${pad(h)}:${pad(m)}` : "GMT";
  return total ? `GMT${sign}${h}${m ? `:${pad(m)}` : ""}` : "GMT";
}

class DateTimeFormat {
  #l: string;
  #o: Opts;
  /** The requested zone, or `undefined` for the phone's, which is read at each use. */
  #zone: string | undefined;
  /** The fields to write, after `dateStyle`, `timeStyle` and the defaults. */
  #f: Opts;
  constructor(l?: unknown, o: Opts = {}) {
    this.#l = locale(l);
    this.#o = o;
    if (o.timeZone !== undefined) this.#zone = zones.zoneInfo(String(o.timeZone), 0)[0];
    const f: Opts = { ...DATE_STYLES[o.dateStyle], ...TIME_STYLES[o.timeStyle] };
    if (o.dateStyle === undefined && o.timeStyle === undefined) {
      for (const k of [...DATE_FIELDS, ...TIME_FIELDS, "timeZoneName", "dayPeriod"]) if (o[k] !== undefined) f[k] = o[k];
      if (![...DATE_FIELDS.filter((k) => k !== "era"), ...TIME_FIELDS, "dayPeriod"].some((k) => f[k] !== undefined)) {
        Object.assign(f, { year: "numeric", month: "numeric", day: "numeric" });
      }
    }
    if (f.fractionalSecondDigits !== undefined && f.minute !== undefined) f.second ??= "2-digit";
    this.#f = f;
  }

  get #hourCycle(): string {
    const o = this.#o;
    if (o.hour12 !== undefined) return o.hour12 ? "h12" : "h23";
    return o.hourCycle ?? "h12";
  }

  #parts(d?: Date | number): Part[] {
    const date = d === undefined ? new Date() : new Date(d as any);
    const ms = date.getTime();
    if (Number.isNaN(ms)) throw new RangeError("Invalid time value");
    const [zone, offset] = zones.zoneInfo(this.#zone ?? zones.systemZone(), ms);
    // The wall time can lie past the ends of `Date`'s range. The calendar repeats every 400 years, so take those
    // fields from a cycle nearer 1970.
    const local = ms + offset * 1000;
    const shift = Math.abs(local) > 8.64e15 ? Math.sign(local) : 0;
    const wall = new Date(local - shift * CYCLE_MS);
    const f = this.#f;
    const out: Part[] = [];
    const add = (type: string, value: string) => out.push({ type, value });
    const lit = (value: string) => out.length && add("literal", value);

    const fullYear = wall.getUTCFullYear() + shift * 400;
    // Years before 1 count back from 1 BC, with or without the era.
    const eraYear = fullYear <= 0 ? 1 - fullYear : fullYear;
    const year = () => add("year", f.year === "2-digit" ? pad(((eraYear % 100) + 100) % 100) : String(eraYear));
    const day = () => add("day", f.day === "2-digit" ? pad(wall.getUTCDate()) : String(wall.getUTCDate()));
    const era = () => {
      const bc = fullYear <= 0;
      add("era", f.era === "long" ? (bc ? "Before Christ" : "Anno Domini") : f.era === "narrow" ? (bc ? "B" : "A") : bc ? "BC" : "AD");
    };
    const textual = f.month === "long" || f.month === "short" || f.month === "narrow";
    if (f.weekday !== undefined) {
      const name = DAYS[wall.getUTCDay()];
      add("weekday", f.weekday === "long" ? name : f.weekday === "narrow" ? name[0] : name.slice(0, 3));
    }
    const month = () => {
      const m = wall.getUTCMonth();
      const name = MONTHS[m];
      add("month", textual ? (f.month === "long" ? name : f.month === "narrow" ? name[0] : name.slice(0, 3)) : f.month === "2-digit" ? pad(m + 1) : String(m + 1));
    };
    if (textual) {
      lit(", ");
      month();
      if (f.day !== undefined) {
        lit(" ");
        day();
        if (f.year !== undefined) {
          lit(", ");
          year();
        }
      } else if (f.year !== undefined) {
        lit(" ");
        year();
      }
    } else {
      const numeric = [f.month !== undefined && month, f.day !== undefined && day, f.year !== undefined && year].filter(Boolean) as (() => void)[];
      numeric.forEach((write, i) => {
        lit(i ? "/" : ", ");
        write();
      });
    }
    if (f.era !== undefined) {
      lit(" ");
      era();
    }

    if (TIME_FIELDS.some((k) => f[k] !== undefined) || f.dayPeriod !== undefined) {
      const long = this.#o.dateStyle === "full" || this.#o.dateStyle === "long" || (textual && f.month === "long");
      // A weekday alone takes no comma before the time.
      const onlyWeekday = out.every((p) => p.type === "weekday");
      if (TIME_FIELDS.some((k) => f[k] !== undefined)) lit(long ? " at " : onlyWeekday ? " " : ", ");
      const cycle = this.#hourCycle;
      const half = cycle === "h11" || cycle === "h12";
      const h = wall.getUTCHours();
      if (f.hour !== undefined) {
        const shown = cycle === "h12" ? h % 12 || 12 : cycle === "h11" ? h % 12 : cycle === "h24" ? h || 24 : h;
        add("hour", f.hour === "2-digit" || !half ? pad(shown) : String(shown));
      }
      if (f.minute !== undefined) {
        if (f.hour !== undefined) add("literal", ":");
        add("minute", f.hour !== undefined || f.second !== undefined ? pad(wall.getUTCMinutes()) : String(wall.getUTCMinutes()));
      }
      if (f.second !== undefined) {
        if (f.hour !== undefined || f.minute !== undefined) add("literal", ":");
        add("second", f.minute !== undefined ? pad(wall.getUTCSeconds()) : String(wall.getUTCSeconds()));
      }
      if (f.fractionalSecondDigits !== undefined) {
        if (f.second !== undefined) add("literal", ".");
        add("fractionalSecond", pad(wall.getUTCMilliseconds(), 3).slice(0, f.fractionalSecondDigits));
      }
      if (f.dayPeriod !== undefined && (f.hour === undefined || half)) {
        lit(" ");
        add("dayPeriod", flexiblePeriod(h, wall.getUTCMinutes(), f.dayPeriod));
      } else if (f.hour !== undefined && half) {
        add("literal", " ");
        add("dayPeriod", h < 12 ? "AM" : "PM");
      }
    }
    if (f.timeZoneName !== undefined) {
      lit(f.hour !== undefined ? " " : ", ");
      add("timeZoneName", offsetName(zone, offset, f.timeZoneName));
    }
    return out;
  }

  format = (d?: Date | number): string => this.#parts(d).map((p) => p.value).join("");
  formatToParts(d?: Date | number): Part[] {
    return this.#parts(d);
  }
  resolvedOptions() {
    const hour = this.#f.hour !== undefined ? { hourCycle: this.#hourCycle, hour12: this.#hourCycle === "h11" || this.#hourCycle === "h12" } : {};
    const { dateStyle, timeStyle } = this.#o;
    const fields = dateStyle === undefined && timeStyle === undefined ? this.#f : JSON.parse(JSON.stringify({ dateStyle, timeStyle }));
    return { locale: this.#l, calendar: "gregory", numberingSystem: "latn", ...fields, ...hour, timeZone: this.#zone ?? zones.systemZone() };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class Collator {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  compare = (a: unknown, b: unknown): number => {
    let x = String(a), y = String(b);
    if (this.#o.sensitivity === "base" || this.#o.sensitivity === "accent") {
      x = x.toLowerCase();
      y = y.toLowerCase();
    }
    if (this.#o.numeric) {
      const re = /(\d+)|(\D+)/g;
      const px = x.match(re) ?? [], py = y.match(re) ?? [];
      for (let i = 0; i < Math.min(px.length, py.length); i++) {
        const dx = /^\d/.test(px[i]), dy = /^\d/.test(py[i]);
        const c = dx && dy ? Number(px[i]) - Number(py[i]) : px[i].localeCompare(py[i]);
        if (c) return c < 0 ? -1 : 1;
      }
      return Math.sign(px.length - py.length);
    }
    return x.localeCompare(y);
  };
  resolvedOptions() {
    return { locale: "en-US", usage: "sort", sensitivity: "variant", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class PluralRules {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  select(n: number): string {
    n = Number(n);
    if (this.#o.type === "ordinal") {
      const a = n % 10, b = n % 100;
      if (a === 1 && b !== 11) return "one";
      if (a === 2 && b !== 12) return "two";
      if (a === 3 && b !== 13) return "few";
      return "other";
    }
    return n === 1 ? "one" : "other";
  }
  resolvedOptions() {
    return { locale: "en-US", type: "cardinal", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class RelativeTimeFormat {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  format(v: number, unit: string): string {
    const u = String(unit).replace(/s$/, "");
    if (!["second", "minute", "hour", "day", "week", "month", "quarter", "year"].includes(u)) throw new RangeError(`Invalid unit argument for format() '${unit}'`);
    v = Number(v);
    if (this.#o.numeric === "auto") {
      const special: Record<string, Record<number, string>> = {
        day: { 0: "today", 1: "tomorrow", [-1]: "yesterday" },
        second: { 0: "now" },
        year: { 0: "this year", 1: "next year", [-1]: "last year" },
        month: { 0: "this month", 1: "next month", [-1]: "last month" },
        week: { 0: "this week", 1: "next week", [-1]: "last week" },
      };
      const s = special[u]?.[v];
      if (s) return s;
    }
    const abs = Math.abs(v);
    const body = `${new NumberFormat().format(abs)} ${u}${abs === 1 ? "" : "s"}`;
    return v < 0 || Object.is(v, -0) ? `${body} ago` : `in ${body}`;
  }
  formatToParts(v: number, unit: string) {
    return [{ type: "literal", value: this.format(v, unit) }];
  }
  resolvedOptions() {
    return { locale: "en-US", style: "long", numeric: "always", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class ListFormat {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  format(list: Iterable<string>): string {
    const a = [...list].map(String);
    const word = this.#o.type === "disjunction" ? "or" : "and";
    if (this.#o.type === "unit") return a.join(this.#o.style === "narrow" ? " " : ", ");
    if (a.length <= 1) return a.join("");
    if (a.length === 2) return `${a[0]} ${word} ${a[1]}`;
    return `${a.slice(0, -1).join(", ")}, ${word} ${a[a.length - 1]}`;
  }
  formatToParts(list: Iterable<string>) {
    return [{ type: "literal", value: this.format(list) }];
  }
  resolvedOptions() {
    return { locale: "en-US", type: "conjunction", style: "long", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class Segmenter {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  segment(input: string) {
    const str = String(input);
    const gran = this.#o.granularity ?? "grapheme";
    const re =
      gran === "word" ? /[\p{L}\p{N}_']+|\s+|[^\p{L}\p{N}_'\s]/gu
      : gran === "sentence" ? /[^.!?]+[.!?]*\s*/g
      : /\P{M}\p{M}*/gu;
    const segs: { segment: string; index: number; input: string; isWordLike?: boolean }[] = [];
    for (const m of str.matchAll(re)) {
      const s: any = { segment: m[0], index: m.index!, input: str };
      if (gran === "word") s.isWordLike = /[\p{L}\p{N}]/u.test(m[0]);
      segs.push(s);
    }
    return {
      [Symbol.iterator]: () => segs[Symbol.iterator](),
      containing: (i = 0) => segs.find((s) => i >= s.index && i < s.index + s.segment.length),
    };
  }
  resolvedOptions() {
    return { locale: "en-US", granularity: "grapheme", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

const NAMES: Record<string, Record<string, string>> = {
  region: { US: "United States", GB: "United Kingdom", CA: "Canada", DE: "Germany", FR: "France", JP: "Japan", CN: "China", IN: "India", AU: "Australia" },
  language: { en: "English", "en-US": "American English", de: "German", fr: "French", es: "Spanish", ja: "Japanese", zh: "Chinese" },
  currency: { USD: "US Dollar", EUR: "Euro", GBP: "British Pound", JPY: "Japanese Yen" },
  script: { Latn: "Latin", Cyrl: "Cyrillic", Hans: "Simplified Han" },
};

class DisplayNames {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    if (!o.type) throw new TypeError("Required option 'type' is missing");
    this.#o = o;
  }
  of(code: string): string | undefined {
    return NAMES[this.#o.type]?.[code] ?? (this.#o.fallback === "none" ? undefined : code);
  }
  resolvedOptions() {
    return { locale: "en-US", style: "long", fallback: "code", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class Locale {
  language: string;
  script?: string;
  region?: string;
  baseName: string;
  constructor(tag: string | Locale, _o?: Opts) {
    this.baseName = canon(String(tag));
    const p = this.baseName.split("-");
    this.language = p[0];
    for (const s of p.slice(1)) {
      if (s.length === 4) this.script = s;
      else if (s.length === 2 || /^\d{3}$/.test(s)) this.region = s;
    }
  }
  maximize() { return this; }
  minimize() { return this; }
  toString() { return this.baseName; }
}

const SUPPORTED: Record<string, string[]> = {
  calendar: ["gregory"],
  collation: ["default"],
  currency: ["EUR", "GBP", "JPY", "USD"],
  numberingSystem: ["latn"],
  unit: ["byte", "day", "hour", "minute", "second"],
};

/** `C`, which ECMA-402 also lets code call without `new`. */
function callable<C extends new (...args: any[]) => object>(C: C) {
  const F = function (...args: unknown[]) {
    return Reflect.construct(C, args, new.target ?? F);
  } as unknown as C & ((...args: unknown[]) => InstanceType<C>);
  F.prototype = C.prototype;
  Object.defineProperty(C.prototype, "constructor", { value: F, writable: true, configurable: true });
  Object.defineProperty(F, "name", { value: C.name, configurable: true });
  (F as any).supportedLocalesOf = (C as any).supportedLocalesOf;
  return F;
}

const parts: Record<string, unknown> = {
  Collator: callable(Collator), DateTimeFormat: callable(DateTimeFormat), DisplayNames, ListFormat, Locale, NumberFormat: callable(NumberFormat), PluralRules, RelativeTimeFormat, Segmenter,
  getCanonicalLocales: (l?: unknown) => (l === undefined ? [] : [l].flat().map((x) => canon(String(x)))),
  supportedValuesOf: (k: string) => {
    const v = k === "timeZone" ? zones.zoneNames() : SUPPORTED[k];
    if (!v) throw new RangeError(`Invalid key : ${k}`);
    return [...v];
  },
};

if (typeof g.Intl !== "object" || g.Intl === null) {
  Object.defineProperty(g, "Intl", { value: {}, writable: true, configurable: true, enumerable: false });
}
for (const [k, v] of Object.entries(parts)) {
  if (g.Intl[k] === undefined) Object.defineProperty(g.Intl, k, { value: v, writable: true, configurable: true, enumerable: false });
}

// The engine's `toLocale*String` take no options and know no zone. Given arguments, they format through
// `DateTimeFormat`; without them they stay the engine's.
for (const [name, needs] of [
  ["toLocaleString", ["date", "time"]],
  ["toLocaleDateString", ["date"]],
  ["toLocaleTimeString", ["time"]],
] as const) {
  const engine = Date.prototype[name] as (this: Date) => string;
  const method = function (this: Date, l?: unknown, o: Opts = {}) {
    if (l === undefined && arguments.length < 2) return engine.call(this);
    if (Number.isNaN(this.getTime())) return "Invalid Date";
    const has = (keys: string[]) => keys.some((k) => o[k] !== undefined);
    const options = { ...o };
    if (o.dateStyle === undefined && o.timeStyle === undefined) {
      const date = has(["weekday", "year", "month", "day"]);
      const time = has([...TIME_FIELDS, "dayPeriod"]);
      const addDate = needs.includes("date" as never) && !date && (name === "toLocaleDateString" || !time);
      const addTime = needs.includes("time" as never) && !time && (name === "toLocaleTimeString" || !date);
      if (addDate) Object.assign(options, { year: "numeric", month: "numeric", day: "numeric" });
      if (addTime) Object.assign(options, { hour: "numeric", minute: "2-digit", second: "2-digit" });
    }
    return new DateTimeFormat(l, options).format(this);
  };
  Object.defineProperty(method, "name", { value: name, configurable: true });
  Object.defineProperty(Date.prototype, name, { value: method, writable: true, configurable: true });
}

export {};
