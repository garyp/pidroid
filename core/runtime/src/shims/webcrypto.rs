//! Natives behind `crypto.subtle` (globals.js), over `aws-lc-rs`.
//!
//! Key material stays here. JS holds only a `u32` handle per `CryptoKey`, in a table private to
//! the context; no native returns secret bytes, and the one export is a public key's SPKI.
//!
//! Errors reach JS as `Error`s whose message is `<DOMException name>: <text>`, which globals.js
//! turns into a `DOMException`.
//!
//! [`parse_spki`] reads the DER of the few key types the subset
//! takes (EC P-256 and P-384, RSA, Ed25519). It checks structure and the algorithm OIDs, and
//! leaves the point and the modulus to aws-lc-rs, which rejects bad ones at verify time.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use aws_lc_rs::{aead, hmac, signature};
use rquickjs::{Ctx, Exception, Function, Object, TypedArray};

use super::natives::bytes_arg;

/// Smallest and largest RSA modulus `aws-lc-rs` verifies.
const RSA_MIN_BITS: usize = 2048;
const RSA_MAX_BITS: usize = 8192;

const OID_EC_PUBLIC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
const OID_P384: &[u8] = &[0x2B, 0x81, 0x04, 0x00, 0x22];
const OID_RSA_ENCRYPTION: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];
const OID_ED25519: &[u8] = &[0x2B, 0x65, 0x70];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Curve {
    P256,
    P384,
}

impl Curve {
    fn name(self) -> &'static str {
        match self {
            Curve::P256 => "P-256",
            Curve::P384 => "P-384",
        }
    }
    fn coordinate_len(self) -> usize {
        match self {
            Curve::P256 => 32,
            Curve::P384 => 48,
        }
    }
    fn oid(self) -> &'static [u8] {
        match self {
            Curve::P256 => OID_P256,
            Curve::P384 => OID_P384,
        }
    }
    fn parse(name: &str) -> Option<Curve> {
        match name {
            "P-256" => Some(Curve::P256),
            "P-384" => Some(Curve::P384),
            _ => None,
        }
    }
}

enum Key {
    /// An uncompressed point, `0x04 || x || y`.
    Ec {
        curve: Curve,
        point: Vec<u8>,
    },
    /// The `RSAPublicKey` DER, with the modulus size and the public exponent (big-endian).
    Rsa {
        der: Vec<u8>,
        bits: usize,
        exponent: Vec<u8>,
    },
    Ed25519([u8; 32]),
    /// An HMAC or AES-GCM key.
    Secret(Vec<u8>),
}

/// What a key was imported for. The operations check it, so a key serves only the algorithm, hash
/// and usages it was created with, whatever a caller of the natives asks for.
struct Bind {
    algorithm: String,
    /// The hash an HMAC or RSA key is bound to; empty for the others.
    hash: String,
    usages: Vec<String>,
}

struct Entry {
    key: Key,
    bind: Bind,
}

impl Entry {
    /// The key if it is bound to `algorithm` and allows `usage`.
    fn check(&self, algorithm: &str, usage: &str) -> R<&Key> {
        if self.bind.algorithm != algorithm || !self.bind.usages.iter().any(|u| u == usage) {
            return Err(err(
                "InvalidAccessError",
                format!("the key does not allow {usage} with {algorithm}"),
            ));
        }
        Ok(&self.key)
    }

    fn check_hash(&self, hash: &str) -> R<()> {
        if self.bind.hash == hash {
            Ok(())
        } else {
            Err(err(
                "InvalidAccessError",
                "the key is bound to another hash",
            ))
        }
    }
}

/// Handles are random 53-bit numbers (exact in a JS number), so one key's handle cannot be
/// guessed from another's.
const HANDLE_MASK: u64 = (1 << 53) - 1;

#[derive(Default)]
struct Store {
    keys: HashMap<u64, Arc<Entry>>,
}

type Keys = Arc<Mutex<Store>>;

struct CryptoError {
    name: &'static str,
    message: String,
}

type R<T> = Result<T, CryptoError>;

fn err(name: &'static str, message: impl Into<String>) -> CryptoError {
    CryptoError {
        name,
        message: message.into(),
    }
}

fn data_err(message: &str) -> CryptoError {
    err("DataError", message)
}

