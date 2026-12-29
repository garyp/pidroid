//! Adding a lock's packages to the store, over a mock registry and the real converter child.

use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use flate2::{write::GzEncoder, Compression};
use pidroid_core::broker::capability::Defaults;
use pidroid_core::broker::{Broker, SystemClock};
use pidroid_core::convert::{ChildRunner, ConvertError, Converter, Op};
use pidroid_core::disk_space::{DiskSpace, RESERVE_BYTES};
use pidroid_core::egress::{Egress, EgressConfig};
use pidroid_core::jsbuild::packages::{
    add, tarball_url, CheckedEntry, FetchEnv, LockEntry, PackageError, PackageStore, Progress,
    Reason, REGISTRY,
};
use pidroid_core::policy::{PolicyStore, RecordingSink};
use sha2::{Digest as _, Sha512};
use tar::EntryType;
use test_support::{MockRegistry, Served};

const CHILD: &str = env!("CARGO_BIN_EXE_pidroid-convert");

/// A tarball being built, entry names put in the headers as they are.
struct Tgz(tar::Builder<GzEncoder<Vec<u8>>>);

impl Tgz {
    /// One holding the `package.json` of `name` at `version` 1.0.0.
    fn of(name: &str) -> Self {
        let gz = GzEncoder::new(Vec::new(), Compression::fast());
        let manifest = format!(r#"{{"name":"{name}","version":"1.0.0"}}"#);
        Self(tar::Builder::new(gz)).file("package/package.json", manifest.as_bytes())
    }

    fn entry(mut self, kind: EntryType, path: &str, size: u64, data: impl Read) -> Self {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..path.len()].copy_from_slice(path.as_bytes());
        header.set_entry_type(kind);
        header.set_size(size);
        header.set_mode(0o644);
        header.set_cksum();
        self.0.append(&header, data).unwrap();
        self
    }

    fn file(self, path: &str, data: &[u8]) -> Self {
        self.entry(EntryType::Regular, path, data.len() as u64, data)
    }

    fn build(self) -> Vec<u8> {
        self.0.into_inner().unwrap().finish().unwrap()
    }
}

/// The checked lock entry of `name` 1.0.0 whose tarball is `bytes`.
fn entry(name: &str, bytes: &[u8]) -> CheckedEntry {
    let digest = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes));
    LockEntry {
        name: name.into(),
        version: "1.0.0".into(),
        resolved: tarball_url(name, "1.0.0"),
        integrity: format!("sha512-{digest}"),
    }
    .check()
    .unwrap()
}

/// The registry's path of `name` 1.0.0.
fn at(name: &str) -> String {
    tarball_url(name, "1.0.0")[REGISTRY.len()..].to_string()
}

struct Fixture {
    dir: tempfile::TempDir,
    env: FetchEnv,
    store: Arc<PackageStore>,
}

impl Fixture {
    fn new(mock: &MockRegistry) -> Self {
        Self::with(
            mock,
            DiskSpace::new(|_| Ok(u64::MAX)),
            Arc::new(ChildRunner::new(CHILD)),
        )
    }

    fn with(mock: &MockRegistry, disk: DiskSpace, converter: Arc<dyn Converter>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let broker = Broker::new(policy, Defaults::default(), Arc::new(SystemClock));
        let audit = Arc::new(RecordingSink::default());
        let egress = Arc::new(Egress::new(EgressConfig {
            origin_rewrites: vec![(REGISTRY.into(), mock.origin())],
            ..EgressConfig::new(audit, broker.clone())
        }));
        let store = PackageStore::open(dir.path().join("packages"), None, disk).unwrap();
        Self {
            env: FetchEnv {
                broker,
                fetch: egress.private_fetch(),
                converter,
            },
            store: Arc::new(store),
            dir,
        }
    }

    async fn add(&self, entries: &[CheckedEntry]) -> Result<(), PackageError> {
        add(&self.store, &self.env, entries, &|_| {}).await
    }

    fn under(&self, path: &str) -> Vec<PathBuf> {
        std::fs::read_dir(self.dir.path().join("packages").join(path))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect()
    }

    /// Nothing is left half stored, and exactly `stored` packages are.
    fn holds_only(&self, stored: usize) {
        assert_eq!(self.under("staging"), Vec::<PathBuf>::new());
        assert_eq!(self.under("downloaded").len(), stored);
    }
}

async fn registry(files: &[(&str, &[u8])]) -> MockRegistry {
    let served = files
        .iter()
        .map(|(name, bytes)| (at(name), Served::Ok(bytes.to_vec())))
        .collect();
    MockRegistry::start(served).await
}

