//! The converter's wire format (plan 1d Tasks 8b and 11b), shared by the converter
//! (`pidroid-convert`: the desktop child process and Android's isolated service) and its reader
//! in pidroid-core, which must not link the converter itself.
//!
//! Every output ends in one status byte; a stream that does not (empty, cut short by a crash or
//! a kill) is a crash, whatever the process or pipe reported ([`WireError::Incomplete`]).
//!
//! - **HTML to text** ([`encode`], [`decode`]): the text (at most `max_out` bytes of UTF-8),
//!   then [`COMPLETE`] or [`CUT`]. Neither byte ever occurs in UTF-8, so the reader reads at most
//!   `max_out + 1` bytes.
//! - **Image prepare** ([`encode_image`], [`decode_image`]): a fixed header (outcome, types,
//!   sizes), the encoded image's bytes, then [`COMPLETE`].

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

/// What the model may take: `limits` of Pi Durable's `ImageProcessor.prepare`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageLimits {
    pub max_width: u32,
    pub max_height: u32,
    /// Bytes of base64.
    pub max_bytes: usize,
}

/// What a converter is asked to do; its code and numbers are the child's arguments and the
/// Android service's `op` and `params`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// HTML to text, at most `max_out` bytes.
    Html { max_out: usize },
    /// An image prepared to fit the limits, within `timeout_ms` (the size steps stop there).
    /// With `reencode`, it is always decoded and encoded again (PNG or JPEG), even when it
    /// already fits: a surface's image (Task 15) never reaches Flutter's decoder as given.
    Image {
        limits: ImageLimits,
        timeout_ms: u64,
        reencode: bool,
    },
}

impl Op {
    pub const HTML: i32 = 1;
    pub const IMAGE: i32 = 2;

    /// `(code, params)`.
    pub fn encode(self) -> (i32, Vec<i64>) {
        let n = |v: u64| i64::try_from(v).unwrap_or(i64::MAX);
        match self {
            Self::Html { max_out } => (Self::HTML, vec![n(max_out as u64)]),
            Self::Image {
                limits,
                timeout_ms,
                reencode,
            } => (
                Self::IMAGE,
                vec![
                    i64::from(limits.max_width),
                    i64::from(limits.max_height),
                    n(limits.max_bytes as u64),
                    n(timeout_ms),
                    i64::from(reencode),
                ],
            ),
        }
    }

    /// The op of `code` with `params`, if well formed.
    pub fn decode(code: i32, params: &[i64]) -> Option<Self> {
        let u = |i: usize| params.get(i).and_then(|v| u64::try_from(*v).ok());
        match (code, params.len()) {
            (Self::HTML, 1) => Some(Self::Html {
                max_out: usize::try_from(u(0)?).ok()?,
            }),
            (Self::IMAGE, 5) => Some(Self::Image {
                limits: ImageLimits {
                    max_width: u32::try_from(u(0)?).ok()?,
                    max_height: u32::try_from(u(1)?).ok()?,
                    max_bytes: usize::try_from(u(2)?).ok()?,
                },
                timeout_ms: u(3)?,
                reencode: match u(4)? {
                    0 => false,
                    1 => true,
                    _ => return None,
                },
            }),
            _ => None,
        }
    }
}

/// An image type the converter reads or writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageType {
    Png = 1,
    Jpeg = 2,
    Gif = 3,
    Webp = 4,
    Bmp = 5,
    Heif = 6,
    Avif = 7,
}

impl ImageType {
    pub fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
            Self::Bmp => "image/bmp",
            Self::Heif => "image/heic",
            Self::Avif => "image/avif",
        }
    }

    pub fn from_code(c: u8) -> Option<Self> {
        Some(match c {
            1 => Self::Png,
            2 => Self::Jpeg,
            3 => Self::Gif,
            4 => Self::Webp,
            5 => Self::Bmp,
            6 => Self::Heif,
            7 => Self::Avif,
            _ => return None,
        })
    }
}

