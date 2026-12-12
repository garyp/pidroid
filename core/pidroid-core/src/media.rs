//! Surface media (plan 1d Task 15): what a surface's `Image`, `Video` or `AudioPlayer` shows,
//! staged by Rust as a file in the app cache (`<cache>/media/`), which Flutter shows. Flutter
//! never fetches anything itself (owner decision 2026-11-27).
//!
//! **Sources.** An absolute VFS path under `/files`, `/inbox`, `/resources`, `/shared` or
//! `/workspace`, read under the normal `read /fs/…` rules; an `http(s)` URL, fetched
//! through the runtime's egress with a body table of its own ([`PrivateFetch`]: the runtime's
//! `fetch_read` cannot read or abort a media body by id), so the `net:` grant, the SSRF filter
//! and the per-hop redirect checks all apply, and its audit rows carry `ext: "media"`; or a
//! `data:` URL (base64 or percent-encoded), decoded here, fetching nothing.
//!
//! **Never asks** (spec §7.3, "renderer fetches never prompt"): every call authorizes with no
//! tool call and no lease, so a refusal is [`MediaError::Refused`] with the usual
//! `CapabilityRequired` notice, which the Inbox can grant. It authorizes on *every* call, before
//! the cache is looked at, so a revoked grant stops a staged file being shown again (F8).
//!
//! **Type** (F7): read from the first bytes, never from a `Content-Type` or a name: PNG, JPEG,
//! GIF or WebP for an image; MP4, WebM, Ogg, MP3, M4A or WAV for video and audio. A streaming
//! playlist or manifest (HLS, DASH) is [`MediaError::WrongType`]: playback is progressive only.
//!
//! **Where untrusted bytes are parsed.** Images: only in the converter process
//! ([`crate::convert`]: a desktop child, Android's isolated `ConvertService`), which decodes
//! and always encodes them again as PNG or JPEG of at most [`IMAGE_SIDE`] px a side (owner
//! choice A; controller ruling for Task 15): only bytes the converter wrote are staged, so
//! Flutter's image decoder never sees the agent's or a web server's bytes (an animated GIF or
//! WebP keeps its first frame). This module only sniffs magic bytes. Video and audio are staged
//! as they are; Flutter's `video_player` plays them with ExoPlayer (Media3), whose extractors
//! (container parsing) are Java/Kotlin code in the app process and whose decoders run in
//! Android's media codec processes (`MediaCodec`); no native parser of them runs in this
//! process.
//!
//! **Cache** (O4): `<cache>/media/<sha256(src)>.<ext>` (for a file, of its path, modification
//! time and size), at most [`CACHE_BYTES`]; the oldest
//! files (by modification time, refreshed on each hit) go at agent start and after each stage.
//! At most [`STAGE_SLOTS`] stages run at once; an image's conversion takes the converter slot
//! the model's images use ([`crate::images`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use base64::Engine as _;
use pidroid_convert_wire::{
    decode_image, image_read_limit, ImageLimits, ImageOutcome, ImageType, Op, Refusal,
};
use sha2::{Digest, Sha256};

use crate::agent::Agent;
use crate::broker::capability::Mount;
use crate::broker::path::{self, Root, Verb};
use crate::broker::Request;
use crate::broker::{Broker, CapabilityError, DenyReason};
use crate::convert::Converter;
use crate::egress::{EgressError, PrivateFetch};
use crate::vfs::Vfs;

/// Largest image source (a file, a download or a decoded `data:` URL).
pub const IMAGE_BYTES: u64 = 16 << 20;
/// Largest video or audio source.
pub const AV_BYTES: u64 = 64 << 20;
/// Largest decoded `data:` URL, of every kind.
pub const DATA_BYTES: u64 = 16 << 20;
/// The media cache's cap.
pub const CACHE_BYTES: u64 = 512 << 20;
/// Stages at once.
pub const STAGE_SLOTS: usize = 4;
/// The longest side of a staged image: the converter scales larger ones down.
pub const IMAGE_SIDE: u32 = 2048;
/// Most bytes of a staged image's encoding, as base64 (the converter's unit): 12 MiB of PNG
/// or JPEG.
const IMAGE_OUT_BASE64: usize = 16 << 20;
/// How long an image's download may take in all.
pub const IMAGE_FETCH_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a video's or audio's download may take in all.
pub const AV_FETCH_TIMEOUT: Duration = Duration::from_secs(120);
/// How long one image's conversion may take (as for the model's images).
const IMAGE_TIMEOUT: Duration = crate::images::PREPARE_TIMEOUT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
}

