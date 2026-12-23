// The codemode VM's determinism layer (plan 2c Task 1), evaluated before upstream's prelude in
// deterministic mode. quickjs-wasi gets these semantics from WASI hooks (pi-codemode 1.8.0
// `dist/runtime/vm.js` L66-92, L132-141); native quickjs-ng reads the process's clock, random
// seed and timezone instead (rquickjs-sys 0.15.0 `quickjs/quickjs.c` L2954-2962, L49621-49670,
// L58224, L63560-63578), so they are rebuilt here before the prelude freezes the built-ins:
//
// - Clock: `Date.now()` and `new Date()` read `Math.round(readNow())`, `performance.now()` reads
//   `Math.round(readNow() - startedAt)` and `performance.timeOrigin` is 0, which is what quickjs
//   computes from upstream's WASI clocks (realtime: round(now) ms; monotonic: round(now -
//   startedAt) ms; both 0 while the context is created). `readNow` is the run's clock, kept by
//   Rust; it never goes backwards.
// - Randomness: `Math.random()` is quickjs-ng's own generator (xorshift64*, quickjs.c
//   L49509-49530) seeded as upstream's VM seeds it: the realtime clock reads seed + 1
//   microseconds while the context is created, and the context takes one draw for its hash seed
//   (quickjs.c L2954-2962). So the values equal upstream's (deterministic.test.ts L407-410).
// - Timezone: UTC. Every local-time method is the UTC one, `getTimezoneOffset()` is 0, the
//   `to*String` family formats as quickjs-ng's `get_date_string` does with offset 0 (quickjs.c
//   L57525-57625), and `Date.parse` is a port of quickjs-ng's parser (quickjs.c L57713-58180)
//   that reads strings without an offset as UTC.
// - The real `Date` constructor is reachable from nowhere: `globalThis.Date` and
//   `Date.prototype.constructor` are the virtual constructor, which shares the real prototype.
//
// Called once as `(startedAt, seed, readNow) => void`. Strict, so no function here exposes
// `caller` or `arguments`.
(function (startedAt, seed, readNow) {
	"use strict";
	const RealDate = Date;
	const proto = RealDate.prototype;
	const apply = Reflect.apply;
	const construct = Reflect.construct;
	const defineProperty = Object.defineProperty;
	const round = Math.round;
	const trunc = Math.trunc;
	const toNumber = Number;
	const toBigInt = BigInt;
	const isFinite = Number.isFinite;
	const TypeErrorCtor = TypeError;
	const toPrimitiveSymbol = Symbol.toPrimitive;
	const realUTC = RealDate.UTC;
	const getTime = proto.getTime;
	const setTime = proto.setTime;
	const getUTCFullYear = proto.getUTCFullYear;
	const getUTCMonth = proto.getUTCMonth;
	const getUTCDate = proto.getUTCDate;
	const getUTCDay = proto.getUTCDay;
	const getUTCHours = proto.getUTCHours;
	const getUTCMinutes = proto.getUTCMinutes;
	const getUTCSeconds = proto.getUTCSeconds;
	const getUTCMilliseconds = proto.getUTCMilliseconds;
	const setUTCMilliseconds = proto.setUTCMilliseconds;
	const setUTCSeconds = proto.setUTCSeconds;
	const setUTCMinutes = proto.setUTCMinutes;
	const setUTCHours = proto.setUTCHours;
	const setUTCDate = proto.setUTCDate;
	const setUTCMonth = proto.setUTCMonth;
	const setUTCFullYear = proto.setUTCFullYear;

	const now = () => round(readNow());

	// ---- Math.random: quickjs-ng's xorshift64*, seeded as upstream's VM seeds it ----

	const MASK = 0xffffffffffffffffn;
	let state = toBigInt(seed + 1);
	const step = () => {
		let x = state;
		x ^= x >> 12n;
		x = (x ^ (x << 25n)) & MASK;
		x ^= x >> 27n;
		state = x;
		return (x * 0x2545f4914f6cdd1dn) & MASK;
	};
	step(); // the context's hash seed
	const random = {
		random() {
			// 52 random bits as a double in [0, 1), exactly as js_math_random builds it.
			return toNumber(step() >> 12n) / 4503599627370496;
		},
	}.random;
	defineProperty(Math, "random", { value: random, writable: true, enumerable: false, configurable: true });

	// ---- performance: what JS_AddPerformance defines, on the virtual monotonic clock ----

	const performance = {};
	const perfNow = {
		now() {
			return round(readNow() - startedAt);
		},
	}.now;
	defineProperty(performance, "now", { value: perfNow, enumerable: true });
	defineProperty(performance, "timeOrigin", { value: 0, enumerable: true });
	defineProperty(globalThis, "performance", {
		value: performance,
		writable: true,
		enumerable: false,
		configurable: true,
	});

	// ---- Formatting: get_date_string with offset 0 ----

	const DAYS = "SunMonTueWedThuFriSat";
	const MONTHS = "JanFebMarAprMayJunJulAugSepOctNovDec";
	const two = (n) => (n < 10 ? "0" + n : "" + n);
	// "%0*d" with width 4 + (y < 0): four digits after the sign.
	const year4 = (y) => {
		let digits = "" + (y < 0 ? -y : y);
		while (digits.length < 4) digits = "0" + digits;
		return (y < 0 ? "-" : "") + digits;
	};
	// fmt 1: toString, fmt 3: toLocaleString; part 1: date, 2: time, 3: both.
	function format(date, fmt, part) {
		const t = apply(getTime, date, []);
		if (t !== t) return "Invalid Date";
		const y = apply(getUTCFullYear, date, []);
		const mon = apply(getUTCMonth, date, []);
		const d = apply(getUTCDate, date, []);
		const h = apply(getUTCHours, date, []);
		const m = apply(getUTCMinutes, date, []);
		const s = apply(getUTCSeconds, date, []);
		const wd = apply(getUTCDay, date, []);
		let out = "";
		if (part & 1) {
			if (fmt === 1) {
				out += DAYS.slice(wd * 3, wd * 3 + 3) + " " + MONTHS.slice(mon * 3, mon * 3 + 3) + " " + two(d) + " " + year4(y);
				if (part === 3) out += " ";
			} else {
				out += two(mon + 1) + "/" + two(d) + "/" + year4(y);
				if (part === 3) out += ", ";
			}
		}
		if (part & 2) {
			if (fmt === 1) out += two(h) + ":" + two(m) + ":" + two(s) + " GMT+0000";
			else out += two(((h + 11) % 12) + 1) + ":" + two(m) + ":" + two(s) + " " + (h < 12 ? "A" : "P") + "M";
		}
		return out;
	}

	// ---- Date.parse: a port of quickjs-ng's js_Date_parse, without local time ----

	const MONTH_NAMES = "JanFebMarAprMayJunJulAugSepOctNovDec";
	const TZ_ABBREVIATIONS = [
		["GMT", 0], ["UTC", 0], ["UT", 0], ["Z", 0],
		["EDT", -4 * 60], ["EST", -5 * 60], ["CDT", -5 * 60], ["CST", -6 * 60],
		["MDT", -6 * 60], ["MST", -7 * 60], ["PDT", -7 * 60], ["PST", -8 * 60],
		["WET", 0], ["WEST", 60], ["CET", 60], ["CEST", 120], ["EET", 120], ["EEST", 180],
	];
	const upper = (c) => (c >= 97 && c <= 122 ? c - 32 : c);
	const isDigit = (c) => c >= 48 && c <= 57;

	function parseDate(text) {
		// The C parser reads at most 127 code units as bytes; others become 'x', U+2212 '-'.
		const sp = [];
		for (let i = 0; i < text.length && i < 127; i++) {
			let c = text.charCodeAt(i);
			if (c > 255) c = c === 0x2212 ? 45 : 120;
			sp.push(c);
		}
		const at = (p) => (p < sp.length ? sp[p] : 0);
		const cursor = { p: 0 };

		const skipChar = (c) => {
			if (at(cursor.p) === c) {
				cursor.p++;
				return true;
			}
			return false;
		};
		const skipSpaces = () => {
			while (at(cursor.p) === 32) cursor.p++;
			return at(cursor.p);
		};
		const skipSeparators = () => {
			let c;
			while ((c = at(cursor.p)) === 45 || c === 47 || c === 46 || c === 44) cursor.p++;
			return c;
		};
		const skipUntil = (stop) => {
			let c;
			while ((c = at(cursor.p)) !== 0 && !stop.includes(c)) cursor.p++;
			return c;
		};
		// Returns the value, or undefined on failure (the cursor is then unchanged).
		const getDigits = (minDigits, maxDigits) => {
			let v = 0;
			let p = cursor.p;
			const start = p;
			let c;
			while (isDigit((c = at(p)))) {
				if (v >= 100000000) return undefined;
				v = v * 10 + c - 48;
				p++;
				if (p - start === maxDigits) break;
			}
			if (p - start < minDigits) return undefined;
			cursor.p = p;
			return v;
		};
		const getMilliseconds = (fields) => {
			let mul = 100;
			let ms = 0;
			let p = cursor.p;
			let c = at(p);
			if (c === 46 || c === 44) {
				p++;
				const start = p;
				while (isDigit((c = at(p)))) {
					ms += (c - 48) * mul;
					mul = trunc(mul / 10);
					p++;
					if (p - start === 9) break;
				}
				if (p > start) {
					fields[6] = ms;
					cursor.p = p;
				}
			}
		};
		// Returns the offset in minutes, or undefined (the cursor is then unchanged).
		const getTzOffset = (strict) => {
			const saved = cursor.p;
			const sgn = at(cursor.p++);
			let tz = 0;
			if (sgn === 43 || sgn === 45) {
				let n = cursor.p;
				let hh = getDigits(1, 0);
				if (hh === undefined) {
					cursor.p = saved;
					return undefined;
				}
				n = cursor.p - n;
				if (strict && n !== 2 && n !== 4) {
					cursor.p = saved;
					return undefined;
				}
				while (n > 4) {
					n -= 2;
					hh = trunc(hh / 100);
				}
				let mm;
				if (n > 2) {
					mm = hh % 100;
					hh = trunc(hh / 100);
				} else {
					mm = 0;
					if (skipChar(58)) {
						mm = getDigits(2, 2);
						if (mm === undefined) {
							cursor.p = saved;
							return undefined;
						}
					}
				}
				if (hh > 23 || mm > 59) {
					cursor.p = saved;
					return undefined;
				}
				tz = hh * 60 + mm;
				if (sgn !== 43) tz = -tz;
			} else if (sgn !== 90) {
				cursor.p = saved;
				return undefined;
			}
			return tz;
		};
		const match = (word) => {
			let p = cursor.p;
			for (let i = 0; i < word.length; i++) {
				if (upper(at(p)) !== upper(word.charCodeAt(i))) return false;
				p++;
			}
			cursor.p = p;
			return true;
		};
		const getMonth = () => {
			for (let n = 0; n < 12; n++) {
				for (let i = 0; ; i++) {
					if (upper(at(cursor.p + i)) !== upper(MONTH_NAMES.charCodeAt(n * 3 + i))) break;
					if (i === 2) {
						cursor.p += 3;
						return n + 1;
					}
				}
			}
			return undefined;
		};
		const getTzAbbreviation = () => {
			for (const [name, offset] of TZ_ABBREVIATIONS) if (match(name)) return offset;
			return undefined;
		};

		// js_date_parse_isostring
		const iso = (fields) => {
			cursor.p = 0;
			for (let i = 0; i < 9; i++) fields[i] = i === 2 ? 1 : 0;
			const sgn = at(cursor.p);
			let v;
			if (sgn === 45 || sgn === 43) {
				cursor.p++;
				if ((v = getDigits(6, 6)) === undefined) return false;
				if (sgn === 45) {
					if (v === 0) return false;
					v = -v;
				}
				fields[0] = v;
			} else {
				if ((v = getDigits(4, 4)) === undefined) return false;
				fields[0] = v;
			}
			if (skipChar(45)) {
				if ((v = getDigits(2, 2)) === undefined) return false;
				if (v < 1) return false;
				fields[1] = v - 1;
				if (skipChar(45)) {
					if ((v = getDigits(2, 2)) === undefined) return false;
					if (v < 1) return false;
					fields[2] = v;
				}
			}
			if (skipChar(84)) {
				let h, m;
				if ((h = getDigits(2, 2)) !== undefined) fields[3] = h;
				if (h === undefined || !skipChar(58) || (m = getDigits(2, 2)) === undefined) {
					fields[3] = 100; // reject unconditionally
					return true;
				}
				fields[4] = m;
				if (skipChar(58)) {
					if ((v = getDigits(2, 2)) === undefined) return false;
					fields[5] = v;
					getMilliseconds(fields);
				}
			}
			if (at(cursor.p)) {
				const tz = getTzOffset(true);
				if (tz === undefined) return false;
				fields[8] = tz;
			}
			return at(cursor.p) === 0;
		};

		// js_date_parse_otherstring
		const other = (fields) => {
			cursor.p = 0;
			const num = [];
			let hasYear = false;
			let hasMon = false;
			let hasTime = false;
			fields[0] = 2001;
			fields[1] = 1;
			fields[2] = 1;
			for (let i = 3; i < 9; i++) fields[i] = 0;
			let c;
			while (skipSpaces()) {
				const start = cursor.p;
				let v;
				if ((c = at(cursor.p)) === 43 || c === 45) {
					let tz;
					if (hasTime && (tz = getTzOffset(false)) !== undefined) {
						fields[8] = tz;
					} else {
						cursor.p++;
						if ((v = getDigits(1, 0)) !== undefined) {
							if (c === 45) {
								if (v === 0) return false;
								v = -v;
							}
							fields[0] = v;
							hasYear = true;
						}
					}
				} else if ((v = getDigits(1, 0)) !== undefined) {
					if (skipChar(58)) {
						fields[3] = v;
						if ((v = getDigits(1, 2)) === undefined) return false;
						fields[4] = v;
						if (skipChar(58)) {
							if ((v = getDigits(1, 2)) === undefined) return false;
							fields[5] = v;
							getMilliseconds(fields);
						} else if (at(cursor.p) !== 0 && at(cursor.p) !== 32) {
							return false;
						}
						hasTime = true;
					} else if (cursor.p - start > 2) {
						fields[0] = v;
						hasYear = true;
					} else if (v < 1 || v > 31) {
						fields[0] = v + (v < 100 ? 1900 : 0) + (v < 50 ? 100 : 0);
						hasYear = true;
					} else {
						if (num.length === 3) return false;
						num.push(v);
					}
				} else if ((v = getMonth()) !== undefined) {
					fields[1] = v;
					hasMon = true;
					skipUntil([48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 32, 45, 47, 40]);
				} else if (hasTime && match("PM")) {
					if (fields[3] !== 12) fields[3] += 12;
					continue;
				} else if (hasTime && match("AM")) {
					if (fields[3] > 12) return false;
					if (fields[3] === 12) fields[3] -= 12;
					continue;
				} else if ((v = getTzAbbreviation()) !== undefined) {
					fields[8] = v;
					continue;
				} else if (c === 40) {
					let level = 0;
					while ((c = at(cursor.p)) !== 0) {
						cursor.p++;
						level += c === 40 ? 1 : 0;
						level -= c === 41 ? 1 : 0;
						if (!level) break;
					}
					if (level > 0) return false;
				} else if (c === 41) {
					return false;
				} else {
					if (hasYear || hasMon || hasTime || num.length) return false;
					skipUntil([32, 45, 47, 40]);
				}
				skipSeparators();
			}
			if (num.length + hasYear + hasMon > 3) return false;
			switch (num.length) {
				case 0:
					if (!hasYear) return false;
					break;
				case 1:
					if (hasMon) fields[2] = num[0];
					else fields[1] = num[0];
					break;
				case 2:
					if (hasYear) {
						fields[1] = num[0];
						fields[2] = num[1];
					} else if (hasMon) {
						fields[0] = num[1] + (num[1] < 100 ? 1900 : 0) + (num[1] < 50 ? 100 : 0);
						fields[2] = num[0];
					} else {
						fields[1] = num[0];
						fields[2] = num[1];
					}
					break;
				case 3:
					fields[0] = num[2] + (num[2] < 100 ? 1900 : 0) + (num[2] < 50 ? 100 : 0);
					fields[1] = num[0];
					fields[2] = num[1];
					break;
				default:
					return false;
			}
			if (fields[1] < 1 || fields[2] < 1) return false;
			fields[1] -= 1;
			return true;
		};

		const fields = [];
		if (!iso(fields) && !other(fields)) return NaN;
		const MAX = [0, 11, 31, 24, 59, 59];
		for (let i = 1; i < 6; i++) if (fields[i] > MAX[i]) return NaN;
		if (fields[3] === 24 && (fields[4] | fields[5] | fields[6])) return NaN;
		return makeDate(fields) - fields[8] * 60000;
	}

	// set_date_fields(fields, 0): Date.UTC without its two-digit-year rule.
	function makeDate(fields) {
		let y = fields[0];
		let shift = 0;
		// Date.UTC maps years 0-99 to 1900-1999; 400 Gregorian years are exactly 146097 days.
		if (y >= 0 && y < 100) {
			y += 400;
			shift = 146097 * 86400000;
		}
		return realUTC(y, fields[1], fields[2], fields[3], fields[4], fields[5], fields[6]) - shift;
	}

	// ToPrimitive(input, default) (ECMA-262 7.1.1).
	function toPrimitive(input) {
		if ((typeof input !== "object" || input === null) && typeof input !== "function") return input;
		const exotic = input[toPrimitiveSymbol];
		if (exotic !== undefined && exotic !== null) {
			if (typeof exotic !== "function") throw new TypeErrorCtor("not a function");
			const result = apply(exotic, input, ["default"]);
			if ((typeof result === "object" && result !== null) || typeof result === "function") {
				throw new TypeErrorCtor("toPrimitive");
			}
			return result;
		}
		for (const name of ["valueOf", "toString"]) {
			const method = input[name];
			if (typeof method === "function") {
				const result = apply(method, input, []);
				if ((typeof result !== "object" || result === null) && typeof result !== "function") return result;
			}
		}
		throw new TypeErrorCtor("toPrimitive");
	}

	// ---- The virtual constructor ----

	// A named function expression: its name is "Date" and its length 7, as the real one's, while
	// `Date` above still names the real constructor.
	// eslint-disable-next-line no-unused-vars
	const VirtualDate = function Date(year, month, date, hours, minutes, seconds, ms) {
		if (new.target === undefined) return format(construct(RealDate, [now()]), 1, 3);
		const argc = arguments.length;
		let value;
		if (argc === 0) {
			value = now();
		} else if (argc === 1) {
			const arg = arguments[0];
			let time;
			try {
				time = apply(getTime, arg, []);
			} catch {
				time = undefined;
			}
			if (time !== undefined) {
				value = time;
			} else {
				const primitive = toPrimitive(arg);
				value = typeof primitive === "string" ? parseDate(primitive) : primitive;
			}
		} else {
			// In UTC, the constructor's local fields are Date.UTC's.
			value = apply(realUTC, undefined, arguments);
		}
		return construct(RealDate, [value], new.target);
	};
	defineProperty(VirtualDate, "prototype", { value: proto, writable: false, enumerable: false, configurable: false });
	const statics = {
		now() {
			return now();
		},
		parse(string) {
			return parseDate(`${string}`);
		},
	};
	defineProperty(VirtualDate, "now", { value: statics.now, writable: true, enumerable: false, configurable: true });
	defineProperty(VirtualDate, "parse", { value: statics.parse, writable: true, enumerable: false, configurable: true });
	defineProperty(VirtualDate, "UTC", { value: realUTC, writable: true, enumerable: false, configurable: true });
	defineProperty(proto, "constructor", { value: VirtualDate, writable: true, enumerable: false, configurable: true });

	// ---- Local-time methods: their UTC counterparts ----

	const methods = {
		getYear() {
			return apply(getUTCFullYear, this, []) - 1900;
		},
		getFullYear() {
			return apply(getUTCFullYear, this, []);
		},
		getMonth() {
			return apply(getUTCMonth, this, []);
		},
		getDate() {
			return apply(getUTCDate, this, []);
		},
		getHours() {
			return apply(getUTCHours, this, []);
		},
		getMinutes() {
			return apply(getUTCMinutes, this, []);
		},
		getSeconds() {
			return apply(getUTCSeconds, this, []);
		},
		getMilliseconds() {
			return apply(getUTCMilliseconds, this, []);
		},
		getDay() {
			return apply(getUTCDay, this, []);
		},
		getTimezoneOffset() {
			const t = apply(getTime, this, []);
			return t !== t ? NaN : 0;
		},
		// eslint-disable-next-line no-unused-vars
		setMilliseconds(ms) {
			return apply(setUTCMilliseconds, this, arguments);
		},
		// eslint-disable-next-line no-unused-vars
		setSeconds(sec, ms) {
			return apply(setUTCSeconds, this, arguments);
		},
		// eslint-disable-next-line no-unused-vars
		setMinutes(min, sec, ms) {
			return apply(setUTCMinutes, this, arguments);
		},
		// eslint-disable-next-line no-unused-vars
		setHours(hour, min, sec, ms) {
			return apply(setUTCHours, this, arguments);
		},
		// eslint-disable-next-line no-unused-vars
		setDate(date) {
			return apply(setUTCDate, this, arguments);
		},
		// eslint-disable-next-line no-unused-vars
		setMonth(month, date) {
			return apply(setUTCMonth, this, arguments);
		},
		// eslint-disable-next-line no-unused-vars
		setFullYear(year, month, date) {
			return apply(setUTCFullYear, this, arguments);
		},
		// js_date_setYear: the time value is checked first, then the argument.
		setYear(year) {
			apply(getTime, this, []);
			let y = +year;
			if (y !== y) return apply(setTime, this, [NaN]);
			if (isFinite(y)) {
				y = trunc(y);
				if (y >= 0 && y < 100) y += 1900;
			}
			return apply(setUTCFullYear, this, [y]);
		},
		toString() {
			return format(this, 1, 3);
		},
		toDateString() {
			return format(this, 1, 1);
		},
		toTimeString() {
			return format(this, 1, 2);
		},
		toLocaleString() {
			return format(this, 3, 3);
		},
		toLocaleDateString() {
			return format(this, 3, 1);
		},
		toLocaleTimeString() {
			return format(this, 3, 2);
		},
	};
	for (const name of Reflect.ownKeys(methods)) {
		defineProperty(proto, name, { value: methods[name], writable: true, enumerable: false, configurable: true });
	}

	defineProperty(globalThis, "Date", { value: VirtualDate, writable: true, enumerable: false, configurable: true });
})