#[tokio::test]
async fn packages_are_stored_once_with_their_files() {
    let lib = vec![b'x'; 200_000];
    let one = Tgz::of("yaml").file("package/lib/index.js", &lib).build();
    let two = Tgz::of("@scope/pkg").file("package/a", b"").build();
    let mock = registry(&[("yaml", &one), ("@scope/pkg", &two)]).await;
    let fixture = Fixture::new(&mock);
    let entries = [entry("yaml", &one), entry("@scope/pkg", &two)];

    let seen = Mutex::new(Vec::new());
    let note = |p: Progress| seen.lock().unwrap().push((p.package, p.done, p.total));
    add(&fixture.store, &fixture.env, &entries, &note)
        .await
        .unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [
            ("yaml@1.0.0".to_string(), 0, 2),
            ("@scope/pkg@1.0.0".to_string(), 1, 2)
        ]
    );
    let stored = fixture.store.get(&entries[0].integrity).unwrap();
    assert_eq!(
        (stored.name.as_str(), stored.version.as_str()),
        ("yaml", "1.0.0")
    );
    assert_eq!(
        std::fs::read(stored.files.join("lib/index.js")).unwrap(),
        lib
    );
    let manifest = std::fs::read(stored.files.join("package.json")).unwrap();
    assert_eq!(stored.bytes, (lib.len() + manifest.len()) as u64);
    assert_eq!(
        std::fs::read(stored.files.parent().unwrap().join("pkg.tgz")).unwrap(),
        one
    );
    let scoped = fixture.store.get(&entries[1].integrity).unwrap();
    assert!(scoped.files.join("a").exists());
    fixture.holds_only(2);

    fixture.add(&entries).await.unwrap();
    assert_eq!(mock.requests().len(), 2);
}

/// Adds a good package and then `bad`, served as `served`: the reason `bad` was not added.
async fn refused(name: &str, bad: CheckedEntry, served: Served) -> Reason {
    let good = Tgz::of("good").build();
    let mock = MockRegistry::start(vec![
        (at("good"), Served::Ok(good.clone())),
        (at(name), served),
    ])
    .await;
    let fixture = Fixture::new(&mock);
    let e = fixture
        .add(&[entry("good", &good), bad.clone()])
        .await
        .unwrap_err();
    assert_eq!(e.package, format!("{name}@1.0.0"));
    assert_eq!(fixture.store.get(&bad.integrity), None);
    fixture.holds_only(1);
    e.reason
}

/// [`refused`] for a tarball served as its entry names it.
async fn refused_tarball(tgz: Vec<u8>) -> Reason {
    refused("yaml", entry("yaml", &tgz), Served::Ok(tgz)).await
}

#[tokio::test]
async fn a_download_that_is_not_the_locked_file_is_not_stored() {
    let tgz = Tgz::of("yaml").build();
    let other = Tgz::of("yaml").file("package/x", b"x").build();
    let reason = refused("yaml", entry("yaml", &tgz), Served::Ok(other)).await;
    assert_eq!(reason, Reason::WrongBytes);
    let reason = refused("yaml", entry("yaml", &tgz), Served::Status(404)).await;
    assert_eq!(reason, Reason::NotFound);
}

#[tokio::test]
async fn an_unreachable_registry_stores_nothing() {
    let tgz = Tgz::of("yaml").build();
    let mock = registry(&[("yaml", &tgz)]).await;
    let fixture = Fixture::new(&mock);
    drop(mock);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let e = fixture.add(&[entry("yaml", &tgz)]).await.unwrap_err();
    assert!(matches!(e.reason, Reason::Offline(_)), "{e}");
    fixture.holds_only(0);
}

#[tokio::test]
async fn a_hostile_or_wrong_tarball_is_not_stored() {
    let link = Tgz::of("yaml").entry(EntryType::Symlink, "package/x", 0, io::empty());
    let cases = [
        (link.build(), "link or a special file"),
        (
            Tgz::of("yaml").file("package/../../x", b"x").build(),
            "cannot be used",
        ),
        (
            Tgz::of("yaml")
                .file("package/node_modules/a/i.js", b"x")
                .build(),
            "node_modules",
        ),
        (Tgz::of("other").build(), "another package"),
        (
            Tgz::of("yaml")
                .file("package/x", b"1")
                .file("package/x", b"2")
                .build(),
            "twice",
        ),
        (
            Tgz::of("yaml")
                .file("package/x", b"1")
                .file("package/x/y", b"2")
                .build(),
            "twice",
        ),
        (
            Tgz::of("yaml")
                .file(&format!("package/{}", "n".repeat(90)), b"1")
                .file("package/binding.gyp", b"{}")
                .build(),
            "native add-on",
        ),
    ];
    for (tgz, want) in cases {
        let reason = refused_tarball(tgz).await;
        assert!(
            matches!(&reason, Reason::Refused(why) if why.contains(want)),
            "{want}: {reason:?}"
        );
    }
    let whole = Tgz::of("yaml").file("package/x", &[7; 100_000]).build();
    let cut = whole[..whole.len() / 2].to_vec();
    let reason = refused_tarball(cut).await;
    assert_eq!(reason, Reason::Refused("it could not be unpacked".into()));
}

