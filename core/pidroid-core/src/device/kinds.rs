//! The argument kinds of a device declaration (Phase 6 design "The declaration": "The argument
//! kinds are a closed set implemented in Rust"; P7). Each check takes one argument's value and
//! its declared bounds, and refuses anything outside them; nothing is fixed. The time forms and
//! caps (from Phase 6 Task 2's event reads, `9392444`) and share, notify and open's rules
//! (`CORE/device.rs` `validate`) moved here, so every declaration shares one copy.
//!
//! Also the card text helpers: [`card_title`], [`card_text`], [`one_line`] and [`cut`].
//!
//! Times (P9): `YYYY-MM-DD` (a day on the device's calendar), `YYYY-MM-DDTHH:MM[:SS]` (a
//! wall-clock time in the device's zone), or that date-time with `Z` or `±HH:MM` (an instant).
//! For dates `to` is inclusive, for date-times it is exclusive.

use serde_json::Value;
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

use crate::broker::capability::{card_unsafe, Mount};

/// The approval card shows this many characters of a `text`.
pub const CARD_TEXT_CHARS: usize = 500;
/// Longest URL a link may be (`/device/open`), in bytes.
pub const MAX_URL_BYTES: usize = 8 * 1024;
/// Most digits of a decimal id: every positive `Long` fits.
const ID_DIGITS: usize = 19;
/// The largest id JavaScript reads exactly (2^53 - 1).
const MAX_SAFE_ID: u64 = 9_007_199_254_740_991;
/// Largest UTC offset accepted, in hours: `java.time.ZoneOffset`'s range, so Kotlin can convert
/// every time Rust accepts.
const MAX_OFFSET_HOURS: u8 = 18;

const MIXED_FORMS: &str =
    "from and to must take the same form: two dates, two date-times, or two date-times with an \
     offset";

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

/// The `when` kind: a time in one of P9's forms, exactly: `YYYY-MM-DD`,
/// `YYYY-MM-DDTHH:MM[:SS]` (device-local), or that date-time with `Z` or `±HH:MM`. No fractions
/// of a second, no lowercase `t` or `z`, no spaces.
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

/// A `when` value in [`When::Local`] form as an instant in `zone`: the same date-time with the
/// zone's offset then (`2027-03-14T03:30:00-04:00`). Any other form, and a zone whose offset is
/// not a whole number of minutes there, give `None` (the value stays as written). A time the
/// clocks skip runs at the next valid instant and a repeated time takes its first occurrence
/// (jiff's compatible disambiguation, like `java.time`'s `atZone`).
pub fn local_in_zone(s: &str, zone: &jiff::tz::TimeZone) -> Option<String> {
    let When::Local(l) = parse_when(s).ok()? else {
        return None;
    };
    let civil = jiff::civil::DateTime::new(
        l.year().try_into().ok()?,
        u8::from(l.month()).try_into().ok()?,
        l.day().try_into().ok()?,
        l.hour().try_into().ok()?,
        l.minute().try_into().ok()?,
        l.second().try_into().ok()?,
        0,
    )
    .ok()?;
    let at = zone.to_ambiguous_zoned_datetime(civil).compatible().ok()?;
    if at.offset().seconds() % 60 != 0 {
        return None;
    }
    // jiff writes a whole-minute offset as `±HH:MM`.
    Some(at.strftime("%Y-%m-%dT%H:%M:%S%:z").to_string())
}

/// The `id` kind: a canonical decimal id, 1–19 digits, no leading zero, at most `i64::MAX`. Ids
/// are compared as strings, so each has one spelling.
pub fn decimal_id(s: &str) -> Result<(), String> {
    let ok = !s.is_empty()
        && s.len() <= ID_DIGITS
        && s.bytes().all(|b| b.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'))
        && s.parse::<i64>().is_ok();
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{:?} is not a decimal id (at most {ID_DIGITS} digits, no leading zero)",
            s.chars().take(64).collect::<String>()
        ))
    }
}

