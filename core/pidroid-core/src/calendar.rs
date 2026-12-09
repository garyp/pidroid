//! `device:calendar.read` (Phase 6, D1): the agent's read-only calendar tools, one capability
//! whose `args.tool` names the tool ([`CalendarTool`]). This module holds the caps (the plan's
//! Values), the strict time forms of P9 ([`parse_when`]), the argument rules every request must
//! pass (`validate_args`, called by `device::validate`) and the approval card's fields
//! (`card_fields`, P14).
//!
//! P9: JS passes the time strings through unconverted; Rust parses and checks them here, and
//! Kotlin converts them in the device's zone. For dates `to` is inclusive, for date-times it is
//! exclusive.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

use crate::broker::capability::card_unsafe;
use crate::device::{card_text, only_keys, string};

/// Longest range, in days (dates: `to − from + 1`; date-times: `to − from`).
pub const RANGE_DAYS: i64 = 366;
/// Rows an `events` or `search` answer has when the request gives no `limit`.
pub const DEFAULT_ROWS: usize = 50;
/// Largest `limit`.
pub const MAX_ROWS: usize = 200;
/// An event's title is cut to this many characters (`…` included).
pub const TITLE_CHARS: usize = 200;
/// An event's location is cut to this many characters (`…` included).
pub const LOCATION_CHARS: usize = 200;
/// An event's description is cut to this many characters (`…` included).
pub const DESCRIPTION_CHARS: usize = 2_000;
/// An event's recurrence rule is cut to this many characters (`…` included).
pub const RRULE_CHARS: usize = 200;
/// A calendar's name and account are cut to this many characters (`…` included).
pub const NAME_CHARS: usize = 100;
/// Longest search `query`, in characters.
pub const QUERY_CHARS: usize = 200;
/// Most calendar ids a request may name (P23; a grant may hold more).
pub const NAMED_CALENDARS: usize = 50;
/// Most calendars in a grant, or sent to Kotlin in one call.
pub const GRANT_CALENDARS: usize = 200;
/// Largest answer to the agent (header and JSON), in bytes (`MAX_OUTPUT_BYTES` of
/// `runtime-js/src/builtins/web-fetch/index.ts`).
pub const ANSWER_BYTES: usize = 64 * 1024;
/// Largest reply Kotlin may send, in bytes (P10).
pub const REPLY_BYTES: usize = 1 << 20;
/// Calendar reads allowed per rolling hour (D9).
pub const READS_PER_HOUR: usize = 60;

const MIXED_FORMS: &str =
    "from and to must take the same form: two dates, two date-times, or two date-times with an \
     offset";
/// Largest UTC offset accepted, in hours: `java.time.ZoneOffset`'s range, so Kotlin can convert
/// every time Rust accepts.
const MAX_OFFSET_HOURS: u8 = 18;
/// Most digits of a decimal id: every positive `Long` fits.
const ID_DIGITS: usize = 19;

/// A calendar tool, `args.tool` of a `device:calendar.read` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarTool {
    /// The device's calendars (`calendar_list`).
    List,
    /// The events of a range (`calendar_events`).
    Events,
    /// The events matching a query (`calendar_search`).
    Search,
    /// One event occurrence in detail (`calendar_event`).
    Event,
}

impl CalendarTool {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::List => "list",
            Self::Events => "events",
            Self::Search => "search",
            Self::Event => "event",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::List, Self::Events, Self::Search, Self::Event]
            .into_iter()
            .find(|t| t.as_str() == s)
    }
}

/// A time in one of P9's forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// `YYYY-MM-DD`: a day on the device's calendar.
    Date(Date),
    /// `YYYY-MM-DDTHH:MM[:SS]`: a wall-clock time in the device's zone.
    Local(PrimitiveDateTime),
    /// `YYYY-MM-DDTHH:MM[:SS]` with `Z` or `±HH:MM`: an instant.
    At(OffsetDateTime),
}

