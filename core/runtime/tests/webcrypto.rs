//! `crypto.subtle` in the runtime: digest, `importKey`/`exportKey` for public keys, `verify`,
//! HMAC `sign` and AES-GCM, over `ring`. The vectors are in `fixtures/webcrypto/` (see its README).

use std::collections::HashMap;
use std::time::Duration;

use pidroid_runtime::runtime::{RuntimeHandle, RuntimeLimits};
use serde_json::{json, Value};

/// `n` copies of `v`, as a JSON array.
fn rep(v: Value, n: usize) -> Value {
    Value::Array(vec![v; n])
}

const VECTORS: &str = include_str!("fixtures/webcrypto/vectors.json");

/// JS helpers every test body gets: `V` (the vectors), hex conversion, and `err(promise)`,
/// which resolves to the rejection's `name`.
const PRELUDE: &str = r#"
const hex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, "0")).join("");
const unhex = (s) => Uint8Array.from(s.match(/../g) ?? [], (h) => parseInt(h, 16));
const err = async (p) => { try { await p; return "no error"; } catch (e) { return e instanceof DOMException ? e.name : `${e?.name}: ${e?.message}`; } };
const ecdsa = (curve) => ({ name: "ECDSA", namedCurve: curve });
"#;

/// Runs `body` as an async function with the prelude and `V` in scope and returns its JSON.
async fn run(body: &str) -> Value {
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module(
        "m",
        format!("export async function f(){{ const V = {VECTORS}; {PRELUDE} {body} }}"),
    )
    .await
    .unwrap();
    let out = tokio::time::timeout(Duration::from_secs(30), rt.call("m", "f", "[]".into()))
        .await
        .expect("call did not finish within 30 s")
        .unwrap();
    serde_json::from_str(&out.json).unwrap()
}

