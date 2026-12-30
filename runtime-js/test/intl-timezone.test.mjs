// `Intl.DateTimeFormat` in named time zones (src/intl-polyfill.ts). The runtime's zone natives exist only there, so
// these tests stand in for them with Node's own `Intl`, bundle the polyfill into a process whose `Intl` is empty, and
// compare what it gives with Node's.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { bundleNode } from "../build-plugin.mjs";

const Real = globalThis.Intl;
const realLocale = Date.prototype.toLocaleString;
const realLocaleDate = Date.prototype.toLocaleDateString;
const realLocaleTime = Date.prototype.toLocaleTimeString;
const PHONE = "Europe/Berlin";
process.env.TZ = PHONE;

/** Node writes U+202F before AM and PM; the runtime writes a space, which its `Date.parse` reads. */
const plain = (s) => s.replace(/\u202f/g, " ");

function zoneInfo(name, at) {
  // The stand-in's own arithmetic has to stay inside `Date`'s range.
  const ms = Math.max(-8.6e15, Math.min(8.6e15, at));
  const f = new Real.DateTimeFormat("en-US", { timeZone: name, hourCycle: "h23", era: "short", year: "numeric", month: "numeric", day: "numeric", hour: "numeric", minute: "numeric", second: "numeric" });
  const p = Object.fromEntries(f.formatToParts(ms).map((x) => [x.type, x.value]));
  const wall = new Date(0);
  wall.setUTCFullYear(p.era === "BC" ? 1 - p.year : +p.year, p.month - 1, +p.day);
  wall.setUTCHours(+p.hour, +p.minute, +p.second, 0);
  return [f.resolvedOptions().timeZone, Math.round((wall.getTime() - Math.floor(ms / 1000) * 1000) / 1000)];
}

const natives = { systemZone: () => PHONE, zoneInfo, zoneNames: () => Real.supportedValuesOf("timeZone") };
let Ours;

test.before(async () => {
  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "pidroid-intl-"));
  const out = path.join(tmp, "polyfill.mjs");
  await bundleNode({ contents: `import "./src/intl-polyfill.ts";`, out, agent: true });
  globalThis.__native = { ...natives, other: 1 };
  globalThis.Intl = {};
  await import(pathToFileURL(out).href);
  Ours = globalThis.Intl;
  fs.rmSync(tmp, { recursive: true, force: true });
});

