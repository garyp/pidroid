//! The `time_now`, `time_resolve` and `time_local` host calls, over a manual clock.

use std::sync::Arc;

use pidroid_core::broker::ManualClock;
use pidroid_core::runtime::{HostTable, Message};
use pidroid_core::zone;
use serde_json::{json, Value};

/// 2026-12-19T23:30:00Z.
const LATE_DEC_19: u64 = 1_797_723_000_000;

fn table(zone_name: &str, now_ms: u64) -> HostTable {
    let clock = ManualClock::new(now_ms);
    clock.set_zone(zone_name);
    zone::host_fns(Arc::new(clock))
}

async fn call(host: &HostTable, name: &str, args: Value) -> Result<Value, String> {
    let out = host[name](Message::json(args.to_string())).await?;
    Ok(serde_json::from_str(&out.json).unwrap())
}

#[tokio::test]
async fn resolve_uses_the_phone_zone() {
    let host = table("America/Los_Angeles", 0);
    let r = call(&host, "time_resolve", json!({"local": "2027-01-04T09:00"}))
        .await
        .unwrap();
    // 2027-01-04T17:00:00Z
    assert_eq!(r["ms"], 1_799_082_000_000_i64);
    assert_eq!(r["offset"], "-08:00");
    assert_eq!(r["zone"], "America/Los_Angeles");
    assert_eq!(r["local"], "2027-01-04T09:00");
}

#[tokio::test]
async fn resolve_gap_runs_at_next_valid_instant() {
    let host = table("America/New_York", 0);
    let r = call(&host, "time_resolve", json!({"local": "2027-03-14T02:30"}))
        .await
        .unwrap();
    assert_eq!(r["local"], "2027-03-14T03:30");
    assert_eq!(r["offset"], "-04:00");
}

#[tokio::test]
async fn resolve_repeated_time_takes_the_first() {
    let host = table("America/New_York", 0);
    let r = call(&host, "time_resolve", json!({"local": "2027-11-07T01:30"}))
        .await
        .unwrap();
    assert_eq!(r["offset"], "-04:00");
    assert_eq!(r["local"], "2027-11-07T01:30");
}

#[tokio::test]
async fn resolve_in_a_named_zone() {
    // The phone is in Berlin; the time is New York's.
    let host = table("Europe/Berlin", 0);
    let r = call(
        &host,
        "time_resolve",
        json!({"local": "2027-01-05T15:00", "zone": "America/New_York"}),
    )
    .await
    .unwrap();
    // 2027-01-05T20:00:00Z
    assert_eq!(r["ms"], 1_799_179_200_000_i64);
    assert_eq!(r["zone"], "America/New_York");
    assert_eq!(r["offset"], "-05:00");
    assert_eq!(r["local"], "2027-01-05T15:00");
}

#[tokio::test]
async fn resolve_gap_in_a_named_zone_moves_forward() {
    let host = table("Asia/Tokyo", 0);
    let r = call(
        &host,
        "time_resolve",
        json!({"local": "2027-03-14T02:30", "zone": "America/New_York"}),
    )
    .await
    .unwrap();
    assert_eq!(r["local"], "2027-03-14T03:30");
    assert_eq!(r["zone"], "America/New_York");
    assert_eq!(r["offset"], "-04:00");
}

#[tokio::test]
async fn resolve_refuses_an_unknown_zone() {
    let host = table("Europe/Berlin", 0);
    for zone in [
        json!("Mars/Olympus"),
        json!("../etc/passwd"),
        json!(""),
        json!(7),
    ] {
        let e = call(
            &host,
            "time_resolve",
            json!({"local": "2027-01-05T15:00", "zone": zone}),
        )
        .await
        .unwrap_err();
        assert!(e.starts_with("BadHandle:"), "{zone}: {e}");
    }
}

#[tokio::test]
async fn now_reports_date_weekday_and_zone() {
    let host = table("Europe/Berlin", LATE_DEC_19);
    let r = call(&host, "time_now", json!({})).await.unwrap();
    assert_eq!(r["date"], "2026-12-20");
    assert_eq!(r["weekday"], "Sunday");
    assert_eq!(r["local"], "2026-12-20T00:30");
    assert_eq!(r["zone"], "Europe/Berlin");
    assert_eq!(r["offset"], "+01:00");
    assert_eq!(r["ms"], LATE_DEC_19);
}

#[tokio::test]
async fn local_converts_an_instant() {
    let host = table("Europe/Berlin", 0);
    let r = call(&host, "time_local", json!({"ms": LATE_DEC_19}))
        .await
        .unwrap();
    assert_eq!(r["local"], "2026-12-20T00:30");
    assert_eq!(r["offset"], "+01:00");
    assert_eq!(r["ms"], LATE_DEC_19);
}

#[tokio::test]
async fn default_zone_is_utc() {
    let host = zone::host_fns(Arc::new(ManualClock::new(LATE_DEC_19)));
    let r = call(&host, "time_now", json!({})).await.unwrap();
    assert_eq!(r["zone"], "UTC");
    assert_eq!(r["offset"], "+00:00");
}

#[tokio::test]
async fn bad_local_is_refused() {
    let host = table("UTC", 0);
    for args in [
        json!({"local": "2027-01-04 09:00"}),
        json!({"local": "2027-13-01T09:00"}),
        json!({"local": "2027-1-4T9:00"}),
        json!({}),
    ] {
        let e = call(&host, "time_resolve", args.clone()).await.unwrap_err();
        assert!(e.starts_with("BadHandle:"), "{args}: {e}");
    }
    let e = call(&host, "time_local", json!({"ms": "x"}))
        .await
        .unwrap_err();
    assert!(e.starts_with("BadHandle:"), "{e}");
}

#[tokio::test]
async fn hostile_arguments_are_refused() {
    let host = table("UTC", 0);
    for json in [
        r#"{"a":1}"#,
        "[]",
        "\"x\"",
        "null",
        "not json",
        "{\"a\":\"\\ud800\"}",
    ] {
        for name in ["time_now", "time_resolve", "time_local"] {
            let e = host[name](Message::json(json.to_string()))
                .await
                .map(|m| m.json)
                .unwrap_err();
            assert!(e.starts_with("BadHandle:"), "{name} {json}: {e}");
        }
    }
    let deep = format!("{}1{}", "{\"a\":".repeat(500), "}".repeat(500));
    assert!(host["time_now"](Message::json(deep)).await.is_err());
    for name in ["time_now", "time_resolve", "time_local"] {
        let with_buf = Message {
            json: "{}".into(),
            bufs: vec![vec![1u8]],
        };
        let e = host[name](with_buf).await.map(|m| m.json).unwrap_err();
        assert!(e.starts_with("BadHandle:"), "{name}: {e}");
    }
}