/// The number written by `s`, which is all ASCII digits (`str::parse` would also take a sign).
fn number(s: &str) -> Option<u16> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// `HH:MM` as hours and minutes, each two digits.
fn hours_minutes(s: &str) -> Option<(u8, u8)> {
    let (h, m) = s.split_once(':')?;
    if h.len() != 2 || m.len() != 2 {
        return None;
    }
    Some((number(h)?.try_into().ok()?, number(m)?.try_into().ok()?))
}

fn date_of(s: &str) -> Option<Date> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let year = number(&s[..4])?;
    let month = Month::try_from(u8::try_from(number(&s[5..7])?).ok()?).ok()?;
    let day = u8::try_from(number(&s[8..10])?).ok()?;
    Date::from_calendar_date(year.into(), month, day).ok()
}

/// `HH:MM[:SS]`.
fn time_of(s: &str) -> Option<Time> {
    let (hm, second) = match s.len() {
        5 => (s, 0),
        8 if s.as_bytes()[5] == b':' => (&s[..5], u8::try_from(number(&s[6..])?).ok()?),
        _ => return None,
    };
    let (hour, minute) = hours_minutes(hm)?;
    Time::from_hms(hour, minute, second).ok()
}

/// `Z` or `±HH:MM`, at most [`MAX_OFFSET_HOURS`].
fn offset_of(s: &str) -> Option<UtcOffset> {
    if s == "Z" {
        return Some(UtcOffset::UTC);
    }
    let (sign, hm) = match s.as_bytes().first()? {
        b'+' => (1, &s[1..]),
        b'-' => (-1, &s[1..]),
        _ => return None,
    };
    let (hours, minutes) = hours_minutes(hm)?;
    if minutes > 59 || hours > MAX_OFFSET_HOURS || (hours == MAX_OFFSET_HOURS && minutes > 0) {
        return None;
    }
    let (hours, minutes) = (hours as i8, minutes as i8);
    UtcOffset::from_hms(sign * hours, sign * minutes, 0).ok()
}

/// A time in one of P9's forms, exactly: `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM[:SS]` (device-local),
/// or that date-time with `Z` or `±HH:MM`. No fractions of a second, no lowercase `t` or `z`, no
/// spaces.
pub fn parse_when(s: &str) -> Result<When, String> {
    let bad = || {
        format!(
            "{:?} is not a date (YYYY-MM-DD) or a date-time (YYYY-MM-DDTHH:MM[:SS], optionally \
             with Z or ±HH:MM)",
            s.chars().take(64).collect::<String>()
        )
    };
    // ASCII, so every byte index below is a character boundary.
    if !s.is_ascii() || s.len() < 10 {
        return Err(bad());
    }
    let date = date_of(&s[..10]).ok_or_else(bad)?;
    let rest = &s[10..];
    if rest.is_empty() {
        return Ok(When::Date(date));
    }
    let rest = rest.strip_prefix('T').ok_or_else(bad)?;
    // The time is `HH:MM` or `HH:MM:SS`; whatever follows is the offset.
    let time_len = if rest.as_bytes().get(5) == Some(&b':') {
        8
    } else {
        5
    };
    if rest.len() < time_len {
        return Err(bad());
    }
    let (time, offset) = rest.split_at(time_len);
    let local = PrimitiveDateTime::new(date, time_of(time).ok_or_else(bad)?);
    if offset.is_empty() {
        return Ok(When::Local(local));
    }
    Ok(When::At(
        local.assume_offset(offset_of(offset).ok_or_else(bad)?),
    ))
}

/// A canonical decimal id: 1–[`ID_DIGITS`] digits, no leading zero, at most `i64::MAX`. Ids are
/// compared as strings, so each has one spelling.
pub(crate) fn decimal_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= ID_DIGITS
        && s.bytes().all(|b| b.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'))
        && s.parse::<i64>().is_ok()
}

