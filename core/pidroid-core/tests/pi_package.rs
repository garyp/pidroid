//! Plan 2f Task 6: reading a Pi package (`npm pack`'s `.tgz`, or a `.zip`) in memory and
//! resolving its skills and prompts as pi-coding-agent 1.8.0 does (`package-manager.js`
//! `collectPackageResources`). Files outside the resolved roots are never read (C1); a bad item
//! is skipped with the plan's Copy text (C2, Decision 15); whole-archive caps refuse the package.

use std::io::{Cursor, Read, Write};

use flate2::write::GzEncoder;
use flate2::Compression;
use pidroid_core::pi_package::{
    read_import, Import, ImportRefusal, PackageRead, MAX_IMPORT_PACKAGE_BYTES,
};
use serde_json::{json, Value};
use tar::{EntryType, Header};
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

// ---------------------------------------------------------------- archive builders

/// One tar entry: a raw name (bytes, set as written), a type and the data.
struct T {
    name: Vec<u8>,
    kind: EntryType,
    data: Vec<u8>,
    link: &'static str,
}

fn file(name: &str, data: impl Into<Vec<u8>>) -> T {
    T {
        name: name.as_bytes().to_vec(),
        kind: EntryType::Regular,
        data: data.into(),
        link: "",
    }
}

fn special(name: &str, kind: EntryType, link: &'static str) -> T {
    T {
        name: name.as_bytes().to_vec(),
        kind,
        data: Vec::new(),
        link,
    }
}

/// A GNU header whose name is exactly `name` (at most 100 bytes): `Builder::append_data`
/// would refuse `..` and rewrite odd names, so the bytes are set directly.
fn header(name: &[u8], kind: EntryType, size: u64, link: &str) -> Header {
    assert!(name.len() <= 100, "test names fit the old header");
    let mut h = Header::new_gnu();
    h.as_old_mut().name[..name.len()].copy_from_slice(name);
    h.set_entry_type(kind);
    h.set_size(size);
    h.set_mode(0o644);
    if !link.is_empty() {
        h.as_old_mut().linkname[..link.len()].copy_from_slice(link.as_bytes());
    }
    h.set_cksum();
    h
}

fn tgz(entries: Vec<T>) -> Vec<u8> {
    let mut b = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    for e in entries {
        let h = header(&e.name, e.kind, e.data.len() as u64, e.link);
        b.append(&h, &e.data[..]).unwrap();
    }
    b.into_inner().unwrap().finish().unwrap()
}

/// A zip of `entries` (a name ending `/` is a directory), deflated.
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, bytes) in entries {
        if let Some(dir) = name.strip_suffix('/') {
            w.add_directory(dir, opts).unwrap();
        } else {
            w.start_file(*name, opts).unwrap();
            w.write_all(bytes).unwrap();
        }
    }
    w.finish().unwrap().into_inner()
}

/// Replaces every occurrence of `from` with `to` (same length) in `zip`: names the writer
/// would not take.
fn renamed(mut zip: Vec<u8>, from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut i = 0;
    let mut n = 0;
    while i + from.len() <= zip.len() {
        if &zip[i..i + from.len()] == from {
            zip[i..i + from.len()].copy_from_slice(to);
            n += 1;
        }
        i += 1;
    }
    assert!(n >= 2, "local and central names");
    zip
}

/// Positions of the local header and the central directory header of the entry named `name`.
fn headers_of(zip: &[u8], name: &[u8]) -> (usize, usize) {
    let mut local = None;
    let mut central = None;
    for i in 0..zip.len().saturating_sub(46) {
        if zip[i..i + 4] == [0x50, 0x4b, 0x03, 0x04] {
            let n = u16::from_le_bytes([zip[i + 26], zip[i + 27]]) as usize;
            if zip.get(i + 30..i + 30 + n) == Some(name) {
                local = Some(i);
            }
        }
        if zip[i..i + 4] == [0x50, 0x4b, 0x01, 0x02] {
            let n = u16::from_le_bytes([zip[i + 28], zip[i + 29]]) as usize;
            if zip.get(i + 46..i + 46 + n) == Some(name) {
                central = Some(i);
            }
        }
    }
    (local.unwrap(), central.unwrap())
}

/// Marks the entry `name` encrypted (general purpose flag bit 0, in both headers).
fn encrypted(mut zip: Vec<u8>, name: &str) -> Vec<u8> {
    let (local, central) = headers_of(&zip, name.as_bytes());
    zip[local + 6] |= 1;
    zip[central + 8] |= 1;
    zip
}

/// Sets the uncompressed size both headers record for `name` to `size`.
fn lie_about_size(mut zip: Vec<u8>, name: &str, size: u32) -> Vec<u8> {
    let (local, central) = headers_of(&zip, name.as_bytes());
    zip[local + 22..local + 26].copy_from_slice(&size.to_le_bytes());
    zip[central + 24..central + 28].copy_from_slice(&size.to_le_bytes());
    zip
}