/// Whether `head` (a file's first 12 bytes or more) is an ISO-BMFF HEIF or AVIF image: an
/// `ftyp` box with a HEIF or AVIF major brand. Sniffing only, never decoding.
pub fn heif_type(head: &[u8]) -> Option<ImageType> {
    if head.len() < 12 || &head[4..8] != b"ftyp" {
        return None;
    }
    match &head[8..12] {
        b"avif" | b"avis" => Some(ImageType::Avif),
        b"heic" | b"heix" | b"heim" | b"heis" | b"hevc" | b"hevx" | b"mif1" | b"msf1" => {
            Some(ImageType::Heif)
        }
        _ => None,
    }
}

/// Why an image was not prepared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Not an image this converter reads, or damaged.
    Undecodable = 1,
    /// Its header declares more pixels or memory than the converter decodes.
    TooLarge = 2,
    /// A type this converter cannot decode here (HEIF/AVIF on desktop, or where the platform
    /// decoder is unavailable).
    Unsupported = 3,
    /// No encoding fitted the limits before the deadline.
    TooSlow = 4,
}

impl Refusal {
    fn from_code(c: u8) -> Option<Self> {
        Some(match c {
            1 => Self::Undecodable,
            2 => Self::TooLarge,
            3 => Self::Unsupported,
            4 => Self::TooSlow,
            _ => return None,
        })
    }
}

/// A prepared image: `bytes` of type `mime`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    pub mime: ImageType,
    /// The source type, when it differs from `mime`.
    pub converted_from: Option<ImageType>,
    /// `(from, to)` sizes, upright, when the image was scaled.
    pub resized: Option<((u32, u32), (u32, u32))>,
    pub bytes: Vec<u8>,
}

/// What the converter made of an image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageOutcome {
    Prepared(Prepared),
    Refused(Refusal),
}

/// Bytes before an image's data: outcome, type, source type, resized flag, four sizes.
pub const IMAGE_HEADER: usize = 4 + 16;

/// The most bytes [`decode_image`] reads for a result whose base64 is at most `max_base64`.
pub fn image_read_limit(max_base64: usize) -> usize {
    IMAGE_HEADER + max_base64 / 4 * 3 + 3 + 1
}

/// `outcome` on the wire.
pub fn encode_image(outcome: &ImageOutcome) -> Vec<u8> {
    let mut out = Vec::new();
    match outcome {
        ImageOutcome::Refused(r) => {
            out.extend_from_slice(&[0, *r as u8]);
        }
        ImageOutcome::Prepared(p) => {
            out.reserve(IMAGE_HEADER + p.bytes.len() + 1);
            let ((fw, fh), (tw, th)) = p.resized.unwrap_or_default();
            out.extend_from_slice(&[
                1,
                p.mime as u8,
                p.converted_from.map_or(0, |t| t as u8),
                u8::from(p.resized.is_some()),
            ]);
            for n in [fw, fh, tw, th] {
                out.extend_from_slice(&n.to_le_bytes());
            }
            out.extend_from_slice(&p.bytes);
        }
    }
    out.push(COMPLETE);
    out
}

