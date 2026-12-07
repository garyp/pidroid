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

use crate::runtime::MAX_CALL_BUFS;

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
    /// The embedded bytecode of the agent bundle's chunk `name` ([`crate::bundle::BUNDLE_CHUNKS`]):
    /// the bytes never cross the pipe, and the child refuses a name with no chunk. QuickJS does
    /// not verify bytecode, and the runtime admits a chunk's bytecode only under its own name,
    /// so no other bytecode could load anyway.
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
    /// Once, first. `args_json` is the payload; the arguments' buffers follow it.
    Job {
        module: String,
        export: String,
        args_json: String,
        load_bundle: bool,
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
}