// ---------------------------------------------------------------- package contents

fn skill_md(name: &str) -> Vec<u8> {
    format!("---\nname: {name}\ndescription: The {name} skill.\n---\nDo {name}.\n").into_bytes()
}

fn manifest(pi: Option<Value>) -> Vec<u8> {
    let mut m = json!({"name": "demo-pack", "version": "1.2.3", "main": "dist/index.js"});
    if let Some(pi) = pi {
        m["pi"] = pi;
    }
    serde_json::to_vec(&m).unwrap()
}

fn package(archive: &[u8]) -> PackageRead {
    match read_import(archive) {
        Ok(Import::Package(p)) => p,
        Ok(Import::Skill(s)) => panic!("read as a single skill: {:?}", s.files.keys()),
        Err(e) => panic!("refused: {e}"),
    }
}

fn refusal(archive: &[u8]) -> String {
    match read_import(archive) {
        Ok(Import::Package(p)) => panic!("read as a package: {} {}", p.name, p.version),
        Ok(Import::Skill(_)) => panic!("read as a single skill"),
        Err(e) => e.to_string(),
    }
}

fn skill_names(p: &PackageRead) -> Vec<&str> {
    p.skills.iter().map(|s| s.name.as_str()).collect()
}

fn prompt_names(p: &PackageRead) -> Vec<&str> {
    p.prompts.iter().map(|s| s.name.as_str()).collect()
}

fn skipped(p: &PackageRead) -> Vec<(String, String)> {
    p.skipped
        .iter()
        .map(|s| (s.item.clone(), s.reason.clone()))
        .collect()
}

/// Two bytes `npm pack` would never write but a tar or zip can hold: not UTF-8.
const NOT_UTF8: &[u8] = b"\xff\xfe";

// ---------------------------------------------------------------- layouts

#[test]
fn npm_pack_tgz_layout() {
    let p = package(&tgz(vec![
        file("package/package.json", manifest(None)),
        file("package/skills/a/SKILL.md", skill_md("a")),
        file("package/skills/a/references/x.md", "x\n"),
        file("package/prompts/p.md", "Review $1.\n"),
        file("package/dist/index.js", "export default 1;\n"),
    ]));
    assert_eq!(p.name, "demo-pack");
    assert_eq!(p.version, "1.2.3");
    assert!(!p.ignored_parts);
    assert_eq!(skill_names(&p), ["a"]);
    let a = &p.skills[0];
    assert_eq!(a.root, "skills/a");
    assert_eq!(a.description, "The a skill.");
    assert_eq!(
        a.snapshot.files.keys().collect::<Vec<_>>(),
        ["SKILL.md", "references/x.md"]
    );
    assert_eq!(a.snapshot.files["SKILL.md"], skill_md("a"));
    assert_eq!(prompt_names(&p), ["p"]);
    assert_eq!(p.prompts[0].path, "prompts/p.md");
    assert_eq!(p.prompts[0].text, "Review $1.\n");
    assert!(p.skipped.is_empty(), "{:?}", skipped(&p));
}

#[test]
fn zip_layouts_root_and_one_folder() {
    let md = skill_md("a");
    let json = manifest(None);
    let root = zip_of(&[
        ("package.json", &json),
        ("skills/a/SKILL.md", &md),
        ("prompts/p.md", b"Hi.\n"),
        ("dist/index.js", b"1"),
    ]);
    let folder = zip_of(&[
        ("pkg/", b""),
        ("pkg/package.json", &json),
        ("pkg/skills/a/SKILL.md", &md),
        ("pkg/prompts/p.md", b"Hi.\n"),
        ("pkg/dist/index.js", b"1"),
    ]);
    for archive in [root, folder] {
        let p = package(&archive);
        assert_eq!(
            (p.name.as_str(), p.version.as_str()),
            ("demo-pack", "1.2.3")
        );
        assert_eq!(skill_names(&p), ["a"]);
        assert_eq!(p.skills[0].root, "skills/a");
        assert_eq!(
            p.skills[0].snapshot.files.keys().collect::<Vec<_>>(),
            ["SKILL.md"]
        );
        assert_eq!(prompt_names(&p), ["p"]);
        assert_eq!(p.prompts[0].path, "prompts/p.md");
        assert!(p.skipped.is_empty(), "{:?}", skipped(&p));
    }
}