impl MediaKind {
    fn cap(self) -> u64 {
        match self {
            Self::Image => IMAGE_BYTES,
            Self::Video | Self::Audio => AV_BYTES,
        }
    }
}

/// A staged file: its path in the cache, its sniffed type and its size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedMedia {
    pub path: PathBuf,
    pub mime: String,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MediaError {
    /// No grant allows it (or one denies it): what was refused, a `net` request's origin
    /// (`https://host[:port]`) or an `fs` request's VFS path (preflight H10).
    #[error("refused: {0}")]
    Refused(String),
    #[error("too large")]
    TooLarge,
    /// Not a media type this kind takes (sniffed), or a playlist.
    #[error("wrong type: {0}")]
    WrongType(String),
    #[error("failed: {0}")]
    Failed(String),
}

/// The staged files of `ext` by extension: `(extension, MIME type, kind)`.
const TYPES: [(&str, &str, Class); 10] = [
    ("png", "image/png", Class::Image),
    ("jpg", "image/jpeg", Class::Image),
    ("gif", "image/gif", Class::Image),
    ("webp", "image/webp", Class::Image),
    ("mp4", "video/mp4", Class::Av),
    ("webm", "video/webm", Class::Av),
    ("ogg", "audio/ogg", Class::Av),
    ("mp3", "audio/mpeg", Class::Av),
    ("m4a", "audio/mp4", Class::Av),
    ("wav", "audio/wav", Class::Av),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Image,
    Av,
}

impl Class {
    fn of(kind: MediaKind) -> Self {
        match kind {
            MediaKind::Image => Self::Image,
            MediaKind::Video | MediaKind::Audio => Self::Av,
        }
    }
}