#[tokio::test]
async fn a_refusal_is_one_sentence_naming_the_package() {
    let tgz = Tgz::of("yaml").build();
    let mock = registry(&[]).await;
    let e = Fixture::new(&mock)
        .add(&[entry("yaml", &tgz)])
        .await
        .unwrap_err();
    assert_eq!(
        e.to_string(),
        "Could not add yaml@1.0.0: the npm registry does not have it."
    );
}

#[tokio::test]
async fn an_entry_naming_another_stored_file_is_refused() {
    let tgz = Tgz::of("yaml").build();
    let mock = registry(&[("yaml", &tgz)]).await;
    let fixture = Fixture::new(&mock);
    fixture.add(&[entry("yaml", &tgz)]).await.unwrap();
    let e = fixture.add(&[entry("other", &tgz)]).await.unwrap_err();
    assert!(
        matches!(&e.reason, Reason::Refused(why) if why.contains("another package")),
        "{e}"
    );
    assert_eq!(mock.requests().len(), 1);
}

#[tokio::test]
async fn a_full_disk_while_unpacking_stores_nothing() {
    let mut many = Tgz::of("yaml");
    for i in 0..200 {
        many = many.file(&format!("package/{i}"), b"");
    }
    // Far more zeros than there is room for, in about a megabyte.
    let bomb = Tgz::of("yaml").entry(
        EntryType::Regular,
        "package/zeros",
        256 << 20,
        io::repeat(0).take(256 << 20),
    );
    for (tgz, room) in [(many.build(), 40 * 4096), (bomb.build(), 64 << 20)] {
        let mock = registry(&[("yaml", &tgz)]).await;
        let disk = DiskSpace::new(move |_| Ok(RESERVE_BYTES + room));
        let fixture = Fixture::with(&mock, disk, Arc::new(ChildRunner::new(CHILD)));
        let e = fixture.add(&[entry("yaml", &tgz)]).await.unwrap_err();
        assert_eq!(e.reason, Reason::StorageFull);
        fixture.holds_only(0);
    }
}

/// Waits, at most a few seconds, until `done` holds.
async fn until(done: impl Fn() -> bool) -> bool {
    for _ in 0..500 {
        if done() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

/// Runs `add` until `reached` holds, then stops it by dropping it.
async fn stop_when(fixture: &Fixture, entries: &[CheckedEntry], reached: impl Fn() -> bool) {
    let add = fixture.add(entries);
    tokio::pin!(add);
    tokio::select! {
        got = &mut add => panic!("it ended: {got:?}"),
        reached = until(reached) => assert!(reached),
    }
}

#[tokio::test]
async fn stop_while_downloading_leaves_nothing() {
    let tgz = Tgz::of("yaml").build();
    let mock = MockRegistry::start(vec![(at("yaml"), Served::Silent)]).await;
    let fixture = Fixture::new(&mock);
    stop_when(&fixture, &[entry("yaml", &tgz)], || {
        !mock.requests().is_empty()
    })
    .await;
    assert!(until(|| mock.given_up() == 1).await);
    fixture.holds_only(0);
}

/// A converter that sends one file a byte at a time, without end.
struct Endless {
    dropped: Arc<AtomicBool>,
}

struct Drip {
    head: Vec<u8>,
    dropped: Arc<AtomicBool>,
}

impl Read for Drip {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.head.is_empty() {
            std::thread::sleep(Duration::from_millis(10));
            buf[0] = 0;
            return Ok(1);
        }
        let n = buf.len().min(self.head.len());
        buf[..n].copy_from_slice(&self.head[..n]);
        self.head.drain(..n);
        Ok(n)
    }
}

impl Drop for Drip {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::SeqCst);
    }
}

impl Converter for Endless {
    fn run(&self, _: Op, _: &[u8], _: usize, _: Duration) -> Result<Vec<u8>, ConvertError> {
        unreachable!("an unpack is streamed")
    }