#[test]
fn skill_zip_still_single_skill() {
    let md = skill_md("trip");
    let json = manifest(None);
    for archive in [
        zip_of(&[("SKILL.md", &md)]),
        zip_of(&[("SKILL.md", &md), ("package.json", &json)]),
        zip_of(&[("trip/SKILL.md", &md), ("trip/package.json", &json)]),
    ] {
        match read_import(&archive) {
            Ok(Import::Skill(s)) => assert_eq!(s.files["SKILL.md"], md),
            Ok(Import::Package(p)) => panic!("read as a package: {}", p.name),
            Err(e) => panic!("refused: {e}"),
        }
    }
    // 2d's refusal, unchanged.
    let broken = zip_of(&[("s/SKILL.md", &md), ("../x", b"x")]);
    assert_eq!(
        refusal(&broken),
        "Not a skill: ../x is outside the archive's folder"
    );
    // Neither a skill nor a package.
    assert_eq!(
        refusal(&zip_of(&[("README.md", b"hi")])),
        "Not a skill or Pi package: the archive has no SKILL.md or package.json"
    );
    assert!(refusal(b"just text").starts_with("Not a skill or Pi package: "));
    // A tgz with an entry outside `package/` is not npm pack's layout.
    let stray = tgz(vec![
        file("package/package.json", manifest(None)),
        file("other/skills/a/SKILL.md", skill_md("a")),
    ]);
    assert!(
        refusal(&stray).starts_with("Not a skill or Pi package: "),
        "{}",
        refusal(&stray)
    );
}

#[test]
fn scoped_and_odd_names_display_only() {
    let long = "9".repeat(300);
    let json =
        serde_json::to_vec(&json!({"name": "@scope/../../x\u{202e}", "version": long})).unwrap();
    let p = package(&tgz(vec![
        file("package/package.json", json),
        file("package/skills/a/SKILL.md", skill_md("a")),
    ]));
    assert_eq!(p.name, "@scope/../../x\u{fffd}");
    assert_eq!(p.version, "9".repeat(64));
    // 214 characters at most.
    let json = serde_json::to_vec(&json!({"name": "n".repeat(300), "version": "1"})).unwrap();
    let p = package(&tgz(vec![
        file("package/package.json", json),
        file("package/skills/a/SKILL.md", skill_md("a")),
    ]));
    assert_eq!(p.name.chars().count(), 214);
}

// ---------------------------------------------------------------- resolution

#[test]
fn manifest_globs_and_exclusions() {
    let pi = json!({
        "skills": ["skills/*", "!skills/b"],
        "prompts": ["prompts/*.md", "-prompts/x.md"],
    });
    let p = package(&tgz(vec![
        file("package/package.json", manifest(Some(pi))),
        file("package/skills/a/SKILL.md", skill_md("a")),
        file("package/skills/b/SKILL.md", skill_md("b")),
        file("package/skills/c/SKILL.md", skill_md("c")),
        file("package/prompts/w.md", "W\n"),
        file("package/prompts/x.md", "X\n"),
        file("package/prompts/y.md", "Y\n"),
    ]));
    assert_eq!(skill_names(&p), ["a", "c"]);
    assert_eq!(prompt_names(&p), ["w", "y"]);
    assert!(p.skipped.is_empty(), "{:?}", skipped(&p));

    // `pi` listing a resource makes the manifest explicit: no `prompts` key, no prompts.
    let p = package(&tgz(vec![
        file(
            "package/package.json",
            manifest(Some(json!({"skills": ["./more"]}))),
        ),
        file("package/more/m/SKILL.md", skill_md("m")),
        file("package/skills/a/SKILL.md", skill_md("a")),
        file("package/prompts/p.md", "P\n"),
    ]));
    assert_eq!(skill_names(&p), ["m"]);
    assert!(p.prompts.is_empty());

    // A prompt entry: a directory is collected recursively, a file counts when it ends `.md`,
    // and an exclusion by name.
    let p = package(&tgz(vec![
        file(
            "package/package.json",
            manifest(Some(
                json!({"prompts": ["./tpl", "extra/one.md", "!two.md"]}),
            )),
        ),
        file("package/tpl/a.md", "A\n"),
        file("package/tpl/deep/b.md", "B\n"),
        file("package/tpl/two.md", "2\n"),
        file("package/tpl/.hidden/h.md", "H\n"),
        file("package/extra/one.md", "1\n"),
    ]));
    assert_eq!(prompt_names(&p), ["one", "a", "b"]);
    assert!(p.skipped.is_empty(), "{:?}", skipped(&p));
}

#[test]
fn conventional_dirs_prompts_recursive() {
    let p = package(&tgz(vec![
        file("package/package.json", manifest(None)),
        file("package/prompts/a.md", "A\n"),
        file("package/prompts/sub/b.md", "B\n"),
        file("package/prompts/.hidden/c.md", "C\n"),
        file("package/prompts/node_modules/d.md", "D\n"),
        file("package/prompts/e.txt", "E\n"),
    ]));
    assert_eq!(prompt_names(&p), ["a", "b"]);
    assert_eq!(p.prompts[1].path, "prompts/sub/b.md");
    assert!(p.skills.is_empty());
    assert!(p.skipped.is_empty(), "{:?}", skipped(&p));
}