/// `from` and `to` (P9): the same form, `to` after `from` (for dates, not before it: `to` is
/// inclusive), at most [`RANGE_DAYS`] apart. Offset date-times are measured in instants.
fn check_range(from: &str, to: &str) -> Result<(), String> {
    let from_when = parse_when(from).map_err(|e| format!("from: {e}"))?;
    let to_when = parse_when(to).map_err(|e| format!("to: {e}"))?;
    let too_long = || format!("the range is longer than {RANGE_DAYS} days");
    let span = match (from_when, to_when) {
        (When::Date(f), When::Date(t)) => {
            if t < f {
                return Err("to is before from".into());
            }
            return if (t - f).whole_days() + 1 > RANGE_DAYS {
                Err(too_long())
            } else {
                Ok(())
            };
        }
        (When::Local(f), When::Local(t)) => t - f,
        (When::At(f), When::At(t)) => t - f,
        _ => return Err(MIXED_FORMS.into()),
    };
    if span <= Duration::ZERO {
        return Err("to must be after from".into());
    }
    if span > Duration::days(RANGE_DAYS) {
        return Err(too_long());
    }
    Ok(())
}

/// An optional `limit`: a whole number from 1 to [`MAX_ROWS`].
fn check_limit(args: &Map<String, Value>) -> Result<(), String> {
    let rows = 1..=MAX_ROWS as u64;
    if args
        .get("limit")
        .is_none_or(|v| v.as_u64().is_some_and(|n| rows.contains(&n)))
    {
        Ok(())
    } else {
        Err(format!("limit must be a whole number from 1 to {MAX_ROWS}"))
    }
}

/// An optional `calendars`: 1–[`NAMED_CALENDARS`] decimal ids (G9: never empty).
fn check_calendars(args: &Map<String, Value>) -> Result<(), String> {
    let Some(v) = args.get("calendars") else {
        return Ok(());
    };
    let ids = v
        .as_array()
        .filter(|a| (1..=NAMED_CALENDARS).contains(&a.len()))
        .ok_or_else(|| format!("calendars must list 1 to {NAMED_CALENDARS} calendar ids"))?;
    if !ids.iter().all(|id| id.as_str().is_some_and(decimal_id)) {
        return Err("calendars must hold decimal calendar ids, as strings".into());
    }
    Ok(())
}

/// A search `query`: 1–[`QUERY_CHARS`] characters, not blank, nothing card-unsafe (the card
/// shows it).
fn check_query(query: &str) -> Result<(), String> {
    if query.trim().is_empty() {
        return Err("query is empty".into());
    }
    if query.chars().count() > QUERY_CHARS {
        return Err(format!("query is longer than {QUERY_CHARS} characters"));
    }
    if query.chars().any(card_unsafe) {
        return Err("query contains a control or format character".into());
    }
    Ok(())
}

/// Whether `args` fit their tool: `list` takes only `tool`; `events` requires `from` and `to`;
/// `search` requires `query`, and takes `from` and `to` together or not at all; both take
/// `calendars` and `limit`; `event` requires `eventId` and `begin` (any P9 form).
pub(crate) fn validate_args(args: &Map<String, Value>) -> Result<(), String> {
    let tool = string(args, "tool")?.ok_or("tool is required")?;
    let tool = CalendarTool::parse(tool).ok_or_else(|| {
        format!(
            "tool {:?} is not list, events, search or event",
            tool.chars().take(64).collect::<String>()
        )
    })?;
    match tool {
        CalendarTool::List => only_keys(args, &["tool"]),
        CalendarTool::Events => {
            only_keys(args, &["tool", "from", "to", "calendars", "limit"])?;
            let from = string(args, "from")?.ok_or("from is required")?;
            let to = string(args, "to")?.ok_or("to is required")?;
            check_range(from, to)?;
            check_calendars(args)?;
            check_limit(args)
        }
        CalendarTool::Search => {
            only_keys(args, &["tool", "query", "from", "to", "calendars", "limit"])?;
            check_query(string(args, "query")?.ok_or("query is required")?)?;
            match (string(args, "from")?, string(args, "to")?) {
                (Some(from), Some(to)) => check_range(from, to)?,
                (None, None) => {}
                _ => return Err("from and to go together: give both or neither".into()),
            }
            check_calendars(args)?;
            check_limit(args)
        }
        CalendarTool::Event => {
            only_keys(args, &["tool", "eventId", "begin"])?;
            let id = string(args, "eventId")?.ok_or("eventId is required")?;
            if !decimal_id(id) {
                return Err("eventId must be a decimal event id".into());
            }
            let begin = string(args, "begin")?.ok_or("begin is required")?;
            parse_when(begin).map_err(|e| format!("begin: {e}"))?;
            Ok(())
        }
    }
}

