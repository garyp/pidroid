//! The frames between the core and a `pidroid-runtime` child process (Phase 4, W1), with no
//! QuickJS in it: pidroid-core links this module without the `engine` feature.
//!
//! A frame on a pipe is:
//!
//! 1. a `u32` little-endian length `N` of the rest of the frame, at most [`MAX_FRAME_BYTES`];
//! 2. a `u32` little-endian length `H` of the header, at most [`MAX_HEADER_BYTES`];
//! 3. `H` bytes of JSON header, `{"msg": <the message>, "bufs": [<length of each buffer>]}`;
//! 4. the buffers' bytes, back to back, in the order the header lists them.
//!
//! `N` must equal `4 + H` plus the buffers' lengths, and a frame carries at most
//! [`MAX_FRAME_BUFS`] buffers. Every length is checked before the bytes it covers are read or
//! allocated, so a frame from a hostile child costs at most what [`MAX_FRAME_BYTES`] allows.
//!
//! The sandbox protocol (Part A): the core sends one [`SandboxCore::Job`]; the child asks for
//! its imports ([`SandboxChild::Resolve`], [`SandboxChild::Load`]) and the core answers each
//! ([`SandboxCore::Resolved`], [`SandboxCore::ModuleReply`]) before the child asks again; the
//! child ends with one [`SandboxChild::Done`] and exits.
//!
//! The header is small. A message's payload text (a job's `args_json`, a module's source, a
//! successful reply's JSON) travels as the frame's first buffer, and its field in the header
//! is empty ([`write_message`], [`read_message`]); the [`crate::runtime::Message`] buffers
//! follow it.

use std::io::{self, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::runtime::{MAX_CALL_BUFS, MAX_CALL_BYTES};

/// Most bytes of one frame after its length (Caps: 16 MiB).
pub const MAX_FRAME_BYTES: usize = 16 << 20;
/// Most bytes of a frame's JSON header (Caps: 64 KiB).
pub const MAX_HEADER_BYTES: usize = 64 << 10;
/// Most buffers in one frame: a [`crate::runtime::Message`]'s ([`MAX_CALL_BUFS`]) and the
/// payload text before them.
pub const MAX_FRAME_BUFS: usize = MAX_CALL_BUFS + 1;

/// Why a frame could not be read.
#[derive(Debug)]
pub enum FrameError {
    /// The stream ended cleanly, before a frame's first byte.
    Eof,
    /// The stream ended inside a frame, or reading failed.
    Io(io::Error),
    /// A length is over its cap; nothing it covers was read.
    TooLarge(usize),
    /// The header does not parse as the expected message, or the lengths do not add up.
    Bad(String),
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Eof => write!(f, "the stream ended"),
            Self::Io(e) => write!(f, "reading a frame failed: {e}"),
            Self::TooLarge(n) => write!(f, "a frame length of {n} bytes is over its cap"),
            Self::Bad(e) => write!(f, "a frame does not parse: {e}"),
        }
    }
}

impl std::error::Error for FrameError {}

#[derive(Serialize)]
struct EnvelopeOut<'a, H: Serialize> {
    msg: &'a H,
    bufs: Vec<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeIn<H> {
    msg: H,
    bufs: Vec<usize>,
}

fn too_large(what: &str, n: usize, cap: usize) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{what} of {n} bytes is over the {cap}-byte cap"),
    )
}

/// Writes `header` and `bufs` as one frame and flushes. A frame over a cap is an
/// `InvalidInput` error and writes nothing.
pub fn write_frame(
    w: &mut impl Write,
    header: &impl Serialize,
    bufs: &[Vec<u8>],
) -> io::Result<()> {
    let parts: Vec<&[u8]> = bufs.iter().map(Vec::as_slice).collect();
    write_parts(w, header, &parts)
}

