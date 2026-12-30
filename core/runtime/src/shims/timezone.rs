//! The phone's time zone and the zone rules, for `Intl` (`runtime-js/src/intl-polyfill.ts`). `Date` needs none of
//! this: QuickJS reads local time from the C library. They are engine natives, not host calls, because `Intl` is
//! synchronous (docs/superpowers/specs/2026-12-30-time-zones.md §2).

use jiff::tz::TimeZone;
use jiff::Timestamp;
use rquickjs::{Ctx, Exception, Function, Object};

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

/// The zone called `name`, ignoring ASCII case.
fn lookup(name: &str) -> Option<TimeZone> {
    jiff::tz::db().get(name).ok()
}

/// `[canonical name, offset]` of the zone `name` at `ms` since the epoch, the offset in seconds east of UTC. An
/// unknown name is a `RangeError`. An instant outside jiff's years takes the offset at the nearest end.
fn zone_info(ctx: Ctx<'_>, name: String, ms: f64) -> rquickjs::Result<(String, i32)> {
    let Some(tz) = lookup(&name) else {
        return Err(Exception::throw_range(&ctx, &format!("Invalid time zone specified: {name}")));
    };
    let (min, max) = (Timestamp::MIN.as_millisecond(), Timestamp::MAX.as_millisecond());
    // `as` saturates, and NaN becomes 0.
    let at = Timestamp::from_millisecond((ms as i64).clamp(min, max)).unwrap_or(Timestamp::UNIX_EPOCH);
    let canonical = tz.iana_name().unwrap_or("UTC").to_string();
    Ok((canonical, tz.to_offset(at).seconds()))
}

/// Every zone name the platform's rules hold, sorted.
fn zone_names() -> Vec<String> {
    let mut names: Vec<String> = jiff::tz::db().available().map(|n| n.to_string()).collect();
    names.sort();
    names
}
