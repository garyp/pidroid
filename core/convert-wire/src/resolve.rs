//! The records `Op::Resolve` reads and the answer it gives.
//!
//! A record is a tag byte, a name (its length as a u32, little-endian, and its bytes; empty where a
//! record has none) and a body (its length as a u64 and its bytes). The records come from the core,
//! but what a document, a lock or a `package.json` holds is another's, and the answer is what the
//! converter made of it.

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

use crate::{WireError, COMPLETE, MAX_RECORD_NAME};

/// The most bytes of an answer's JSON. It protects the app's memory, which holds the answer whole,
/// from a lock or a list of names without end. Unmeasured: a lock entry is under 1 KiB, and a lock of
/// an extension is held to the 2 MiB of the whole extension.
pub const RESOLVE_MAX_OUTPUT: usize = 8 << 20;

/// What a record is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolveKind {
    Root = 1,
    Shared = 2,
    Previous = 3,
    Document = 4,
    NotFound = 5,
    Stored = 6,
    End = 7,
    Held = 8,
}

/// One record of `Op::Resolve`'s input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveRecord {
    /// The consumer's `package.json`.
    Root(Vec<u8>),
    /// A package the app provides, at the version it runs.
    Shared { name: String, version: String },
    /// A lock to start from.
    Previous(Vec<u8>),
    /// The registry's abbreviated document of a package.
    Document { name: String, body: Vec<u8> },
    /// The registry has no package of this name.
    NotFound { name: String },
    /// A package on the phone: what it was stored as, its integrity (`sha512-…`) and its
    /// `package.json`, whose own `name` and `version` are not read.
    Stored {
        name: String,
        version: String,
        integrity: String,
        package_json: Vec<u8>,
    },
    /// The integrity of a package on the phone. Where a [`Self::Document`] lists a version with
    /// it, that version is taken before any other that satisfies a range.
    Held { integrity: String },
    /// Nothing follows.
    End,
}

/// What the converter answers.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Resolved {
    /// The text of the `package-lock.json`.
    Lock(String),
    /// The names whose documents are needed.
    Missing(Vec<String>),
    /// Why `package` cannot be had: there is none of the name, or no version that is asked for.
    Unmet { package: String, why: String },
    /// Why the packages cannot be used.
    Refused(String),
}

fn invalid(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.to_string())
}

/// Writes a record up to its body: the caller writes the `len` bytes of it next.
pub fn write_resolve_header(
    w: &mut impl Write,
    kind: ResolveKind,
    name: &str,
    len: u64,
) -> io::Result<()> {
    if name.len() > MAX_RECORD_NAME {
        return Err(invalid("a record's name is too long"));
    }
    w.write_all(&[kind as u8])?;
    w.write_all(&(name.len() as u32).to_le_bytes())?;
    w.write_all(name.as_bytes())?;
    w.write_all(&len.to_le_bytes())
}

/// Writes a [`ResolveRecord::Stored`] up to its `package.json`: the caller writes the `len` bytes
/// of it next. `version` holds no line break, as no version does.
pub fn write_stored_header(
    w: &mut impl Write,
    name: &str,
    version: &str,
    integrity: &str,
    len: u64,
) -> io::Result<()> {
    if name.contains('\n') || version.contains('\n') {
        return Err(invalid("a line break in a package's name or version"));
    }
    let of = format!("{name}\n{version}\n");
    let len = len.saturating_add(of.len() as u64);
    write_resolve_header(w, ResolveKind::Stored, integrity, len)?;
    w.write_all(of.as_bytes())
}