/// The type of `b` from its first bytes (F7): an index into [`TYPES`].
fn sniff(b: &[u8]) -> Result<usize, MediaError> {
    let at = |i: usize, m: &[u8]| b.get(i..i + m.len()) == Some(m);
    let ext = if at(0, b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if at(0, &[0xFF, 0xD8, 0xFF]) {
        "jpg"
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        "gif"
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        "webp"
    } else if at(0, b"RIFF") && at(8, b"WAVE") {
        "wav"
    } else if at(4, b"ftyp") {
        if pidroid_convert_wire::heif_type(b).is_some() {
            return Err(MediaError::WrongType(
                "HEIF/AVIF images are not shown".into(),
            ));
        }
        if at(8, b"M4A ") || at(8, b"M4B ") {
            "m4a"
        } else {
            "mp4"
        }
    } else if at(0, &[0x1A, 0x45, 0xDF, 0xA3]) {
        "webm"
    } else if at(0, b"OggS") {
        "ogg"
    } else if at(0, b"ID3") || (b.len() >= 2 && b[0] == 0xFF && b[1] & 0xE0 == 0xE0) {
        "mp3"
    } else {
        let text = String::from_utf8_lossy(&b[..b.len().min(64)]);
        let text = text.trim_start_matches('\u{FEFF}').trim_start();
        return Err(MediaError::WrongType(
            if text.starts_with("#EXTM3U") || text.starts_with("<?xml") || text.starts_with("<MPD")
            {
                "a streaming playlist or manifest (only progressive files play)".into()
            } else {
                "not an allowed media type".into()
            },
        ));
    };
    Ok(TYPES
        .iter()
        .position(|t| t.0 == ext)
        .expect("a listed type"))
}

/// The media cache: its directory, cap and stage slots. Shared by every runtime of an agent.
#[derive(Clone)]
pub(crate) struct MediaCache {
    dir: PathBuf,
    cap: u64,
    slots: Arc<tokio::sync::Semaphore>,
    /// How long an image's download may take ([`IMAGE_FETCH_TIMEOUT`]; a test sets less).
    image_fetch: Duration,
}

impl MediaCache {
    pub(crate) fn new(dir: PathBuf, cap: u64) -> Self {
        Self {
            dir,
            cap,
            slots: Arc::new(tokio::sync::Semaphore::new(STAGE_SLOTS)),
            image_fetch: IMAGE_FETCH_TIMEOUT,
        }
    }

    /// Test-only: images download within `timeout` instead of [`IMAGE_FETCH_TIMEOUT`].
    #[cfg(feature = "test-hooks")]
    pub(crate) fn with_image_fetch_timeout(mut self, timeout: Duration) -> Self {
        self.image_fetch = timeout;
        self
    }

    /// How long a whole download of `kind` may take.
    fn deadline(&self, kind: MediaKind) -> Duration {
        match kind {
            MediaKind::Image => self.image_fetch,
            MediaKind::Video | MediaKind::Audio => AV_FETCH_TIMEOUT,
        }
    }

    /// The staged file of `key` for `class`, if any; a hit counts as a use (its mtime).
    fn lookup(&self, key: &str, class: Class) -> Option<StagedMedia> {
        TYPES
            .iter()
            .filter(|t| t.2 == class)
            .find_map(|(ext, mime, _)| {
                let path = self.dir.join(format!("{key}.{ext}"));
                let meta = std::fs::symlink_metadata(&path).ok()?;
                if !meta.is_file() {
                    return None;
                }
                if let Ok(f) = std::fs::File::options().write(true).open(&path) {
                    let _ = f.set_modified(SystemTime::now());
                }
                Some(StagedMedia {
                    path,
                    mime: (*mime).into(),
                    bytes: meta.len(),
                })
            })
    }

    /// Writes `bytes` as `<key>.<ext>` (through a temporary file), then evicts.
    fn store(&self, key: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf, MediaError> {
        let failed = |e: std::io::Error| MediaError::Failed(format!("media cache: {e}"));
        std::fs::create_dir_all(&self.dir).map_err(failed)?;
        let path = self.dir.join(format!("{key}.{ext}"));
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir).map_err(failed)?;
        std::io::Write::write_all(&mut tmp, bytes).map_err(failed)?;
        tmp.persist(&path).map_err(|e| failed(e.error))?;
        self.evict_keeping(Some(&path));
        Ok(path)
    }

    /// Removes the oldest files until the cache is within its cap.
    pub(crate) fn evict(&self) {
        self.evict_keeping(None);
    }

    fn evict_keeping(&self, keep: Option<&Path>) {
        let Ok(dir) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = dir
            .flatten()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                meta.is_file().then(|| {
                    (
                        meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                        meta.len(),
                        e.path(),
                    )
                })
            })
            .collect();
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort();
        for (_, len, path) in files {
            if total <= self.cap {
                break;
            }
            if Some(path.as_path()) == keep {
                continue;
            }
            if std::fs::remove_file(&path).is_ok() {
                total -= len;
            }
        }
    }
}

/// What a stage uses, from the agent's current runtime ([`Agent::media_host`]).
pub(crate) struct MediaHost {
    pub vfs: Arc<Vfs>,
    pub fetch: PrivateFetch,
    pub broker: Arc<Broker>,
    pub converter: Arc<dyn Converter>,
    pub cache: MediaCache,
}

/// Where a source is.
enum Source {
    Vfs { path: String },
    Http(url::Url),
    Data,
}

/// The mounts media may come from.
const MEDIA_MOUNTS: [Mount; 5] = [
    Mount::Files,
    Mount::Inbox,
    Mount::Resources,
    Mount::Shared,
    Mount::Workspace,
];

fn source(src: &str) -> Result<Source, MediaError> {
    if src.starts_with("data:") {
        return Ok(Source::Data);
    }
    if src.starts_with('/') {
        let (mount, path) =
            crate::vfs::normalize(src).map_err(|e| MediaError::Failed(e.message))?;
        if !MEDIA_MOUNTS.contains(&mount) {
            return Err(MediaError::Failed(format!(
                "{} is not a media folder",
                mount.as_str()
            )));
        }
        return Ok(Source::Vfs { path });
    }
    match url::Url::parse(src) {
        Ok(u) if matches!(u.scheme(), "http" | "https") => Ok(Source::Http(u)),
        _ => Err(MediaError::Failed(
            "not a file path or an http(s) URL".into(),
        )),
    }
}