/// The `range` rule: `from` and `to` in the same form, `to` after `from` (for dates, not
/// before it: `to` is inclusive), at most `max_days` apart. Offset date-times are measured in
/// instants.
pub fn check_range(from: &str, to: &str, max_days: i64) -> Result<(), String> {
    let from_when = parse_when(from).map_err(|e| format!("from: {e}"))?;
    let to_when = parse_when(to).map_err(|e| format!("to: {e}"))?;
    let too_long = || format!("the range is longer than {max_days} days");
    let span = match (from_when, to_when) {
        (When::Date(f), When::Date(t)) => {
            if t < f {
                return Err("to is before from".into());
            }
            return if (t - f).whole_days() + 1 > max_days {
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
    if span > Duration::days(max_days) {
        return Err(too_long());
    }
    Ok(())
}

/// The `int` kind: a whole number from `min` to `max`.
pub fn check_int(v: &Value, min: i64, max: i64) -> Result<i64, String> {
    v.as_i64()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("must be a whole number from {min} to {max}"))
}

/// The `items` kind: 1 to `max` decimal ids, as strings (never an empty list).
pub fn check_items(v: &Value, max: usize) -> Result<Vec<String>, String> {
    let ids = v
        .as_array()
        .filter(|a| (1..=max).contains(&a.len()))
        .ok_or_else(|| format!("must list 1 to {max} ids"))?;
    ids.iter()
        .map(|id| match id.as_str() {
            Some(s) if decimal_id(s).is_ok() => Ok(s.to_owned()),
            _ => Err("must hold decimal ids, as strings".to_owned()),
        })
        .collect()
}

/// What a `text` argument must be (P7): at least `min` characters once surrounding whitespace
/// is trimmed (so `min: 1` refuses a blank text), at most `max` characters and `max_bytes` UTF-8
/// bytes, and, with `card_safe`, no [card-unsafe](card_unsafe) character at all, or, with
/// `card_title`, [`card_title`]'s rules and no title posing as PiDroid (F10).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextRule {
    pub min: usize,
    pub max: Option<usize>,
    pub max_bytes: Option<usize>,
    pub card_safe: bool,
    pub card_title: bool,
}

/// The `text` kind: `s` within `rule`.
pub fn check_text(s: &str, rule: TextRule) -> Result<(), String> {
    if s.trim().chars().count() < rule.min {
        return Err(if rule.min == 1 {
            "is empty".to_owned()
        } else {
            format!("is shorter than {} characters", rule.min)
        });
    }
    if let Some(max) = rule.max {
        if s.chars().count() > max {
            return Err(format!("is longer than {max} characters"));
        }
    }
    if let Some(max) = rule.max_bytes {
        if s.len() > max {
            return Err(format!("is {} bytes; at most {max}", s.len()));
        }
    }
    if rule.card_safe && s.chars().any(card_unsafe) {
        return Err("contains a control or format character".into());
    }
    if rule.card_title {
        if card_title(s).is_none() {
            return Err("contains a control or format character".into());
        }
        // F10: an agent's title cannot pose as PiDroid's own.
        if s.trim_start()
            .get(..7)
            .is_some_and(|p| p.eq_ignore_ascii_case("pidroid"))
        {
            return Err("cannot start with \"PiDroid\"".into());
        }
    }
    Ok(())
}

/// The `uri` kind: an absolute URI of at most `max_bytes`, shown exactly as given on the card
/// (G2: every scheme asks), so nothing card-unsafe and no surrounding spaces (the parser would
/// drop them silently). An `http(s)` URI carries no user name or password (`https://bank.example@
/// evil.example/` reads as the wrong host) and is written exactly as the URL parser writes it:
/// its `/device/open` path is built from the parsed URL, and Kotlin opens the text, so the two
/// must name one target (Task 1 review ruling).
pub fn check_uri(s: &str, max_bytes: usize) -> Result<(), String> {
    if s.len() > max_bytes {
        return Err(format!("is longer than {max_bytes} bytes"));
    }
    if s.chars().any(card_unsafe) {
        return Err("contains a control or format character".into());
    }
    if s.trim() != s {
        return Err("has leading or trailing spaces".into());
    }
    let parsed = url::Url::parse(s).map_err(|e| format!("is not an absolute URI: {e}"))?;
    if matches!(parsed.scheme(), "http" | "https") {
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err("an http(s) link cannot carry a user name or password".into());
        }
        if parsed.as_str() != s {
            return Err(format!(
                "must be written in its normal form: {}",
                parsed.as_str().chars().take(200).collect::<String>()
            ));
        }
    }
    Ok(())
}

/// The `vfsFile` kind: a normalized VFS path of a file inside one of `mounts` (not the mount
/// itself), every name valid. The file itself (a regular file, its size) is checked when it is
/// used, through the VFS.
pub fn check_vfs_file(path: &str, mounts: &[Mount]) -> Result<(), String> {
    let (mount, normalized) =
        crate::vfs::path::normalize(path).map_err(|e| format!("path: {}", e.message))?;
    if normalized != path {
        return Err(format!("path {path:?} is not normalized"));
    }
    if !mounts.contains(&mount) || path == mount.as_str() {
        let names: Vec<&str> = mounts.iter().map(|m| m.as_str()).collect();
        return Err(format!(
            "path {path:?} is not a file under {}",
            names.join(", ")
        ));
    }
    if !path[1..].split('/').all(crate::vfs::path::valid_segment) {
        return Err(format!("path {path:?} has an invalid name"));
    }
    Ok(())
}

/// The `conversationId` kind (P7): a Durable conversation id, a positive decimal safe integer,
/// which the `chat:<id>` route (F9) also accepts.
pub fn check_conversation_id(s: &str) -> Result<(), String> {
    if crate::ui::conversation::valid_conversation_id(s) {
        Ok(())
    } else {
        Err("must be a decimal conversation id".into())
    }
}

