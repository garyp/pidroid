//! `pidroid:bytes` (`runtime-js/src/pidroid/bytes.ts`) in the real runtime.

use std::collections::HashMap;
use std::io::Write as _;
use std::time::Duration;

use flate2::{write::ZlibEncoder, Compression};
use pidroid_core::runtime::{RuntimeHandle, RuntimeLimits};
use serde_json::{json, Value};

/// Runs `body` as an async function with the module's exports (bound to the extension `x`, and `bind` itself), `hex`
/// and `thrown(f)`, the name and message of what `f` throws. `None` when the module cannot be built here.
async fn run(body: &str) -> Option<Value> {
    let source = format!(
        r#"import {{ bind }} from "./src/pidroid/bytes.ts";
        const {{ Inflater, Hasher, crc32 }} = bind("x");
        const hex = b => [...b].map(x => x.toString(16).padStart(2, "0")).join("");
        const thrown = f => {{ try {{ f(); return "nothing"; }} catch (e) {{ return `${{e.name}}: ${{e.message}}`; }} }};
        const unhex = s => Uint8Array.from(s.match(/../g) ?? [], h => parseInt(h, 16));
        export async function f() {{ {body} }}"#
    );
    let js = pidroid_core::jsbuild::test_support::bundle_module(&source)?;
    let rt = RuntimeHandle::spawn(RuntimeLimits::default(), HashMap::new()).unwrap();
    rt.load_module("t", js).await.unwrap();
    let out = tokio::time::timeout(Duration::from_secs(60), rt.call("t", "f", "[]".into()))
        .await
        .expect("the call ends")
        .unwrap();
    Some(serde_json::from_str(&out.json).unwrap())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn zlib(b: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
    z.write_all(b).unwrap();
    z.finish().unwrap()
}

macro_rules! check {
    ($body:expr, $want:expr) => {
        if let Some(got) = run(&$body).await {
            assert_eq!(got, $want);
        }
    };
}

#[tokio::test]
async fn inflater_reports_what_it_used() {
    let (a, b) = (zlib(b"first"), zlib(b"second stream"));
    let both = hex(&[a.clone(), b.clone()].concat());
    check!(
        format!(
            r#"const all = unhex("{both}"), z = new Inflater(), d = new TextDecoder(), seen = [];
            seen.push(z.used, z.done);
            seen.push(d.decode(z.push(all)), z.used, z.done);
            seen.push(z.push(all, z.used).length, z.used, z.done);
            z.reset();
            seen.push(z.used, z.done);
            seen.push(d.decode(z.push(all, {})), z.used, z.done);
            return seen;"#,
            a.len()
        ),
        json!([
            0,
            false,
            "first",
            a.len(),
            true,
            0,
            0,
            true,
            0,
            false,
            "second stream",
            b.len(),
            true
        ])
    );
}

#[tokio::test]
async fn inflater_takes_any_split() {
    let data: Vec<u8> = (0..100_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8 & 15)
        .collect();
    let digest = {
        use sha2::Digest as _;
        hex(&sha2::Sha256::digest(&data))
    };
    check!(
        format!(
            r#"const z = new Inflater(), h = new Hasher("SHA-256"), all = unhex("{}");
            let p = 0, n = 0, most = 0;
            while (!z.done) {{
                const out = z.push(all, p, Math.min(all.length, p + 1), 7);
                p += z.used;
                n += out.length;
                most = Math.max(most, out.length);
                h.update(out);
            }}
            return [p === all.length, n, most, hex(h.finish())];"#,
            hex(&zlib(&data))
        ),
        json!([true, 100_000, 7, digest])
    );
}

#[tokio::test]
async fn inflater_takes_a_raw_stream() {
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), Compression::default());
    z.write_all(b"raw").unwrap();
    let raw = hex(&z.finish().unwrap());
    check!(
        format!(
            r#"const z = new Inflater("deflate-raw"), out = z.push(unhex("{raw}"));
            z.reset();
            return [new TextDecoder().decode(out), new TextDecoder().decode(z.push(unhex("{raw}"))), z.done];"#
        ),
        json!(["raw", "raw", true])
    );
}

#[tokio::test]
async fn inflater_bounds_one_push() {
    check!(
        format!(
            r#"const z = new Inflater(), all = unhex("{}");
            const big = z.push(all, 0, all.length, 2 ** 30);
            const used = z.used, one = z.push(all, used);
            return [big.length, one.length, z.done];"#,
            hex(&zlib(&vec![0; 64 << 20]))
        ),
        json!([4 << 20, 1 << 20, false])
    );
}

#[tokio::test]
async fn a_bad_stream_throws_until_reset() {
    let good = hex(&zlib(b"good"));
    check!(
        format!(
            r#"const z = new Inflater(), bad = new Uint8Array(40).fill(255), good = unhex("{good}");
            const seen = [thrown(() => z.push(bad)), thrown(() => z.push(good))].map(m => m.startsWith("TypeError: inflate:"));
            z.reset();
            seen.push(new TextDecoder().decode(z.push(good)));
            z.reset();
            good[good.length - 1] ^= 1;
            seen.push(thrown(() => {{ z.push(good); }}).startsWith("TypeError: inflate:"));
            return seen;"#
        ),
        json!([true, true, "good", true])
    );
}

