//! What the core and a codemode child process exchange (plan 2c Task 1b), with no QuickJS in
//! it: pidroid-core links this module alone (`default-features = false`).
//!
//! - The VM's message types and limits (Task 1, `protocol.d.ts` of pi-codemode 1.12.0), moved
//!   here unchanged from the VM module, which re-exports them.
//! - The frames on the two pipes: a `u32` little-endian length, then that many bytes of JSON,
//!   at most [`MAX_FRAME_BYTES`]. The core sends one [`HostFrame::Start`], then
//!   [`HostFrame::Reply`]s, or [`HostFrame::Stop`]; the child sends [`ChildFrame::Msg`]s and,
//!   after the run's terminal message, one [`ChildFrame::Exited`].

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The VM's heap cap; a run may ask for less ([`VmStart::memory_limit_bytes`]), never more.
pub const CODEMODE_HEAP_BYTES: usize = 64 << 20;
/// QuickJS's stack guard.
pub const CODEMODE_STACK_BYTES: usize = 1 << 20;
/// Interrupt polls a script may use (upstream's `DEFAULT_INTERRUPT_BUDGET`, `inline.js` L3). It
/// is not the time bound ([`CODEMODE_COMPUTE_MS`] is), so plan 2c Task 11 kept upstream's value.
pub const CODEMODE_INTERRUPT_BUDGET: u64 = 100_000;
/// VMs that may run at once.
pub const MAX_CODEMODE_VMS: usize = 2;
/// How long a run waits for a free VM before it fails.
pub const CODEMODE_ADMISSION_WAIT: Duration = Duration::from_secs(60);
/// Outputs buffered before they are flushed without waiting for a call (`remote.js` L5).
pub const CODEMODE_FLUSH_ITEMS: usize = 1_000;
/// Output characters buffered before they are flushed (`remote.js` L6).
pub const CODEMODE_FLUSH_CHARS: usize = 1 << 20;
/// Largest `codemode_reply` JSON; larger stops the run.
pub const MAX_CODEMODE_REPLY_BYTES: usize = 4 << 20;
/// Most UTF-8 bytes of one call's arguments, or of a script's return value or error, that the
/// VM hands the host. Upstream has no such cap (its output cap, prelude L295–309, covers only
/// `text()`/`image()`/`console`, which stay under it); on a phone the host is the app process.
pub const MAX_CODEMODE_MESSAGE_BYTES: usize = 1 << 20;
/// Most UTF-8 bytes of call arguments (tools and globals) one run hands the host in total.
pub const MAX_CODEMODE_CALL_BYTES_PER_RUN: usize = 16 << 20;
/// Most UTF-8 bytes of the store writes a finished run hands the host. Upstream bounds the live
/// store at 1,048,576 characters of keys and JSON (prelude L265–271). As writes JSON that is at
/// most 7.5 bytes per character, plus a few bytes for the brackets and the one empty key: the
/// worst entry is a one-character control-code key with JSON `0`, `["\u0001","0"],`, 15 bytes for
/// 2 characters. So 8 MiB holds every set of writes the prelude allows. Deletions are not
/// counted by upstream (prelude L245–248) and keys have no length limit (L237–239); this cap
/// bounds them.
pub const MAX_CODEMODE_WRITES_BYTES: usize = 8 << 20;
/// Most UTF-8 bytes of the `started` fingerprint (the VM's is about 200; the core checks it).
pub const MAX_CODEMODE_FINGERPRINT_BYTES: usize = 1 << 10;
/// The only image types the prelude sends (`IMAGE_SIGNATURES`; the core checks them).
pub const CODEMODE_IMAGE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// `VmStartData` (`protocol.d.ts` L12–36).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmStart {
    pub code: String,
    pub tools: Vec<VmTool>,
    pub globals: Vec<VmGlobal>,
    /// Namespaces whose tools may arrive while the script runs: a member under one of them that
    /// `tools` lacks calls `<namespace>__<member>`.
    #[serde(default)]
    pub pending_namespaces: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_limit_bytes: Option<usize>,
    /// Snapshot for `load()`: key to JSON text.
    pub store: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deterministic: Option<Deterministic>,
}

