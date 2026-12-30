//! The phone's time zone and the zone rules, for `Intl` (`runtime-js/src/intl-polyfill.ts`). `Date` needs none of
//! this: QuickJS reads local time from the C library. They are engine natives, not host calls, because `Intl` is
//! synchronous (docs/superpowers/specs/2026-12-30-time-zones.md §2).

use jiff::tz::TimeZone;
use jiff::Timestamp;
use rquickjs::{Array, Ctx, Exception, Function, Object};

/// Adds `systemZone`, `zoneInfo` and `zoneNames` to the natives `n`.
pub(super) fn install<'js>(ctx: &Ctx<'js>, n: &Object<'js>) -> rquickjs::Result<()> {
    n.set("systemZone", Function::new(ctx.clone(), system_zone)?)?;
    n.set("zoneInfo", Function::new(ctx.clone(), zone_info)?)?;
    n.set("zoneNames", Function::new(ctx.clone(), zone_names)?)?;
    Ok(())
}

/// The IANA name of the device's zone, or `UTC` when there is none. On Android it is read from the system property on
/// every call, as bionic does for `Date`, so the two agree as soon as the user changes the zone.
fn system_zone() -> String {
    #[cfg(target_os = "android")]
    {
        // PROP_VALUE_MAX.
        let mut value = [0u8; 92];
        // SAFETY: the name is NUL-terminated, and the buffer holds any property value and its NUL.
        let len = unsafe {
            libc::__system_property_get(c"persist.sys.timezone".as_ptr(), value.as_mut_ptr().cast())
        };
        let len = usize::try_from(len).unwrap_or(0).min(value.len());
        if let Ok(name) = std::str::from_utf8(&value[..len]) {
            if let Some(name) = lookup(name).as_ref().and_then(TimeZone::iana_name) {
                return name.to_string();
            }
        }
        "UTC".to_string()
    }
    #[cfg(not(target_os = "android"))]
    {
        TimeZone::system().iana_name().unwrap_or("UTC").to_string()
    }
}

/// The zone called `name`, ignoring ASCII case, or the fixed offset `name` writes (`+05:30`), as ECMA-402 takes both.
fn lookup(name: &str) -> Option<TimeZone> {
    match offset_seconds(name) {
        Some(seconds) => jiff::tz::Offset::from_seconds(seconds)
            .ok()
            .map(TimeZone::fixed),
        None => jiff::tz::db().get(name).ok(),
    }
}

/// The seconds east of UTC of `+HH`, `+HHMM` or `+HH:MM` (or with `-`).
fn offset_seconds(name: &str) -> Option<i32> {
    let (sign, rest) = match name.as_bytes().first()? {
        b'+' => (1, &name[1..]),
        b'-' => (-1, &name[1..]),
        _ => return None,
    };
    let digits = match rest.len() {
        5 if rest.as_bytes()[2] == b':' => [&rest[..2], &rest[3..]].concat(),
        2 | 4 => rest.to_string(),
        _ => return None,
    };
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: i32 = digits.parse().ok()?;
    let (hours, minutes) = if digits.len() == 2 {
        (number, 0)
    } else {
        (number / 100, number % 100)
    };
    (hours < 24 && minutes < 60).then_some(sign * (hours * 3600 + minutes * 60))
}

/// The name of `tz`: its IANA name, or its offset as `+HH:MM`. A zone with neither acts as UTC.
fn name_of(tz: &TimeZone) -> String {
    if let Some(name) = tz.iana_name() {
        return name.to_string();
    }
    match tz.to_fixed_offset() {
        Ok(offset) => {
            let s = offset.seconds();
            let sign = if s < 0 { '-' } else { '+' };
            format!("{sign}{:02}:{:02}", s.abs() / 3600, s.abs() / 60 % 60)
        }
        Err(_) => "UTC".to_string(),
    }
}

/// `[canonical name, offset]` of the zone `name` at `ms` since the epoch, the offset in seconds east of UTC. An
/// unknown name is a `RangeError`. An instant outside jiff's years takes the offset at the nearest end.
fn zone_info<'js>(ctx: Ctx<'js>, name: String, ms: f64) -> rquickjs::Result<Array<'js>> {
    let Some(tz) = lookup(&name) else {
        return Err(Exception::throw_range(
            &ctx,
            &format!("Invalid time zone specified: {name}"),
        ));
    };
    let (min, max) = (
        Timestamp::MIN.as_millisecond(),
        Timestamp::MAX.as_millisecond(),
    );
    // `as` saturates, and NaN becomes 0.
    let at =
        Timestamp::from_millisecond((ms as i64).clamp(min, max)).unwrap_or(Timestamp::UNIX_EPOCH);
    let pair = Array::new(ctx.clone())?;
    pair.set(0, name_of(&tz))?;
    pair.set(1, tz.to_offset(at).seconds())?;
    Ok(pair)
}

/// Every zone name the platform's rules hold, sorted.
fn zone_names() -> Vec<String> {
    let mut names: Vec<String> = jiff::tz::db().available().map(|n| n.to_string()).collect();
    names.sort();
    names
}