#[test]
fn manifest_entry_outside_or_matching_nothing_noted() {
    let pi = json!({
        "skills": ["../x", "nothing/", "skills/a"],
        "prompts": ["/etc/p.md", "dist/index.js", "prompts"],
    });
    let p = package(&tgz(vec![
        file("package/package.json", manifest(Some(pi))),
        file("package/skills/a/SKILL.md", skill_md("a")),
        file("package/prompts/p.md", "P\n"),
        file("package/dist/index.js", "1"),
    ]));
    assert_eq!(skill_names(&p), ["a"]);
    assert_eq!(prompt_names(&p), ["p"]);
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(
        skipped(&p),
        vec![
            s("../x", "pi.skills: ../x is outside the package"),
            s("nothing/", "pi.skills: nothing/ matches no skill"),
            s("/etc/p.md", "pi.prompts: /etc/p.md is outside the package"),
            s(
                "dist/index.js",
                "pi.prompts: dist/index.js matches no prompt"
            ),
        ]
    );
}

// ---------------------------------------------------------------- whole-archive caps

#[test]
fn refuses_over_16_mib_compressed() {
    // Incompressible bytes, stored: past 16 MiB as a file.
    let mut noise = vec![0u8; (MAX_IMPORT_PACKAGE_BYTES as usize) + 1];
    let mut x: u32 = 1;
    for b in noise.iter_mut() {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        *b = x as u8;
    }
    let mut gz = vec![0x1f, 0x8b];
    gz.extend_from_slice(&noise[2..]);
    assert_eq!(refusal(&gz), "The package is over 16 MiB compressed");
    let mut zip = b"PK\x03\x04".to_vec();
    zip.extend_from_slice(&noise[4..]);
    assert_eq!(refusal(&zip), "The package is over 16 MiB compressed");
}

#[test]
fn refuses_over_4096_entries() {
    let mut entries = vec![
        file("package/package.json", manifest(None)),
        file("package/skills/a/SKILL.md", skill_md("a")),
    ];
    for i in 0..4095 {
        entries.push(file(&format!("package/dist/{i}.js"), ""));
    }
    assert_eq!(refusal(&tgz(entries)), "The package is over 4096 entries");
    // Exactly 4096 is fine.
    let mut entries = vec![
        file("package/package.json", manifest(None)),
        file("package/skills/a/SKILL.md", skill_md("a")),
    ];
    for i in 0..4094 {
        entries.push(file(&format!("package/dist/{i}.js"), ""));
    }
    assert_eq!(skill_names(&package(&tgz(entries))), ["a"]);
    // A zip counts the same.
    let json = manifest(None);
    let names: Vec<String> = (0..4096).map(|i| format!("dist/{i}.js")).collect();
    let mut list: Vec<(&str, &[u8])> = vec![("package.json", &json)];
    list.extend(names.iter().map(|n| (n.as_str(), &b""[..])));
    assert_eq!(refusal(&zip_of(&list)), "The package is over 4096 entries");
}

#[test]
fn refuses_gzip_bomb_over_64_mib() {
    // 65 MiB of zeros in one file outside the roots, streamed into the encoder: about 65 KiB
    // compressed, and never 65 MiB in memory here or in the reader.
    let mut b = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::best()));
    let json = manifest(None);
    b.append(
        &header(
            b"package/package.json",
            EntryType::Regular,
            json.len() as u64,
            "",
        ),
        &json[..],
    )
    .unwrap();
    let md = skill_md("a");
    b.append(
        &header(
            b"package/skills/a/SKILL.md",
            EntryType::Regular,
            md.len() as u64,
            "",
        ),
        &md[..],
    )
    .unwrap();
    let size = 65u64 << 20;
    b.append(
        &header(b"package/dist/zeros.bin", EntryType::Regular, size, ""),
        std::io::repeat(0).take(size),
    )
    .unwrap();
    let bomb = b.into_inner().unwrap().finish().unwrap();
    assert!(bomb.len() < 1 << 20, "{}", bomb.len());
    assert_eq!(refusal(&bomb), "The package is over 64 MiB uncompressed");

    // A zip counts the declared sizes first.
    let json = manifest(None);
    let zip = lie_about_size(
        zip_of(&[("package.json", &json), ("dist/zeros.bin", b"0")]),
        "dist/zeros.bin",
        (64 << 20) + 1,
    );
    assert_eq!(refusal(&zip), "The package is over 64 MiB uncompressed");
}

#[test]
fn refuses_big_package_json() {
    let mut big = manifest(None);
    big.pop();
    big.extend_from_slice(format!(", \"pad\": \"{}\"}}", "x".repeat(1 << 20)).as_bytes());
    let archive = tgz(vec![
        file("package/package.json", big.clone()),
        file("package/skills/a/SKILL.md", skill_md("a")),
    ]);
    assert_eq!(
        refusal(&archive),
        "The package's package.json is over 1 MiB"
    );
    let archive = zip_of(&[
        ("package.json", &big),
        ("skills/a/SKILL.md", &skill_md("a")),
    ]);
    assert_eq!(
        refusal(&archive),
        "The package's package.json is over 1 MiB"
    );
}