/// The `tap` kind: `{taskId, key}`, the task a notification's tap signals and the nonce it
/// signals under. `taskId` is a decimal id ([`decimal_id`]); `key` is 16–64 characters of
/// `[A-Za-z0-9_-]`, so a 64-bit nonce at least and nothing that reads as a path or markup.
pub fn check_tap(v: &Value) -> Result<(), String> {
    let obj = v
        .as_object()
        .ok_or_else(|| "must be an object {taskId, key}".to_owned())?;
    if let Some(k) = obj.keys().find(|k| *k != "taskId" && *k != "key") {
        return Err(format!(
            "has unknown field {:?}",
            k.chars().take(64).collect::<String>()
        ));
    }
    let field = |name: &str| {
        obj.get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{name} must be a string"))
    };
    let task = field("taskId")?;
    decimal_id(task)?;
    // The runtime reads the id as a JavaScript number.
    if task.parse::<u64>().map_or(true, |n| n > MAX_SAFE_ID) {
        return Err("taskId is too large".into());
    }
    let key = field("key")?;
    let ok = (16..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err("key must be 16-64 characters of A-Z, a-z, 0-9, _ and -".into())
    }
}

/// A title as the card shows it: line breaks and tabs become spaces (as for the agent's own
/// text on a card); `None` if another card-unsafe character remains (F4).
pub fn card_title(s: &str) -> Option<String> {
    let s: String = s
        .chars()
        .map(|c| match c {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
            c => c,
        })
        .collect();
    (!s.chars().any(card_unsafe)).then_some(s)
}

/// A character as the card shows it: line breaks and tabs as spaces, other card-unsafe
/// characters as U+FFFD.
fn card_shown(c: char) -> char {
    match c {
        '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
        c if card_unsafe(c) => '\u{FFFD}',
        c => c,
    }
}

/// A free text as the card shows it, whole: [`card_text`] without the cut, for a text whose
/// every character the user must see to judge it (its length is limited where it is accepted).
pub fn card_text_whole(s: &str) -> String {
    s.chars().map(card_shown).collect()
}

/// A free text as the card shows it (F4): line breaks and tabs become spaces, any other
/// card-unsafe character U+FFFD; past [`CARD_TEXT_CHARS`] it is cut, with
/// `… (<n> characters)` after it.
pub fn card_text(s: &str) -> String {
    cut_for_card(card_text_whole(s), CARD_TEXT_CHARS).0
}

/// `whole` as a card's cut view of it: past `max` characters cut there, with
/// `… (<n> characters)` after it. The flag says whether it was cut.
pub(crate) fn cut_for_card(whole: String, max: usize) -> (String, bool) {
    let Some((end, _)) = whole.char_indices().nth(max) else {
        return (whole, false);
    };
    let n = whole.chars().count();
    (format!("{}… ({n} characters)", &whole[..end]), true)
}

/// `s` on one line: line breaks and tabs become spaces, every other
/// [card-unsafe](card_unsafe) character is removed.
pub fn one_line(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' | '\u{2028}' | '\u{2029}' => Some(' '),
            c if card_unsafe(c) => None,
            c => Some(c),
        })
        .collect()
}

/// `s` cut to at most `chars` characters (never inside one), `…` included when cut.
pub fn cut(s: &str, chars: usize) -> String {
    if s.chars().count() <= chars {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn local_times_resolve_in_the_zone_across_dst() {
        let ny = jiff::tz::TimeZone::get("America/New_York").unwrap();
        let at = |s| local_in_zone(s, &ny);
        // Before and after the 2027-03-14 spring-forward.
        assert_eq!(at("2027-03-14T01:30").unwrap(), "2027-03-14T01:30:00-05:00");
        assert_eq!(at("2027-03-14T03:30").unwrap(), "2027-03-14T03:30:00-04:00");
        // 02:30 does not exist: it runs at 03:30.
        assert_eq!(at("2027-03-14T02:30").unwrap(), "2027-03-14T03:30:00-04:00");
        // 01:30 happens twice on 2027-11-07: the first one.
        assert_eq!(
            at("2027-11-07T01:30:15").unwrap(),
            "2027-11-07T01:30:15-04:00"
        );
        // A date, an instant, and text that is neither stay as written.
        assert_eq!(at("2027-03-14"), None);
        assert_eq!(at("2027-03-14T03:30:00+01:00"), None);
        assert_eq!(at("soon"), None);
        let kolkata = jiff::tz::TimeZone::get("Asia/Kolkata").unwrap();
        assert_eq!(
            local_in_zone("2027-01-04T09:00", &kolkata).unwrap(),
            "2027-01-04T09:00:00+05:30"
        );
    }

    use super::*;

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
    fn card_text_cuts_and_flattens() {
        assert_eq!(card_text("a\nb\tc"), "a b c");
        assert_eq!(card_text("a\u{202E}b"), "a\u{FFFD}b");
        let long = "é".repeat(600);
        assert_eq!(
            card_text(&long),
            format!("{}… (600 characters)", "é".repeat(500))
        );
    }

    #[test]
    fn one_line_and_cut() {
        assert_eq!(one_line("Wo\u{202E}rk\nA"), "Work A");
        assert_eq!(cut("abc", 3), "abc");
        assert_eq!(cut("abcd", 3), "ab…");
        assert_eq!(cut(&"é".repeat(5), 2), "é…");
    }
}
