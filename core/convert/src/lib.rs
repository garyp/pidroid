//! Untrusted content conversion (plan 1d Tasks 8b and 11b): HTML to text for `web_fetch`
//! ([`html`]), image prepare for the model ([`image`]), and extensions' TypeScript to
//! JavaScript ([`transpile`]), and PiDroid's JS build with Rolldown ([`bundle`]).
//!
//! **Where it runs.** Never inside the security boundary. html5ever and html2text have no
//! limits, and image decoders parse hostile bytes, so pidroid-core runs this code only in a
//! process it can kill: a child process on desktop (pidroid-core's `pidroid-convert` binary,
//! [`child_main`]) and Android's isolated `ConvertService`, which loads this crate's own
//! `libpidroid_convert.so` (never `libpidroid_core.so`). This crate must never depend on
//! pidroid-core; both sides share only `pidroid-convert-wire`.

use std::io::{Read, Write};
use std::process::ExitCode;
use std::time::{Duration, Instant};

pub mod bundle;
pub mod html;
pub mod image;
#[cfg(unix)]
pub mod memory;
pub mod resolve;
pub mod transpile;
pub mod unpack;

pub use pidroid_convert_wire::{
    decode, encode, encode_image, set_peak, ImageLimits, Op, Text, WireError, COMPLETE, CUT,
    UNCAPPED,
};

#[cfg(all(target_os = "android", feature = "jni"))]
mod android;

/// The most input `op` reads.
pub fn max_input(op: Op) -> usize {
    match op {
        Op::Bundle {
            max_out: UNCAPPED, ..
        } => UNCAPPED,
        Op::Html { .. } => html::MAX_INPUT_BYTES as usize,
        Op::Image { .. } => image::MAX_INPUT_BYTES,
        Op::Transpile { .. } => {
            pidroid_convert_wire::MAX_TRANSPILE_PATH
                + 1
                + pidroid_convert_wire::MAX_TRANSPILE_SOURCE
        }
        Op::Bundle { .. } => bundle::MAX_INPUT_BYTES,
        Op::Unpack | Op::Resolve { .. } => UNCAPPED,
    }
}

/// Runs `op` on `input`: its wire format, or the message of an error that is not a crash.
pub fn run(op: Op, input: &[u8]) -> Result<Vec<u8>, String> {
    match op {
        Op::Html { max_out } => html::convert(input, max_out)
            .map(|t| encode(&t))
            .map_err(|e| e.to_string()),
        Op::Image {
            limits,
            timeout_ms,
            reencode,
        } => {
            let deadline = Instant::now() + Duration::from_millis(timeout_ms);
            Ok(encode_image(&image::prepare(
                input, limits, deadline, reencode,
            )))
        }
        Op::Transpile { max_out } => {
            let (path, source) = pidroid_convert_wire::split_transpile_input(input)?;
            if path.len() > pidroid_convert_wire::MAX_TRANSPILE_PATH {
                return Err(format!("a path of {} bytes", path.len()));
            }
            if source.len() > pidroid_convert_wire::MAX_TRANSPILE_SOURCE {
                return Err(format!("{path}: {} bytes of source", source.len()));
            }
            let outcome = transpile::transpile(path, source).and_then(|js| {
                if js.len() > max_out {
                    Err(format!("{path}: the JavaScript is over {max_out} bytes"))
                } else {
                    Ok(js)
                }
            });
            Ok(pidroid_convert_wire::encode_transpiled(&outcome))
        }
        Op::Bundle { max_out, .. } => bundle::bundle(input, max_out),
        Op::Unpack => Err("unpacking is streamed".into()),
        Op::Resolve { .. } => Err("resolving is streamed".into()),
    }
}

/// Sets the process up for `op` with `limit` ([`memory::limit_op`]). A failure is no fault of
/// the input and no lack of memory for it, so `out` is told what it was, in the form the op's
/// reader takes; the op is not to be run.
pub fn set_up(
    op: Op,
    limit: impl FnOnce(Op) -> Result<(), String>,
    out: &mut impl Write,
) -> Result<(), String> {
    let Err(e) = limit(op) else { return Ok(()) };
    let why = format!("the converter could not set itself up: {e}");
    let told = match op {
        Op::Bundle { .. } => out.write_all(&pidroid_convert_wire::encode_not_run(&why)),
        Op::Unpack => pidroid_convert_wire::write_record(
            out,
            &pidroid_convert_wire::UnpackRecord::Refused(why.clone()),
        )
        .and_then(|_| out.write_all(&[COMPLETE])),
        Op::Resolve { .. } => out.write_all(&pidroid_convert_wire::encode_resolved(
            &pidroid_convert_wire::Resolved::Refused(why.clone()),
        )),
        _ => Ok(()),
    };
    // The reader may be gone; the message is returned all the same.
    let _ = told.and_then(|_| out.flush());
    Err(why)
}

/// Why [`run_stream`] wrote no output.
#[derive(Debug)]
pub enum StreamError {
    /// The input could not be read or the output could not be written.
    Io(&'static str, std::io::Error),
    /// The converter refused the input ([`run`]'s error, or an input over its cap).
    Refused(String),
}

impl std::fmt::Display for StreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(what, e) => write!(f, "{what}: {e}"),
            Self::Refused(e) => f.write_str(e),
        }
    }
}