/// A tool as the script sees it: `js_name` is its identifier, `description` is listed in
/// `ALL_TOOLS`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmTool {
    pub name: String,
    pub js_name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmGlobal {
    pub name: String,
    pub spread: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deterministic {
    /// The clock's start, in ms since the epoch.
    pub started_at: f64,
    pub seed: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VmCallTarget {
    Tool,
    Global,
}

/// `CodemodeOutputItem` as the VM posts it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum VmOutputItem {
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        console: Option<bool>,
    },
    #[serde(rename_all = "camelCase")]
    Image { data: String, mime_type: String },
}

/// `CodemodeDuring`: the result the VM was processing when the script finished (0: its first
/// run) and the calls issued by then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VmDuring {
    pub seq: u32,
    pub issued: u32,
}

/// `WorkerToHostMessage` (`protocol.d.ts` L48–92).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum VmMessage {
    Call {
        id: u32,
        target: VmCallTarget,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        args: Option<String>,
    },
    Output {
        item: VmOutputItem,
    },
    /// `ok: true` carries `value` and `writes`; `ok: false` carries `error` (a JSON
    /// `{ name?, message, stack? }`).
    Done {
        ok: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        writes: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        during: Option<VmDuring>,
    },
    Crash {
        message: String,
    },
    Started {
        fingerprint: String,
    },
    Idle {
        seq: u32,
        issued: u32,
    },
}

/// `HostToWorkerMessage` (`protocol.d.ts` L93–107), `{"type": "result", ...}`: `payload` is the
/// JSON result when `ok`, otherwise the error message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "result", rename_all = "camelCase")]
pub struct VmReply {
    pub id: u32,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VmLimits {
    /// Interrupt polls before the VM is exhausted.
    pub interrupt_budget: u64,
    pub heap_bytes: usize,
    /// QuickJS's stack guard.
    pub stack_bytes: usize,
}

impl Default for VmLimits {
    fn default() -> Self {
        Self {
            interrupt_budget: CODEMODE_INTERRUPT_BUDGET,
            heap_bytes: CODEMODE_HEAP_BYTES,
            stack_bytes: CODEMODE_STACK_BYTES,
        }
    }
}

/// Most bytes of JSON in one frame, in either direction (19 MiB). A message carries JSON text as
/// a string, which the frame escapes again (`"` and `\` double), so the frame must hold twice
/// the largest message the VM's caps allow: a `done` with [`MAX_CODEMODE_MESSAGE_BYTES`] of value
/// and [`MAX_CODEMODE_WRITES_BYTES`] of writes, plus 1 MiB for the rest of the frame. It also
/// holds a [`MAX_CODEMODE_REPLY_BYTES`] result escaped twice over (checked below).
///
/// A larger frame from the child is a breach (the core kills it). The child turns a message that
/// would need one into a crash ([`crate::child`]); only one `output` item can still need it, as
/// its text is capped by the prelude in characters (16 Mi), not bytes: over 19 MiB escaped needs
/// more than about 3 Mi control characters or 9.5 Mi quotes in one item.
pub const MAX_FRAME_BYTES: usize =
    2 * (MAX_CODEMODE_WRITES_BYTES + MAX_CODEMODE_MESSAGE_BYTES) + (1 << 20);
const _: () = assert!(MAX_FRAME_BYTES >= 2 * MAX_CODEMODE_REPLY_BYTES + (1 << 20));
/// Compute time a run may use, summed over the run: from its start, or from a delivered result,
/// until the VM's next `idle` (waits on tools and cards do not count). Past it the core kills the
/// child and the run fails with [`compute_timeout_message`].
///
/// The larger of 10 s and five times the emulator's reference workload (16 MiB of tool output
/// parsed, filtered and stringified: at most 455.5 ms over three runs, run.cloud API 36,
/// 2026-12-03, plan 2c Task 11), rounded up to 5 s. Five times covers a phone slower than the
/// emulator and a script that does the reference work more than once.
pub const CODEMODE_COMPUTE_MS: u64 = 10_000;
/// How long past its own count of the compute limit the child exits by itself: a second line if
/// the core's kill does not land (`ConvertService.WATCHDOG_MARGIN_MS`).
pub const CODEMODE_WATCHDOG_MARGIN_MS: u64 = 1_000;
/// The child's address space cap on the desktop (`RLIMIT_AS`), as the converter's
/// `CHILD_MEMORY_BYTES`. On Android the low-memory killer bounds it (`BIND_NOT_PERCEPTIBLE`).
pub const CODEMODE_CHILD_MEMORY_BYTES: u64 = 512 << 20;
/// Most bytes of a run's recorded start and results for a re-run after the child died
/// unexpectedly; past it, such a death fails the run.
pub const MAX_CODEMODE_RECORD_BYTES: usize = 32 << 20;

/// The run's failure message once it used up its compute time (plan 2c, "Caps and values").
pub fn compute_timeout_message(compute_ms: u64) -> String {
    format!("Execution exceeded its compute time of {compute_ms} ms")
}

/// `{"start": {start, limits, computeMs}}`: what the child runs, and under which limits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartFrame {
    pub start: VmStart,
    pub limits: VmLimits,
    /// The run's compute time limit ([`CODEMODE_COMPUTE_MS`]): the child's watchdog exits
    /// [`CODEMODE_WATCHDOG_MARGIN_MS`] past it.
    pub compute_ms: u64,
}

