//! Time-zone host calls behind `pidroid:time`: extensions resolve local wall times, which `Date` and
//! `Intl` can't do for a named zone, and read the local date, in the zone the [`Clock`] reports.

use std::sync::Arc;

use crate::runtime::{json_host_fn, HostTable};
use futures::FutureExt;
use jiff::{civil::DateTime, tz::TimeZone, Timestamp, ZonedDateTime};
use serde_json::{json, Value};

use crate::broker::Clock;

/// The wall-time format the host calls take and return.
const LOCAL_FORMAT: &str = "%Y-%m-%dT%H:%M";

fn bad(reason: impl std::fmt::Display) -> String {
    format!("BadHandle: {reason}")
}

fn parse_args(json: &str, call: &str) -> Result<Value, String> {
    let v: Value =
        serde_json::from_str(json).map_err(|e| bad(format!("bad {call} arguments: {e}")))?;
    if v.is_object() {
        Ok(v)
    } else {
        Err(bad(format!("{call} takes an object")))
    }
}

/// The IANA name of `tz`. A zone without one (an unresolved system zone, a fixed offset) acts
/// as UTC, so it is reported as UTC.
pub(crate) fn zone_name(tz: &TimeZone) -> &str {
    tz.iana_name().unwrap_or("UTC")
}

/// `{ms, local, zone, offset}` for `at`.
fn instant_json(at: &ZonedDateTime, tz: &TimeZone) -> Value {
    json!({
        "ms": at.timestamp().as_millisecond(),
        "local": at.strftime(LOCAL_FORMAT).to_string(),
        "zone": zone_name(tz),
        "offset": at.strftime("%:z").to_string(),
    })
}

/// Parses exactly `YYYY-MM-DDTHH:MM`.
pub(crate) fn parse_local(s: &str) -> Result<DateTime, String> {
    let dt = DateTime::strptime(LOCAL_FORMAT, s)
        .map_err(|e| bad(format!("local must be YYYY-MM-DDTHH:MM: {e}")))?;
    // strptime accepts unpadded numbers; the format here is fixed-width.
    if dt.strftime(LOCAL_FORMAT).to_string() != s {
        return Err(bad("local must be YYYY-MM-DDTHH:MM"));
    }
    Ok(dt)
}

/// `time_now` takes `{}`: any other argument is a malformed call.
fn now(clock: &dyn Clock, json: &str) -> Result<String, String> {
    let args = parse_args(json, "time_now")?;
    if args.as_object().is_some_and(|o| !o.is_empty()) {
        return Err(bad("time_now takes {}"));
    }
    let tz = clock.zone();
    let ms = i64::try_from(clock.now_ms()).map_err(|_| bad("the clock is out of range"))?;
    let at = Timestamp::from_millisecond(ms)
        .map_err(bad)?
        .to_zoned_datetime(tz.clone());
    let mut out = instant_json(&at, &tz);
    out["date"] = at.strftime("%Y-%m-%d").to_string().into();
    out["weekday"] = at.strftime("%A").to_string().into();
    Ok(out.to_string())
}

/// A local wall time to an instant, in the zone `clock` reports or in the IANA zone `zone` when
/// given (an unknown name is an error). A time in a gap is shifted forward by the gap's length,
/// and a repeated time takes its first occurrence (jiff's compatible disambiguation).
fn resolve(clock: &dyn Clock, json: &str) -> Result<String, String> {
    let args = parse_args(json, "time_resolve")?;
    let local = args["local"]
        .as_str()
        .ok_or_else(|| bad("time_resolve takes {local: \"YYYY-MM-DDTHH:MM\", zone?: IANA name}"))?;
    let dt = parse_local(local)?;
    let tz = match args.get("zone") {
        None | Some(Value::Null) => clock.zone(),
        Some(Value::String(name)) => jiff::tz::db()
            .get(name)
            .map_err(|_| bad(format!("unknown time zone {name:?}")))?,
        Some(_) => return Err(bad("zone must be an IANA time zone name")),
    };
    let (at, _) =
        resolve_local(&tz, dt).map_err(|e| bad(format!("{local} is out of range: {e}")))?;
    Ok(instant_json(&at, &tz).to_string())
}

/// The instant of wall time `local` in `tz` by jiff's compatible disambiguation: a time in a gap
/// is shifted forward by the gap's length, a repeated time its first occurrence. The flag is true when the
/// clocks skip `local`, so the instant's own wall time differs from it.
pub(crate) fn resolve_local(
    tz: &TimeZone,
    local: DateTime,
) -> Result<(ZonedDateTime, bool), jiff::Error> {
    let at = tz.to_ambiguous_zoned_datetime(local).compatible()?;
    let moved = at.datetime() != local;
    Ok((at, moved))
}