fn write_parts(w: &mut impl Write, header: &impl Serialize, bufs: &[&[u8]]) -> io::Result<()> {
    if bufs.len() > MAX_FRAME_BUFS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{} buffers; a frame carries at most {MAX_FRAME_BUFS}",
                bufs.len()
            ),
        ));
    }
    let env = EnvelopeOut {
        msg: header,
        bufs: bufs.iter().map(|b| b.len()).collect(),
    };
    let json = serde_json::to_vec(&env).map_err(io::Error::other)?;
    if json.len() > MAX_HEADER_BYTES {
        return Err(too_large("a header", json.len(), MAX_HEADER_BYTES));
    }
    let total = bufs
        .iter()
        .try_fold(4 + json.len(), |n, b| n.checked_add(b.len()))
        .unwrap_or(usize::MAX);
    if total > MAX_FRAME_BYTES {
        return Err(too_large("a frame", total, MAX_FRAME_BYTES));
    }
    let mut head = Vec::with_capacity(8 + json.len());
    head.extend_from_slice(&(total as u32).to_le_bytes());
    head.extend_from_slice(&(json.len() as u32).to_le_bytes());
    head.extend_from_slice(&json);
    w.write_all(&head)?;
    for b in bufs {
        w.write_all(b)?;
    }
    w.flush()
}

fn read_u32(r: &mut impl Read, first: bool) -> Result<usize, FrameError> {
    let mut b = [0u8; 4];
    let mut got = 0;
    while got < b.len() {
        match r.read(&mut b[got..]) {
            Ok(0) if got == 0 && first => return Err(FrameError::Eof),
            Ok(0) => return Err(FrameError::Io(io::ErrorKind::UnexpectedEof.into())),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(FrameError::Io(e)),
        }
    }
    Ok(u32::from_le_bytes(b) as usize)
}

fn read_exact(r: &mut impl Read, n: usize) -> Result<Vec<u8>, FrameError> {
    let mut v = vec![0u8; n];
    r.read_exact(&mut v).map_err(FrameError::Io)?;
    Ok(v)
}

/// Reads one frame: its header and its buffers. [`FrameError::Eof`] at a clean end of the
/// stream. Each length is checked against its cap, and against the frame's length, before the
/// bytes it covers are read.
pub fn read_frame<H: DeserializeOwned>(r: &mut impl Read) -> Result<(H, Vec<Vec<u8>>), FrameError> {
    let total = read_u32(r, true)?;
    if total > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge(total));
    }
    if total < 4 {
        return Err(FrameError::Bad(format!(
            "a frame of {total} bytes has no header length"
        )));
    }
    let header_len = read_u32(r, false)?;
    if header_len > MAX_HEADER_BYTES {
        return Err(FrameError::TooLarge(header_len));
    }
    let rest = total - 4;
    if header_len > rest {
        return Err(FrameError::Bad(format!(
            "a header of {header_len} bytes in a frame of {total}"
        )));
    }
    let json = read_exact(r, header_len)?;
    let env: EnvelopeIn<H> =
        serde_json::from_slice(&json).map_err(|e| FrameError::Bad(e.to_string()))?;
    if env.bufs.len() > MAX_FRAME_BUFS {
        return Err(FrameError::Bad(format!(
            "{} buffers; a frame carries at most {MAX_FRAME_BUFS}",
            env.bufs.len()
        )));
    }
    let sum = env
        .bufs
        .iter()
        .try_fold(0usize, |n, b| n.checked_add(*b))
        .unwrap_or(usize::MAX);
    if sum != rest - header_len {
        return Err(FrameError::Bad(format!(
            "buffers of {sum} bytes in a frame with {} bytes for them",
            rest - header_len
        )));
    }
    let mut bufs = Vec::with_capacity(env.bufs.len());
    for len in env.bufs {
        bufs.push(read_exact(r, len)?);
    }
    Ok((env.msg, bufs))
}

/// A message whose payload text travels as its frame's first buffer (module doc).
pub trait Payload {
    /// Takes the payload out of the message, leaving its field empty; `None` for a message
    /// without one.
    fn take_payload(&mut self) -> Option<String>;
    /// Puts `text` into the message's (empty) payload field; `Err` when the message has no
    /// payload, or its field was not empty on the wire.
    fn put_payload(&mut self, text: String) -> Result<(), String>;
    /// Whether this message carries a payload.
    fn has_payload(&self) -> bool;
}