/// Writes `r` whole.
pub fn write_resolve_record(w: &mut impl Write, r: &ResolveRecord) -> io::Result<()> {
    use ResolveKind as Kind;
    use ResolveRecord as R;
    let (kind, name, body): (Kind, &str, &[u8]) = match r {
        R::Root(body) => (Kind::Root, "", body),
        R::Shared { name, version } => (Kind::Shared, name, version.as_bytes()),
        R::Previous(body) => (Kind::Previous, "", body),
        R::Document { name, body } => (Kind::Document, name, body),
        R::NotFound { name } => (Kind::NotFound, name, &[]),
        R::Stored {
            name,
            version,
            integrity,
            package_json,
        } => {
            write_stored_header(w, name, version, integrity, package_json.len() as u64)?;
            return w.write_all(package_json);
        }
        R::Held { integrity } => (Kind::Held, integrity, &[]),
        R::End => (Kind::End, "", &[]),
    };
    write_resolve_header(w, kind, name, body.len() as u64)?;
    w.write_all(body)
}

/// Reads one record. The body grows as it arrives: its stated length is not allocated.
pub fn read_resolve_record(r: &mut impl Read) -> io::Result<ResolveRecord> {
    fn array<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        r.read_exact(&mut b)?;
        Ok(b)
    }
    let tag = array::<1>(r)?[0];
    let len = u32::from_le_bytes(array(r)?) as usize;
    if len > MAX_RECORD_NAME {
        return Err(invalid("a record's name is too long"));
    }
    let mut name = vec![0; len];
    r.read_exact(&mut name)?;
    let name = String::from_utf8(name).map_err(|_| invalid("a record's name is not UTF-8"))?;
    let len = u64::from_le_bytes(array(r)?);
    let mut body = Vec::new();
    if r.by_ref().take(len).read_to_end(&mut body)? as u64 != len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(match tag {
        1 => ResolveRecord::Root(body),
        2 => ResolveRecord::Shared {
            name,
            version: String::from_utf8(body).map_err(|_| invalid("a version is not UTF-8"))?,
        },
        3 => ResolveRecord::Previous(body),
        4 => ResolveRecord::Document { name, body },
        5 => ResolveRecord::NotFound { name },
        6 => {
            let mut parts = body.splitn(3, |b| *b == b'\n');
            let mut text = || {
                let part = parts.next().and_then(|p| std::str::from_utf8(p).ok());
                part.map(str::to_owned)
                    .ok_or_else(|| invalid("a stored package is not said"))
            };
            let (stored_name, version) = (text()?, text()?);
            let package_json = parts
                .next()
                .ok_or_else(|| invalid("a stored package is not said"))?
                .to_vec();
            ResolveRecord::Stored {
                name: stored_name,
                version,
                integrity: name,
                package_json,
            }
        }
        7 => ResolveRecord::End,
        8 => ResolveRecord::Held { integrity: name },
        _ => return Err(invalid("an unknown record")),
    })
}

/// `answer` on the wire: its JSON, then [`COMPLETE`].
pub fn encode_resolved(answer: &Resolved) -> Vec<u8> {
    // Strings and lists of strings always serialize.
    let mut out = serde_json::to_vec(answer).unwrap_or_default();
    out.push(COMPLETE);
    out
}