fn js<T>(ctx: &Ctx<'_>, r: R<T>) -> rquickjs::Result<T> {
    r.map_err(|e| Exception::throw_message(ctx, &format!("{}: {}", e.name, e.message)))
}

fn insert(keys: &Keys, key: Key, bind: Bind) -> R<f64> {
    let mut s = keys.lock().unwrap();
    for _ in 0..8 {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b)
            .map_err(|e| err("OperationError", format!("no randomness: {e}")))?;
        let id = u64::from_le_bytes(b) & HANDLE_MASK;
        if id != 0 && !s.keys.contains_key(&id) {
            s.keys.insert(id, Arc::new(Entry { key, bind }));
            return Ok(id as f64);
        }
    }
    Err(err("OperationError", "could not allocate a key handle"))
}

/// The table index of a handle a native was given (a JS number).
fn handle_id(handle: f64) -> u64 {
    if handle.is_finite() && handle >= 1.0 && handle <= HANDLE_MASK as f64 {
        handle as u64
    } else {
        0
    }
}

fn lookup(keys: &Keys, handle: f64) -> R<Arc<Entry>> {
    keys.lock()
        .unwrap()
        .keys
        .get(&handle_id(handle))
        .cloned()
        .ok_or_else(|| err("InvalidAccessError", "the key was released"))
}

// ---- DER ----

/// One TLV with a single-byte tag: `(tag, content, rest)`.
fn read_tlv(buf: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *buf.first()?;
    let first = *buf.get(1)?;
    let (len, header) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let n = (first & 0x7F) as usize;
        if n == 0 || n > 3 || *buf.get(2)? == 0 {
            return None;
        }
        let mut len = 0usize;
        for i in 0..n {
            len = (len << 8) | *buf.get(2 + i)? as usize;
        }
        // DER uses the short form for every length below 0x80.
        if len < 0x80 {
            return None;
        }
        (len, 2 + n)
    };
    let end = header.checked_add(len)?;
    Some((tag, buf.get(header..end)?, buf.get(end..)?))
}

/// The content and the rest of a TLV that must have `tag`.
fn expect(buf: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (t, content, rest) = read_tlv(buf)?;
    (t == tag).then_some((content, rest))
}

fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let n = content.len();
    let mut v = vec![tag];
    match n {
        0..=0x7F => v.push(n as u8),
        0x80..=0xFF => v.extend([0x81, n as u8]),
        0x100..=0xFFFF => v.extend([0x82, (n >> 8) as u8, n as u8]),
        _ => v.extend([0x83, (n >> 16) as u8, (n >> 8) as u8, n as u8]),
    }
    v.extend_from_slice(content);
    v
}

/// A DER INTEGER for the unsigned big-endian `n`.
fn der_uint(n: &[u8]) -> Vec<u8> {
    let n = match n.iter().position(|&b| b != 0) {
        Some(i) => &n[i..],
        None => &[0],
    };
    let mut body = Vec::with_capacity(n.len() + 1);
    if n[0] & 0x80 != 0 {
        body.push(0);
    }
    body.extend_from_slice(n);
    tlv(0x02, &body)
}

/// The DER `ECDSA-Sig-Value` for an IEEE P1363 signature (`r || s`).
fn p1363_to_der(sig: &[u8]) -> Vec<u8> {
    let (r, s) = sig.split_at(sig.len() / 2);
    let mut body = der_uint(r);
    body.extend(der_uint(s));
    tlv(0x30, &body)
}

fn spki(algorithm: Vec<u8>, key: &[u8]) -> Vec<u8> {
    let mut bits = vec![0u8];
    bits.extend_from_slice(key);
    let mut body = tlv(0x30, &algorithm);
    body.extend(tlv(0x03, &bits));
    tlv(0x30, &body)
}

fn encode_spki(key: &Key) -> R<Vec<u8>> {
    Ok(match key {
        Key::Ec { curve, point } => {
            let mut alg = tlv(0x06, OID_EC_PUBLIC_KEY);
            alg.extend(tlv(0x06, curve.oid()));
            spki(alg, point)
        }
        Key::Rsa { der, .. } => {
            let mut alg = tlv(0x06, OID_RSA_ENCRYPTION);
            alg.extend([0x05, 0x00]);
            spki(alg, der)
        }
        Key::Ed25519(pk) => spki(tlv(0x06, OID_ED25519), pk),
        Key::Secret(_) => return Err(err("InvalidAccessError", "a secret key has no SPKI")),
    })
}