// Both sides of Berlin's and New York's daylight-saving changes, a year's end, and a distant past date.
const INSTANTS = [0, Date.UTC(2027, 2, 28, 0, 59, 59), Date.UTC(2027, 2, 28, 1), Date.UTC(2027, 10, 7, 6), Date.UTC(2026, 11, 31, 23, 30, 5), Date.UTC(1969, 6, 20, 20, 17)];
const ZONES = [undefined, "UTC", "Europe/Berlin", "America/New_York", "Asia/Tokyo", "Asia/Kolkata", "Australia/Lord_Howe"];
const OPTIONS = [
  {},
  { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false },
  { year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23" },
  { hour: "numeric" },
  { hour: "2-digit", minute: "2-digit" },
  { hour: "numeric", minute: "numeric", second: "numeric" },
  { month: "long", day: "numeric", year: "numeric" },
  { month: "short", day: "numeric" },
  { weekday: "long", year: "numeric", month: "long", day: "numeric" },
  { weekday: "short", hour: "numeric", minute: "2-digit" },
  { month: "long", year: "numeric" },
  { month: "numeric", day: "numeric" },
  { year: "2-digit", month: "numeric", day: "numeric" },
  { dateStyle: "full" },
  { dateStyle: "long", timeStyle: "short" },
  { dateStyle: "medium", timeStyle: "medium" },
  { dateStyle: "short", timeStyle: "short" },
  { timeStyle: "medium" },
  { hour: "numeric", minute: "2-digit", fractionalSecondDigits: 3 },
  { weekday: "long" },
  { hour: "numeric", hourCycle: "h23" },
  { hour: "numeric", dayPeriod: "short" },
  { era: "short", year: "numeric", month: "long", day: "numeric" },
];

// Named zone abbreviations ("EST") come from tables the runtime lacks, so these compare only where Node writes offsets.
const NAMED = [{ timeStyle: "long" }, { year: "numeric", month: "numeric", day: "numeric", timeZoneName: "short" }];

const fields = (parts) => parts.filter((p) => p.type !== "literal").map((p) => `${p.type}=${p.value}`).sort();

test("format matches Node in every zone and option set", () => {
  for (const timeZone of ZONES) {
    for (const options of OPTIONS) {
      const o = { ...options, timeZone };
      const ours = new Ours.DateTimeFormat("en-US", o);
      const real = new Real.DateTimeFormat("en-US", o);
      for (const ms of INSTANTS) {
        assert.equal(ours.format(ms), plain(real.format(ms)), `${JSON.stringify(o)} at ${ms}`);
      }
    }
  }
});

test("a zone name follows the date or the time", () => {
  for (const timeZone of ["UTC", "Europe/Berlin", "Asia/Tokyo"]) {
    for (const options of NAMED) {
      const o = { ...options, timeZone };
      assert.equal(new Ours.DateTimeFormat("en-US", o).format(0), plain(new Real.DateTimeFormat("en-US", o).format(0)), JSON.stringify(o));
    }
  }
});

test("formatToParts gives the fields date libraries read", () => {
  for (const timeZone of ZONES) {
    for (const options of OPTIONS.slice(0, 3).concat({ era: "short", year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", hour12: false }, { hour: "numeric", minute: "2-digit", fractionalSecondDigits: 3 })) {
      const o = { ...options, timeZone };
      for (const ms of INSTANTS) {
        const ours = new Ours.DateTimeFormat("en-US", o).formatToParts(ms);
        assert.deepEqual(fields(ours), fields(new Real.DateTimeFormat("en-US", o).formatToParts(ms)), `${JSON.stringify(o)} at ${ms}`);
        assert.equal(ours.map((p) => p.value).join(""), new Ours.DateTimeFormat("en-US", o).format(ms));
      }
    }
  }
});

test("the zone is the phone's unless one is asked for", () => {
  assert.equal(new Ours.DateTimeFormat().resolvedOptions().timeZone, PHONE);
  assert.equal(Ours.DateTimeFormat().resolvedOptions().timeZone, PHONE);
  assert.equal(new Ours.DateTimeFormat("en-US", { timeZone: "asia/tokyo" }).resolvedOptions().timeZone, "Asia/Tokyo");
  assert.throws(() => new Ours.DateTimeFormat("en-US", { timeZone: "Mars/Olympus" }), RangeError);
  assert.ok(Ours.supportedValuesOf("timeZone").includes("Asia/Tokyo"));
});

test("the ends of Date's range and years before 1", () => {
  for (const [ms, timeZone] of [[8.64e15, "Europe/Berlin"], [-8.64e15, "America/New_York"], [Date.UTC(-1, 5, 1), "UTC"]]) {
    const o = { timeZone, year: "numeric", month: "numeric", day: "numeric" };
    assert.equal(new Ours.DateTimeFormat("en-US", o).format(ms), new Real.DateTimeFormat("en-US", o).format(ms), `${ms} ${timeZone}`);
  }
});

test("zone names are offsets", () => {
  const name = (timeZone, timeZoneName) => new Ours.DateTimeFormat("en-US", { timeZone, timeZoneName }).formatToParts(0).find((p) => p.type === "timeZoneName").value;
  assert.equal(name("Europe/Berlin", "short"), "GMT+1");
  assert.equal(name("Asia/Kolkata", "shortOffset"), "GMT+5:30");
  assert.equal(name("Europe/Berlin", "longOffset"), "GMT+01:00");
  assert.equal(name("UTC", "short"), "UTC");
  assert.equal(name("America/New_York", "long"), "GMT-05:00");
});

test("NumberFormat and Collator work with and without new", () => {
  assert.equal(Ours.NumberFormat("en-US").format(1234.5), "1,234.5");
  assert.equal(Ours.Collator().compare("a", "b"), -1);
  assert.ok(new Ours.NumberFormat() instanceof Ours.NumberFormat);
});

test("Date's toLocale methods read their options", () => {
  const d = new Date(Date.UTC(2026, 11, 30, 3, 17, 42));
  const cases = [
    [realLocale, "toLocaleString", { timeZone: "Asia/Tokyo" }],
    [realLocaleDate, "toLocaleDateString", { timeZone: "America/New_York" }],
    [realLocaleDate, "toLocaleDateString", { month: "long" }],
    [realLocaleTime, "toLocaleTimeString", { timeZone: "Asia/Kolkata" }],
    [realLocaleTime, "toLocaleTimeString", { hour: "2-digit", minute: "2-digit" }],
    [realLocale, "toLocaleString", undefined],
  ];
  globalThis.Intl = Real; // Node's own methods read `Intl`
  const want = cases.map(([real, , options]) => plain(real.call(d, "en-US", options)));
  globalThis.Intl = Ours;
  assert.deepEqual(cases.map(([, method, options]) => d[method]("en-US", options)), want);
  assert.equal(new Date(NaN).toLocaleString("en-US"), "Invalid Date");
});

test("the zone natives are taken off the natives object", () => {
  assert.deepEqual(Object.keys(globalThis.__native), ["other"]);
});

// What npm packages do to work in a named zone: each of these reads `formatToParts` or `toLocaleString`.
test("luxon, date-fns-tz and dayjs convert into a named zone", async () => {
  const { DateTime } = await import("luxon");
  const { formatInTimeZone, fromZonedTime } = await import("date-fns-tz");
  const { default: dayjs } = await import("dayjs");
  for (const plugin of ["utc", "timezone"]) dayjs.extend((await import(`dayjs/plugin/${plugin}.js`)).default);
  const ms = Date.UTC(2027, 2, 28, 1, 30); // half an hour after Berlin's clocks went forward
  for (const [zone, want] of [["Europe/Berlin", "2027-03-28 03:30 +02:00"], ["Asia/Tokyo", "2027-03-28 10:30 +09:00"], ["America/New_York", "2027-03-27 21:30 -04:00"]]) {
    assert.equal(DateTime.fromMillis(ms, { zone }).toFormat("yyyy-MM-dd HH:mm ZZ"), want, `luxon ${zone}`);
    assert.equal(formatInTimeZone(ms, zone, "yyyy-MM-dd HH:mm xxx"), want, `date-fns-tz ${zone}`);
    assert.equal(dayjs(ms).tz(zone).format("YYYY-MM-DD HH:mm Z"), want, `dayjs ${zone}`);
  }
  assert.equal(fromZonedTime("2027-03-28T10:30:00", "Asia/Tokyo").getTime(), ms);
  assert.equal(DateTime.local().zoneName, PHONE);
  assert.equal(dayjs.tz.guess(), PHONE);
});