/// Writes `msg` as a frame: its payload text first, then `bufs`.
pub fn write_message<M: Payload + Serialize>(
    w: &mut impl Write,
    mut msg: M,
    bufs: &[Vec<u8>],
) -> io::Result<()> {
    let payload = msg.take_payload();
    let mut parts: Vec<&[u8]> = Vec::with_capacity(bufs.len() + 1);
    if let Some(p) = &payload {
        parts.push(p.as_bytes());
    }
    parts.extend(bufs.iter().map(Vec::as_slice));
    write_parts(w, &msg, &parts)
}

/// Reads a frame written by [`write_message`]: the message with its payload back in place, and
/// the buffers after the payload. A payload that is missing or not UTF-8, or a payload field
/// that is not empty in the header, is [`FrameError::Bad`].
pub fn read_message<M: Payload + DeserializeOwned>(
    r: &mut impl Read,
) -> Result<(M, Vec<Vec<u8>>), FrameError> {
    let (mut msg, mut bufs): (M, _) = read_frame(r)?;
    if msg.has_payload() {
        if bufs.is_empty() {
            return Err(FrameError::Bad("the message's payload is missing".into()));
        }
        let text = String::from_utf8(bufs.remove(0))
            .map_err(|_| FrameError::Bad("the message's payload is not UTF-8".into()))?;
        msg.put_payload(text).map_err(FrameError::Bad)?;
    }
    Ok((msg, bufs))
}

/// A module as the core serves it to the child.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WireModule {
    /// ES module source.
    Source(String),
    /// The bytecode of module `name`, which the core loaded into the child under that name
    /// ([`RuntimeCore::LoadBytecode`]); the bytes do not cross again. The child refuses a name it
    /// holds nothing under. QuickJS then reads it only if it was compiled under `name`.
    Bytecode { name: String },
}

/// [`crate::runtime::SandboxError`] as the child reports it: no `Start` (a child that cannot
/// start its engine exits, and the core reports that).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WireSandboxError {
    Limit,
    TimedOut(u64),
    Js(String),
}

/// Core to child (sandbox protocol).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxCore {
    /// Once, first. `args_json` is the payload; the `arg_bufs` arguments' buffers follow it. With
    /// `bundle` (the chunks' names, in order) the agent bundle's bytecode follows them: the
    /// entry's, then each chunk's, one buffer each.
    Job {
        module: String,
        export: String,
        args_json: String,
        arg_bufs: u32,
        bundle: Option<Vec<String>>,
        heap_bytes: u64,
        cpu_slice_ms: u64,
        trusted_load_ms: u64,
    },
    /// The answer to [`SandboxChild::Load`] `id`. A `Source`'s text is the payload.
    ModuleReply {
        id: u64,
        result: Result<WireModule, String>,
    },
    /// The answer to [`SandboxChild::Resolve`] `id`.
    Resolved {
        id: u64,
        result: Result<String, String>,
    },
}

/// Child to core (sandbox protocol).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxChild {
    /// Resolve import `name` from module `base`.
    Resolve { id: u64, base: String, name: String },
    /// Load resolved module `name`.
    Load { id: u64, name: String },
    /// Last: the job's outcome. An `Ok` reply's JSON is the payload; its buffers follow it.
    Done {
        result: Result<String, WireSandboxError>,
    },
}

impl Payload for SandboxCore {
    fn take_payload(&mut self) -> Option<String> {
        match self {
            Self::Job { args_json, .. } => Some(std::mem::take(args_json)),
            Self::ModuleReply {
                result: Ok(WireModule::Source(s)),
                ..
            } => Some(std::mem::take(s)),
            _ => None,
        }
    }

    fn put_payload(&mut self, text: String) -> Result<(), String> {
        let field = match self {
            Self::Job { args_json, .. } => args_json,
            Self::ModuleReply {
                result: Ok(WireModule::Source(s)),
                ..
            } => s,
            _ => return Err("the message has no payload".into()),
        };
        if !field.is_empty() {
            return Err("a payload field is not empty in the header".into());
        }
        *field = text;
        Ok(())
    }

    fn has_payload(&self) -> bool {
        matches!(
            self,
            Self::Job { .. }
                | Self::ModuleReply {
                    result: Ok(WireModule::Source(_)),
                    ..
                }
        )
    }
}

impl Payload for SandboxChild {
    fn take_payload(&mut self) -> Option<String> {
        match self {
            Self::Done { result: Ok(json) } => Some(std::mem::take(json)),
            _ => None,
        }
    }