/// A parsed `SubjectPublicKeyInfo` of one of the supported key types.
fn parse_spki(der: &[u8]) -> R<Key> {
    let bad = || data_err("invalid SubjectPublicKeyInfo");
    let (info, rest) = expect(der, 0x30).ok_or_else(bad)?;
    if !rest.is_empty() {
        return Err(bad());
    }
    let (alg, rest) = expect(info, 0x30).ok_or_else(bad)?;
    let (bits, rest) = expect(rest, 0x03).ok_or_else(bad)?;
    if !rest.is_empty() || bits.first() != Some(&0) {
        return Err(bad());
    }
    let key = &bits[1..];
    let (oid, params) = expect(alg, 0x06).ok_or_else(bad)?;
    match oid {
        OID_EC_PUBLIC_KEY => {
            let (curve_oid, rest) = expect(params, 0x06).ok_or_else(bad)?;
            if !rest.is_empty() {
                return Err(bad());
            }
            let curve = match curve_oid {
                OID_P256 => Curve::P256,
                OID_P384 => Curve::P384,
                // P-521 and any other curve: not the curve the caller asked for, which is P-256 or P-384.
                _ => return Err(data_err("unsupported elliptic curve")),
            };
            ec_point(curve, key)
        }
        OID_RSA_ENCRYPTION => {
            if params != [0x05, 0x00] {
                return Err(bad());
            }
            parse_rsa(key)
        }
        OID_ED25519 => {
            if !params.is_empty() {
                return Err(bad());
            }
            ed25519(key)
        }
        _ => Err(data_err("unsupported public key algorithm")),
    }
}

fn parse_rsa(der: &[u8]) -> R<Key> {
    let bad = || data_err("invalid RSAPublicKey");
    let (seq, rest) = expect(der, 0x30).ok_or_else(bad)?;
    if !rest.is_empty() {
        return Err(bad());
    }
    let (n, rest) = expect(seq, 0x02).ok_or_else(bad)?;
    let (e, rest) = expect(rest, 0x02).ok_or_else(bad)?;
    if !rest.is_empty() || n.first().is_none_or(|b| b & 0x80 != 0) || e.is_empty() {
        return Err(bad());
    }
    let n = if n[0] == 0 { &n[1..] } else { n };
    let Some(&top) = n.first() else {
        return Err(bad());
    };
    let bits = (n.len() - 1) * 8 + (8 - top.leading_zeros() as usize);
    if !(RSA_MIN_BITS..=RSA_MAX_BITS).contains(&bits) {
        return Err(err(
            "NotSupportedError",
            format!("RSA keys of {bits} bits are not supported (2048 to 8192)"),
        ));
    }
    let e = match e.iter().position(|&b| b != 0) {
        Some(i) => e[i..].to_vec(),
        None => return Err(bad()),
    };
    Ok(Key::Rsa {
        der: der.to_vec(),
        bits,
        exponent: e,
    })
}

fn ec_point(curve: Curve, point: &[u8]) -> R<Key> {
    if point.len() != 1 + 2 * curve.coordinate_len() || point[0] != 0x04 {
        return Err(data_err("expected an uncompressed elliptic curve point"));
    }
    Ok(Key::Ec {
        curve,
        point: point.to_vec(),
    })
}

fn ed25519(bytes: &[u8]) -> R<Key> {
    let pk: [u8; 32] = bytes
        .try_into()
        .map_err(|_| data_err("an Ed25519 public key is 32 bytes"))?;
    Ok(Key::Ed25519(pk))
}

// ---- operations ----

fn digest_len(hash: &str) -> R<usize> {
    match hash {
        "SHA-256" => Ok(32),
        "SHA-384" => Ok(48),
        "SHA-512" => Ok(64),
        _ => Err(err("NotSupportedError", format!("unsupported hash {hash}"))),
    }
}