/// What a refusal's text (after `CapabilityRequired: ` or `CapabilityDenied: `) names, as
/// media shows it (preflight H10): a `net` request's origin (`https://host[:port]`), an `fs`
/// request's VFS path, else the `<verb> <path>` it names.
fn refused_text(what: &str) -> String {
    let named = DenyReason::refused_capability(what);
    let shown = named
        .split_once(' ')
        .and_then(|(_, p)| path::parse(p).ok())
        .and_then(|p| match p.root() {
            Root::Net => p.display_origin(),
            Root::Fs => p.vfs_path().map(str::to_owned),
            _ => None,
        });
    shown.unwrap_or_else(|| named.to_owned())
}

/// What a refusal names ([`refused_text`]).
fn refused(e: CapabilityError) -> MediaError {
    let (CapabilityError::Required(what) | CapabilityError::Denied(what)) = e;
    MediaError::Refused(refused_text(&what))
}

/// What a refusal names ([`refused_text`]), or another egress failure. A media fetch names no
/// tool call, so egress ends a redirect hop's `CapabilityRequired` with its
/// [`NO_CALL_HINT`](crate::egress::NO_CALL_HINT), which is for the agent: it is cut before the
/// request is read.
fn egress_error(e: EgressError) -> MediaError {
    match e {
        EgressError::CapabilityRequired(what) | EgressError::CapabilityDenied(what) => {
            let what = what
                .strip_suffix(crate::egress::NO_CALL_HINT)
                .unwrap_or(&what);
            MediaError::Refused(refused_text(what))
        }
        e => MediaError::Failed(e.to_string()),
    }
}

/// `data:[<type>][;base64],<data>`, decoded (at most [`DATA_BYTES`]).
fn decode_data_url(src: &str) -> Result<Vec<u8>, MediaError> {
    let bad = || MediaError::Failed("not a well-formed data: URL".into());
    let (meta, data) = src["data:".len()..].split_once(',').ok_or_else(bad)?;
    // Each base64 character or `%XX` triple yields at most one byte: refuse the encoding
    // before decoding anything larger than the cap could come from.
    if data.len() as u64 > DATA_BYTES * 3 {
        return Err(MediaError::TooLarge);
    }
    let bytes = if meta.to_ascii_lowercase().ends_with(";base64") {
        let clean: Vec<u8> = data.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        base64::engine::general_purpose::STANDARD
            .decode(clean)
            .map_err(|_| bad())?
    } else {
        percent_decode(data).ok_or_else(bad)?
    };
    if bytes.len() as u64 > DATA_BYTES {
        return Err(MediaError::TooLarge);
    }
    Ok(bytes)
}

fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    Some(out)
}

/// The size limit's error from the VFS, or another read failure.
fn vfs_error(e: crate::vfs::FsError) -> MediaError {
    if e.message.contains("LimitExceeded") {
        MediaError::TooLarge
    } else {
        MediaError::Failed(e.message)
    }
}

/// Decodes and encodes `bytes` again in the converter: `(bytes, index into TYPES)`.
fn reencode(converter: &dyn Converter, bytes: &[u8]) -> Result<(Vec<u8>, usize), MediaError> {
    let limits = ImageLimits {
        max_width: IMAGE_SIDE,
        max_height: IMAGE_SIDE,
        max_bytes: IMAGE_OUT_BASE64,
    };
    let op = Op::Image {
        limits,
        timeout_ms: IMAGE_TIMEOUT.as_millis() as u64,
        reencode: true,
    };
    let out = converter
        .run(op, bytes, image_read_limit(IMAGE_OUT_BASE64), IMAGE_TIMEOUT)
        .map_err(|e| MediaError::Failed(format!("the converter {e}")))?;
    let outcome = decode_image(out, IMAGE_OUT_BASE64 / 4 * 3 + 3)
        .map_err(|e| MediaError::Failed(e.to_string()))?;
    match outcome {
        ImageOutcome::Prepared(p) => {
            let ext = match p.mime {
                ImageType::Png => "png",
                ImageType::Jpeg => "jpg",
                t => {
                    return Err(MediaError::Failed(format!(
                        "the converter wrote {}",
                        t.mime()
                    )))
                }
            };
            Ok((
                p.bytes,
                TYPES.iter().position(|t| t.0 == ext).expect("listed"),
            ))
        }
        ImageOutcome::Refused(Refusal::TooLarge) => Err(MediaError::TooLarge),
        ImageOutcome::Refused(r) => {
            Err(MediaError::Failed(format!("the image was refused: {r:?}")))
        }
    }
}