/// The calendar ids a request names (`calendars`), or `None` when it names none. `args` were
/// checked by [`validate_args`].
pub(crate) fn requested_ids(args: &Value) -> Option<Vec<String>> {
    let ids = args.get("calendars")?.as_array()?;
    Some(
        ids.iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    )
}

/// The calendars a grant covers (`Target::Calendars`, P6): id → name. Coverage is decided by
/// id only; the names are kept for Settings text (`Calendar: Work, Personal`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarSet(pub BTreeMap<String, String>);

impl CalendarSet {
    /// The calendar ids, in order.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// Whether every id of `ids` is in the set.
    pub fn contains_all(&self, ids: &[String]) -> bool {
        ids.iter().all(|id| self.0.contains_key(id))
    }

    /// Whether the set may be stored (P6): 1–[`GRANT_CALENDARS`] canonical decimal ids, each
    /// named with at most [`NAME_CHARS`] characters and nothing card-unsafe (Settings shows the
    /// names).
    pub(crate) fn check(&self) -> Result<(), String> {
        if !(1..=GRANT_CALENDARS).contains(&self.0.len()) {
            return Err(format!(
                "a calendar grant names 1 to {GRANT_CALENDARS} calendars"
            ));
        }
        for (id, name) in &self.0 {
            if !decimal_id(id) {
                return Err("calendar ids are decimal".into());
            }
            if name.chars().count() > NAME_CHARS || name.chars().any(card_unsafe) {
                return Err(format!(
                    "calendar {id}'s name is longer than {NAME_CHARS} characters or has a \
                     control or format character"
                ));
            }
        }
        Ok(())
    }
}

/// One calendar on an approval card's picker (P1): what Rust's own `list` call found, and
/// whether the card shows it checked (`selected`, the default selection a plain Allow takes,
/// P5). `free_busy`: the device sees only its free/busy times (an access level below 200), and
/// the picker says so. Stored with the card (`approvals.calendars`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarChoice {
    pub id: String,
    pub name: String,
    pub account: String,
    pub selected: bool,
    pub free_busy: bool,
}