/// Reads [`encode_resolved`]'s output. The bytes are untrusted.
pub fn decode_resolved(mut bytes: Vec<u8>) -> Result<Resolved, WireError> {
    if bytes.pop() != Some(COMPLETE) {
        return Err(WireError::Incomplete);
    }
    if bytes.len() > RESOLVE_MAX_OUTPUT {
        return Err(WireError::Invalid(format!(
            "an answer of {} bytes, over {RESOLVE_MAX_OUTPUT}",
            bytes.len()
        )));
    }
    serde_json::from_slice(&bytes).map_err(|e| WireError::Invalid(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Op, COMPLETE};

    fn records() -> Vec<ResolveRecord> {
        vec![
            ResolveRecord::Root(b"{}".to_vec()),
            ResolveRecord::Shared {
                name: "react".into(),
                version: "18.3.1".into(),
            },
            ResolveRecord::Previous(b"lock".to_vec()),
            ResolveRecord::Document {
                name: "@s/n".into(),
                body: vec![0, 1, 2],
            },
            ResolveRecord::NotFound {
                name: "gone".into(),
            },
            ResolveRecord::Stored {
                name: "@s/n".into(),
                version: "1.0.0".into(),
                integrity: "sha512-abc".into(),
                package_json: b"{\n}".to_vec(),
            },
            ResolveRecord::Held {
                integrity: "sha512-def".into(),
            },
            ResolveRecord::End,
        ]
    }

    #[test]
    fn every_record_reads_back_as_written() {
        let mut wire = Vec::new();
        for r in records() {
            write_resolve_record(&mut wire, &r).unwrap();
        }
        let mut from = wire.as_slice();
        for want in records() {
            assert_eq!(read_resolve_record(&mut from).unwrap(), want);
        }
        assert!(from.is_empty());
    }

    /// A body is streamed by writing its header and then its bytes.
    #[test]
    fn a_header_and_then_the_body_is_the_same_record() {
        let mut whole = Vec::new();
        let record = ResolveRecord::Document {
            name: "a".into(),
            body: b"body".to_vec(),
        };
        write_resolve_record(&mut whole, &record).unwrap();
        let mut streamed = Vec::new();
        write_resolve_header(&mut streamed, ResolveKind::Document, "a", 4).unwrap();
        streamed.extend_from_slice(b"body");
        assert_eq!(streamed, whole);
    }

    #[test]
    fn a_cut_record_is_an_error() {
        let mut wire = Vec::new();
        write_resolve_record(&mut wire, &records()[3]).unwrap();
        for len in 0..wire.len() {
            assert!(read_resolve_record(&mut &wire[..len]).is_err(), "{len}");
        }
    }

    /// The length a record states is not believed before its bytes arrive.
    #[test]
    fn a_stated_length_is_not_allocated() {
        let mut wire = Vec::new();
        write_resolve_header(&mut wire, ResolveKind::Root, "", u64::MAX).unwrap();
        wire.extend_from_slice(b"short");
        assert!(read_resolve_record(&mut wire.as_slice()).is_err());
    }

    #[test]
    fn an_unknown_tag_and_a_long_name_are_refused() {
        assert!(read_resolve_record(&mut [99u8; 16].as_slice()).is_err());
        let long = "a".repeat(crate::MAX_RECORD_NAME + 1);
        assert!(write_resolve_header(&mut Vec::new(), ResolveKind::Document, &long, 0).is_err());
        let mut wire = vec![4];
        wire.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(read_resolve_record(&mut wire.as_slice()).is_err());
    }

    #[test]
    fn an_answer_is_read_back() {
        for answer in [
            Resolved::Lock("{}".into()),
            Resolved::Missing(vec!["yaml".into()]),
            Resolved::Refused("why".into()),
            Resolved::Unmet {
                package: "a".into(),
                why: "why".into(),
            },
        ] {
            let wire = encode_resolved(&answer);
            assert_eq!(wire.last(), Some(&COMPLETE));
            assert_eq!(decode_resolved(wire).unwrap(), answer);
        }
    }

    #[test]
    fn an_answer_cut_short_or_too_long_is_refused() {
        let mut wire = encode_resolved(&Resolved::Lock("{}".into()));
        wire.pop();
        assert_eq!(decode_resolved(wire), Err(crate::WireError::Incomplete));
        assert_eq!(
            decode_resolved(Vec::new()),
            Err(crate::WireError::Incomplete)
        );
        assert!(matches!(
            decode_resolved(vec![b'x', COMPLETE]),
            Err(crate::WireError::Invalid(_))
        ));
        let mut long = vec![b' '; RESOLVE_MAX_OUTPUT + 1];
        long.push(COMPLETE);
        assert!(matches!(
            decode_resolved(long),
            Err(crate::WireError::Invalid(_))
        ));
    }

    #[test]
    fn the_op_is_decoded_from_what_it_encodes_to() {
        let op = Op::Resolve { memory: 7 };
        let (code, params) = op.encode();
        assert_eq!((code, op.name(), Op::code_of("resolve")), (6, "resolve", 6));
        assert_eq!(Op::decode(code, &params), Some(op));
    }
}