/// Reads [`encode_image`]'s output; at most `max_bytes` of image data.
pub fn decode_image(mut bytes: Vec<u8>, max_bytes: usize) -> Result<ImageOutcome, WireError> {
    if bytes.pop() != Some(COMPLETE) {
        return Err(WireError::Incomplete);
    }
    let bad = |e: &str| WireError::Invalid(e.to_string());
    match bytes.first() {
        Some(0) if bytes.len() == 2 => Refusal::from_code(bytes[1])
            .map(ImageOutcome::Refused)
            .ok_or_else(|| bad("unknown refusal")),
        Some(1) if bytes.len() >= IMAGE_HEADER => {
            let mime = ImageType::from_code(bytes[1]).ok_or_else(|| bad("unknown type"))?;
            let converted_from = match bytes[2] {
                0 => None,
                c => Some(ImageType::from_code(c).ok_or_else(|| bad("unknown source type"))?),
            };
            let n = |i: usize| u32::from_le_bytes(bytes[4 + 4 * i..8 + 4 * i].try_into().unwrap());
            let resized = match bytes[3] {
                0 => None,
                1 => Some(((n(0), n(1)), (n(2), n(3)))),
                _ => return Err(bad("bad resized flag")),
            };
            if bytes.len() - IMAGE_HEADER > max_bytes {
                return Err(bad("image over its limit"));
            }
            bytes.drain(..IMAGE_HEADER);
            Ok(ImageOutcome::Prepared(Prepared {
                mime,
                converted_from,
                resized,
                bytes,
            }))
        }
        _ => Err(bad("bad image header")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ops_roundtrip() {
        for op in [
            Op::Html { max_out: 65536 },
            Op::Image {
                limits: ImageLimits {
                    max_width: 2000,
                    max_height: 1000,
                    max_bytes: 4_718_592,
                },
                timeout_ms: 10_000,
                reencode: false,
            },
            Op::Image {
                limits: ImageLimits {
                    max_width: 2048,
                    max_height: 2048,
                    max_bytes: 16 << 20,
                },
                timeout_ms: 10_000,
                reencode: true,
            },
        ] {
            let (code, params) = op.encode();
            assert_eq!(Op::decode(code, &params), Some(op));
        }
        assert_eq!(Op::decode(Op::HTML, &[]), None);
        assert_eq!(Op::decode(Op::IMAGE, &[1, 2, -3, 4, 0]), None);
        assert_eq!(Op::decode(Op::IMAGE, &[1, 2, 3, 4, 2]), None);
        assert_eq!(Op::decode(Op::IMAGE, &[1, 2, 3, 4]), None);
        assert_eq!(Op::decode(9, &[1]), None);
    }

    #[test]
    fn image_roundtrip() {
        for o in [
            ImageOutcome::Refused(Refusal::TooLarge),
            ImageOutcome::Prepared(Prepared {
                mime: ImageType::Jpeg,
                converted_from: Some(ImageType::Heif),
                resized: Some(((4000, 3000), (2000, 1500))),
                bytes: vec![1, 2, 3],
            }),
            ImageOutcome::Prepared(Prepared {
                mime: ImageType::Png,
                converted_from: None,
                resized: None,
                bytes: Vec::new(),
            }),
        ] {
            assert_eq!(decode_image(encode_image(&o), 3).unwrap(), o);
        }
        let mut cut = encode_image(&ImageOutcome::Refused(Refusal::Undecodable));
        cut.pop();
        assert_eq!(decode_image(cut, 3), Err(WireError::Incomplete));
        assert_eq!(decode_image(Vec::new(), 3), Err(WireError::Incomplete));
        assert!(matches!(
            decode_image(vec![1, COMPLETE], 3),
            Err(WireError::Invalid(_))
        ));
        let big = ImageOutcome::Prepared(Prepared {
            mime: ImageType::Png,
            converted_from: None,
            resized: None,
            bytes: vec![0; 4],
        });
        assert!(matches!(
            decode_image(encode_image(&big), 3),
            Err(WireError::Invalid(_))
        ));
    }

    #[test]
    fn heif_sniffed() {
        let boxed = |brand: &[u8]| [&[0, 0, 0, 0x18][..], b"ftyp", brand].concat();
        assert_eq!(heif_type(&boxed(b"heic")), Some(ImageType::Heif));
        assert_eq!(heif_type(&boxed(b"mif1")), Some(ImageType::Heif));
        assert_eq!(heif_type(&boxed(b"avif")), Some(ImageType::Avif));
        assert_eq!(heif_type(&boxed(b"isom")), None); // an MP4 video
        assert_eq!(heif_type(&[0xFF, 0xD8, 0xFF]), None);
    }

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