    fn put_payload(&mut self, text: String) -> Result<(), String> {
        match self {
            Self::Done { result: Ok(json) } if json.is_empty() => {
                *json = text;
                Ok(())
            }
            Self::Done { result: Ok(_) } => {
                Err("a payload field is not empty in the header".into())
            }
            _ => Err("the message has no payload".into()),
        }
    }

    fn has_payload(&self) -> bool {
        matches!(self, Self::Done { result: Ok(_) })
    }
}

// ---------------------------------------------------------------------------------------------
// The runtime protocol (Part B): the agent's runtime in a child process.
// ---------------------------------------------------------------------------------------------

/// Most bytes of a runtime message's JSON text (a call's arguments or result, a host call's
/// request or reply, a module's source). `boundary.rs` caps a message's buffers
/// ([`MAX_CALL_BYTES`], [`MAX_CALL_BUFS`]); the text gets the same byte cap.
pub const MAX_MESSAGE_JSON_BYTES: usize = MAX_CALL_BYTES;

/// Most bytes of one compile exchange's body in either direction
/// ([`RuntimeCore::CompileBundle`]'s sources, its reply's bytecode): the sum of the buffers. The
/// base measures 7,628,417 bytes of source in (33 modules) and 4,439,719 bytes of bytecode out
/// (printed by
/// `compile_frame_cap_fits_the_base`), so this is about 3 times the larger. It is also what the
/// core accepts from a child: a reply over it is a breach. A message this size crosses as several
/// frames ([`write_runtime`]); it stays under `boundary.rs`'s [`MAX_CALL_BYTES`].
pub const MAX_COMPILE_FRAME_BYTES: usize = 24 << 20;
const _: () = assert!(MAX_COMPILE_FRAME_BYTES <= MAX_CALL_BYTES);
/// Most modules (the entry and the chunks) in one compile exchange, either direction. The base has
/// about 40 chunks; the reply's buffers and names count the same.
pub const MAX_COMPILE_MODULES: usize = 256;
const _: () = assert!(MAX_COMPILE_MODULES < MAX_CALL_BUFS);
/// Most bytes of one module name in a compile exchange (a manifest name is `chunks/<file>.mjs`).
pub const MAX_COMPILE_NAME_BYTES: usize = 256;

/// [`crate::runtime::RuntimeError`] as the child reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WireRuntimeError {
    HeapExhausted,
    CpuBudgetExceeded,
    Poisoned,
    Js(String),
}

/// Core to child (runtime protocol). Request ids (`LoadModule`, `LoadBytecode`, `Call`) are the
/// core's, each larger than the last; `Start` is request 0. `HostReply`, `ModuleReply` and
/// `Resolved` answer the child's requests by the child's id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeCore {
    /// Once, first: the runtime's limits and the names of its host functions (one `__host.<name>`
    /// each). The child answers with [`RuntimeChild::Started`] once its engine is up, or with
    /// `CallReply { id: 0 }` carrying the error that kept it from starting.
    Start {
        heap_bytes: u64,
        cpu_slice_ms: u64,
        trusted_load_ms: u64,
        host: Vec<String>,
    },
    /// [`crate::runtime::AgentRuntime::load_module`]. `source` is the message text (it is empty
    /// in the header). `bundled`: [`crate::runtime::Trust::Bundled`].
    LoadModule {
        id: u64,
        name: String,
        source: String,
        bundled: bool,
    },
    /// [`crate::runtime::AgentRuntime::load_bytecode`]. The bytecode is the frame's message
    /// (its one buffer, the text empty); `name` is the module it is loaded as. The child
    /// evaluates `agent` and keeps any other name's bytes for the imports that name it. A message
    /// without its one buffer is refused.
    LoadBytecode {
        id: u64,
        name: String,
        bundled: bool,
    },
    /// [`crate::runtime::AgentRuntime::compile_bundle`]: the frame's message holds the module
    /// names (the text, a JSON array of strings, the manifest's chunks in order) and, as its
    /// buffers, the entry's source then each chunk's, UTF-8, in that order. The child answers with
    /// `CallReply` whose message holds the names (`agent` first, then those it was sent) as its
    /// text and each module's bytecode as a buffer in the same order. Both directions stay within
    /// [`MAX_COMPILE_FRAME_BYTES`] and [`MAX_COMPILE_MODULES`]. `bundled`: the compile's wall is
    /// a trusted load's.
    CompileBundle { id: u64, bundled: bool },
    /// [`crate::runtime::AgentRuntime::call`]; the arguments are the frame's message.
    Call {
        id: u64,
        module: String,
        export: String,
    },
    /// The answer to [`RuntimeChild::HostCall`] `id`; an `Ok` reply is the frame's message.
    HostReply { id: u64, result: Result<(), String> },
    /// The answer to [`RuntimeChild::Load`] `id`. A `Source`'s text is the message text.
    ModuleReply {
        id: u64,
        result: Result<WireModule, String>,
    },
    /// The answer to [`RuntimeChild::Resolve`] `id`.
    Resolved {
        id: u64,
        result: Result<String, String>,
    },
    /// Stop: the child exits.
    Shutdown,
}