#[test]
fn refuses_no_name() {
    let no_name = serde_json::to_vec(&json!({"version": "1.0.0"})).unwrap();
    let archive = tgz(vec![
        file("package/package.json", no_name),
        file("package/skills/a/SKILL.md", skill_md("a")),
    ]);
    assert_eq!(
        refusal(&archive),
        "Not a skill or Pi package: package.json has no name"
    );
    let no_version = serde_json::to_vec(&json!({"name": "x", "version": 1})).unwrap();
    let archive = tgz(vec![
        file("package/package.json", no_version),
        file("package/skills/a/SKILL.md", skill_md("a")),
    ]);
    assert_eq!(
        refusal(&archive),
        "Not a skill or Pi package: package.json has no version"
    );
    let archive = tgz(vec![file("package/skills/a/SKILL.md", skill_md("a"))]);
    assert_eq!(
        refusal(&archive),
        "Not a skill or Pi package: the archive has no package.json"
    );
}

#[test]
fn refuses_nothing_found() {
    let archive = tgz(vec![
        file("package/package.json", manifest(None)),
        file("package/dist/index.js", "1"),
        file("package/README.md", "hi"),
    ]);
    assert_eq!(
        refusal(&archive),
        "This package has no skills or prompts PiDroid can import."
    );
}

// ---------------------------------------------------------------- C1: outside the roots

#[test]
fn outside_roots_never_read() {
    let mut weird = b"package/dist/".to_vec();
    weird.extend_from_slice(NOT_UTF8);
    weird.extend_from_slice(b".js");
    let p = package(&tgz(vec![
        file("package/package.json", manifest(None)),
        file("package/dist/../../evil", "x"),
        special("package/dist/link", EntryType::Symlink, "/etc/passwd"),
        special("package/dist/hard", EntryType::Link, "package/package.json"),
        special("package/dist/tty", EntryType::Char, ""),
        file("package/dist/big.bin", vec![0u8; 10 << 20]),
        T {
            name: weird,
            kind: EntryType::Regular,
            data: b"1".to_vec(),
            link: "",
        },
        file("package/skills/a/SKILL.md", skill_md("a")),
        file("package/prompts/p.md", "P\n"),
    ]));
    assert_eq!(skill_names(&p), ["a"]);
    assert_eq!(prompt_names(&p), ["p"]);
    assert!(p.skipped.is_empty(), "{:?}", skipped(&p));

    // A zip: a `../` name, a symlink, an encrypted entry, a size lie and a non-UTF-8 name.
    let json = manifest(None);
    let md = skill_md("a");
    let zip = {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default();
        for (n, b) in [
            ("package.json", &json[..]),
            ("dist/../../evil", b"x"),
            ("dist/_x.js", b"1"),
            ("dist/secret.js", b"s"),
            ("dist/lie.js", b"0123456789"),
            ("skills/a/SKILL.md", &md[..]),
            ("prompts/p.md", b"P\n"),
        ] {
            w.start_file(n, opts).unwrap();
            w.write_all(b).unwrap();
        }
        w.add_symlink("dist/link", "/etc/passwd", opts).unwrap();
        w.finish().unwrap().into_inner()
    };
    let zip = renamed(zip, b"dist/_x.js", b"dist/\xffx.js");
    let zip = encrypted(zip, "dist/secret.js");
    let zip = lie_about_size(zip, "dist/lie.js", 3);
    let p = package(&zip);
    assert_eq!(skill_names(&p), ["a"]);
    assert_eq!(prompt_names(&p), ["p"]);
    assert!(p.skipped.is_empty(), "{:?}", skipped(&p));
}

// ---------------------------------------------------------------- C2: per item

