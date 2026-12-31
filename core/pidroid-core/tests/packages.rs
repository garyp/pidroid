//! Adding a lock's packages to the store and building with them, over a mock registry and the real converter child.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use flate2::{write::GzEncoder, Compression};
use pidroid_bundle::{BuildRequest, Tree};
use pidroid_core::broker::capability::{Defaults, Mode};
use pidroid_core::broker::path::{self, Match};
use pidroid_core::broker::{Broker, GrantScope, GrantSpec, SystemClock};
use pidroid_core::convert::{ChildRunner, ConvertError, Converter, Op};
use pidroid_core::disk_space::{DiskSpace, RESERVE_BYTES};
use pidroid_core::egress::{Egress, EgressConfig};
use pidroid_core::jsbuild::packages::{
    add, build, made_from, tarball_url, CheckedEntry, Consumer, Declared, FetchEnv, Lock,
    LockEntry, PackageError, PackageStore, PackagesBuildError, Progress, Reason, REGISTRY,
};
use pidroid_core::jsbuild::packages::{recorded_builds, BuildOutcome};
use pidroid_core::jsbuild::packages::{
    registry_facts, resolve_registry, resolve_stored, FromStore, RegistryFact, ResolveError, Wanted,
};
use pidroid_core::policy::{PolicyStore, RecordingSink};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha512};
use tar::EntryType;
use test_support::{MockRegistry, Served};

const CHILD: &str = env!("CARGO_BIN_EXE_pidroid-convert");

/// A tarball being built, entry names put in the headers as they are.
pub(crate) struct Tgz(tar::Builder<GzEncoder<Vec<u8>>>);

