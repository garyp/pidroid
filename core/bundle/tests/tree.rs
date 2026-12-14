//! `Tree`'s tar form and hash, including hostile archives (the tar is agent-editable data).

use pidroid_bundle::{tree_hash, Tree};

fn tree(files: &[(&str, &[u8])]) -> Tree {
    Tree {
        files: files
            .iter()
            .map(|(p, d)| ((*p).to_string(), d.to_vec()))
            .collect(),
    }
}

/// A one-entry tar by hand: `name` bytes, declared `size`, `data` (maybe shorter), typeflag `0`.
fn raw_tar(name: &[u8], size: u64, data: &[u8]) -> Vec<u8> {
    let mut h = [0u8; 512];
    h[..name.len()].copy_from_slice(name);
    h[100..107].copy_from_slice(b"0000644");
    h[108..115].copy_from_slice(b"0000000");
    h[116..123].copy_from_slice(b"0000000");
    h[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    h[136..147].copy_from_slice(b"00000000000");
    h[156] = b'0';
    h[257..262].copy_from_slice(b"ustar");
    h[148..156].copy_from_slice(b"        ");
    let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut out = h.to_vec();
    out.extend_from_slice(data);
    out.resize(out.len().div_ceil(512) * 512, 0);
    out.extend_from_slice(&[0u8; 1024]);
    out
}

#[test]
fn round_trip_and_order_independence() {
    let a = tree(&[
        ("src/b.ts", b"b"),
        ("src/a.ts", b"a"),
        ("node_modules/p/package.json", b"{}"),
        ("e", b""),
    ]);
    let mut b = Tree::default();
    for (p, d) in a.files.iter().rev() {
        b.files.insert(p.clone(), d.clone());
    }
    assert_eq!(a.to_tar(), b.to_tar(), "equal trees give equal tars");
    assert_eq!(a.to_tar(), a.to_tar());
    assert_eq!(Tree::from_tar(&a.to_tar()).unwrap(), a);
    assert_eq!(tree_hash(&a), tree_hash(&b));
}

#[test]
fn long_path_round_trips() {
    let path = format!("node_modules/{}/index.js", "d".repeat(150));
    assert!(path.len() > 100);
    let a = tree(&[(path.as_str(), b"x")]);
    assert_eq!(Tree::from_tar(&a.to_tar()).unwrap(), a);
}

#[test]
fn hash_changes_with_one_byte_and_with_paths() {
    let a = tree(&[("src/a.ts", b"abc"), ("src/b.ts", b"x")]);
    let b = tree(&[("src/a.ts", b"abd"), ("src/b.ts", b"x")]);
    let c = tree(&[("src/a.ts", b"abc"), ("src/c.ts", b"x")]);
    assert_ne!(tree_hash(&a), tree_hash(&b));
    assert_ne!(tree_hash(&a), tree_hash(&c));
    // Content cannot slide between files: lengths are hashed.
    let d = tree(&[("a", b"xy"), ("b", b"")]);
    let e = tree(&[("a", b"x"), ("b", b"y")]);
    assert_ne!(tree_hash(&d), tree_hash(&e));
}

#[test]
fn hostile_tars_are_errors_not_panics() {
    for name in [
        &b"/abs.ts"[..],
        b"../x",
        b"a/../x",
        b"a//b",
        b"a\\b",
        b"./x",
        b"\xff\xfe.ts",
        b"dir/",
    ] {
        let r = Tree::from_tar(&raw_tar(name, 1, b"x"));
        assert!(
            r.is_err(),
            "{:?} must be refused, got {r:?}",
            String::from_utf8_lossy(name)
        );
    }
    // An empty name.
    assert!(Tree::from_tar(&raw_tar(b"", 1, b"x")).is_err());
}

#[test]
fn duplicate_huge_and_truncated_archives_are_errors() {
    let mut two = raw_tar(b"src/a.ts", 1, b"x");
    two.truncate(two.len() - 1024);
    two.extend(raw_tar(b"src/a.ts", 1, b"y"));
    let e = Tree::from_tar(&two).expect_err("duplicate").to_string();
    assert!(e.contains("twice"), "{e}");

    for size in [0o77777777777, 1 << 32, 65 * 1024 * 1024] {
        let e = Tree::from_tar(&raw_tar(b"src/a.ts", size, b"x")).expect_err("huge");
        assert!(e.to_string().contains("limit"), "{e}");
    }
    // A declared size beyond the bytes present, within the limit.
    let mut t = raw_tar(b"src/a.ts", 2048, b"x");
    t.truncate(600);
    assert!(Tree::from_tar(&t).is_err());
    // Cut in the middle of a header, and of a real archive.
    let real = tree(&[("src/a.ts", &[7u8; 5000])]).to_tar();
    assert!(Tree::from_tar(&real[..700]).is_err());
    assert!(
        Tree::from_tar(&real[..100]).is_err()
            || Tree::from_tar(&real[..100]).unwrap().files.is_empty()
    );
    assert!(Tree::from_tar(b"not a tar at all")
        .map(|t| t.files.is_empty())
        .unwrap_or(true));
}

#[test]
fn tree_hash_is_the_hash_of_the_file_digests() {
    let a = tree(&[("src/a.ts", b"abc"), ("src/b.ts", b"x")]);
    let mut digests = pidroid_bundle::file_digests(&a);
    assert_eq!(
        pidroid_bundle::tree_hash_of_digests(&digests),
        tree_hash(&a)
    );
    // A changed digest, or a path with the same digest under another name, is another hash.
    let before = tree_hash(&a);
    digests.get_mut("src/a.ts").unwrap()[0] ^= 1;
    assert_ne!(pidroid_bundle::tree_hash_of_digests(&digests), before);
    let renamed = tree(&[("src/c.ts", b"abc"), ("src/b.ts", b"x")]);
    assert_ne!(tree_hash(&renamed), before);
}