impl MediaHost {
    /// Stages `src` (see the module docs).
    pub(crate) async fn stage(
        &self,
        src: &str,
        kind: MediaKind,
    ) -> Result<StagedMedia, MediaError> {
        let source = source(src)?;
        // F8: every call, before the cache.
        match &source {
            Source::Vfs { path, .. } => {
                let req = Request::fs(Verb::Read, path).map_err(|e| MediaError::Failed(e.0))?;
                self.broker.authorize(&req, None, None).map_err(refused)?;
            }
            Source::Http(url) => {
                let req = Request::net("GET", url.as_str()).map_err(|e| MediaError::Failed(e.0))?;
                self.broker.authorize(&req, None, None).map_err(refused)?;
            }
            Source::Data => {}
        }
        let class = Class::of(kind);
        // A file's key also names its modification time and size, so an edited file is staged
        // again rather than served stale.
        let mut keyed = src.to_owned();
        if let Source::Vfs { path, .. } = &source {
            let vfs = self.vfs.clone();
            let p = path.clone();
            let (mtime, size) = blocking(move || {
                vfs.file_stamp(&p)
                    .map_err(|e| MediaError::Failed(e.message))
            })
            .await?;
            keyed.push_str(&format!("\0{mtime}\0{size}"));
        }
        let key: String = Sha256::digest(keyed.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let cache = self.cache.clone();
        let k = key.clone();
        if let Some(hit) = blocking(move || Ok(cache.lookup(&k, class))).await? {
            return Ok(hit);
        }
        let _slot = self
            .cache
            .slots
            .acquire()
            .await
            .map_err(|e| MediaError::Failed(e.to_string()))?;
        let bytes = match source {
            Source::Vfs { path, .. } => {
                let vfs = self.vfs.clone();
                let cap = kind.cap();
                blocking(move || vfs.read_bounded(&path, cap).map_err(vfs_error)).await?
            }
            Source::Http(url) => {
                self.fetch(url.as_str(), kind.cap(), self.cache.deadline(kind))
                    .await?
            }
            Source::Data => decode_data_url(src)?,
        };
        let sniffed = sniff(&bytes)?;
        if TYPES[sniffed].2 != class {
            return Err(MediaError::WrongType(format!(
                "{} is not a {}",
                TYPES[sniffed].1,
                if class == Class::Image {
                    "picture"
                } else {
                    "video or audio"
                }
            )));
        }
        let (bytes, t) = if class == Class::Image {
            let _converting = crate::images::SLOTS
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| MediaError::Failed(e.to_string()))?;
            let converter = self.converter.clone();
            blocking(move || reencode(converter.as_ref(), &bytes)).await?
        } else {
            (bytes, sniffed)
        };
        let (ext, mime, _) = TYPES[t];
        let cache = self.cache.clone();
        let len = bytes.len() as u64;
        let path = blocking(move || cache.store(&key, ext, &bytes)).await?;
        Ok(StagedMedia {
            path,
            mime: mime.into(),
            bytes: len,
        })
    }

    /// GETs `url` through the egress's [`PrivateFetch`], at most `cap` bytes of body, all
    /// within `limit` (an open body is aborted at the deadline).
    async fn fetch(&self, url: &str, cap: u64, limit: Duration) -> Result<Vec<u8>, MediaError> {
        let deadline = tokio::time::Instant::now() + limit;
        let late = || MediaError::Failed(format!("the download took over {} s", limit.as_secs()));
        let head = tokio::time::timeout_at(deadline, self.fetch.open(url, "GET"))
            .await
            .map_err(|_| late())?
            .map_err(egress_error)?;
        let id = head.id;
        let length = head.headers.iter().find_map(|(name, value)| {
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<u64>().ok())
                .flatten()
        });
        let ok = (200..300).contains(&head.status);
        if !ok || length.is_some_and(|n| n > cap) {
            self.fetch.abort(id);
            return Err(if ok {
                MediaError::TooLarge
            } else {
                MediaError::Failed(format!("HTTP {}", head.status))
            });
        }
        let mut body = Vec::new();
        loop {
            let chunk = match tokio::time::timeout_at(deadline, self.fetch.read(id)).await {
                Ok(c) => c.map_err(egress_error)?,
                Err(_) => {
                    self.fetch.abort(id);
                    return Err(late());
                }
            };
            let Some(chunk) = chunk else {
                return Ok(body);
            };
            body.extend_from_slice(&chunk);
            if body.len() as u64 > cap {
                self.fetch.abort(id);
                return Err(MediaError::TooLarge);
            }
        }
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, MediaError> + Send + 'static,
) -> Result<T, MediaError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| MediaError::Failed(format!("media task: {e}")))?
}