/// Child to core (runtime protocol). The child's own request ids (`HostCall`, `Resolve`,
/// `Load`) share one sequence, each larger than the last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuntimeChild {
    /// The answer to `Start` when the engine is up: the Pi Durable version and the interface
    /// version the child was built with ([`crate::bundle::DURABLE_VERSION`],
    /// [`crate::bundle::INTERFACE_VERSION`]). The core compares both with its own and refuses to
    /// start on a difference; it never acts on the child's values otherwise.
    Started { durable: String, interface: u32 },
    /// The answer to core request `id`; an `Ok` reply is the frame's message (empty for a load).
    CallReply {
        id: u64,
        result: Result<(), WireRuntimeError>,
    },
    /// JS called `__host.<name>`; the request is the frame's message.
    HostCall { id: u64, name: String },
    /// Resolve import `name` from module `base`.
    Resolve { id: u64, base: String, name: String },
    /// Load resolved module `name`.
    Load { id: u64, name: String },
    /// The runtime hit a limit: [`crate::runtime::AgentRuntime::limit_culprit`]'s inner value.
    /// Sent before the reply that reports the limit.
    Limit {
        culprit: Option<String>,
        /// [`crate::runtime::LimitStats`]'s two fields.
        cpu: bool,
        heap_used: Option<u64>,
    },
    /// The child's engine thread answered a ping while a request is in flight (about once a
    /// second): the core's wall counts silence from the last frame.
    Alive,
}

/// What a runtime frame carries besides its header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    /// Nothing.
    None,
    /// A [`crate::runtime::Message`]: its text and its buffers.
    Message,
    /// A text (taken from, and put back into, one header field), no buffers.
    Text,
}

/// A runtime protocol message ([`RuntimeCore`], [`RuntimeChild`]).
pub trait RuntimeFrame {
    /// What this message carries.
    fn body(&self) -> Body;
    /// For [`Body::Text`]: takes the text out of its header field.
    fn take_text(&mut self) -> String {
        String::new()
    }
    /// For [`Body::Text`]: puts `text` into its (empty) header field; `Err` if it was not empty.
    fn put_text(&mut self, _text: String) -> Result<(), String> {
        Err("the message has no text".into())
    }
}

fn put_into(field: &mut String, text: String) -> Result<(), String> {
    if !field.is_empty() {
        return Err("a text field is not empty in the header".into());
    }
    *field = text;
    Ok(())
}

impl RuntimeFrame for RuntimeCore {
    fn body(&self) -> Body {
        match self {
            Self::Call { .. }
            | Self::LoadBytecode { .. }
            | Self::CompileBundle { .. }
            | Self::HostReply { result: Ok(()), .. } => Body::Message,
            Self::LoadModule { .. }
            | Self::ModuleReply {
                result: Ok(WireModule::Source(_)),
                ..
            } => Body::Text,
            _ => Body::None,
        }
    }

    fn take_text(&mut self) -> String {
        match self {
            Self::LoadModule { source, .. }
            | Self::ModuleReply {
                result: Ok(WireModule::Source(source)),
                ..
            } => std::mem::take(source),
            _ => String::new(),
        }
    }