fn verify(key: &Key, scheme: &str, hash: &str, salt: i64, sig: &[u8], data: &[u8]) -> R<bool> {
    let mismatch = || err("InvalidAccessError", "the key does not fit the algorithm");
    match (scheme, key) {
        ("ECDSA", Key::Ec { curve, point }) => {
            // WebCrypto signatures are IEEE P1363. aws-lc-rs checks that form only for a curve with
            // its own hash; the other two pairs go through its DER verifiers.
            let (alg, der): (&'static dyn signature::VerificationAlgorithm, bool) =
                match (curve, hash) {
                    (Curve::P256, "SHA-256") => (&signature::ECDSA_P256_SHA256_FIXED, false),
                    (Curve::P384, "SHA-384") => (&signature::ECDSA_P384_SHA384_FIXED, false),
                    (Curve::P256, "SHA-384") => (&signature::ECDSA_P256_SHA384_ASN1, true),
                    (Curve::P384, "SHA-256") => (&signature::ECDSA_P384_SHA256_ASN1, true),
                    _ => {
                        return Err(err(
                            "NotSupportedError",
                            format!("ECDSA {} with {hash} is not supported", curve.name()),
                        ))
                    }
                };
            if sig.len() != 2 * curve.coordinate_len() {
                return Ok(false);
            }
            let sig = if der { p1363_to_der(sig) } else { sig.to_vec() };
            Ok(signature::UnparsedPublicKey::new(alg, point)
                .verify(data, &sig)
                .is_ok())
        }
        ("RSASSA-PKCS1-v1_5", Key::Rsa { der, .. }) => {
            let alg: &'static signature::RsaParameters = match hash {
                "SHA-256" => &signature::RSA_PKCS1_2048_8192_SHA256,
                "SHA-384" => &signature::RSA_PKCS1_2048_8192_SHA384,
                "SHA-512" => &signature::RSA_PKCS1_2048_8192_SHA512,
                _ => return Err(err("NotSupportedError", format!("unsupported hash {hash}"))),
            };
            Ok(signature::UnparsedPublicKey::new(alg, der)
                .verify(data, sig)
                .is_ok())
        }
        ("RSA-PSS", Key::Rsa { der, .. }) => {
            // aws-lc-rs verifies PSS with a salt as long as the digest and MGF1 over the same hash.
            let len = digest_len(hash)?;
            if usize::try_from(salt) != Ok(len) {
                return Err(err(
                    "NotSupportedError",
                    format!("RSA-PSS salt length must equal the {len}-byte digest, got {salt}"),
                ));
            }
            let alg: &'static signature::RsaParameters = match hash {
                "SHA-256" => &signature::RSA_PSS_2048_8192_SHA256,
                "SHA-384" => &signature::RSA_PSS_2048_8192_SHA384,
                _ => &signature::RSA_PSS_2048_8192_SHA512,
            };
            Ok(signature::UnparsedPublicKey::new(alg, der)
                .verify(data, sig)
                .is_ok())
        }
        ("Ed25519", Key::Ed25519(pk)) => {
            Ok(signature::UnparsedPublicKey::new(&signature::ED25519, pk)
                .verify(data, sig)
                .is_ok())
        }
        ("HMAC", Key::Secret(k)) => {
            let key = hmac::Key::new(hmac_alg(hash)?, k);
            Ok(hmac::verify(&key, data, sig).is_ok())
        }
        _ => Err(mismatch()),
    }
}

fn hmac_alg(hash: &str) -> R<hmac::Algorithm> {
    match hash {
        "SHA-256" => Ok(hmac::HMAC_SHA256),
        "SHA-384" => Ok(hmac::HMAC_SHA384),
        "SHA-512" => Ok(hmac::HMAC_SHA512),
        _ => Err(err("NotSupportedError", format!("unsupported hash {hash}"))),
    }
}

fn aes_key(key: &Key) -> R<aead::LessSafeKey> {
    let Key::Secret(k) = key else {
        return Err(err("InvalidAccessError", "not a secret key"));
    };
    let alg = match k.len() {
        16 => &aead::AES_128_GCM,
        32 => &aead::AES_256_GCM,
        _ => return Err(err("OperationError", "AES-GCM keys are 128 or 256 bits")),
    };
    let unbound = aead::UnboundKey::new(alg, k)
        .map_err(|_| err("OperationError", "the AES key was refused"))?;
    Ok(aead::LessSafeKey::new(unbound))
}

