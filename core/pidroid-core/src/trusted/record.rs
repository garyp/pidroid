//! Records exchanges, for the replay test of `pidroid-trusted` and of whatever else is to give the same replies: with
//! `PIDROID_EXCHANGES=<dir>` set, each one is written to a file of its own there.

use std::sync::atomic::{AtomicU32, Ordering};

use pidroid_trusted_iface::Exchange;

pub(super) fn record(exchange: &Exchange) {
    static WRITTEN: AtomicU32 = AtomicU32::new(0);
    let Some(dir) = std::env::var_os("PIDROID_EXCHANGES") else {
        return;
    };
    // Named so that they sort in the order they happened in this process.
    let n = WRITTEN.fetch_add(1, Ordering::Relaxed);
    let path = std::path::Path::new(&dir).join(format!("{n:06}-{}.json", std::process::id()));
    let json = serde_json::to_vec(exchange).expect("exchanges serialize");
    if let Err(e) = std::fs::write(&path, json) {
        log::error!(target: "pidroid::trusted", "exchange not recorded in {path:?}: {e}");
    }
}
