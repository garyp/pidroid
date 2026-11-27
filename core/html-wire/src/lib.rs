//! The HTML converter's wire format (plan 1d Task 8b), shared by the converter
//! (`pidroid-html-text`: the desktop child process and Android's isolated service) and its
//! reader in pidroid-core, which must not link the converter itself.
//!
//! The converter writes the text (at most `max_out` bytes of UTF-8), then one status byte:
//! [`COMPLETE`] or [`CUT`]. Neither byte ever occurs in UTF-8, so the reader reads at most
//! `max_out + 1` bytes, and a stream that does not end in a status byte (empty, cut short by a
//! crash or a kill) is a crash, whatever the process or pipe reported.

/// The last byte of a conversion whose text is all there.
pub const COMPLETE: u8 = 0xFE;
/// The last byte of a conversion whose text was cut at `max_out`.
pub const CUT: u8 = 0xFF;

/// Converted text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    /// At most the `max_out` given, cut at a character boundary.
    pub text: String,
    /// The text was longer than `max_out`.
    pub cut: bool,
}

/// Why [`decode`] refused a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    /// No status byte at the end: the converter did not finish (it crashed or was killed).
    Incomplete,
    /// A finished stream that breaks the format (too long, or not UTF-8).
    Invalid(String),
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Incomplete => write!(f, "the converter's output ended without a status byte"),
            Self::Invalid(e) => write!(f, "bad converter output: {e}"),
        }
    }
}

/// `text` on the wire: its bytes, then [`CUT`] or [`COMPLETE`].
pub fn encode(text: &Text) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.text.len() + 1);
    out.extend_from_slice(text.text.as_bytes());
    out.push(if text.cut { CUT } else { COMPLETE });
    out
}

/// Reads [`encode`]'s output for a conversion with `max_out`.
pub fn decode(mut bytes: Vec<u8>, max_out: usize) -> Result<Text, WireError> {
    let cut = match bytes.pop() {
        Some(COMPLETE) => false,
        Some(CUT) => true,
        _ => return Err(WireError::Incomplete),
    };
    if bytes.len() > max_out {
        return Err(WireError::Invalid(format!(
            "{} bytes of text, over {max_out}",
            bytes.len()
        )));
    }
    let text = String::from_utf8(bytes).map_err(|e| WireError::Invalid(e.to_string()))?;
    Ok(Text { text, cut })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        for t in [
            Text {
                text: "aé".into(),
                cut: false,
            },
            Text {
                text: "a".into(),
                cut: true,
            },
            Text {
                text: String::new(),
                cut: false,
            },
            Text {
                text: String::new(),
                cut: true,
            },
        ] {
            assert_eq!(decode(encode(&t), 3).unwrap(), t);
        }
    }

    /// A stream cut short (a crash after part of the text, or nothing at all) is incomplete,
    /// never text.
    #[test]
    fn missing_status_is_incomplete() {
        assert_eq!(decode(Vec::new(), 10), Err(WireError::Incomplete));
        assert_eq!(decode(b"abc".to_vec(), 10), Err(WireError::Incomplete));
        // Truncated mid-character: the last byte is not a status byte.
        assert_eq!(
            decode("aé".as_bytes()[..2].to_vec(), 10),
            Err(WireError::Incomplete)
        );
        let mut full = encode(&Text {
            text: "hello".into(),
            cut: false,
        });
        full.pop();
        assert_eq!(decode(full, 10), Err(WireError::Incomplete));
    }

    #[test]
    fn invalid_finished_stream() {
        assert!(matches!(
            decode(b"abcd\xFE".to_vec(), 3),
            Err(WireError::Invalid(_))
        ));
        assert!(matches!(
            decode(vec![b'a', 0xC3, COMPLETE], 3),
            Err(WireError::Invalid(_))
        ));
    }
}