/// The refusal text for `local` (`YYYY-MM-DDTHH:MM`) when the clocks skip it in `tz`, naming the time
/// it would run at instead; `None` when it exists, or is not a readable local time (the caller
/// reports that itself).
pub(crate) fn gap_refusal(tz: &TimeZone, local: &str) -> Option<String> {
    let dt = parse_local(local).ok()?;
    let (at, moved) = resolve_local(tz, dt).ok()?;
    moved.then(|| {
        let resolved = at.strftime(LOCAL_FORMAT).to_string();
        format!(
            "{} doesn't exist in {}: the clocks change that day. Use {} or another time.",
            local.replace('T', " "),
            zone_name(tz),
            resolved.replace('T', " ")
        )
    })
}

fn local(clock: &dyn Clock, json: &str) -> Result<String, String> {
    let args = parse_args(json, "time_local")?;
    let ms = args["ms"]
        .as_i64()
        .ok_or_else(|| bad("time_local takes {ms: integer}"))?;
    let tz = clock.zone();
    let at = Timestamp::from_millisecond(ms)
        .map_err(|e| bad(format!("ms is out of range: {e}")))?
        .to_zoned_datetime(tz.clone());
    Ok(instant_json(&at, &tz).to_string())
}

/// `time_now`, `time_resolve` and `time_local`, in the zone `clock` reports.
pub fn host_fns(clock: Arc<dyn Clock>) -> HostTable {
    let mut t = HostTable::new();
    let c = clock.clone();
    t.insert(
        "time_now".to_string(),
        json_host_fn(move |j| {
            let r = now(c.as_ref(), &j);
            async move { r }.boxed()
        }),
    );
    let c = clock.clone();
    t.insert(
        "time_resolve".to_string(),
        json_host_fn(move |j| {
            let r = resolve(c.as_ref(), &j);
            async move { r }.boxed()
        }),
    );
    t.insert(
        "time_local".to_string(),
        json_host_fn(move |j| {
            let r = local(clock.as_ref(), &j);
            async move { r }.boxed()
        }),
    );
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::ManualClock;

    #[test]
    fn local_round_trips_through_resolve() {
        let c = ManualClock::new(0);
        c.set_zone("Asia/Tokyo");
        let r: Value =
            serde_json::from_str(&resolve(&c, r#"{"local":"2027-06-01T08:05"}"#).unwrap()).unwrap();
        assert_eq!(r["offset"], "+09:00");
        let ms = r["ms"].as_i64().unwrap();
        let back: Value =
            serde_json::from_str(&local(&c, &format!(r#"{{"ms":{ms}}}"#)).unwrap()).unwrap();
        assert_eq!(back["local"], "2027-06-01T08:05");
    }

    #[test]
    fn a_skipped_time_is_refused_with_the_time_it_would_move_to() {
        let tz = jiff::tz::db().get("America/New_York").unwrap();
        assert_eq!(
            gap_refusal(&tz, "2027-03-14T02:30").unwrap(),
            "2027-03-14 02:30 doesn't exist in America/New_York: the clocks change that day. \
             Use 2027-03-14 03:30 or another time."
        );
        assert_eq!(gap_refusal(&tz, "2027-03-14T03:30"), None);
        // A repeated time exists (its first occurrence), and an unreadable one is not this check's.
        assert_eq!(gap_refusal(&tz, "2027-11-07T01:30"), None);
        assert_eq!(gap_refusal(&tz, "2027-3-14T2:30"), None);
    }

    #[test]
    fn unpadded_local_is_refused() {
        let c = ManualClock::new(0);
        assert!(resolve(&c, r#"{"local":"2027-1-4T9:00"}"#)
            .unwrap_err()
            .starts_with("BadHandle:"));
    }

    #[test]
    fn unknown_zone_is_reported_as_utc() {
        struct Unknown;
        impl Clock for Unknown {
            fn now_ms(&self) -> u64 {
                0
            }
            fn zone(&self) -> TimeZone {
                TimeZone::unknown()
            }
        }
        let r: Value = serde_json::from_str(&now(&Unknown, "{}").unwrap()).unwrap();
        assert_eq!(r["zone"], "UTC");
        assert_eq!(r["offset"], "+00:00");
    }
}