/// The approval card's fields for a calendar read (P14, R23): `tool` (which selects the device
/// template's `Read your calendar ({tool})`), then `range` (`<from> to <to>`) when both are
/// given, then `query` ([`card_text`]).
pub(crate) fn card_fields(args: &Value) -> Vec<(&'static str, String)> {
    let text = |key: &str| args.get(key).and_then(Value::as_str).map(card_text);
    let mut f = Vec::new();
    if let Some(tool) = text("tool") {
        f.push(("tool", tool));
    }
    if let (Some(from), Some(to)) = (text("from"), text("to")) {
        f.push(("range", format!("{from} to {to}")));
    }
    if let Some(query) = text("query") {
        f.push(("query", query));
    }
    f
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn check(args: Value) -> Result<(), String> {
        validate_args(args.as_object().expect("an object"))
    }

    #[test]
    fn parse_when_forms() {
        assert!(matches!(parse_when("2026-12-08"), Ok(When::Date(_))));
        assert!(matches!(parse_when("2026-12-08T09:00"), Ok(When::Local(_))));
        assert!(matches!(
            parse_when("2026-12-08T09:00:30"),
            Ok(When::Local(_))
        ));
        assert!(matches!(
            parse_when("2026-12-08T09:00+01:00"),
            Ok(When::At(_))
        ));
        assert!(matches!(parse_when("2026-12-08T09:00Z"), Ok(When::At(_))));
        let Ok(When::At(at)) = parse_when("2026-12-08T09:00:30-07:30") else {
            panic!("an offset date-time");
        };
        assert_eq!(at.unix_timestamp(), 1_796_747_430);
        for bad in [
            "2026-02-30",
            "2026-12-08 09:00",
            "09:00",
            "1765000000",
            "2026-12-08T25:00Z",
            "",
            "2026-12-8",
            "2026-12-08T09",
            "2026-12-08T09:00:30.5Z",
            "2026-12-08t09:00",
            "2026-12-08T09:00z",
            "2026-12-08T09:00+19:00",
            "2026-12-08T09:00+0100",
            "2026-12-08Z",
            "+2026-12-08",
            "2026-12-08T09:00 ",
            "２026-12-08",
        ] {
            assert!(parse_when(bad).is_err(), "{bad:?} parsed");
        }
    }

    #[test]
    fn validate_rules() {
        let events =
            |from: &str, to: &str| check(json!({"tool": "events", "from": from, "to": to}));
        // Tools and keys.
        assert!(check(json!({"tool": "list"})).is_ok());
        assert!(check(json!({})).is_err());
        assert!(check(json!({"tool": "write"})).is_err());
        assert!(check(json!({"tool": "list", "from": "2026-12-10"})).is_err());
        assert!(
            check(json!({"tool": "events", "from": "2026-12-10", "to": "2026-12-11", "x": 1}))
                .is_err()
        );
        assert!(check(json!({"tool": "events", "from": "2026-12-10"})).is_err());
        assert!(check(json!({"tool": "events", "to": "2026-12-10"})).is_err());
        // Ranges (P9): dates inclusive, date-times exclusive, one form.
        assert!(events("2026-12-10", "2026-12-11").is_ok());
        assert!(events("2026-12-11", "2026-12-10").is_err());
        assert!(events("2026-12-10", "2026-12-10").is_ok());
        assert!(events("2026-12-10T09:00", "2026-12-10T09:00").is_err());
        assert!(events("2026-12-10T09:00Z", "2026-12-10T09:00Z").is_err());
        assert!(events("2026-12-10T09:00", "2026-12-10T10:00").is_ok());
        assert!(events("2026-12-10T10:00", "2026-12-10T09:00").is_err());
        assert!(events("2026-01-01", "2027-01-01").is_ok());
        assert!(events("2026-01-01", "2027-01-02").is_err());
        assert!(events("2026-01-01T00:00", "2027-01-02T00:00").is_ok());
        assert!(events("2026-01-01T00:00", "2027-01-02T00:00:01").is_err());
        assert!(events("2026-12-10", "2026-12-11T00:00").is_err());
        assert!(events("2026-12-10T00:00", "2026-12-11T00:00Z").is_err());
        assert!(events("2026-12-10", "tomorrow").is_err());
        assert!(check(json!({"tool": "events", "from": 1, "to": 2})).is_err());
        // Limit.
        let limit = |n: Value| {
            check(json!({"tool": "events", "from": "2026-12-10", "to": "2026-12-11", "limit": n}))
        };
        assert!(limit(json!(1)).is_ok());
        assert!(limit(json!(200)).is_ok());
        assert!(limit(json!(201)).is_err());
        assert!(limit(json!(0)).is_err());
        assert!(limit(json!(-1)).is_err());
        assert!(limit(json!(1.5)).is_err());
        assert!(limit(json!("5")).is_err());
        // Search.
        let search = |q: Value| check(json!({"tool": "search", "query": q}));
        assert!(search(json!("a".repeat(200))).is_ok());
        assert!(search(json!("é".repeat(200))).is_ok());
        assert!(search(json!("a".repeat(201))).is_err());
        assert!(search(json!("")).is_err());
        assert!(search(json!("  ")).is_err());
        assert!(search(json!("a\u{202E}b")).is_err());
        assert!(search(json!("a\nb")).is_err());
        assert!(search(json!(3)).is_err());
        assert!(check(json!({"tool": "search"})).is_err());
        assert!(check(
            json!({"tool": "search", "query": "x", "from": "2026-12-10", "to": "2026-12-11"})
        )
        .is_ok());
        assert!(check(json!({"tool": "search", "query": "x", "from": "2026-12-10"})).is_err());
        assert!(check(json!({"tool": "search", "query": "x", "to": "2026-12-10"})).is_err());
        assert!(check(
            json!({"tool": "events", "from": "2026-12-10", "to": "2026-12-11", "query": "x"})
        )
        .is_err());
        // Calendars named in a request: 1–50 decimal ids (G9: never an empty list).
        let calendars = |ids: Value| {
            check(
                json!({"tool": "events", "from": "2026-12-10", "to": "2026-12-11", "calendars": ids}),
            )
        };
        let ids = |n: usize| (1..=n).map(|i| i.to_string()).collect::<Vec<_>>();
        assert!(calendars(json!(ids(1))).is_ok());
        assert!(calendars(json!(ids(50))).is_ok());
        assert!(calendars(json!(ids(51))).is_err());
        assert!(calendars(json!([])).is_err());
        assert!(calendars(json!(["2a"])).is_err());
        assert!(calendars(json!([""])).is_err());
        assert!(calendars(json!(["-1"])).is_err());
        assert!(calendars(json!([2])).is_err());
        assert!(calendars(json!("2")).is_err());
        assert!(calendars(json!(["99999999999999999999"])).is_err());
        // One event.
        let event =
            |id: Value, begin: &str| check(json!({"tool": "event", "eventId": id, "begin": begin}));
        assert!(event(json!("123"), "2026-12-10T09:00:00+01:00").is_ok());
        assert!(event(json!("123"), "2026-12-10").is_ok());
        assert!(event(json!("123"), "2026-12-10T09:00").is_ok());
        assert!(event(json!("9223372036854775807"), "2026-12-10").is_ok());
        assert!(event(json!("9223372036854775808"), "2026-12-10").is_err());
        assert!(event(json!("12345678901234567890"), "2026-12-10").is_err());
        assert!(event(json!("2a"), "2026-12-10").is_err());
        assert!(event(json!(123), "2026-12-10").is_err());
        assert!(event(json!("123"), "soon").is_err());
        assert!(check(json!({"tool": "event", "eventId": "123"})).is_err());
        assert!(check(json!({"tool": "event", "begin": "2026-12-10"})).is_err());
        assert!(check(
            json!({"tool": "event", "eventId": "1", "begin": "2026-12-10", "calendars": ["1"]})
        )
        .is_err());
    }

    /// Review Focus 1 (R15): a date-time range with two offsets is measured in instants.
    #[test]
    fn range_with_two_offsets() {
        let events =
            |to: &str| check(json!({"tool": "events", "from": "2027-03-13T00:00-08:00", "to": to}));
        // 365 days and 23 hours.
        assert!(events("2028-03-13T00:00-07:00").is_ok());
        // Exactly 366 days.
        assert!(events("2028-03-13T01:00-07:00").is_ok());
        // 366 days and 1 hour.
        assert!(events("2028-03-13T02:00-07:00").is_err());
    }

    #[test]
    fn card_fields_calendar() {
        assert_eq!(
            card_fields(&json!({"tool": "events", "from": "2026-12-10", "to": "2026-12-11"})),
            vec![
                ("tool", "events".to_owned()),
                ("range", "2026-12-10 to 2026-12-11".to_owned())
            ]
        );
        assert_eq!(
            card_fields(&json!({"tool": "search", "query": "stand\tup"})),
            vec![
                ("tool", "search".to_owned()),
                ("query", "stand up".to_owned())
            ]
        );
        assert_eq!(
            card_fields(&json!({"tool": "list"})),
            vec![("tool", "list".to_owned())]
        );
    }

    #[test]
    fn requested_ids_of_args() {
        assert_eq!(requested_ids(&json!({"tool": "list"})), None);
        assert_eq!(
            requested_ids(&json!({"tool": "events", "calendars": ["2", "7"]})),
            Some(vec!["2".to_owned(), "7".to_owned()])
        );
    }

    #[test]
    fn tool_names_round_trip() {
        for t in [
            CalendarTool::List,
            CalendarTool::Events,
            CalendarTool::Search,
            CalendarTool::Event,
        ] {
            assert_eq!(CalendarTool::parse(t.as_str()), Some(t));
        }
        assert_eq!(CalendarTool::parse("List"), None);
    }
}
