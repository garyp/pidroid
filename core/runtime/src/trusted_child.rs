//! The child's side of the trusted process: one QuickJS runtime holding the trusted bundle,
//! answering [`TrustedCore::Ping`] frames until its input ends. Never returns: the process exits
//! with `_exit`.
//!
//! The bundle is bytecode compiled by `build.rs` and embedded here, so it ships with the engine
//! that runs it and is never read from a file.

use std::fs::File;

use crate::child::exit_now;
use crate::runtime::{HostTable, Message, RuntimeHandle, RuntimeLimits, Trust};
use crate::trusted_wire::{TrustedChild, TrustedCore, TRUSTED_VERSION};
use crate::wire::{read_frame, write_frame};

/// The module name the bundle is compiled under (`build.rs`).
const MODULE: &str = "trusted";

static BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/trusted.qbc"));

/// `(PSS, private, swapped PSS)` memory of this process in kB, from `/proc/self/smaps_rollup`.
fn memory() -> (Option<u64>, Option<u64>, Option<u64>) {
    let Ok(text) = std::fs::read_to_string("/proc/self/smaps_rollup") else {
        return (None, None, None);
    };
    let kb = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|v| v.parse::<u64>().ok())
    };
    let private = match (kb("Private_Clean:"), kb("Private_Dirty:")) {
        (Some(c), Some(d)) => Some(c + d),
        _ => None,
    };
    (kb("Pss:"), private, kb("SwapPss:"))
}

/// Serves the trusted process (module doc).
pub fn serve_trusted(mut input: File, mut output: File) -> ! {
    std::panic::set_hook(Box::new(|info| {
        eprintln!("pidroid-runtime: {info}");
        exit_now();
    }));
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
    else {
        exit_now();
    };
    rt.block_on(async move {
        let Ok(js) = RuntimeHandle::spawn(RuntimeLimits::default(), HostTable::new()) else {
            exit_now();
        };
        if js
            .load_static_bytecode(MODULE, BUNDLE, Trust::Bundled)
            .await
            .is_err()
        {
            exit_now();
        }
        let ready = TrustedChild::Ready {
            version: TRUSTED_VERSION,
            pid: std::process::id(),
        };
        if write_frame(&mut output, &ready, &[]).is_err() {
            exit_now();
        }
        loop {
            let Ok((TrustedCore::Ping { id }, mut bufs)) = read_frame(&mut input) else {
                exit_now();
            };
            let Some(Ok(payload)) = bufs.pop().map(String::from_utf8) else {
                exit_now();
            };
            let Ok(args) = serde_json::to_string(&[payload]) else {
                exit_now();
            };
            let args = Message {
                json: args,
                bufs: Vec::new(),
            };
            let Ok(reply) = js.call(MODULE, "ping", args).await else {
                exit_now();
            };
            let Ok(echo) = serde_json::from_str::<String>(&reply.json) else {
                exit_now();
            };
            let (pss_kb, private_kb, swap_pss_kb) = memory();
            let pong = TrustedChild::Pong {
                id,
                pss_kb,
                private_kb,
                swap_pss_kb,
            };
            if write_frame(&mut output, &pong, &[echo.into_bytes()]).is_err() {
                exit_now();
            }
        }
    })
}