    fn put_text(&mut self, text: String) -> Result<(), String> {
        match self {
            Self::LoadModule { source, .. }
            | Self::ModuleReply {
                result: Ok(WireModule::Source(source)),
                ..
            } => put_into(source, text),
            _ => Err("the message has no text".into()),
        }
    }
}

impl RuntimeFrame for RuntimeChild {
    fn body(&self) -> Body {
        match self {
            Self::CallReply { result: Ok(()), .. } | Self::HostCall { .. } => Body::Message,
            _ => Body::None,
        }
    }
}

/// A runtime message's frames: the first holds the header and the length of each part of the
/// body (its text, then its buffers); the body's bytes follow, back to back, in the buffers of
/// that frame and of as many [`Segment::More`] frames as they need. So a message as large as
/// `boundary.rs` allows crosses even though one frame holds at most [`MAX_FRAME_BYTES`].
#[derive(Debug, Serialize, Deserialize)]
enum Segment<M> {
    Head { msg: M, parts: Vec<usize> },
    More,
}

/// Why a runtime message's body is refused: over a cap of `boundary.rs`
/// ([`MAX_CALL_BUFS`], [`MAX_CALL_BYTES`]) or [`MAX_MESSAGE_JSON_BYTES`].
pub fn check_message(json_len: usize, bufs: &[usize]) -> Result<(), String> {
    if json_len > MAX_MESSAGE_JSON_BYTES {
        return Err(format!(
            "LimitExceeded: {json_len} bytes of JSON; one message carries at most {MAX_MESSAGE_JSON_BYTES}"
        ));
    }
    if bufs.len() > MAX_CALL_BUFS {
        return Err(format!(
            "LimitExceeded: {} buffers; one host call carries at most {MAX_CALL_BUFS}",
            bufs.len()
        ));
    }
    let bytes = bufs
        .iter()
        .try_fold(0usize, |n, b| n.checked_add(*b))
        .unwrap_or(usize::MAX);
    if bytes > MAX_CALL_BYTES {
        return Err(format!(
            "LimitExceeded: {bytes} bytes of buffers; one message carries at most {MAX_CALL_BYTES}"
        ));
    }
    Ok(())
}

/// Writes `msg` and its body (`body`'s text and buffers for [`Body::Message`], the header's text
/// for [`Body::Text`]; `body` is ignored otherwise) as one or more frames ([`Segment`]). A body
/// over [`check_message`]'s caps is an `InvalidInput` error and writes nothing.
pub fn write_runtime<M: RuntimeFrame + Serialize>(
    w: &mut impl Write,
    mut msg: M,
    body: &crate::runtime::Message,
) -> io::Result<()> {
    let text;
    let parts: Vec<&[u8]> = match msg.body() {
        Body::None => Vec::new(),
        Body::Text => {
            text = msg.take_text();
            vec![text.as_bytes()]
        }
        Body::Message => std::iter::once(body.json.as_bytes())
            .chain(body.bufs.iter().map(Vec::as_slice))
            .collect(),
    };
    let lens: Vec<usize> = parts.iter().map(|p| p.len()).collect();
    if let Some((json, bufs)) = lens.split_first() {
        check_message(*json, bufs).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    }
    let head = Segment::Head { msg, parts: lens };
    let head_len = serde_json::to_vec(&EnvelopeOut {
        msg: &head,
        bufs: vec![usize::MAX; parts.len()],
    })
    .map_err(io::Error::other)?
    .len();
    if head_len > MAX_HEADER_BYTES {
        return Err(too_large("a header", head_len, MAX_HEADER_BYTES));
    }
    // Each frame's room for body bytes, leaving space for its header (the head's, measured with
    // every length at its widest; a `More` frame's is far smaller).
    let room = |header: usize| MAX_FRAME_BYTES - 4 - header;
    let more_len = 64 + 21 * parts.len();
    let mut first = true;
    let mut pieces: Vec<&[u8]> = Vec::new();
    let mut left = room(head_len);
    let mut flush = |pieces: &mut Vec<&[u8]>, first: &mut bool| -> io::Result<()> {
        if *first {
            write_parts(w, &head, pieces)?;
            *first = false;
        } else {
            write_parts(w, &Segment::<M>::More, pieces)?;
        }
        pieces.clear();
        Ok(())
    };
    for part in &parts {
        let mut rest: &[u8] = part;
        loop {
            if left == 0 {
                flush(&mut pieces, &mut first)?;
                left = room(more_len);
            }
            let n = rest.len().min(left);
            if n > 0 {
                pieces.push(&rest[..n]);
            }
            left -= n;
            rest = &rest[n..];
            if rest.is_empty() {
                break;
            }
        }
    }
    if first || !pieces.is_empty() {
        flush(&mut pieces, &mut first)?;
    }
    Ok(())
}