/// Stages `src` for `kind`: authorizes it on every call (no tool call, no lease, never asks;
/// F8), then reuses `<cache>/media/<sha256(src)>.<ext>` if it exists, else reads, fetches or
/// decodes it, sniffs its type (F7) and, for an image, has the converter encode it again.
pub async fn stage(agent: &Agent, src: &str, kind: MediaKind) -> Result<StagedMedia, MediaError> {
    let host = agent
        .media_host()
        .await
        .map_err(|e| MediaError::Failed(e.to_string()))?;
    host.stage(src, kind).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_by_bytes() {
        let ext = |b: &[u8]| sniff(b).map(|i| TYPES[i].0);
        assert_eq!(ext(b"\x89PNG\r\n\x1a\n...."), Ok("png"));
        assert_eq!(ext(&[0xFF, 0xD8, 0xFF, 0xE0]), Ok("jpg"));
        assert_eq!(ext(b"GIF89a..."), Ok("gif"));
        assert_eq!(ext(b"RIFF\0\0\0\0WEBPVP8 "), Ok("webp"));
        assert_eq!(ext(b"RIFF\0\0\0\0WAVEfmt "), Ok("wav"));
        assert_eq!(ext(b"\0\0\0\x18ftypisom...."), Ok("mp4"));
        assert_eq!(ext(b"\0\0\0\x18ftypM4A ...."), Ok("m4a"));
        assert_eq!(ext(&[0x1A, 0x45, 0xDF, 0xA3, 1]), Ok("webm"));
        assert_eq!(ext(b"OggS\0"), Ok("ogg"));
        assert_eq!(ext(b"ID3\x04"), Ok("mp3"));
        assert_eq!(ext(&[0xFF, 0xFB, 0x90]), Ok("mp3"));
        assert!(
            matches!(sniff(b"#EXTM3U\n#EXT-X-VERSION:3"), Err(MediaError::WrongType(m)) if m.contains("playlist"))
        );
        assert!(matches!(
            sniff(b"<?xml version=\"1.0\"?><MPD"),
            Err(MediaError::WrongType(_))
        ));
        assert!(matches!(sniff(b"<html>"), Err(MediaError::WrongType(_))));
        assert!(matches!(
            sniff(b"\0\0\0\x18ftypheic...."),
            Err(MediaError::WrongType(_))
        ));
    }

    #[test]
    fn data_urls_decode() {
        assert_eq!(
            decode_data_url("data:image/png;base64,aGk=").unwrap(),
            b"hi"
        );
        assert_eq!(decode_data_url("data:,a%20b").unwrap(), b"a b");
        assert!(decode_data_url("data:;base64,!!").is_err());
        assert!(decode_data_url("data:text/plain").is_err());
        assert!(decode_data_url("data:,%4").is_err());
    }

    #[test]
    fn eviction_keeps_newest() {
        let dir = tempfile::tempdir().unwrap();
        let cache = MediaCache::new(dir.path().to_path_buf(), 10);
        let old = cache.store("a", "wav", &[0; 8]).unwrap();
        let t = SystemTime::now() - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(t)
            .unwrap();
        let new = cache.store("b", "wav", &[0; 8]).unwrap();
        assert!(!old.exists());
        assert!(new.exists());
        // Alone over the cap, the file just staged stays.
        let big = cache.store("c", "wav", &[0; 20]).unwrap();
        assert!(big.exists());
    }
}