    fn open(
        &self,
        _: Op,
        _: Box<dyn Read + Send>,
        _: Duration,
    ) -> Result<Box<dyn Read + Send>, ConvertError> {
        // A file record: tag 1, the path "x", a size of a megabyte.
        let mut head = vec![1];
        head.write_all(&1u32.to_le_bytes()).unwrap();
        head.push(b'x');
        head.write_all(&(1u64 << 20).to_le_bytes()).unwrap();
        Ok(Box::new(Drip {
            head,
            dropped: self.dropped.clone(),
        }))
    }
}

#[tokio::test]
async fn stop_while_unpacking_ends_the_converter_and_leaves_nothing() {
    let tgz = Tgz::of("yaml").build();
    let mock = registry(&[("yaml", &tgz)]).await;
    let dropped = Arc::new(AtomicBool::new(false));
    let converter = Arc::new(Endless {
        dropped: dropped.clone(),
    });
    let fixture = Fixture::with(&mock, DiskSpace::new(|_| Ok(u64::MAX)), converter);
    let staging: &Path = &fixture.dir.path().join("packages/staging");
    let writing = || {
        std::fs::read_dir(staging)
            .unwrap()
            .flatten()
            .any(|e| e.path().join("files/x").exists())
    };
    stop_when(&fixture, &[entry("yaml", &tgz)], writing).await;
    assert!(until(|| dropped.load(Ordering::SeqCst)).await);
    assert!(until(|| fixture.under("staging").is_empty()).await);
    fixture.holds_only(0);
}

/// Stop does not wait for a converter that says nothing: it is closed at once.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn stop_while_a_silent_converter_unpacks_ends_it_promptly() {
    use std::os::unix::fs::PermissionsExt;
    let tgz = Tgz::of("yaml").build();
    let mock = registry(&[("yaml", &tgz)]).await;
    let scripts = tempfile::tempdir().unwrap();
    let (exe, pid) = (
        scripts.path().join("converter.sh"),
        scripts.path().join("pid"),
    );
    let script = format!(
        "#!/bin/sh\necho $$ > {}\nexec /bin/sleep 600\n",
        pid.display()
    );
    std::fs::write(&exe, script).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let converter = Arc::new(ChildRunner::new(exe));
    let fixture = Fixture::with(&mock, DiskSpace::new(|_| Ok(u64::MAX)), converter);
    let started = || std::fs::read_to_string(&pid).is_ok_and(|t| t.ends_with('\n'));
    stop_when(&fixture, &[entry("yaml", &tgz)], started).await;
    let proc = PathBuf::from("/proc").join(std::fs::read_to_string(&pid).unwrap().trim());
    assert!(until(|| !proc.exists()).await, "the converter still runs");
    assert!(until(|| fixture.under("staging").is_empty()).await);
    fixture.holds_only(0);
}

#[tokio::test]
async fn an_archive_with_an_oversized_header_is_refused_by_name() {
    let tgz = Tgz::of("yaml")
        .entry(
            EntryType::GNULongName,
            "././@LongLink",
            4 << 20,
            io::repeat(b'a').take(4 << 20),
        )
        .file("package/x", b"")
        .build();
    let mock = registry(&[("yaml", &tgz)]).await;
    let fixture = Fixture::new(&mock);
    let e = fixture.add(&[entry("yaml", &tgz)]).await.unwrap_err();
    assert_eq!(
        e.to_string(),
        "Could not add yaml@1.0.0: its archive has an oversized header."
    );
    fixture.holds_only(0);
}

/// `package.json` is the one file the converter holds whole, so its process has a memory limit
/// of its own where nothing else puts one on it, as on a phone.
#[cfg(target_os = "linux")]
#[test]
fn an_unpack_that_would_hold_too_much_ends_its_converter() {
    use std::process::{Command, Stdio};
    const TEXT: &[u8] = br#"{"name":"yaml","version":"1.0.0"}"#;
    let unpacks = |padding: u64| {
        let size = padding + TEXT.len() as u64;
        let data = io::repeat(b' ').take(padding).chain(TEXT);
        let gz = GzEncoder::new(Vec::new(), Compression::fast());
        let tgz = Tgz(tar::Builder::new(gz))
            .entry(EntryType::Regular, "package/package.json", size, data)
            .build();
        let mut child = Command::new(CHILD)
            .arg("unpack")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&tgz);
        });
        let status = child.wait().unwrap();
        writer.join().unwrap();
        status.success()
    };
    assert!(unpacks(8 << 20));
    assert!(!unpacks(384 << 20));
}