impl Tgz {
    /// One holding the `package.json` of `name` at `version` 1.0.0.
    pub(crate) fn of(name: &str) -> Self {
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

    pub(crate) fn file(self, path: &str, data: &[u8]) -> Self {
        self.entry(EntryType::Regular, path, data.len() as u64, data)
    }

    pub(crate) fn build(self) -> Vec<u8> {
        self.0.into_inner().unwrap().finish().unwrap()
    }
}

/// The checked lock entry of `name` 1.0.0 whose tarball is `bytes`.
pub(crate) fn entry(name: &str, bytes: &[u8]) -> CheckedEntry {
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

/// Stores `packages` (each 1.0.0) in the store of data directory `dir`, over a mock registry that is stopped when this
/// returns: whatever is done with them afterwards reaches no registry.
pub(crate) async fn store_in(dir: &Path, packages: &[(&str, &[u8])]) {
    let mock = registry(packages).await;
    let policy_dir = tempfile::tempdir().unwrap();
    let policy = PolicyStore::open(&policy_dir.path().join("policy.db")).unwrap();
    let broker = Broker::new(policy, Defaults::default(), Arc::new(SystemClock));
    let egress = Arc::new(Egress::new(EgressConfig {
        origin_rewrites: vec![(REGISTRY.into(), mock.origin())],
        ..EgressConfig::new(Arc::new(RecordingSink::default()), broker.clone())
    }));
    let env = FetchEnv {
        broker,
        fetch: egress.private_fetch(),
        converter: Arc::new(ChildRunner::new(CHILD)),
    };
    let store =
        Arc::new(PackageStore::open(dir.join("packages"), None, DiskSpace::default()).unwrap());
    let entries: Vec<CheckedEntry> = packages
        .iter()
        .map(|(name, bytes)| entry(name, bytes))
        .collect();
    add(&store, &env, &entries, &|_| {}).await.unwrap();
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

pub(crate) async fn registry(files: &[(&str, &[u8])]) -> MockRegistry {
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

/// The installed base (`runtime-js/dist/base`).
fn base() -> Tree {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime-js/dist/base");
    Tree::from_dir(&root, None).expect("runtime-js is built (npm run build)")
}

/// An extension with `source` as its `index.ts`, locked to `packages` (each 1.0.0, a dependency).
struct Extension {
    files: BTreeMap<String, Vec<u8>>,
    lock: Lock,
}

impl Extension {
    fn new(source: &str, packages: &[(&str, &[u8])]) -> Self {
        let dependencies: serde_json::Map<String, Value> = packages
            .iter()
            .map(|(name, _)| (name.to_string(), json!("1.0.0")))
            .collect();
        let manifest = json!({"dependencies": dependencies}).to_string();
        let mut locked = serde_json::Map::new();
        locked.insert("".into(), json!({"dependencies": dependencies}));
        for (name, bytes) in packages {
            let digest = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes));
            locked.insert(
                format!("node_modules/{name}"),
                json!({"version": "1.0.0", "resolved": tarball_url(name, "1.0.0"), "integrity": format!("sha512-{digest}")}),
            );
        }
        let lock = json!({"lockfileVersion": 3, "packages": locked}).to_string();
        let declared = Declared::parse(manifest.as_bytes()).unwrap();
        Self {
            files: [
                ("index.ts".to_string(), source.as_bytes().to_vec()),
                ("package.json".to_string(), manifest.into_bytes()),
            ]
            .into(),
            lock: Lock::parse(lock.as_bytes(), &declared, &BTreeSet::new()).unwrap(),
        }
    }

    /// Builds into a new folder: the folder and the names of the built files.
    fn build(
        &self,
        fixture: &Fixture,
        converter: &dyn Converter,
    ) -> Result<(tempfile::TempDir, Vec<String>), PackagesBuildError> {
        let (out, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let consumer = Consumer {
            files: &self.files,
            request: BuildRequest {
                entries: vec!["index.ts".into()],
                test: None,
                shared: [(
                    "node:path".to_string(),
                    vec!["default".to_string(), "join".into()],
                )]
                .into(),
            },
            lock: &self.lock,
        };
        let names = build(
            &fixture.store,
            &base(),
            converter,
            &consumer,
            out.path(),
            &AtomicBool::new(false),
            data.path(),
        )?;
        Ok((out, names))
    }
}

fn library(source: &str) -> Vec<u8> {
    Tgz::of("lib")
        .file("package/index.js", source.as_bytes())
        .build()
}

/// A fixture whose store holds `lib`.
async fn stored(lib: &[u8]) -> Fixture {
    let mock = registry(&[("lib", lib)]).await;
    let fixture = Fixture::new(&mock);
    fixture.add(&[entry("lib", lib)]).await.unwrap();
    fixture
}

/// The desktop child, keeping the input of its last build.
struct Keeping {
    child: ChildRunner,
    input: Arc<Mutex<Vec<u8>>>,
}

struct Tee {
    inner: Box<dyn Read + Send>,
    into: Arc<Mutex<Vec<u8>>>,
}

impl Read for Tee {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.into.lock().unwrap().extend_from_slice(&buf[..n]);
        Ok(n)
    }
}

impl Converter for Keeping {
    fn run(
        &self,
        op: Op,
        input: &[u8],
        read_limit: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        self.child.run(op, input, read_limit, timeout)
    }

    fn open(
        &self,
        op: Op,
        input: Box<dyn Read + Send>,
        stall: Duration,
    ) -> Result<Box<dyn Read + Send>, ConvertError> {
        let into = self.input.clone();
        self.child
            .open(op, Box::new(Tee { inner: input, into }), stall)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_extension_is_built_with_its_package_from_the_store() {
    let lib = Tgz::of("lib")
        .file(
            "package/index.js",
            b"export const greeting = 'from the package';",
        )
        .file(
            "package/index.d.ts",
            b"export declare const greeting: string;",
        )
        .file("package/index.d.mts", b"")
        .file("package/index.d.cts", b"")
        .file("package/index.js.map", b"{}")
        .file("package/README.md", b"# lib")
        .build();
    let fixture = stored(&lib).await;
    let extension = Extension::new(
        "import { greeting } from 'lib';\nexport const E = greeting;\n",
        &[("lib", &lib)],
    );
    let converter = Keeping {
        child: ChildRunner::new(CHILD),
        input: Arc::default(),
    };
    let (out, names) = extension.build(&fixture, &converter).unwrap();
    assert_eq!(names, ["e0.mjs"]);
    let built = std::fs::read_to_string(out.path().join("e0.mjs")).unwrap();
    assert!(built.contains("from the package"), "{built}");

    let input = converter.input.lock().unwrap();
    let mut archive = tar::Archive::new(&input[..]);
    let paths: Vec<String> = archive
        .entries()
        .unwrap()
        .map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned())
        .collect();
    let of_lib: Vec<&str> = paths
        .iter()
        .filter_map(|p| p.strip_prefix("ext/node_modules/lib/"))
        .collect();
    assert_eq!(of_lib, ["index.js", "package.json"]);
    fixture.holds_only(1);
}

/// Every Node shim a package may be given is in what the build takes from the base.
#[tokio::test(flavor = "multi_thread")]
async fn a_package_may_import_every_shim() {
    let config: Value = serde_json::from_slice(&base().files["build-config.json"]).unwrap();
    let specs: Vec<&String> = config["shims"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|s| *s != "pako")
        .collect();
    assert!(specs.len() > 10, "{specs:?}");
    let source: String = specs
        .iter()
        .enumerate()
        .map(|(i, s)| format!("import * as m{i} from '{s}';\n"))
        .chain([format!(
            "export const all = [{}];\n",
            (0..specs.len())
                .map(|i| format!("m{i}"))
                .collect::<Vec<_>>()
                .join(", ")
        )])
        .collect();
    let lib = library(&source);
    let fixture = stored(&lib).await;
    let extension = Extension::new(
        "import { all } from 'lib';\nexport const E = all;\n",
        &[("lib", &lib)],
    );
    extension.build(&fixture, &ChildRunner::new(CHILD)).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_package_that_is_not_stored_is_named() {
    let lib = library("export default 1;");
    let fixture = Fixture::new(&registry(&[]).await);
    let extension = Extension::new("export const E = 1;\n", &[("lib", &lib)]);
    let e = extension
        .build(&fixture, &ChildRunner::new(CHILD))
        .unwrap_err();
    assert_eq!(e, PackagesBuildError::Missing("lib@1.0.0".into()));
    fixture.holds_only(0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_that_does_not_fit_in_memory_gives_both_numbers() {
    let lib = library("export default 1;");
    let fixture = stored(&lib).await;
    let extension = Extension::new("export const E = 1;\n", &[("lib", &lib)]);
    let converter = ChildRunner::new(CHILD).with_free_memory(1_000_000);
    let e = extension.build(&fixture, &converter).unwrap_err();
    assert!(
        matches!(e, PackagesBuildError::Memory { needed, free: 1_000_000, started: false } if needed > 1_000_000),
        "{e:?}"
    );
    let text = e.to_string();
    assert!(
        text.starts_with("Its packages need about ")
            && text.ends_with(" MB of memory to build, and 1 MB is free."),
        "{text}"
    );
    fixture.holds_only(1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_build_and_a_file_too_large_to_load_leave_nothing_behind() {
    let lib = library("import 'node:net';");
    let fixture = stored(&lib).await;
    let extension = Extension::new("import 'lib';\n", &[("lib", &lib)]);
    let e = extension
        .build(&fixture, &ChildRunner::new(CHILD))
        .unwrap_err();
    assert!(
        matches!(&e, PackagesBuildError::Refused(why) if why.contains("lib") && why.contains("node:net")),
        "{e:?}"
    );
    fixture.holds_only(1);

    let big = library(&format!("export default '{}';", "x".repeat(17 << 20)));
    let fixture = stored(&big).await;
    let extension = Extension::new(
        "import big from 'lib';\nexport const E = big;\n",
        &[("lib", &big)],
    );
    let e = extension
        .build(&fixture, &ChildRunner::new(CHILD))
        .unwrap_err();
    assert_eq!(
        e.to_string(),
        "One built file is 18 MB; PiDroid loads at most 16 MB."
    );
    fixture.holds_only(1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_build_is_stopped_or_refused_for_storage() {
    let lib = library("export default 1;");
    let mock = registry(&[("lib", &lib)]).await;
    let free = Arc::new(Mutex::new(u64::MAX));
    let disk = {
        let free = free.clone();
        DiskSpace::new(move |_| Ok(*free.lock().unwrap()))
    };
    let fixture = Fixture::with(&mock, disk, Arc::new(ChildRunner::new(CHILD)));
    fixture.add(&[entry("lib", &lib)]).await.unwrap();
    let extension = Extension::new("export const E = 1;\n", &[("lib", &lib)]);
    let out = tempfile::tempdir().unwrap();
    let consumer = Consumer {
        files: &extension.files,
        request: BuildRequest {
            entries: vec!["index.ts".into()],
            ..Default::default()
        },
        lock: &extension.lock,
    };
    let stopped = build(
        &fixture.store,
        &base(),
        &ChildRunner::new(CHILD),
        &consumer,
        out.path(),
        &AtomicBool::new(true),
        out.path(),
    );
    assert_eq!(stopped, Err(PackagesBuildError::Stopped));
    *free.lock().unwrap() = RESERVE_BYTES;
    let e = extension
        .build(&fixture, &ChildRunner::new(CHILD))
        .unwrap_err();
    assert_eq!(e, PackagesBuildError::StorageFull);
    fixture.holds_only(1);
}

/// A build under a memory limit says how it ended, whether the converter died under it or was told to stop.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_build_that_dies_or_is_stopped_is_recorded() {
    use std::os::unix::fs::PermissionsExt as _;

    let lib = library("export default 1;");
    let fixture = stored(&lib).await;
    let extension = Extension::new("export const E = 1;\n", &[("lib", &lib)]);
    let dir = tempfile::tempdir().unwrap();
    for (script, stop_after, outcome) in [
        ("cat >/dev/null; kill -9 $$", None, BuildOutcome::RanOut),
        (
            "cat >/dev/null; exec /bin/sleep 60",
            Some(Duration::from_millis(500)),
            BuildOutcome::Stopped,
        ),
    ] {
        let exe = dir.path().join(format!("{outcome:?}"));
        std::fs::write(&exe, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let converter = ChildRunner::new(&exe).with_free_memory(2 << 30);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        if let Some(after) = stop_after {
            std::thread::spawn(move || {
                std::thread::sleep(after);
                flag.store(true, Ordering::SeqCst);
            });
        }
        let out = tempfile::tempdir().unwrap();
        let consumer = Consumer {
            files: &extension.files,
            request: BuildRequest {
                entries: vec!["index.ts".into()],
                ..Default::default()
            },
            lock: &extension.lock,
        };
        build(
            &fixture.store,
            &base(),
            &converter,
            &consumer,
            out.path(),
            &stop,
            dir.path(),
        )
        .unwrap_err();
        let last = recorded_builds(dir.path()).remove(0);
        assert_eq!(last.outcome, outcome);
        assert_eq!(last.free_bytes, 2 << 30);
        assert!(last.needed_bytes > 0 && last.peak_bytes.is_none());
    }
}

/// The converter's lock of a `package.json` asking for `dependencies`, over one document each:
/// `(name, the one version's dependencies)`.
fn resolved_lock(dependencies: Value, documents: &[(&str, Value)]) -> (Value, String) {
    use pidroid_convert_wire::{decode_resolved, write_resolve_record, ResolveRecord, Resolved};
    let root = json!({"name": "ext", "version": "1.0.0", "dependencies": dependencies});
    let mut input = Vec::new();
    let mut put = |record| write_resolve_record(&mut input, &record).unwrap();
    put(ResolveRecord::Root(root.to_string().into_bytes()));
    for (name, needs) in documents {
        let digest = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(name));
        let body = json!({"name": name, "dist-tags": {"latest": "1.0.0"}, "versions": {"1.0.0": {
            "version": "1.0.0",
            "dependencies": needs,
            "dist": {"integrity": format!("sha512-{digest}"), "tarball": tarball_url(name, "1.0.0")},
        }}});
        put(ResolveRecord::Document {
            name: (*name).into(),
            body: body.to_string().into_bytes(),
        });
    }
    put(ResolveRecord::End);
    let mut output = Vec::new();
    pidroid_convert::run_stream(Op::Resolve { memory: 0 }, input.as_slice(), &mut output).unwrap();
    match decode_resolved(output).unwrap() {
        Resolved::Lock(lock) => (root, lock),
        other => panic!("no lock: {other:?}"),
    }
}

#[test]
fn the_resolved_lock_is_one_the_core_takes() {
    let (root, lock) = resolved_lock(
        json!({"a": "^1", "@s/n": "1"}),
        &[
            ("a", json!({"b": "^1"})),
            ("b", json!({})),
            ("@s/n", json!({"a": "^1"})),
        ],
    );
    let declared = Declared::parse(root.to_string().as_bytes()).unwrap();
    let lock = Lock::parse(lock.as_bytes(), &declared, &BTreeSet::new()).unwrap();
    assert_eq!(lock.packages.len(), 3);
}

/// `deno_npm` leaves a folder or a git address out of what it resolves; the entry still says it,
/// so the core refuses the lock.
#[test]
fn a_dependency_on_a_folder_stays_in_its_entry_and_is_refused() {
    let (root, lock) = resolved_lock(json!({"a": "^1"}), &[("a", json!({"x": "file:../x"}))]);
    let declared = Declared::parse(root.to_string().as_bytes()).unwrap();
    let refused = Lock::parse(lock.as_bytes(), &declared, &BTreeSet::new()).unwrap_err();
    assert!(refused.0.contains('x'), "{refused}");
}

#[test]
fn a_lock_is_made_from_what_its_root_entry_asks_for() {
    let (root, lock) = resolved_lock(json!({"a": "^1"}), &[("a", json!({}))]);
    let declared = |text: String| Declared::parse(text.as_bytes()).unwrap();
    assert!(made_from(lock.as_bytes(), &declared(root.to_string())));
    let changed = json!({"dependencies": {"a": "^2"}}).to_string();
    assert!(!made_from(lock.as_bytes(), &declared(changed)));
    let moved = json!({"peerDependencies": {"a": "^1"}}).to_string();
    assert!(!made_from(lock.as_bytes(), &declared(moved)));
    for unreadable in ["", "[]", "{}", r#"{"packages":{"":{"dependencies":1}}}"#] {
        assert!(
            !made_from(unreadable.as_bytes(), &declared("{}".into())),
            "{unreadable}"
        );
    }
}

/// The tarball of `name` 1.0.0 whose `package.json` holds `more` besides its name and version.
pub(crate) fn package(name: &str, more: Value) -> Vec<u8> {
    package_at(name, "1.0.0", more)
}

/// [`package`] at `version`.
pub(crate) fn package_at(name: &str, version: &str, more: Value) -> Vec<u8> {
    let mut manifest = json!({"name": name, "version": version});
    for (key, value) in more.as_object().unwrap() {
        manifest[key] = value.clone();
    }
    let gz = GzEncoder::new(Vec::new(), Compression::fast());
    Tgz(tar::Builder::new(gz))
        .file("package/package.json", manifest.to_string().as_bytes())
        .file(
            "package/index.js",
            b"export const greeting = 'hi'; export default 1;",
        )
        .build()
}

/// A fixture whose store holds `packages` (each 1.0.0).
async fn holding(packages: &[(&str, &[u8])]) -> (Fixture, MockRegistry) {
    let mock = registry(packages).await;
    let fixture = Fixture::new(&mock);
    let entries: Vec<CheckedEntry> = packages.iter().map(|(n, b)| entry(n, b)).collect();
    fixture.add(&entries).await.unwrap();
    (fixture, mock)
}

fn from_store(
    fixture: &Fixture,
    package_json: &Value,
    converter: &dyn Converter,
    stop: bool,
) -> Result<Option<String>, ResolveError> {
    let package_json = package_json.to_string();
    let wanted = Wanted {
        package_json: package_json.as_bytes(),
        shared: &BTreeMap::new(),
        previous: None,
        latest: false,
    };
    let got = resolve_stored(&fixture.store, converter, &wanted, &AtomicBool::new(stop))?;
    Ok(match got {
        FromStore::Lock(lock) => Some(lock),
        FromStore::Short { .. } => None,
    })
}

/// The package the stored ones fall short of for `dependencies`.
fn short_of(fixture: &Fixture, dependencies: Value) -> Option<String> {
    let package_json = json!({"dependencies": dependencies}).to_string();
    let wanted = Wanted {
        package_json: package_json.as_bytes(),
        shared: &BTreeMap::new(),
        previous: None,
        latest: false,
    };
    let converter = ChildRunner::new(CHILD);
    match resolve_stored(&fixture.store, &converter, &wanted, &AtomicBool::new(false)) {
        Ok(FromStore::Short { package, .. }) => package,
        other => panic!("not short: {other:?}"),
    }
}

/// The real converter, keeping what it is given.
struct Reading(ChildRunner, Arc<Mutex<Vec<u8>>>);

struct Kept(Box<dyn Read + Send>, Arc<Mutex<Vec<u8>>>);

impl Read for Kept {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.0.read(buf)?;
        self.1.lock().unwrap().extend_from_slice(&buf[..read]);
        Ok(read)
    }
}

impl Converter for Reading {
    fn run(
        &self,
        op: Op,
        input: &[u8],
        read_limit: usize,
        timeout: Duration,
    ) -> Result<Vec<u8>, ConvertError> {
        self.0.run(op, input, read_limit, timeout)
    }

    fn open(
        &self,
        op: Op,
        input: Box<dyn Read + Send>,
        stall: Duration,
    ) -> Result<Box<dyn Read + Send>, ConvertError> {
        self.0
            .open(op, Box::new(Kept(input, self.1.clone())), stall)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_stored_packages_that_are_needed_are_read() {
    let lib = package("lib", json!({"dependencies": {"dep": "^1"}}));
    let dep = package("dep", json!({}));
    let other = package("other", json!({"description": "UNRELATED"}));
    let (fixture, _mock) = holding(&[("lib", &lib), ("dep", &dep), ("other", &other)]).await;
    let sent = Arc::default();
    let converter = Reading(ChildRunner::new(CHILD), Arc::clone(&sent));
    let manifest = json!({"dependencies": {"lib": "^1"}});
    assert!(from_store(&fixture, &manifest, &converter, false)
        .unwrap()
        .is_some());
    let sent = String::from_utf8_lossy(&sent.lock().unwrap()).into_owned();
    assert!(sent.contains("\"dep\":\"^1\""), "{sent}");
    assert!(!sent.contains("UNRELATED"), "{sent}");
}

/// `ws` names an optional peer and `chokidar` an optional dependency that are not on the phone, as
/// a native build for another system never is.
#[tokio::test(flavor = "multi_thread")]
async fn an_optional_package_that_is_not_stored_is_done_without() {
    let ws = package(
        "ws",
        json!({
            "peerDependencies": {"bufferutil": "^4"},
            "peerDependenciesMeta": {"bufferutil": {"optional": true}},
        }),
    );
    let chokidar = package(
        "chokidar",
        json!({"optionalDependencies": {"fsevents": "~2"}}),
    );
    let (fixture, mock) = holding(&[("ws", &ws), ("chokidar", &chokidar)]).await;
    let asked = mock.requests().len();
    for name in ["ws", "chokidar"] {
        let manifest = json!({"dependencies": {name: "^1"}});
        let lock = from_store(&fixture, &manifest, &ChildRunner::new(CHILD), false)
            .unwrap()
            .expect("a lock");
        let declared = Declared::parse(manifest.to_string().as_bytes()).unwrap();
        let lock = Lock::parse(lock.as_bytes(), &declared, &BTreeSet::new()).unwrap();
        assert_eq!(lock.packages.len(), 1, "{name}");
    }
    assert_eq!(mock.requests().len(), asked);
}

/// npm may have a version the range takes; without npm the lock does without.
#[tokio::test(flavor = "multi_thread")]
async fn an_optional_dependency_stored_at_another_version_is_short_of_it() {
    let lib = package("lib", json!({}));
    let opt = package("opt", json!({}));
    let (fixture, _mock) = holding(&[("lib", &lib), ("opt", &opt)]).await;
    let package_json =
        json!({"dependencies": {"lib": "^1"}, "optionalDependencies": {"opt": "^2"}}).to_string();
    let wanted = Wanted {
        package_json: package_json.as_bytes(),
        shared: &BTreeMap::new(),
        previous: None,
        latest: false,
    };
    let converter = ChildRunner::new(CHILD);
    match resolve_stored(&fixture.store, &converter, &wanted, &AtomicBool::new(false)) {
        Ok(FromStore::Short {
            package,
            without: Some(lock),
        }) => {
            assert_eq!(package.as_deref(), Some("opt"));
            assert!(!lock.contains("node_modules/opt"), "{lock}");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_stored_packages_fall_short_of_is_named() {
    let lib = package("lib", json!({"dependencies": {"dep": "^1"}}));
    let (fixture, _mock) = holding(&[("lib", &lib)]).await;
    assert_eq!(
        short_of(&fixture, json!({"lib": "^1"})).as_deref(),
        Some("dep")
    );
    assert_eq!(
        short_of(&fixture, json!({"lib": "^2"})).as_deref(),
        Some("lib")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_stored_packages_give_a_lock_that_builds() {
    let lib = package("lib", json!({"dependencies": {"dep": "^1"}}));
    let dep = package("dep", json!({}));
    let (fixture, mock) = holding(&[("lib", &lib), ("dep", &dep)]).await;
    let asked = mock.requests().len();
    let manifest = json!({"dependencies": {"lib": "^1"}});
    let lock = from_store(&fixture, &manifest, &ChildRunner::new(CHILD), false)
        .unwrap()
        .expect("a lock");
    let declared = Declared::parse(manifest.to_string().as_bytes()).unwrap();
    let lock = Lock::parse(lock.as_bytes(), &declared, &BTreeSet::new()).unwrap();
    let places: Vec<&str> = lock.packages.iter().map(|p| p.place.as_str()).collect();
    assert_eq!(places, ["node_modules/dep", "node_modules/lib"]);
    assert_eq!(
        lock.packages[1].entry.integrity,
        entry("lib", &lib).integrity
    );

    let extension = Extension {
        files: [(
            "index.ts".to_string(),
            b"import one from 'lib';\nexport const E = one;\n".to_vec(),
        )]
        .into(),
        lock,
    };
    extension.build(&fixture, &ChildRunner::new(CHILD)).unwrap();
    assert_eq!(mock.requests().len(), asked);
}

#[tokio::test(flavor = "multi_thread")]
async fn stored_packages_that_are_not_enough_give_no_lock() {
    let lib = package("lib", json!({"dependencies": {"dep": "^1"}}));
    let (fixture, _mock) = holding(&[("lib", &lib)]).await;
    for dependencies in [
        json!({"other": "1"}),
        json!({"lib": "^1"}),
        json!({"lib": "^2"}),
    ] {
        let got = from_store(
            &fixture,
            &json!({"dependencies": dependencies}),
            &ChildRunner::new(CHILD),
            false,
        );
        assert_eq!(got, Ok(None), "{dependencies}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn resolving_stops_and_keeps_to_the_free_memory() {
    let lib = package("lib", json!({"description": "x".repeat(8 << 20)}));
    let (fixture, _mock) = holding(&[("lib", &lib)]).await;
    let manifest = json!({"dependencies": {"lib": "1"}});
    let little = ChildRunner::new(CHILD).with_free_memory(1_000_000);
    assert_eq!(
        from_store(&fixture, &manifest, &little, false),
        Err(ResolveError::Memory)
    );
    let plenty = ChildRunner::new(CHILD).with_free_memory(2 << 30);
    assert!(from_store(&fixture, &manifest, &plenty, false)
        .unwrap()
        .is_some());
    assert_eq!(
        from_store(&fixture, &manifest, &plenty, true),
        Err(ResolveError::Stopped)
    );
}

/// The registry's abbreviated document of `name`: each `(version, the rest of its entry, its tarball)`, the last
/// the latest.
pub(crate) fn document(name: &str, versions: &[(&str, Value, &[u8])]) -> (String, Served) {
    let mut listed = serde_json::Map::new();
    for (version, more, bytes) in versions {
        let digest = base64::engine::general_purpose::STANDARD.encode(Sha512::digest(bytes));
        let mut entry = json!({"version": version, "dist": {
            "integrity": format!("sha512-{digest}"), "tarball": tarball_url(name, version)}});
        for (key, value) in more.as_object().unwrap() {
            entry[key] = value.clone();
        }
        listed.insert(version.to_string(), entry);
    }
    let latest = versions.last().unwrap().0;
    let body = json!({"name": name, "dist-tags": {"latest": latest}, "versions": listed});
    (
        format!("/{name}"),
        Served::Ok(body.to_string().into_bytes()),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn an_optional_dependency_npm_does_not_have_is_done_without() {
    let tgz = package("x", json!({}));
    let mock = MockRegistry::start(vec![document(
        "lib",
        &[(
            "1.0.0",
            json!({"optionalDependencies": {"gone": "^1"}}),
            &tgz,
        )],
    )])
    .await;
    let fixture = Fixture::new(&mock);
    let lock = from_registry(&fixture, json!({"lib": "^1"})).await.unwrap();
    assert!(!lock.contains("node_modules/gone"), "{lock}");
}

async fn from_registry(fixture: &Fixture, dependencies: Value) -> Result<String, ResolveError> {
    let package_json = json!({"dependencies": dependencies}).to_string();
    let wanted = Wanted {
        package_json: package_json.as_bytes(),
        shared: &BTreeMap::new(),
        previous: None,
        latest: false,
    };
    resolve_registry(&fixture.store, &fixture.env, &wanted).await
}

fn deny_registry(broker: &Arc<Broker>) {
    broker
        .admin()
        .set(GrantSpec {
            verb: path::Verb::Read,
            path: path::net_origin(&url::Url::parse(REGISTRY).unwrap()).unwrap(),
            matching: Match::Prefix,
            mode: Mode::Deny,
            scope: GrantScope::Always,
            conversation: None,
            label: None,
        })
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_registry_is_asked_a_level_at_a_time() {
    let tgz = package("x", json!({}));
    let mock = MockRegistry::start(vec![
        document(
            "lib",
            &[("1.0.0", json!({"dependencies": {"@s/n": "^1"}}), &tgz)],
        ),
        document("@s/n", &[("1.2.0", json!({}), &tgz)]),
    ])
    .await;
    let fixture = Fixture::new(&mock);
    let lock = from_registry(&fixture, json!({"lib": "^1"})).await.unwrap();
    assert!(lock.contains("node_modules/@s/n"), "{lock}");
    assert_eq!(mock.requests(), ["/lib", "/@s/n"]);
    fixture.holds_only(0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_package_that_is_not_on_the_registry_is_refused_by_name() {
    let mock = MockRegistry::start(vec![]).await;
    let fixture = Fixture::new(&mock);
    assert_eq!(
        from_registry(&fixture, json!({"nothing": "1"})).await,
        Err(ResolveError::Refused("nothing is not on npm.".into()))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_is_not_a_package_name_is_not_asked_for() {
    let tgz = package("x", json!({}));
    let mock = MockRegistry::start(vec![document(
        "lib",
        &[("1.0.0", json!({"dependencies": {"../../x": "1"}}), &tgz)],
    )])
    .await;
    let fixture = Fixture::new(&mock);
    let got = from_registry(&fixture, json!({"lib": "1"})).await;
    assert!(matches!(got, Err(ResolveError::Refused(_))), "{got:?}");
    assert_eq!(mock.requests(), ["/lib"]);
    let got = from_registry(&fixture, json!({"..": "1"})).await;
    assert!(matches!(got, Err(ResolveError::Refused(_))), "{got:?}");
    assert_eq!(mock.requests(), ["/lib"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_registry_and_a_full_disk_give_no_lock() {
    let tgz = package("x", json!({}));
    let served = vec![document("lib", &[("1.0.0", json!({}), &tgz)])];
    let mock = MockRegistry::start(served).await;
    let full = Fixture::with(
        &mock,
        DiskSpace::new(|_| Ok(0)),
        Arc::new(ChildRunner::new(CHILD)),
    );
    assert_eq!(
        from_registry(&full, json!({"lib": "1"})).await,
        Err(ResolveError::StorageFull)
    );
    full.holds_only(0);
    let asked = mock.requests().len();
    let fixture = Fixture::new(&mock);
    deny_registry(&fixture.env.broker);
    assert_eq!(
        from_registry(&fixture, json!({"lib": "1"})).await,
        Err(ResolveError::Blocked)
    );
    assert_eq!(mock.requests().len(), asked);
}

#[tokio::test(flavor = "multi_thread")]
async fn dropping_a_resolution_ends_its_requests_and_leaves_nothing() {
    let mock = MockRegistry::start(vec![("/lib".into(), Served::Silent)]).await;
    let fixture = Fixture::new(&mock);
    {
        let resolving = from_registry(&fixture, json!({"lib": "1"}));
        tokio::pin!(resolving);
        tokio::select! {
            got = &mut resolving => panic!("no answer was sent: {got:?}"),
            sent = until(|| !mock.requests().is_empty()) => assert!(sent),
        }
    }
    assert!(until(|| mock.given_up() == 1).await);
    fixture.holds_only(0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_size_and_a_date_are_asked_of_each_file() {
    let body = vec![7; 1234];
    let mock = MockRegistry::start(vec![
        (
            at("ranged"),
            Served::Ranged {
                body: body.clone(),
                last_modified: "Sun, 06 Nov 1994 08:49:37 GMT".into(),
            },
        ),
        (at("whole"), Served::Ok(body.clone())),
    ])
    .await;
    let fixture = Fixture::new(&mock);
    let entries = [entry("ranged", b"a"), entry("whole", b"b")];
    let facts = registry_facts(&fixture.env, &entries).await.unwrap();
    assert_eq!(
        facts["ranged@1.0.0"],
        RegistryFact {
            bytes: 1234,
            modified_ms: Some(784_111_777_000)
        }
    );
    assert_eq!(
        facts["whole@1.0.0"],
        RegistryFact {
            bytes: 1234,
            modified_ms: None
        }
    );
    let missing = registry_facts(&fixture.env, &[entry("gone", b"c")]).await;
    assert!(
        matches!(missing, Err(ResolveError::Failed(_))),
        "{missing:?}"
    );
    deny_registry(&fixture.env.broker);
    let blocked = registry_facts(&fixture.env, &entries).await;
    assert_eq!(blocked, Err(ResolveError::Blocked));
}
