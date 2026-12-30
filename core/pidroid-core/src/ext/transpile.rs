//! TypeScript to JavaScript for installed extensions (spec §7.2; plan 2a Task 5), and a
//! content-addressed cache of the result.
//!
//! oxc does the work, in the converter ([`crate::convert`]: the desktop child process or
//! Android's isolated `ConvertService`), never in this process: its parser, visitors, semantic
//! analysis, transformer and printer recurse with no depth limit, so a deep enough file
//! overflows any stack, and the memory a hostile file takes must stay outside the app. A
//! converter that crashes or times out is an error here, like any other. libpidroid_core.so
//! does not link oxc (`scripts/test.sh` checks).
//!
//! The converter's `transpile` (`core/convert/src/transpile.rs`) follows oxc's own
//! example (`oxc_transformer/examples/transformer.rs`, 0.158.0) with
//! `TransformOptions::from_target("esnext")`: only the TypeScript is stripped.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub use pidroid_convert_wire::{
    max_nesting, MAX_NESTING, MAX_TRANSPILE_PATH, MAX_TRANSPILE_SOURCE, OXC_VERSION,
    TRANSPILE_SCHEME,
};
use pidroid_convert_wire::{Op, WireError};
use sha2::{Digest, Sha256};

use crate::convert::{ConvertError, Converter};

/// How long one transpile may take, the converter's start (or the service's bind) included.
/// Real files take milliseconds; a 512 KiB file well under a second on a desktop.
pub const TRANSPILE_TIMEOUT: Duration = Duration::from_secs(10);

/// The most JavaScript one file may become: four times the largest source (the printer adds
/// spaces: `1+1` becomes `1 + 1`).
pub const MAX_JS_BYTES: usize = 4 * MAX_TRANSPILE_SOURCE;

/// The longest error message passed on, in characters (the converter cuts oxc's messages to
/// 300).
const MAX_ERROR_CHARS: usize = 500;

/// How long [`TranspileCache::get`] waits before asking a busy converter once more.
pub const BUSY_RETRY_PAUSE: Duration = Duration::from_millis(500);

/// Why [`transpile`] gave no JavaScript. Its text is for the user and names the file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TranspileError {
    /// The file: a syntax error, a refused construct, a cap, or a converter that reported a
    /// failure. Asking again gives the same answer.
    #[error("{0}")]
    Refused(String),
    /// The converter gave no answer this time: busy with an earlier call (`busy`), timed out
    /// or crashed. The same file may transpile when asked again (fix wave item 1).
    #[error("{message}")]
    Unavailable { message: String, busy: bool },
    /// The converter timed out or crashed on the file twice in a row ([`TranspileCache::get`]):
    /// refused like [`Refused`](Self::Refused), except by a re-test, where a converter that
    /// keeps crashing is not the extension's fault (fix wave M4).
    #[error("{0}")]
    FailedTwice(String),
}

/// `source`, the file at `path` (relative, as in a snapshot), as JavaScript, through
/// `converter`: a `.ts` file with its types stripped (`import type` and type-only specifiers
/// removed; `enum` and `namespace` compiled); a `.js` or `.mjs` file parsed and returned
/// unchanged. The error is the first syntax error (`<path>:<line>:<column>: <message>`), a
/// refused construct (decorators; nesting deeper than [`MAX_NESTING`]), or the converter's
/// failure ([`TranspileError::Unavailable`] when it was busy, timed out or crashed). Blocking:
/// call it on a blocking thread.
pub fn transpile(
    converter: &dyn Converter,
    path: &str,
    source: &str,
) -> Result<String, TranspileError> {
    let refused = TranspileError::Refused;
    if ![".ts", ".js", ".mjs"].iter().any(|e| path.ends_with(e)) {
        return Err(refused(format!("{path}: not a .ts, .js or .mjs file")));
    }
    if path.len() > MAX_TRANSPILE_PATH {
        return Err(refused(format!(
            "{}…: the path is over {MAX_TRANSPILE_PATH} bytes",
            path.chars().take(64).collect::<String>()
        )));
    }
    if source.len() > MAX_TRANSPILE_SOURCE {
        return Err(refused(format!(
            "{path}: {} bytes; at most {MAX_TRANSPILE_SOURCE}",
            source.len()
        )));
    }
    let nesting = max_nesting(source);
    if nesting > MAX_NESTING {
        return Err(refused(format!(
            "{path}: brackets nested {nesting} deep; at most {MAX_NESTING}"
        )));
    }
    let input = pidroid_convert_wire::transpile_input(path, source);
    let out = converter
        .run(
            Op::Transpile {
                max_out: MAX_JS_BYTES,
            },
            &input,
            pidroid_convert_wire::transpile_read_limit(MAX_JS_BYTES),
            TRANSPILE_TIMEOUT,
        )
        .and_then(|out| {
            pidroid_convert_wire::decode_transpiled(out, MAX_JS_BYTES).map_err(|e| match e {
                WireError::Incomplete => ConvertError::Crashed(e.to_string()),
                WireError::Invalid(_) | WireError::NotRun(_) => ConvertError::Failed(e.to_string()),
            })
        });
    let unavailable = |message: String, busy: bool| TranspileError::Unavailable { message, busy };
    match out {
        Ok(Ok(js)) => Ok(js),
        Ok(Err(e)) => Err(refused(e.chars().take(MAX_ERROR_CHARS).collect())),
        Err(e) => {
            log::warn!(target: "pidroid::ext", "transpiling {} bytes: {e}", source.len());
            Err(match e {
                ConvertError::Timeout => {
                    unavailable(format!("{path}: transpiling took too long"), false)
                }
                ConvertError::Crashed(_) | ConvertError::Panicked(_) => unavailable(
                    format!(
                        "{path}: the transpiler stopped (the file may be too deeply nested or too large)"
                    ),
                    false,
                ),
                ConvertError::Failed(_) => {
                    refused(format!("{path}: the file could not be transpiled"))
                }
                ConvertError::Busy => unavailable(format!("{path}: {}", crate::convert::BUSY), true),
            })
        }
    }
}