/// Reads one runtime message written by [`write_runtime`]: the header (its text back in place for
/// [`Body::Text`]) and its body as a [`crate::runtime::Message`] (empty but for
/// [`Body::Message`]). The parts' lengths are checked against [`check_message`]'s caps before
/// any body byte is read; a body whose presence or shape does not match its header, a text that
/// is not UTF-8, or a frame out of sequence is [`FrameError::Bad`].
pub fn read_runtime<M: RuntimeFrame + DeserializeOwned>(
    r: &mut impl Read,
) -> Result<(M, crate::runtime::Message), FrameError> {
    let (head, first): (Segment<M>, _) = read_frame(r)?;
    let Segment::Head { mut msg, parts } = head else {
        return Err(FrameError::Bad(
            "a continuation frame without a head".into(),
        ));
    };
    let kind = msg.body();
    match (kind, parts.len()) {
        (Body::None, 0) | (Body::Text, 1) => {}
        (Body::Message, n) if n >= 1 => {}
        _ => {
            return Err(FrameError::Bad(format!(
                "a message with {} body parts does not match its header",
                parts.len()
            )))
        }
    }
    if let Some((json, bufs)) = parts.split_first() {
        check_message(*json, bufs).map_err(FrameError::Bad)?;
    }
    let total: usize = parts.iter().sum();
    let mut bytes: Vec<u8> = Vec::with_capacity(total.min(MAX_FRAME_BYTES));
    let take = |bytes: &mut Vec<u8>, bufs: Vec<Vec<u8>>| -> Result<(), FrameError> {
        for b in bufs {
            if b.len() > total - bytes.len() {
                return Err(FrameError::Bad(
                    "more body bytes than the head lists".into(),
                ));
            }
            bytes.extend_from_slice(&b);
        }
        Ok(())
    };
    take(&mut bytes, first)?;
    while bytes.len() < total {
        let (seg, bufs): (Segment<M>, _) = read_frame(r)?;
        if !matches!(seg, Segment::More) {
            return Err(FrameError::Bad(
                "a new message before the last one ended".into(),
            ));
        }
        if bufs.iter().all(Vec::is_empty) {
            return Err(FrameError::Bad("a continuation frame with no bytes".into()));
        }
        take(&mut bytes, bufs)?;
    }
    let mut body = crate::runtime::Message::default();
    let mut rest = bytes;
    let mut split = Vec::with_capacity(parts.len());
    for len in parts.iter().rev() {
        split.push(rest.split_off(rest.len() - len));
    }
    split.reverse();
    let mut split = split.into_iter();
    if let Some(json) = split.next() {
        let text = String::from_utf8(json)
            .map_err(|_| FrameError::Bad("a message's text is not UTF-8".into()))?;
        match kind {
            Body::Text => msg.put_text(text).map_err(FrameError::Bad)?,
            _ => body.json = text,
        }
        body.bufs = split.collect();
    }
    Ok((msg, body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_check_lengths() {
        let mut out = Vec::new();
        let msg = SandboxChild::Done {
            result: Ok("[1]".into()),
        };
        write_message(&mut out, msg.clone(), &[vec![1, 2, 3]]).unwrap();
        let (back, bufs): (SandboxChild, _) = read_message(&mut out.as_slice()).unwrap();
        assert_eq!(back, msg);
        assert_eq!(bufs, [vec![1, 2, 3]]);
        // The payload is not in the header.
        assert!(!String::from_utf8_lossy(&out).contains("\"Ok\":\"[1]\""));

        // A frame over the cap is refused from its length alone.
        let mut big = ((MAX_FRAME_BYTES + 1) as u32).to_le_bytes().to_vec();
        big.extend_from_slice(&[0; 8]);
        assert!(matches!(
            read_frame::<SandboxChild>(&mut big.as_slice()),
            Err(FrameError::TooLarge(_))
        ));
        assert!(matches!(
            read_frame::<SandboxChild>(&mut [].as_slice()),
            Err(FrameError::Eof)
        ));
        assert!(matches!(
            read_frame::<SandboxChild>(&mut out[..6].as_ref()),
            Err(FrameError::Io(_))
        ));
        // Writing over the cap writes nothing.
        let mut sink = Vec::new();
        assert!(write_frame(&mut sink, &(), &[vec![0; MAX_FRAME_BYTES]]).is_err());
        assert!(sink.is_empty());
    }

    #[test]
    fn runtime_messages_span_frames_and_check_caps() {
        use crate::runtime::Message;
        // A body larger than a frame, with empty parts among the others.
        let big = Message {
            json: "[{\"$buf\":0}]".into(),
            bufs: vec![
                vec![7; MAX_FRAME_BYTES + 3],
                vec![],
                vec![1, 2],
                vec![9; 5 << 20],
            ],
        };
        let mut out = Vec::new();
        let msg = RuntimeChild::HostCall {
            id: 3,
            name: "fetch_read".into(),
        };
        write_runtime(&mut out, msg.clone(), &big).unwrap();
        let mut r = out.as_slice();
        let (back, body): (RuntimeChild, _) = read_runtime(&mut r).unwrap();
        assert_eq!(back, msg);
        assert_eq!(body, big);
        assert!(r.is_empty(), "the whole message was read");

        // A text body: the module source travels outside the header and comes back in place.
        let load = RuntimeCore::LoadModule {
            id: 1,
            name: "m".into(),
            source: "export const x = 1".into(),
            bundled: false,
        };
        let mut out = Vec::new();
        write_runtime(&mut out, load.clone(), &Message::default()).unwrap();
        assert!(!String::from_utf8_lossy(&out).contains("\"source\":\"export"));
        let (back, body): (RuntimeCore, _) = read_runtime(&mut out.as_slice()).unwrap();
        assert_eq!((back, body), (load, Message::default()));

        // No body; then two messages back to back.
        let mut out = Vec::new();
        write_runtime(&mut out, RuntimeChild::Alive, &Message::json("ignored")).unwrap();
        write_runtime(
            &mut out,
            RuntimeChild::CallReply {
                id: 1,
                result: Ok(()),
            },
            &Message::json("1"),
        )
        .unwrap();
        let mut r = out.as_slice();
        assert_eq!(
            read_runtime::<RuntimeChild>(&mut r).unwrap(),
            (RuntimeChild::Alive, Message::default())
        );
        assert_eq!(
            read_runtime::<RuntimeChild>(&mut r).unwrap().1,
            Message::json("1")
        );

        // Over a cap: nothing is written, and a head that lists too much is refused unread.
        let mut sink = Vec::new();
        let over = Message {
            json: String::new(),
            bufs: vec![vec![0; MAX_CALL_BYTES + 1]],
        };
        assert!(write_runtime(&mut sink, msg.clone(), &over).is_err());
        assert!(sink.is_empty());
        let head = Segment::Head {
            msg: msg.clone(),
            parts: vec![0, MAX_CALL_BYTES + 1],
        };
        write_frame(&mut sink, &head, &[]).unwrap();
        assert!(matches!(
            read_runtime::<RuntimeChild>(&mut sink.as_slice()),
            Err(FrameError::Bad(_))
        ));
        // A continuation with no head, and a head whose body does not match its kind.
        let mut sink = Vec::new();
        write_frame(&mut sink, &Segment::<RuntimeChild>::More, &[vec![1]]).unwrap();
        assert!(read_runtime::<RuntimeChild>(&mut sink.as_slice()).is_err());
        let mut sink = Vec::new();
        let head = Segment::Head {
            msg: RuntimeChild::Alive,
            parts: vec![1],
        };
        write_frame(&mut sink, &head, &[vec![b'x']]).unwrap();
        assert!(read_runtime::<RuntimeChild>(&mut sink.as_slice()).is_err());
    }
}