#[test]
fn per_item_skips() {
    let mut bad_utf8 = b"---\nname: utf\ndescription: Bad bytes.\n---\n".to_vec();
    bad_utf8.extend_from_slice(NOT_UTF8);
    let mut big_md = skill_md("big");
    big_md.extend(std::iter::repeat_n(b'x', 300 * 1024));
    let mut bin_prompt = b"Prompt ".to_vec();
    bin_prompt.extend_from_slice(NOT_UTF8);
    let p = package(&tgz(vec![
        file("package/package.json", manifest(None)),
        file("package/skills/good/SKILL.md", skill_md("good")),
        file("package/skills/good/notes/a.txt", "a"),
        file("package/skills/trav/SKILL.md", skill_md("trav")),
        file("package/skills/trav/../../x", "x"),
        file("package/skills/sym/SKILL.md", skill_md("sym")),
        special("package/skills/sym/link", EntryType::Symlink, "/etc/passwd"),
        file("package/skills/hard/SKILL.md", skill_md("hard")),
        special(
            "package/skills/hard/link",
            EntryType::Link,
            "package/package.json",
        ),
        file("package/skills/dev/SKILL.md", skill_md("dev")),
        special("package/skills/dev/tty", EntryType::Char, ""),
        file("package/skills/utf/SKILL.md", bad_utf8),
        file(
            "package/skills/nodesc/SKILL.md",
            "---\nname: nodesc\n---\nBody.\n",
        ),
        file("package/skills/badname/SKILL.md", skill_md("Bad_Name")),
        file("package/skills/big/SKILL.md", big_md),
        file("package/skills/zdup/SKILL.md", skill_md("good")),
        file("package/prompts/p.md", "P\n"),
        file("package/prompts/big.md", vec![b'x'; 65 * 1024]),
        file("package/prompts/bin.md", bin_prompt),
        file("package/prompts/sub/p.md", "Another P\n"),
    ]));
    assert_eq!(skill_names(&p), ["good"]);
    assert_eq!(
        p.skills[0].snapshot.files.keys().collect::<Vec<_>>(),
        ["SKILL.md", "notes/a.txt"]
    );
    assert_eq!(prompt_names(&p), ["p"]);
    assert_eq!(p.prompts[0].path, "prompts/p.md");
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(
        skipped(&p),
        vec![
            s(
                "skills/badname",
                "name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)"
            ),
            s("skills/big", "Over 256 KiB: SKILL.md"),
            s("skills/dev", "tty: not a regular file"),
            s("skills/hard", "link: hard link"),
            s("skills/nodesc", "No description"),
            s("skills/sym", "link: symbolic link"),
            s(
                "skills/trav",
                "../../x: path segment \"..\" is not 1-64 characters of [A-Za-z0-9._-]"
            ),
            s("skills/utf", "Not UTF-8: SKILL.md"),
            s("skills/zdup", "Another skill in this package is named good"),
            s("prompts/big.md", "Over 64 KiB: prompts/big.md"),
            s("prompts/bin.md", "Not UTF-8: prompts/bin.md"),
            s(
                "prompts/sub/p.md",
                "Another prompt in this package is named p"
            ),
        ]
    );

    // A zip: an encrypted entry and a size lie inside roots.
    let json = manifest(None);
    let good = skill_md("good");
    let enc = skill_md("enc");
    let lie = skill_md("lie");
    let zip = zip_of(&[
        ("package.json", &json),
        ("skills/good/SKILL.md", &good),
        ("skills/enc/SKILL.md", &enc),
        ("skills/enc/secret.txt", b"secret"),
        ("skills/lie/SKILL.md", &lie),
        ("skills/lie/data.txt", b"0123456789"),
        ("prompts/p.md", b"P\n"),
        ("prompts/q.md", b"0123456789"),
    ]);
    let zip = encrypted(zip, "skills/enc/secret.txt");
    let zip = lie_about_size(zip, "skills/lie/data.txt", 3);
    let zip = lie_about_size(zip, "prompts/q.md", 30);
    let p = package(&zip);
    assert_eq!(skill_names(&p), ["good"]);
    assert_eq!(prompt_names(&p), ["p"]);
    let got = skipped(&p);
    assert_eq!(
        got,
        vec![
            s("skills/enc", "secret.txt: encrypted"),
            // zip's own check fires before PiDroid's `holds more than the 3 bytes it declares`
            // (as in 2d's `import_refuses_hostile_archives`).
            s(
                "skills/lie",
                "data.txt: File is larger than its declared uncompressed size"
            ),
            s(
                "prompts/q.md",
                "prompts/q.md holds fewer than the 30 bytes it declares"
            ),
        ]
    );
}

#[test]
fn ignored_parts_flagged() {
    let cases = [
        (
            Some(json!({"extensions": ["./index.ts"], "skills": ["skills"]})),
            None,
        ),
        (
            Some(json!({"themes": ["./themes"], "skills": ["skills"]})),
            None,
        ),
        (None, Some("package/extensions/x/index.ts")),
        (None, Some("package/themes/dark.json")),
    ];
    for (pi, extra) in cases {
        let mut entries = vec![
            file("package/package.json", manifest(pi.clone())),
            file("package/skills/a/SKILL.md", skill_md("a")),
        ];
        if let Some(e) = extra {
            entries.push(file(e, "1"));
        }
        let p = package(&tgz(entries));
        assert!(p.ignored_parts, "{pi:?} {extra:?}");
    }
    let p = package(&tgz(vec![
        file("package/package.json", manifest(None)),
        file("package/skills/a/SKILL.md", skill_md("a")),
        file("package/dist/extensions/x.js", "1"),
    ]));
    assert!(!p.ignored_parts);
}

/// `ImportRefusal`'s two kinds as the screen shows them.
#[test]
fn refusal_texts() {
    assert_eq!(
        ImportRefusal::NotImportable("x".into()).to_string(),
        "Not a skill or Pi package: x"
    );
    assert_eq!(
        ImportRefusal::Refused("The package is over 4096 entries".into()).to_string(),
        "The package is over 4096 entries"
    );
}