/// [`transpile`]'s results on disk (`<data>/cache/ext-js`), each at
/// `<sha256(scheme, oxc version, path, source)>.js`. Content-addressed, so nothing is ever
/// invalidated; the directory is not exported and may be deleted at any time. Errors are not
/// cached.
pub struct TranspileCache {
    dir: PathBuf,
    converter: Arc<dyn Converter>,
    #[cfg(feature = "test-hooks")]
    transpiled: std::sync::atomic::AtomicUsize,
}

impl TranspileCache {
    /// A cache in `dir` that transpiles a miss through `converter`.
    pub fn new(dir: PathBuf, converter: Arc<dyn Converter>) -> Self {
        Self {
            dir,
            converter,
            #[cfg(feature = "test-hooks")]
            transpiled: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// [`transpile`]`(path, source)`, from the cache when it holds it; a busy converter is
    /// asked once more after [`BUSY_RETRY_PAUSE`], one that timed out or crashed at once; a
    /// second timeout or crash in a row is `FailedTwice` (a busy answer then a timeout is one
    /// timeout: no third call). A cache that cannot be read or written only
    /// costs the work again. Blocking: call it on a blocking thread.
    pub fn get(&self, path: &str, source: &str) -> Result<String, TranspileError> {
        let file = self.dir.join(format!("{}.js", key(path, source)));
        if let Ok(js) = std::fs::read_to_string(&file) {
            return Ok(js);
        }
        let run = || {
            #[cfg(feature = "test-hooks")]
            self.transpiled
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            transpile(self.converter.as_ref(), path, source)
        };
        let js = match run() {
            Err(TranspileError::Unavailable { busy: true, .. }) => {
                std::thread::sleep(BUSY_RETRY_PAUSE);
                run()
            }
            Err(TranspileError::Unavailable { busy: false, .. }) => match run() {
                Err(TranspileError::Unavailable {
                    message,
                    busy: false,
                }) => Err(TranspileError::FailedTwice(format!(
                    "{message} (twice in a row)"
                ))),
                res => res,
            },
            res => res,
        }?;
        if let Err(e) = self.store(&file, &js) {
            log::warn!(target: "pidroid::ext", "transpile cache: {e}");
        }
        Ok(js)
    }

    /// Test-only: how many times [`get`](Self::get) called [`transpile`].
    #[cfg(feature = "test-hooks")]
    pub fn debug_transpiled(&self) -> usize {
        self.transpiled.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Writes `js` to `file` through a temporary file and a rename, so a reader never sees a
    /// partial entry.
    fn store(&self, file: &std::path::Path, js: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
        std::io::Write::write_all(&mut tmp, js.as_bytes())?;
        tmp.persist(file).map_err(|e| e.error)?;
        Ok(())
    }
}

/// The cache key: SHA-256 over the scheme, the oxc version, the path and the source, each
/// length-prefixed.
fn key(path: &str, source: &str) -> String {
    let mut h = Sha256::new();
    for part in [TRANSPILE_SCHEME, OXC_VERSION, path, source] {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part.as_bytes());
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