fn aes_gcm(key: &Key, encrypt: bool, iv: &[u8], aad: &[u8], data: &[u8]) -> R<Vec<u8>> {
    let key = aes_key(key)?;
    let nonce = aead::Nonce::try_assume_unique_for_key(iv)
        .map_err(|_| err("OperationError", "AES-GCM takes a 12-byte iv"))?;
    let mut buf = data.to_vec();
    if encrypt {
        key.seal_in_place_append_tag(nonce, aead::Aad::from(aad), &mut buf)
            .map_err(|_| err("OperationError", "encryption failed"))?;
        Ok(buf)
    } else {
        let plain = key
            .open_in_place(nonce, aead::Aad::from(aad), &mut buf)
            .map_err(|_| err("OperationError", "decryption failed"))?;
        let n = plain.len();
        buf.truncate(n);
        Ok(buf)
    }
}

// ---- installation ----

fn key_info<'js>(ctx: &Ctx<'js>, key: &Key) -> rquickjs::Result<Object<'js>> {
    let o = Object::new(ctx.clone())?;
    match key {
        Key::Ec { curve, .. } => {
            o.set("kind", "EC")?;
            o.set("curve", curve.name())?;
        }
        Key::Rsa { bits, exponent, .. } => {
            o.set("kind", "RSA")?;
            o.set("bits", *bits as u32)?;
            o.set(
                "exponent",
                TypedArray::new_copy(ctx.clone(), exponent.clone())?,
            )?;
        }
        Key::Ed25519(_) => o.set("kind", "Ed25519")?,
        Key::Secret(_) => o.set("kind", "secret")?,
    }
    Ok(o)
}

fn imported<'js>(
    ctx: &Ctx<'js>,
    keys: &Keys,
    key: R<Key>,
    bind: Bind,
) -> rquickjs::Result<Object<'js>> {
    let key = js(ctx, key)?;
    // `key_info` reads the key before the table takes it.
    let info = key_info(ctx, &key)?;
    info.set("handle", js(ctx, insert(keys, key, bind))?)?;
    Ok(info)
}