/// `pi.prompts` is checked like `pi.skills` (`pi_resources`): a list of at most 64 strings.
#[test]
fn bad_pi_lists_not_importable() {
    let entries: Vec<String> = (0..65).map(|i| format!("p{i}.md")).collect();
    for (pi, want) in [
        (
            json!({"prompts": "prompts"}),
            "pi.prompts: not a list of strings",
        ),
        (
            json!({"prompts": [1]}),
            "pi.prompts[0]: not a path or pattern string",
        ),
        (
            json!({"prompts": entries}),
            "pi.prompts: 65 entries; at most 64",
        ),
        (json!({"skills": {}}), "pi.skills: not a list of strings"),
    ] {
        let archive = tgz(vec![
            file("package/package.json", manifest(Some(pi))),
            file("package/skills/a/SKILL.md", skill_md("a")),
        ]);
        assert_eq!(
            refusal(&archive),
            format!("Not a skill or Pi package: {want}")
        );
    }
}

// ---------------------------------------------------------------- fix round 1

/// A tgz entry with a long name (GNU long-name extension), through `append_data`.
fn long_entry(b: &mut tar::Builder<GzEncoder<Vec<u8>>>, name: &str, data: &[u8]) {
    let mut h = Header::new_gnu();
    h.set_size(data.len() as u64);
    h.set_mode(0o644);
    h.set_entry_type(EntryType::Regular);
    b.append_data(&mut h, name, data).unwrap();
}

/// Paths outside the roots may be as long as the format allows (a zip name up to 64 KiB, a tar
/// long name more): resolution never sees them, so the work stays linear in the archive.
#[test]
fn long_paths_outside_roots_bounded() {
    let deep = |n: usize| "d/".repeat(n);
    let started = std::time::Instant::now();
    // tgz: 64 names of about 64 KiB and 32k segments each.
    let mut b = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    long_entry(&mut b, "package/package.json", &manifest(None));
    long_entry(&mut b, "package/skills/a/SKILL.md", &skill_md("a"));
    for i in 0..64 {
        long_entry(
            &mut b,
            &format!("package/dist/{}{i}.js", deep(32_000)),
            b"1",
        );
    }
    let tgz_bytes = b.into_inner().unwrap().finish().unwrap();
    let p = package(&tgz_bytes);
    assert_eq!(skill_names(&p), ["a"]);
    assert!(p.skipped.is_empty(), "{:?}", skipped(&p));
    // zip: the same, at the format's 64 KiB name limit.
    let json = manifest(None);
    let md = skill_md("a");
    let names: Vec<String> = (0..64)
        .map(|i| format!("dist/{}{i}.js", deep(32_000)))
        .collect();
    let mut list: Vec<(&str, &[u8])> = vec![("package.json", &json), ("skills/a/SKILL.md", &md)];
    list.extend(names.iter().map(|n| (n.as_str(), &b"1"[..])));
    let p = package(&zip_of(&list));
    assert_eq!(skill_names(&p), ["a"]);
    assert!(p.skipped.is_empty(), "{:?}", skipped(&p));
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "{:?}",
        started.elapsed()
    );
}

/// Final review Minor 1: hostile `pi.skills` and `pi.prompts` globs over the most paths
/// resolution sees (4096 entries of 32 segments, under 1024 bytes) stay cheap: each directory
/// is scanned or collected at most once, and the globs are matched together, not one pass per
/// glob. Before the fix this took about 18 s and 8.6 s in a release build.
#[test]
fn hostile_globs_bounded() {
    // A shared chain of 30 directories, then 4094 leaves: every chain directory has every
    // file below it.
    let seg = |c: char| c.to_string().repeat(28);
    let chain: String = (0..30)
        .map(|i| format!("{}/", seg((b'a' + i % 26) as char)))
        .collect();
    let globs = |base: &str| -> Vec<String> {
        (0..64)
            .map(|i| format!("{}{base}", "./".repeat(i)))
            .collect()
    };
    let json = manifest(Some(json!({"skills": ["skills"], "prompts": globs("**")})));
    let names: Vec<String> = (0..4094).map(|i| format!("{chain}{i:04}.md")).collect();
    assert!(names
        .iter()
        .all(|n| n.len() < 1024 && n.split('/').count() <= 32));
    let mut list: Vec<(&str, &[u8])> = vec![("package.json", &json)];
    list.extend(names.iter().map(|n| (n.as_str(), &b"P\n"[..])));
    let zip = zip_of(&list);
    let started = std::time::Instant::now();
    let p = package(&zip);
    let prompts = started.elapsed();
    assert!(p.skills.is_empty());
    assert!(!p.prompts.is_empty() || !p.skipped.is_empty());

    // Skills: every leaf a skill below the chain, 64 globs naming every directory.
    let json = manifest(Some(json!({"skills": globs("**"), "prompts": []})));
    let names: Vec<String> = (0..4094)
        .map(|i| format!("{chain}s{i:04}/SKILL.md"))
        .collect();
    assert!(names
        .iter()
        .all(|n| n.len() < 1024 && n.split('/').count() <= 32));
    let md = skill_md("s");
    let mut list: Vec<(&str, &[u8])> = vec![("package.json", &json)];
    list.extend(names.iter().map(|n| (n.as_str(), &md[..])));
    let zip = zip_of(&list);
    let started = std::time::Instant::now();
    let _ = read_import(&zip);
    let skills = started.elapsed();
    eprintln!("hostile_globs_bounded: prompts {prompts:?}, skills {skills:?}");
    // Generous for a debug build on a slow machine; the fixed code takes well under 1 s.
    assert!(
        prompts + skills < std::time::Duration::from_secs(10),
        "prompts {prompts:?}, skills {skills:?}"
    );
}