/// Core to child.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum HostFrame {
    /// Once, first.
    Start(StartFrame),
    /// A call's result (`session.deliver`).
    Reply(VmReply),
    /// Exit now.
    Stop {},
}

/// Child to core.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChildFrame {
    /// A message of the VM, as upstream's protocol has it.
    Msg(VmMessage),
    /// Last, after the run's terminal message: whether the run used up its interrupt budget
    /// (`VmSession::exhausted`, which turns the terminal message into a timeout) and its polls.
    Exited { exhausted: bool, polls: u64 },
}

/// Why a frame could not be read.
#[derive(Debug)]
pub enum FrameError {
    /// The stream ended inside a frame, or reading failed.
    Io(io::Error),
    /// The length is over [`MAX_FRAME_BYTES`]; nothing past the length was read.
    TooLarge(usize),
    /// The JSON does not parse as the expected frame.
    Bad(String),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "reading a frame failed: {e}"),
            Self::TooLarge(n) => write!(
                f,
                "a frame of {n} bytes is over the {MAX_FRAME_BYTES}-byte cap"
            ),
            Self::Bad(e) => write!(f, "a frame does not parse: {e}"),
        }
    }
}

/// `frame` as JSON with its length in front, or the JSON's size when it is over
/// [`MAX_FRAME_BYTES`].
pub fn encode_frame(frame: &impl Serialize) -> Result<Vec<u8>, usize> {
    let json = serde_json::to_vec(frame).expect("frames always serialize");
    if json.len() > MAX_FRAME_BYTES {
        return Err(json.len());
    }
    let mut out = Vec::with_capacity(4 + json.len());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    Ok(out)
}

/// Writes `frame` and flushes. A frame over [`MAX_FRAME_BYTES`] is an `InvalidInput` error and
/// writes nothing.
pub fn write_frame(out: &mut impl Write, frame: &impl Serialize) -> io::Result<()> {
    let bytes = encode_frame(frame).map_err(|n| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("a frame of {n} bytes is over the {MAX_FRAME_BYTES}-byte cap"),
        )
    })?;
    out.write_all(&bytes)?;
    out.flush()
}

/// Reads one frame: `Ok(None)` at a clean end of the stream (before a frame's first byte).
/// The length is checked before anything else is read or allocated.
pub fn read_frame<T: DeserializeOwned>(input: &mut impl Read) -> Result<Option<T>, FrameError> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < len.len() {
        match input.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(FrameError::Io(io::ErrorKind::UnexpectedEof.into())),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(FrameError::Io(e)),
        }
    }
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge(len));
    }
    let mut json = vec![0u8; len];
    input.read_exact(&mut json).map_err(FrameError::Io)?;
    serde_json::from_slice(&json)
        .map(Some)
        .map_err(|e| FrameError::Bad(e.to_string()))
}