pub(super) fn install<'js>(ctx: &Ctx<'js>, n: &Object<'js>) -> rquickjs::Result<()> {
    let keys: Keys = Arc::default();

    let k = keys.clone();
    n.set(
        "cryptoImportSpki",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  der: TypedArray<'js, u8>,
                  algorithm: String,
                  hash: String,
                  usages: Vec<String>| {
                let der = bytes_arg(&ctx, &der)?;
                let bind = Bind {
                    algorithm,
                    hash,
                    usages,
                };
                imported(&ctx, &k, parse_spki(&der), bind)
            },
        )?,
    )?;

    let k = keys.clone();
    n.set(
        "cryptoImportPoint",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  curve: String,
                  point: TypedArray<'js, u8>,
                  algorithm: String,
                  usages: Vec<String>| {
                let point = bytes_arg(&ctx, &point)?;
                let bind = Bind {
                    algorithm,
                    hash: String::new(),
                    usages,
                };
                let key = Curve::parse(&curve)
                    .ok_or_else(|| err("NotSupportedError", format!("unsupported curve {curve}")))
                    .and_then(|c| ec_point(c, &point));
                imported(&ctx, &k, key, bind)
            },
        )?,
    )?;

    let k = keys.clone();
    n.set(
        "cryptoImportEd25519",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, raw: TypedArray<'js, u8>, usages: Vec<String>| {
                let raw = bytes_arg(&ctx, &raw)?;
                let bind = Bind {
                    algorithm: "Ed25519".into(),
                    hash: String::new(),
                    usages,
                };
                imported(&ctx, &k, ed25519(&raw), bind)
            },
        )?,
    )?;

    let k = keys.clone();
    n.set(
        "cryptoImportSecret",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  raw: TypedArray<'js, u8>,
                  algorithm: String,
                  hash: String,
                  usages: Vec<String>| {
                let raw = bytes_arg(&ctx, &raw)?;
                let bind = Bind {
                    algorithm,
                    hash,
                    usages,
                };
                js(&ctx, insert(&k, Key::Secret(raw), bind))
            },
        )?,
    )?;

    let k = keys.clone();
    n.set(
        "cryptoExportSpki",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, handle: f64| -> rquickjs::Result<TypedArray<'js, u8>> {
                let der = js(&ctx, lookup(&k, handle).and_then(|e| encode_spki(&e.key)))?;
                TypedArray::new_copy(ctx, der)
            },
        )?,
    )?;

    let k = keys.clone();
    n.set(
        "cryptoVerify",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  handle: f64,
                  scheme: String,
                  hash: String,
                  salt: f64,
                  sig: TypedArray<'js, u8>,
                  data: TypedArray<'js, u8>|
                  -> rquickjs::Result<bool> {
                let sig = bytes_arg(&ctx, &sig)?;
                let data = bytes_arg(&ctx, &data)?;
                let salt = if salt.is_finite() { salt as i64 } else { -1 };
                js(
                    &ctx,
                    lookup(&k, handle).and_then(|e| {
                        let key = e.check(&scheme, "verify")?;
                        if matches!(scheme.as_str(), "HMAC" | "RSASSA-PKCS1-v1_5" | "RSA-PSS") {
                            e.check_hash(&hash)?;
                        }
                        verify(key, &scheme, &hash, salt, &sig, &data)
                    }),
                )
            },
        )?,
    )?;

    let k = keys.clone();
    n.set(
        "cryptoHmacSign",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  handle: f64,
                  hash: String,
                  data: TypedArray<'js, u8>|
                  -> rquickjs::Result<TypedArray<'js, u8>> {
                let data = bytes_arg(&ctx, &data)?;
                let tag = js(
                    &ctx,
                    lookup(&k, handle).and_then(|e| match e.check("HMAC", "sign")? {
                        Key::Secret(secret) => {
                            e.check_hash(&hash)?;
                            let key = hmac::Key::new(hmac_alg(&hash)?, secret);
                            Ok(hmac::sign(&key, &data).as_ref().to_vec())
                        }
                        _ => Err(err("InvalidAccessError", "not a secret key")),
                    }),
                )?;
                TypedArray::new_copy(ctx, tag)
            },
        )?,
    )?;

    let k = keys.clone();
    n.set(
        "cryptoAesGcm",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>,
                  handle: f64,
                  encrypt: bool,
                  iv: TypedArray<'js, u8>,
                  aad: TypedArray<'js, u8>,
                  data: TypedArray<'js, u8>|
                  -> rquickjs::Result<TypedArray<'js, u8>> {
                let iv = bytes_arg(&ctx, &iv)?;
                let aad = bytes_arg(&ctx, &aad)?;
                let data = bytes_arg(&ctx, &data)?;
                let out = js(
                    &ctx,
                    lookup(&k, handle).and_then(|e| {
                        let key =
                            e.check("AES-GCM", if encrypt { "encrypt" } else { "decrypt" })?;
                        aes_gcm(key, encrypt, &iv, &aad, &data)
                    }),
                )?;
                TypedArray::new_copy(ctx, out)
            },
        )?,
    )?;

    // The synchronous pair behind `node:crypto`'s ECDSA P-256 `verify`: no key table, the caller
    // holds the public point.
    n.set(
        "p256PointFromSpki",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, der: TypedArray<'js, u8>| -> rquickjs::Result<TypedArray<'js, u8>> {
                let der = bytes_arg(&ctx, &der)?;
                let point = js(
                    &ctx,
                    parse_spki(&der).and_then(|k| match k {
                        Key::Ec {
                            curve: Curve::P256,
                            point,
                        } => Ok(point),
                        _ => Err(data_err("expected an ECDSA P-256 public key")),
                    }),
                )?;
                TypedArray::new_copy(ctx, point)
            },
        )?,
    )?;
    n.set(
        "p256VerifyDer",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>,
             point: TypedArray<'js, u8>,
             data: TypedArray<'js, u8>,
             sig: TypedArray<'js, u8>|
             -> rquickjs::Result<bool> {
                let point = bytes_arg(&ctx, &point)?;
                let data = bytes_arg(&ctx, &data)?;
                let sig = bytes_arg(&ctx, &sig)?;
                js(
                    &ctx,
                    ec_point(Curve::P256, &point).map(|_| {
                        signature::UnparsedPublicKey::new(
                            &signature::ECDSA_P256_SHA256_ASN1,
                            &point,
                        )
                        .verify(&data, &sig)
                        .is_ok()
                    }),
                )
            },
        )?,
    )?;

    let k = keys;
    n.set(
        "cryptoFree",
        Function::new(ctx.clone(), move |handle: f64| {
            k.lock().unwrap().keys.remove(&handle_id(handle));
        })?,
    )?;
    Ok(())
}