/// A path too long to resolve that lies under a resolved root still skips its skill with the
/// path rule's text (cut when it would quote a long path).
#[test]
fn long_path_under_root_skips_skill() {
    let mut b = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
    long_entry(&mut b, "package/package.json", &manifest(None));
    for s in ["a", "c", "ok"] {
        long_entry(
            &mut b,
            &format!("package/skills/{s}/SKILL.md"),
            &skill_md(s),
        );
    }
    // 33 segments: past the resolution bound, short in bytes.
    let deep = format!("{}x", "b/".repeat(30));
    long_entry(&mut b, &format!("package/skills/a/{deep}"), b"1");
    // 1100 bytes in one segment.
    let wide = "y".repeat(1100);
    long_entry(&mut b, &format!("package/skills/c/{wide}"), b"1");
    let p = package(&b.into_inner().unwrap().finish().unwrap());
    assert_eq!(skill_names(&p), ["ok"]);
    let got = skipped(&p);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(
        got[0],
        (
            "skills/a".to_string(),
            format!("{deep}: 31 levels deep; at most 8")
        )
    );
    assert_eq!(got[1].0, "skills/c");
    assert!(got[1].1.starts_with("yyyy"), "{}", got[1].1);
    assert!(got[1].1.ends_with('…'), "{}", got[1].1);
    assert!(got[1].1.len() <= 1024 + '…'.len_utf8());
}

/// A zip whose end-of-central-directory record declares more than 4096 entries is refused
/// before the zip crate parses the directory.
#[test]
fn zip_entry_count_checked_before_parsing() {
    let json = manifest(None);
    let mut zip = zip_of(&[
        ("package.json", &json),
        ("skills/a/SKILL.md", &skill_md("a")),
    ]);
    let eocd = zip
        .windows(4)
        .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
        .unwrap();
    for at in [eocd + 8, eocd + 10] {
        zip[at..at + 2].copy_from_slice(&5000u16.to_le_bytes());
    }
    assert_eq!(refusal(&zip), "The package is over 4096 entries");
}

/// The content cap crossed while `package.json` itself is read is the cap's refusal.
#[test]
fn content_cap_inside_package_json() {
    let mut b = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::best()));
    let size = (64u64 << 20) - 100_000;
    b.append(
        &header(b"package/dist/zeros.bin", EntryType::Regular, size, ""),
        std::io::repeat(0).take(size),
    )
    .unwrap();
    let mut json = manifest(None);
    json.pop();
    json.extend_from_slice(format!(", \"pad\": \"{}\"}}", "x".repeat(600_000)).as_bytes());
    b.append(
        &header(
            b"package/package.json",
            EntryType::Regular,
            json.len() as u64,
            "",
        ),
        &json[..],
    )
    .unwrap();
    let archive = b.into_inner().unwrap().finish().unwrap();
    assert_eq!(refusal(&archive), "The package is over 64 MiB uncompressed");
}

/// A root inside another resolved root is skipped: its files are the outer skill's, and are
/// read once.
#[test]
fn nested_roots_skipped() {
    for pi in [
        json!({"skills": ["skills/a", "skills/a/b/SKILL.md"]}),
        json!({"skills": ["**"]}),
    ] {
        let p = package(&tgz(vec![
            file("package/package.json", manifest(Some(pi.clone()))),
            file("package/skills/a/SKILL.md", skill_md("a")),
            file("package/skills/a/b/SKILL.md", skill_md("b")),
        ]));
        assert_eq!(skill_names(&p), ["a"], "{pi}");
        assert_eq!(
            p.skills[0].snapshot.files.keys().collect::<Vec<_>>(),
            ["SKILL.md", "b/SKILL.md"]
        );
        assert_eq!(
            skipped(&p),
            vec![(
                "skills/a/b".to_string(),
                "Inside another skill: skills/a".to_string()
            )],
            "{pi}"
        );
    }
}