#[tokio::test]
async fn a_cut_off_stream_is_not_done() {
    let cut = zlib(b"cut off here");
    check!(
        format!(
            r#"const z = new Inflater(), some = unhex("{}");
            z.push(some);
            return [z.used, z.push(some, some.length).length, z.used, z.done];"#,
            hex(&cut[..cut.len() - 3])
        ),
        json!([cut.len() - 3, 0, 0, false])
    );
}

#[tokio::test]
async fn ranges_and_misuse_throw() {
    let good = hex(&zlib(b"good"));
    check!(
        format!(
            r#"const z = new Inflater(), good = unhex("{good}"), n = good.length;
            const range = [
                () => z.push(good, 0, n, 0), () => z.push(good, -1), () => z.push(good, 0, n + 1), () => z.push(good, 3, 2),
                () => z.push(good, 0.5), () => z.push(good, 0, n, 1.5), () => z.push(good, 0, n, NaN), () => z.push(good, 0, n, -Infinity),
                () => crc32(good, 0, n + 1), () => crc32(good, 0, n, -1), () => crc32(good, 0, n, 2 ** 32),
            ].map(thrown).filter(m => m !== "RangeError: bad range");
            const gone = new Uint8Array(4);
            gone.buffer.transfer();
            const type = [
                () => z.push(gone, 0, 0), () => z.push("text"), () => z.push([1, 2]), () => z.push(new Uint16Array(2)), () => z.push(undefined),
                () => crc32(gone, 0, 0), () => crc32("a"), () => new Hasher("SHA-1").update(gone), () => new Hasher("SHA-1").update(5),
                () => new Hasher("SHA-1").update(null),
            ].map(thrown).filter(m => !m.startsWith("TypeError: "));
            // A refused call leaves the stream as it was.
            const after = new TextDecoder().decode(z.push(good));
            z.close();
            z.close();
            const h = new Hasher("SHA-1");
            h.finish();
            const closed = [() => z.push(good), () => z.reset(), () => h.update("a"), () => h.finish()].map(thrown);
            const names = [() => new Inflater("gzip"), () => new Inflater(null), () => new Hasher("MD5"), () => new Hasher()].map(thrown)
                .filter(m => !m.startsWith("TypeError: unsupported"));
            return {{ range, type, after, closed, names, used: z.used, done: z.done }};"#
        ),
        json!({"range": [], "type": [], "after": "good", "closed": vec!["TypeError: closed"; 4], "names": [], "used": 0, "done": false})
    );
}

#[tokio::test]
async fn the_65th_inflater_of_an_extension_throws() {
    check!(
        r#"const held = Array.from({ length: 64 }, () => new Inflater());
        const full = thrown(() => new Inflater());
        const other = bind("y");
        const theirs = thrown(() => new other.Inflater());
        // Another binding of the same extension shares its count.
        const again = bind("x");
        const same = thrown(() => new again.Inflater());
        held[3].close();
        const room = thrown(() => held.push(new Inflater()));
        return [full, theirs, same, room, thrown(() => new Inflater())];"#,
        json!([
            "RangeError: too many open inflaters",
            "nothing",
            "RangeError: too many open inflaters",
            "nothing",
            "RangeError: too many open inflaters"
        ])
    );
}

#[tokio::test]
async fn the_runtime_has_a_total_of_its_own() {
    check!(
        r#"const held = [];
        const full = thrown(() => { for (let i = 0; i < 1000; i++) { const { Inflater } = bind(`made-up-${i}`); held.push(new Inflater()); } });
        return [held.length, full];"#,
        json!([256, "RangeError: too many open inflaters"])
    );
}

#[tokio::test]
async fn dropped_inflaters_make_room() {
    check!(
        format!(
            r#"let n = 0;
            for (let i = 0; i < 1000; i++) {{ const z = new Inflater(); n += z.push(unhex("{}")).length; }}
            return n;"#,
            hex(&zlib(b"x"))
        ),
        json!(1000)
    );
}

#[tokio::test]
async fn hasher_matches_known_digests() {
    let (sha1, sha256) = (
        "a9993e364706816aba3e25717850c26c9cd0d89d",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    );
    check!(
        r#"const abc = a => [
            hex(new Hasher(a).update("a").update(new Uint8Array([98, 99])).finish()),
            hex(new Hasher(a).update(Uint8Array.of(0, 97, 98, 99, 0).subarray(1, 4)).finish()),
            hex(new Hasher(a).update("abc").update("").finish())];
        const utf8 = s => hex(new Hasher("SHA-256").update(s).finish()) === hex(new Hasher("SHA-256").update(new TextEncoder().encode(s)).finish());
        return [abc("SHA-1"), abc("SHA-256"), utf8("é😀"), utf8("a\ud800b")];"#,
        json!([vec![sha1; 3], vec![sha256; 3], true, true])
    );
}

#[tokio::test]
async fn crc32_goes_on_from_a_seed() {
    check!(
        r#"const d = new TextEncoder().encode("123456789");
        return [crc32(d), crc32(d, 4, 9, crc32(d, 0, 4)), crc32(d, 0, 0), crc32(d, 9, 9, 7)];"#,
        json!([0xcbf4_3926_u32, 0xcbf4_3926_u32, 0, 7])
    );
}