#[tokio::test]
async fn digest_sha384_and_sha512() {
    let v = run(r#"const e = new TextEncoder().encode("abc");
                   return [hex(await crypto.subtle.digest("SHA-384", e)).slice(0, 16),
                           hex(await crypto.subtle.digest("SHA-512", e)).slice(0, 16),
                           await err(crypto.subtle.digest("SHA-1", e))];"#)
    .await;
    assert_eq!(
        v,
        json!(["cb00753f45a35e8b", "ddaf35a193617aba", "NotSupportedError"])
    );
}

/// Imports `vector`'s key in each of the formats it carries and checks a valid and a tampered
/// signature through every key.
async fn ecdsa_case(name: &str, curve: &str, hash: &str) {
    let v = run(&format!(
        r#"const t = V["{name}"];
           const keys = [
             await crypto.subtle.importKey("spki", unhex(t.spki), ecdsa("{curve}"), true, ["verify"]),
           ];
           if (t.raw) keys.push(await crypto.subtle.importKey("raw", unhex(t.raw), ecdsa("{curve}"), false, ["verify"]));
           if (t.jwk) keys.push(await crypto.subtle.importKey("jwk", t.jwk, ecdsa("{curve}"), true, ["verify"]));
           const alg = {{ name: "ECDSA", hash: "{hash}" }};
           const out = [];
           for (const k of keys) {{
             out.push([
               await crypto.subtle.verify(alg, k, unhex(t.valid.sig), unhex(t.valid.msg)),
               await crypto.subtle.verify(alg, k, unhex(t.invalid.sig), unhex(t.invalid.msg)),
               await crypto.subtle.verify(alg, k, unhex(t.valid.sig), unhex(t.valid.msg + "00")),
               await crypto.subtle.verify(alg, k, unhex(t.valid.sig).slice(1), unhex(t.valid.msg)),
             ]);
           }}
           return {{ n: keys.length, out, spki: hex(await crypto.subtle.exportKey("spki", keys[0])) === t.spki }};"#
    ))
    .await;
    let n = v["n"].as_u64().unwrap() as usize;
    assert!(n >= 1);
    for row in v["out"].as_array().unwrap() {
        assert_eq!(row, &json!([true, false, false, false]), "{name}: {v}");
    }
    assert_eq!(v["spki"], json!(true), "{name} spki round trip");
}

#[tokio::test]
async fn ecdsa_p256_sha256_p1363() {
    ecdsa_case("ecdsa_p256_sha256", "P-256", "SHA-256").await;
}

#[tokio::test]
async fn ecdsa_p384_sha384_p1363() {
    ecdsa_case("ecdsa_p384_sha384", "P-384", "SHA-384").await;
}

#[tokio::test]
async fn ecdsa_cross_hash_pairs() {
    ecdsa_case("ecdsa_p256_sha384", "P-256", "SHA-384").await;
    ecdsa_case("ecdsa_p384_sha256", "P-384", "SHA-256").await;
    // ring has no verifier for SHA-512 on either curve.
    let v = run(r#"const t = V.ecdsa_p256_sha256;
                   const k = await crypto.subtle.importKey("spki", unhex(t.spki), ecdsa("P-256"), true, ["verify"]);
                   return await err(crypto.subtle.verify({ name: "ECDSA", hash: "SHA-512" }, k, unhex(t.valid.sig), unhex(t.valid.msg)));"#)
    .await;
    assert_eq!(v, json!("NotSupportedError"));
}

#[tokio::test]
async fn ed25519_verify() {
    let v = run(r#"const t = V.ed25519, r = V.ed25519_rfc8032_test1;
                   const spki = await crypto.subtle.importKey("spki", unhex(t.spki), "Ed25519", true, ["verify"]);
                   const raw = await crypto.subtle.importKey("raw", unhex(t.raw), { name: "Ed25519" }, true, ["verify"]);
                   const rfc = await crypto.subtle.importKey("raw", unhex(r.pk), "Ed25519", true, ["verify"]);
                   const res = [];
                   for (const k of [spki, raw]) {
                     res.push(await crypto.subtle.verify("Ed25519", k, unhex(t.valid.sig), unhex(t.valid.msg)));
                     res.push(await crypto.subtle.verify("Ed25519", k, unhex(t.invalid.sig), unhex(t.invalid.msg)));
                   }
                   res.push(await crypto.subtle.verify("Ed25519", rfc, unhex(r.sig), unhex(r.msg)));
                   res.push(await crypto.subtle.verify("Ed25519", rfc, unhex(r.sig), new Uint8Array([1])));
                   return { res, spki: hex(await crypto.subtle.exportKey("spki", spki)) === t.spki,
                            algorithm: spki.algorithm };"#)
    .await;
    assert_eq!(v["res"], json!([true, false, true, false, true, false]));
    assert_eq!(v["spki"], json!(true));
    assert_eq!(v["algorithm"], json!({"name": "Ed25519"}));
}

#[tokio::test]
async fn rsa_pkcs1_verify() {
    let v = run(r#"const out = [];
                   for (const n of ["rsa_pkcs1_sha256", "rsa_pkcs1_sha512"]) {
                     const t = V[n];
                     const k = await crypto.subtle.importKey("spki", unhex(t.spki),
                       { name: "RSASSA-PKCS1-v1_5", hash: t.hash }, true, ["verify"]);
                     out.push([
                       await crypto.subtle.verify("RSASSA-PKCS1-v1_5", k, unhex(t.valid.sig), unhex(t.valid.msg)),
                       await crypto.subtle.verify({ name: "RSASSA-PKCS1-v1_5" }, k, unhex(t.invalid.sig), unhex(t.invalid.msg)),
                       await crypto.subtle.verify("RSASSA-PKCS1-v1_5", k, unhex(t.valid.sig), unhex(t.valid.msg + "00")),
                       hex(await crypto.subtle.exportKey("spki", k)) === t.spki,
                       k.algorithm.modulusLength === t.bits,
                       hex(k.algorithm.publicExponent),
                     ]);
                   }
                   return out;"#)
    .await;
    assert_eq!(
        v,
        json!([
            [true, false, false, true, true, "010001"],
            [true, false, false, true, true, "010001"]
        ])
    );
}

#[tokio::test]
async fn rsa_pss_verify_and_salt_lengths() {
    let v = run(r#"const out = [];
                   for (const n of ["rsa_pss_sha384_salt48", "rsa_pss_sha256_salt32"]) {
                     const t = V[n];
                     const k = await crypto.subtle.importKey("spki", unhex(t.spki),
                       { name: "RSA-PSS", hash: t.hash }, true, ["verify"]);
                     const alg = { name: "RSA-PSS", saltLength: t.saltLength };
                     out.push([
                       await crypto.subtle.verify(alg, k, unhex(t.valid.sig), unhex(t.valid.msg)),
                       await crypto.subtle.verify(alg, k, unhex(t.invalid.sig), unhex(t.invalid.msg)),
                       await crypto.subtle.verify(alg, k, unhex(t.valid.sig), unhex(t.valid.msg + "00")),
                       await err(crypto.subtle.verify({ name: "RSA-PSS", saltLength: t.saltLength + 1 }, k, unhex(t.valid.sig), unhex(t.valid.msg))),
                       await err(crypto.subtle.verify({ name: "RSA-PSS", saltLength: 0 }, k, unhex(t.valid.sig), unhex(t.valid.msg))),
                       hex(await crypto.subtle.exportKey("spki", k)) === t.spki,
                     ]);
                   }
                   return out;"#)
    .await;
    let row = json!([
        true,
        false,
        false,
        "NotSupportedError",
        "NotSupportedError",
        true
    ]);
    assert_eq!(v, json!([row, row]));
}

#[tokio::test]
async fn hmac_known_answers() {
    let v = run(r#"const out = {};
                   const r = V.hmac_rfc4231_case2;
                   for (const [hash, tag] of Object.entries(r.tags)) {
                     const k = await crypto.subtle.importKey("raw", unhex(r.key), { name: "HMAC", hash }, false, ["sign", "verify"]);
                     out[hash] = [hex(await crypto.subtle.sign("HMAC", k, unhex(r.msg))) === tag,
                                  await crypto.subtle.verify("HMAC", k, unhex(tag), unhex(r.msg)),
                                  await crypto.subtle.verify("HMAC", k, unhex(tag), unhex(r.msg + "00"))];
                   }
                   // Wycheproof: a valid tag and one with a flipped bit.
                   const w = [];
                   for (const c of V.hmac.cases) {
                     const k = await crypto.subtle.importKey("raw", unhex(c.key), { name: "HMAC", hash: c.hash }, false, ["verify"]);
                     w.push(await crypto.subtle.verify("HMAC", k, unhex(c.tag), unhex(c.msg)) === (c.result === "valid"));
                   }
                   return { out, w };"#)
    .await;
    for hash in ["SHA-256", "SHA-384", "SHA-512"] {
        assert_eq!(v["out"][hash], json!([true, true, false]), "{hash}");
    }
    assert_eq!(v["w"], json!([true, true, true, true, true, true]));
}

#[tokio::test]
async fn aes_gcm_wycheproof_round_trip_and_tamper() {
    let v = run(r#"const out = { wycheproof: [], roundTrip: null, tamper: [] };
                   for (const c of V.aes_gcm.cases) {
                     const k = await crypto.subtle.importKey("raw", unhex(c.key), "AES-GCM", false, ["encrypt", "decrypt"]);
                     const alg = { name: "AES-GCM", iv: unhex(c.iv), additionalData: unhex(c.aad) };
                     const sealed = unhex(c.ct + c.tag);
                     if (c.result === "valid") {
                       out.wycheproof.push([hex(await crypto.subtle.decrypt(alg, k, sealed)) === c.msg,
                                            hex(await crypto.subtle.encrypt(alg, k, unhex(c.msg))) === c.ct + c.tag]);
                     } else {
                       out.wycheproof.push(await err(crypto.subtle.decrypt(alg, k, sealed)));
                     }
                   }
                   const key = await crypto.subtle.importKey("raw", crypto.getRandomValues(new Uint8Array(32)), "AES-GCM", false, ["encrypt", "decrypt"]);
                   const iv = crypto.getRandomValues(new Uint8Array(12));
                   const aad = new TextEncoder().encode("header");
                   const msg = new TextEncoder().encode("attack at dawn");
                   const ct = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv, additionalData: aad }, key, msg));
                   out.roundTrip = [ct.length === msg.length + 16,
                                    new TextDecoder().decode(await crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: aad }, key, ct))];
                   const flip = (i) => { const c = ct.slice(); c[i] ^= 1; return c; };
                   out.tamper.push(await err(crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: aad }, key, flip(0))));
                   out.tamper.push(await err(crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: aad }, key, flip(ct.length - 1))));
                   out.tamper.push(await err(crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: new TextEncoder().encode("Header") }, key, ct)));
                   out.tamper.push(await err(crypto.subtle.decrypt({ name: "AES-GCM", iv, additionalData: aad }, key, ct.slice(0, 8))));
                   out.badIv = await err(crypto.subtle.encrypt({ name: "AES-GCM", iv: new Uint8Array(16) }, key, msg));
                   out.badTag = await err(crypto.subtle.encrypt({ name: "AES-GCM", iv, tagLength: 96 }, key, msg));
                   return out;"#)
    .await;
    assert_eq!(
        v["wycheproof"],
        json!([
            [true, true],
            "OperationError",
            [true, true],
            "OperationError"
        ])
    );
    assert_eq!(v["roundTrip"], json!([true, "attack at dawn"]));
    assert_eq!(v["tamper"], rep(json!("OperationError"), 4));
    assert_eq!(v["badIv"], json!("NotSupportedError"));
    assert_eq!(v["badTag"], json!("NotSupportedError"));
}