/// Runs `op` on what `input` gives up to its end, and writes the wire format to `output`. The
/// input is at most [`max_input`]: a bundle of a cut tar would be a wrong build and a transpile
/// of a cut source wrong code, so those are refused over it; the other ops convert what fits
/// (their outputs say they were cut).
pub fn run_stream(op: Op, input: impl Read, mut output: impl Write) -> Result<(), StreamError> {
    // Read and written piece by piece: a package is never held.
    if op == Op::Unpack {
        return unpack::unpack(input, &mut output).map_err(|e| StreamError::Io("unpacking", e));
    }
    // Read record by record: a registry document is parsed and dropped.
    if matches!(op, Op::Resolve { .. }) {
        return resolve::resolve(input, &mut output).map_err(|e| {
            // Running out of memory under the limit is a crash, as it is anywhere else in the process.
            if e.kind() == std::io::ErrorKind::OutOfMemory {
                eprintln!("resolving: {e}");
                std::process::abort();
            }
            StreamError::Io("resolving", e)
        });
    }
    // What a build under a limit is measured against.
    let measured = matches!(op, Op::Bundle { memory, .. } if memory > 0);
    let held = if measured { status_kb("VmRSS:") } else { None };
    let mut data = Vec::new();
    // One byte past the cap tells a cut input from one that fits.
    if let Err(e) = input
        .take((max_input(op) as u64).saturating_add(1))
        .read_to_end(&mut data)
    {
        // Running out of memory under a cap on the process is a crash, as it is anywhere else
        // in it (the allocator aborts), not an error in the input.
        if e.kind() == std::io::ErrorKind::OutOfMemory {
            eprintln!("reading input: {e}");
            std::process::abort();
        }
        return Err(StreamError::Io("reading input", e));
    }
    if data.len() > max_input(op) {
        if matches!(op, Op::Transpile { .. } | Op::Bundle { .. }) {
            return Err(StreamError::Refused(format!(
                "input over {} bytes",
                max_input(op)
            )));
        }
        data.truncate(max_input(op));
    }
    let mut out = run(op, &data).map_err(StreamError::Refused)?;
    drop(data);
    if let (Some(held), Some(peak)) = (held, status_kb("VmHWM:")) {
        set_peak(&mut out, peak.saturating_sub(held).saturating_mul(1024));
    }
    output
        .write_all(&out)
        .and_then(|_| output.flush())
        .map_err(|e| StreamError::Io("writing output", e))
}

/// A size in this process's `/proc/self/status`, in kB.
fn status_kb(field: &str) -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let value = status.lines().find_map(|l| l.strip_prefix(field))?;
    value.split_whitespace().next()?.parse().ok()
}

/// The child process's `main`: `pidroid-convert html <max_out>`, `pidroid-convert image
/// <max_width> <max_height> <max_bytes> <timeout_ms> <reencode 0|1>` or `pidroid-convert
/// transpile <max_out>`, `pidroid-convert bundle <max_out> <memory>`, `pidroid-convert unpack` or
/// `pidroid-convert resolve <memory>` reads its input from stdin and
/// writes the wire format to stdout ([`run_stream`]). Exits 0 on success, 2 on bad
/// arguments, 3 on an error (the message on stderr). The parent kills it at its deadline; a
/// bundle that states its memory limits itself to it ([`memory::limit_op`]).
pub fn child_main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = args.first().map_or(0, |a| Op::code_of(a));
    let params: Option<Vec<i64>> = args.iter().skip(1).map(|a| a.parse().ok()).collect();
    let Some(op) = params.and_then(|p| Op::decode(code, &p)) else {
        eprintln!("usage: pidroid-convert html <max_out> | image <w> <h> <max_bytes> <timeout_ms> <reencode> | transpile <max_out> | bundle <max_out> <memory> | unpack | resolve <memory>");
        return ExitCode::from(2);
    };
    #[cfg(unix)]
    if let Err(e) = set_up(op, memory::limit_op, &mut std::io::stdout().lock()) {
        // Its output says so, which a failed exit would hide.
        eprintln!("{e}");
        return ExitCode::SUCCESS;
    }
    match run_stream(op, std::io::stdin().lock(), std::io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(3)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pidroid_convert_wire::{decode_bundle, read_record, UnpackRecord};

    #[test]
    fn a_setup_failure_is_reported_as_what_it_is() {
        let fails = |_| Err("cannot limit VmData".to_string());
        let op = Op::Bundle {
            max_out: UNCAPPED,
            memory: 1,
        };
        let mut out = Vec::new();
        assert!(set_up(op, fails, &mut out).is_err());
        let why = "the converter could not set itself up: cannot limit VmData";
        assert_eq!(decode_bundle(out, 1000), Err(WireError::NotRun(why.into())));
        let mut out = Vec::new();
        assert!(set_up(Op::Unpack, fails, &mut out).is_err());
        assert_eq!(out.pop(), Some(COMPLETE));
        assert_eq!(
            read_record(&mut out.as_slice()).unwrap(),
            UnpackRecord::Refused(why.into())
        );
        let mut out = Vec::new();
        assert!(set_up(Op::Resolve { memory: 1 }, fails, &mut out).is_err());
        assert_eq!(
            pidroid_convert_wire::decode_resolved(out),
            Ok(pidroid_convert_wire::Resolved::Refused(why.into()))
        );
        let mut out = Vec::new();
        assert_eq!(set_up(op, |_| Ok(()), &mut out), Ok(()));
        assert!(out.is_empty());
    }
}