#[tokio::test]
async fn spki_export_requires_extractable_public_key() {
    let v = run(r#"const t = V.ecdsa_p256_sha256;
                   const locked = await crypto.subtle.importKey("spki", unhex(t.spki), ecdsa("P-256"), false, ["verify"]);
                   const secret = await crypto.subtle.importKey("raw", new Uint8Array(16), "AES-GCM", true, ["encrypt"]);
                   return [await err(crypto.subtle.exportKey("spki", locked)),
                           await err(crypto.subtle.exportKey("raw", locked)),
                           await err(crypto.subtle.exportKey("spki", secret)),
                           await err(crypto.subtle.exportKey("raw", secret))];"#)
    .await;
    assert_eq!(
        v,
        json!([
            "InvalidAccessError",
            "NotSupportedError",
            "NotSupportedError",
            "NotSupportedError"
        ])
    );
}

#[tokio::test]
async fn malformed_keys_and_usages_are_refused() {
    let v = run(r#"const t = V.ecdsa_p256_sha256, p = V.ecdsa_p384_sha384;
                   const spki = unhex(t.spki);
                   const bad = spki.slice(); bad[bad.length - 70] ^= 0xff; // inside the header
                   return [
                     await err(crypto.subtle.importKey("spki", spki.slice(0, 40), ecdsa("P-256"), true, ["verify"])),
                     await err(crypto.subtle.importKey("spki", new Uint8Array([...spki, 0]), ecdsa("P-256"), true, ["verify"])),
                     await err(crypto.subtle.importKey("spki", unhex(p.spki), ecdsa("P-256"), true, ["verify"])),
                     await err(crypto.subtle.importKey("spki", spki, "Ed25519", true, ["verify"])),
                     await err(crypto.subtle.importKey("spki", spki, { name: "RSA-PSS", hash: "SHA-256" }, true, ["verify"])),
                     await err(crypto.subtle.importKey("raw", unhex(t.raw).slice(1), ecdsa("P-256"), true, ["verify"])),
                     await err(crypto.subtle.importKey("spki", spki, ecdsa("P-256"), true, ["sign"])),
                     await err(crypto.subtle.importKey("raw", new Uint8Array(16), "AES-GCM", true, [])),
                     await err(crypto.subtle.importKey("raw", new Uint8Array(15), "AES-GCM", true, ["encrypt"])),
                     await err(crypto.subtle.importKey("raw", new Uint8Array(24), "AES-GCM", true, ["encrypt"])),
                     await err(crypto.subtle.importKey("raw", new Uint8Array(0), { name: "HMAC", hash: "SHA-256" }, true, ["sign"])),
                     await err(crypto.subtle.importKey("jwk", { ...t.jwk, crv: "P-384" }, ecdsa("P-256"), true, ["verify"])),
                     await err(crypto.subtle.importKey("jwk", { ...t.jwk, x: "AAAA" }, ecdsa("P-256"), true, ["verify"])),
                   ];"#)
    .await;
    assert_eq!(
        v,
        json!([
            "DataError",
            "DataError",
            "DataError",
            "DataError",
            "DataError",
            "DataError",
            "SyntaxError",
            "SyntaxError",
            "DataError",
            "NotSupportedError",
            "DataError",
            "DataError",
            "DataError"
        ])
    );
}

#[tokio::test]
async fn usages_are_enforced() {
    let v = run(r#"const t = V.ecdsa_p256_sha256;
                   const verifyOnly = await crypto.subtle.importKey("raw", new Uint8Array(32), { name: "HMAC", hash: "SHA-256" }, false, ["verify"]);
                   const signOnly = await crypto.subtle.importKey("raw", new Uint8Array(32), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
                   const enc = await crypto.subtle.importKey("raw", new Uint8Array(16), "AES-GCM", false, ["encrypt"]);
                   const none = await crypto.subtle.importKey("spki", unhex(t.spki), ecdsa("P-256"), false, []);
                   const pub = await crypto.subtle.importKey("spki", unhex(t.spki), ecdsa("P-256"), false, ["verify"]);
                   const iv = new Uint8Array(12), m = new Uint8Array(4);
                   return [
                     await err(crypto.subtle.sign("HMAC", verifyOnly, m)),
                     await err(crypto.subtle.verify("HMAC", signOnly, m, m)),
                     await err(crypto.subtle.decrypt({ name: "AES-GCM", iv }, enc, new Uint8Array(32))),
                     await err(crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, none, unhex(t.valid.sig), unhex(t.valid.msg))),
                     // A key of one algorithm does not serve another.
                     await err(crypto.subtle.verify("Ed25519", pub, unhex(t.valid.sig), unhex(t.valid.msg))),
                     await err(crypto.subtle.sign("HMAC", pub, m)),
                     pub.usages.join(), none.usages.length,
                   ];"#)
    .await;
    assert_eq!(
        v,
        json!([
            "InvalidAccessError",
            "InvalidAccessError",
            "InvalidAccessError",
            "InvalidAccessError",
            "InvalidAccessError",
            "InvalidAccessError",
            "verify",
            0
        ])
    );
}

#[tokio::test]
async fn private_key_import_refused() {
    let v = run(r#"const t = V.ecdsa_p256_sha256;
                   const seed = new Uint8Array(48);
                   return [
                     await err(crypto.subtle.importKey("pkcs8", seed, ecdsa("P-256"), true, ["sign"])),
                     await err(crypto.subtle.importKey("pkcs8", seed, "Ed25519", true, ["sign"])),
                     await err(crypto.subtle.importKey("pkcs8", seed, { name: "RSA-PSS", hash: "SHA-256" }, true, ["sign"])),
                     await err(crypto.subtle.importKey("jwk", { ...t.jwk, d: "AAAA" }, ecdsa("P-256"), true, ["sign"])),
                     await err(crypto.subtle.importKey("jwk", { ...t.jwk, d: "AAAA" }, ecdsa("P-256"), true, [])),
                   ];"#)
    .await;
    assert_eq!(v, rep(json!("NotSupportedError"), 5));
}

#[tokio::test]
async fn unsupported_algorithm_rejects() {
    let v = run(r#"const t = V.ecdsa_p256_sha256;
                   const hmac = await crypto.subtle.importKey("raw", new Uint8Array(32), { name: "HMAC", hash: "SHA-256" }, false, ["sign", "verify"]);
                   const pub = await crypto.subtle.importKey("spki", unhex(t.spki), ecdsa("P-256"), true, ["verify"]);
                   const m = new Uint8Array(4);
                   return [
                     await err(crypto.subtle.importKey("raw", new Uint8Array(133), ecdsa("P-521"), true, ["verify"])),
                     await err(crypto.subtle.importKey("jwk", { kty: "EC", crv: "P-521", x: "AA", y: "AA" }, ecdsa("P-521"), true, ["verify"])),
                     await err(crypto.subtle.generateKey(ecdsa("P-256"), true, ["sign", "verify"])),
                     await err(crypto.subtle.generateKey({ name: "AES-GCM", length: 256 }, true, ["encrypt"])),
                     await err(crypto.subtle.deriveKey({ name: "ECDH" }, pub, "AES-GCM", true, ["encrypt"])),
                     await err(crypto.subtle.deriveBits({ name: "ECDH" }, pub, 256)),
                     await err(crypto.subtle.wrapKey("raw", hmac, hmac, "AES-GCM")),
                     await err(crypto.subtle.unwrapKey("raw", m, hmac, "AES-GCM", "AES-GCM", true, ["encrypt"])),
                     await err(crypto.subtle.importKey("raw", m, "PBKDF2", false, ["deriveKey"])),
                     await err(crypto.subtle.importKey("raw", m, { name: "HMAC", hash: "SHA-1" }, false, ["sign"])),
                     await err(crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, pub, m)),
                     await err(crypto.subtle.verify("AES-GCM", pub, m, m)),
                     await err(crypto.subtle.encrypt("RSA-OAEP", pub, m)),
                     await err(crypto.subtle.verify({ name: "ECDSA", hash: "SHA-1" }, pub, m, m)),
                   ];"#)
    .await;
    assert_eq!(v, rep(json!("NotSupportedError"), 14));
}

#[tokio::test]
async fn results_are_promises() {
    let v = run(r#"const k = await crypto.subtle.importKey("raw", new Uint8Array(16), "AES-GCM", false, ["encrypt"]);
                   const m = new Uint8Array(1);
                   const calls = [
                     crypto.subtle.digest("SHA-256", m),
                     crypto.subtle.importKey("raw", m, { name: "HMAC", hash: "SHA-256" }, false, ["sign"]),
                     crypto.subtle.exportKey("spki", k),
                     crypto.subtle.sign("RSA-PSS", k, m),
                     crypto.subtle.verify("Ed25519", k, m, m),
                     crypto.subtle.encrypt({ name: "AES-GCM", iv: new Uint8Array(12) }, k, m),
                     crypto.subtle.decrypt("AES-GCM", k, m),
                     crypto.subtle.generateKey("AES-GCM", true, []),
                   ];
                   const promises = calls.map((c) => c instanceof Promise);
                   await Promise.allSettled(calls);
                   return promises;"#)
    .await;
    assert_eq!(v, rep(json!(true), 8));
}

#[tokio::test]
async fn crypto_key_brand() {
    let v = run(r#"const t = V.ecdsa_p256_sha256;
                   const pub = await crypto.subtle.importKey("spki", unhex(t.spki), ecdsa("P-256"), true, ["verify"]);
                   const aes = await crypto.subtle.importKey("raw", unhex(V.aes_gcm.cases[0].key), "AES-GCM", true, ["encrypt", "decrypt"]);
                   const hmac = await crypto.subtle.importKey("raw", unhex(V.hmac_rfc4231_case2.key), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
                   const ctor = (() => { try { new CryptoKey(); return "constructed"; } catch (e) { return e.constructor.name; } })();
                   const keys = [pub, aes, hmac];
                   return {
                     tags: keys.map((k) => Object.prototype.toString.call(k)),
                     instance: keys.map((k) => k instanceof CryptoKey),
                     ctor,
                     pub: [pub.type, pub.extractable, pub.algorithm, [...pub.usages]],
                     aes: [aes.type, aes.extractable, aes.algorithm, [...aes.usages]],
                     hmac: [hmac.type, hmac.extractable, hmac.algorithm, [...hmac.usages]],
                     // Nothing on the object carries the key: no own properties, nothing to serialize.
                     own: keys.map((k) => [Reflect.ownKeys(k).length, JSON.stringify(k)]),
                     protoKeys: Object.getOwnPropertyNames(CryptoKey.prototype).sort(),
                     usagesCopy: (() => { pub.usages.push("sign"); return [...pub.usages]; })(),
                     fake: await err(crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, Object.create(CryptoKey.prototype), new Uint8Array(64), new Uint8Array(1))),
                     plain: await err(crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, { type: "public" }, new Uint8Array(64), new Uint8Array(1))),
                   };"#)
    .await;
    assert_eq!(v["tags"], rep(json!("[object CryptoKey]"), 3));
    assert_eq!(v["instance"], rep(json!(true), 3));
    assert_eq!(v["ctor"], json!("TypeError"));
    assert_eq!(
        v["pub"],
        json!(["public", true, {"name": "ECDSA", "namedCurve": "P-256"}, ["verify"]])
    );
    assert_eq!(
        v["aes"],
        json!(["secret", true, {"name": "AES-GCM", "length": 128}, ["encrypt", "decrypt"]])
    );
    assert_eq!(
        v["hmac"],
        json!(["secret", false, {"name": "HMAC", "hash": {"name": "SHA-256"}, "length": 32}, ["sign"]])
    );
    assert_eq!(v["own"], rep(json!([0, "{}"]), 3));
    assert_eq!(
        v["protoKeys"],
        json!(["algorithm", "constructor", "extractable", "type", "usages"])
    );
    assert_eq!(v["usagesCopy"], json!(["verify"]));
    assert!(
        v["fake"].as_str().unwrap().starts_with("TypeError"),
        "{}",
        v["fake"]
    );
    assert!(
        v["plain"].as_str().unwrap().starts_with("TypeError"),
        "{}",
        v["plain"]
    );
}
