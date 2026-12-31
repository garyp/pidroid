//! Downloads one tarball into a file, as a user job, and checks its hash.

use std::fs::{File, OpenOptions};
use std::io::{self, Write as _};
use std::path::Path;
use std::time::Duration;

use sha2::{Digest as _, Sha512};

use super::{CheckedEntry, Integrity, REGISTRY};
use crate::broker::UserJob;
use crate::disk_space::DiskSpace;
use crate::egress::{EgressError, FetchHead, PrivateFetch};

/// The longest a download may go without a byte. There is no limit on its whole duration.
pub const STALL: Duration = Duration::from_secs(60);

/// Why a package could not be stored.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Reason {
    #[error("the npm registry is blocked in Settings → Permissions")]
    Blocked,
    #[error("the npm registry does not have it")]
    NotFound,
    #[error("the npm registry answered with status {0}")]
    Status(u16),
    #[error("the npm registry could not be reached ({0})")]
    Offline(String),
    #[error("the download stopped")]
    Stalled,
    #[error("the download did not match what was expected")]
    WrongBytes,
    #[error("{0}")]
    Refused(String),
    #[error("there is not enough free storage")]
    StorageFull,
    #[error("it was stopped")]
    Stopped,
    #[error("a file could not be written ({0})")]
    Io(String),
}

impl From<EgressError> for Reason {
    fn from(e: EgressError) -> Self {
        match e {
            EgressError::CapabilityDenied(_) | EgressError::CapabilityRequired(_) => Self::Blocked,
            EgressError::Network(m) => Self::Offline(m),
            EgressError::Aborted(_) => Self::Stopped,
            EgressError::Storage(m) => Self::Io(m),
            other => Self::Refused(other.to_string()),
        }
    }
}

/// A failed write to the file system.
pub(super) fn write_failed(e: io::Error) -> Reason {
    if e.kind() == io::ErrorKind::StorageFull {
        Reason::StorageFull
    } else {
        Reason::Io(e.to_string())
    }
}

/// Closes the response body however the download ends, its future being dropped included.
struct Body<'a> {
    fetch: &'a PrivateFetch,
    id: u64,
}

impl Drop for Body<'_> {
    fn drop(&mut self) {
        self.fetch.abort(self.id);
    }
}

/// Writes `body`, the answer to `head`, to the new file `to`, taking its room from `disk` and giving each piece to
/// `seen`. A piece that does not come within `stall` is [`Reason::Stalled`].
async fn save(
    fetch: &PrivateFetch,
    head: &FetchHead,
    to: &Path,
    disk: &DiskSpace,
    stall: Duration,
    mut seen: impl FnMut(&[u8]),
) -> Result<(), Reason> {
    let length: u64 = head
        .headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut file: File = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
        .map_err(write_failed)?;
    let folder = to.parent().unwrap_or(to);
    // A length that does not fit is refused before a byte is written.
    drop(disk.claim(folder, length).map_err(write_failed)?);
    loop {
        let chunk = tokio::time::timeout(stall, fetch.read(head.id))
            .await
            .map_err(|_| Reason::Stalled)??;
        let Some(chunk) = chunk else { return Ok(()) };
        // Room for each piece as it comes: other writes take from the same storage.
        let _room = disk
            .claim(folder, chunk.len() as u64)
            .map_err(write_failed)?;
        file.write_all(&chunk).map_err(write_failed)?;
        seen(&chunk);
    }
}

/// Writes the registry's abbreviated document of `name`, a checked package name, into the new file `to` under the
/// user job of `lease`. `false` when the registry has no package of that name.
pub(super) async fn document(
    fetch: &PrivateFetch,
    lease: &str,
    name: &str,
    to: &Path,
    disk: &DiskSpace,
) -> Result<bool, Reason> {
    document_within(fetch, lease, name, to, disk, STALL).await
}

/// [`document`] with its stall time.
async fn document_within(
    fetch: &PrivateFetch,
    lease: &str,
    name: &str,
    to: &Path,
    disk: &DiskSpace,
    stall: Duration,
) -> Result<bool, Reason> {
    let accept = (
        "accept".into(),
        "application/vnd.npm.install-v1+json".into(),
    );
    let head = fetch
        .open_package(lease, &document_url(name), vec![accept])
        .await?;
    let _body = Body { fetch, id: head.id };
    match head.status {
        200 => save(fetch, &head, to, disk, stall, |_| {})
            .await
            .map(|()| true),
        404 => Ok(false),
        status => Err(Reason::Status(status)),
    }
}

/// The registry's address of the document of `name`.
pub(super) fn document_url(name: &str) -> String {
    format!("{REGISTRY}/{name}")
}

/// Downloads `entry`'s tarball into the new file `to` under `job`, taking its room from `disk`
/// ([`DiskSpace::claim`]). `Ok` means the file holds exactly the bytes the entry's integrity names. A failure
/// leaves what was written: the caller removes the folder.
pub async fn download(
    fetch: &PrivateFetch,
    job: &UserJob,
    entry: &CheckedEntry,
    to: &Path,
    disk: &DiskSpace,
) -> Result<(), Reason> {
    download_within(fetch, job, entry, to, disk, STALL).await
}

/// [`download`] with its stall time.
async fn download_within(
    fetch: &PrivateFetch,
    job: &UserJob,
    entry: &CheckedEntry,
    to: &Path,
    disk: &DiskSpace,
    stall: Duration,
) -> Result<(), Reason> {
    let head = fetch.open_for_job(job.lease(), entry.url.as_str()).await?;
    let _body = Body { fetch, id: head.id };
    match head.status {
        200 => {}
        404 => return Err(Reason::NotFound),
        status => return Err(Reason::Status(status)),
    }
    let mut hash = Sha512::new();
    save(fetch, &head, to, disk, stall, |chunk| hash.update(chunk)).await?;
    if Integrity::of(hash.finalize().into()) != entry.integrity {
        return Err(Reason::WrongBytes);
    }
    Ok(())
}

#[cfg(all(test, feature = "test-hooks"))]
mod tests {
    use super::*;
    use crate::disk_space::RESERVE_BYTES;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use sha2::Sha512;
    use test_support::{MockRegistry, Served};

    use crate::broker::capability::{Defaults, Mode};
    use crate::broker::path::{self, Match};
    use crate::broker::{Broker, GrantScope, GrantSpec, JobScope, SystemClock};
    use crate::egress::{Egress, EgressConfig};
    use crate::jsbuild::packages::{tarball_url, LockEntry};
    use crate::policy::{AuditEvent, RecordingSink};

    const PATH: &str = "/yaml/-/yaml-2.9.1.tgz";

    /// The checked entry of a package whose tarball is `bytes`.
    fn entry(name: &str, bytes: &[u8]) -> CheckedEntry {
        let digest: [u8; 64] = Sha512::digest(bytes).into();
        LockEntry {
            name: name.into(),
            version: "2.9.1".into(),
            resolved: tarball_url(name, "2.9.1"),
            integrity: format!(
                "sha512-{}",
                base64::Engine::encode(&base64::engine::general_purpose::STANDARD, digest)
            ),
        }
        .check()
        .unwrap()
    }

    /// An egress whose registry is `mock`, and a job over `yaml`'s address alone.
    struct Env {
        _dir: tempfile::TempDir,
        broker: Arc<Broker>,
        fetch: PrivateFetch,
        job: UserJob,
        audit: Arc<RecordingSink>,
        to: std::path::PathBuf,
    }

    fn env(mock: &MockRegistry) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let policy = crate::policy::PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let broker = Broker::new(policy, Defaults::default(), Arc::new(SystemClock));
        let audit = Arc::new(RecordingSink::default());
        let egress = Arc::new(Egress::new(EgressConfig {
            origin_rewrites: vec![(REGISTRY.into(), mock.origin())],
            ..EgressConfig::new(audit.clone(), broker.clone())
        }));
        let url = entry("yaml", b"").url;
        let scope = JobScope::new(&[("GET", url)], "/workspace/.package-job", false).unwrap();
        let job = broker.user_job(scope).unwrap();
        Env {
            to: dir.path().join("pkg.tgz"),
            _dir: dir,
            broker,
            fetch: egress.private_fetch(),
            job,
            audit,
        }
    }

    impl Env {
        async fn get(&self, entry: &CheckedEntry, disk: &DiskSpace) -> Result<(), Reason> {
            download(&self.fetch, &self.job, entry, &self.to, disk).await
        }
    }

    fn plenty() -> DiskSpace {
        DiskSpace::new(|_| Ok(u64::MAX))
    }

    fn bytes(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    async fn served(served: Served) -> (MockRegistry, Env) {
        let mock = MockRegistry::start(vec![(PATH.into(), served)]).await;
        let env = env(&mock);
        (mock, env)
    }

    #[tokio::test]
    async fn the_right_bytes_land_in_the_file() {
        let body = bytes(300_000);
        let (mock, env) = served(Served::Ok(body.clone())).await;
        env.get(&entry("yaml", &body), &plenty()).await.unwrap();
        assert_eq!(std::fs::read(&env.to).unwrap(), body);
        assert_eq!(mock.requests(), [PATH]);
        // The request is put down to the package store, under a name no extension may take.
        assert!(crate::ext::OTHER_RESERVED_NAMES.contains(&"package-store"));
        let audit: Vec<AuditEvent> = env.audit.events.lock().unwrap().clone();
        assert!(
            audit
                .iter()
                .any(|e| e.ext.as_deref() == Some("package-store")),
            "{audit:?}"
        );
    }

    #[tokio::test]
    async fn one_changed_bit_is_wrong_bytes() {
        let body = bytes(10_000);
        let mut other = body.clone();
        other[5000] ^= 1;
        let (_mock, env) = served(Served::Ok(other)).await;
        let got = env.get(&entry("yaml", &body), &plenty()).await;
        assert_eq!(got, Err(Reason::WrongBytes));
    }

    #[tokio::test]
    async fn a_refusal_of_the_registry_is_reported() {
        for (status, reason) in [(404, Reason::NotFound), (500, Reason::Status(500))] {
            let (_mock, env) = served(Served::Status(status)).await;
            let got = env.get(&entry("yaml", b"x"), &plenty()).await;
            assert_eq!(got, Err(reason));
        }
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed() {
        let (mock, env) = served(Served::Redirect(format!("{REGISTRY}/elsewhere"))).await;
        let got = env.get(&entry("yaml", b"x"), &plenty()).await;
        assert_eq!(got, Err(Reason::Status(302)));
        assert_eq!(mock.requests(), [PATH]);
    }

    #[tokio::test]
    async fn an_unreachable_registry_is_offline() {
        let (mock, env) = served(Served::Ok(Vec::new())).await;
        drop(mock);
        // The listener goes when the runtime drops the accept task.
        tokio::time::sleep(Duration::from_millis(100)).await;
        let got = env.get(&entry("yaml", b"x"), &plenty()).await;
        assert!(matches!(got, Err(Reason::Offline(_))), "{got:?}");
    }

    #[tokio::test]
    async fn a_download_that_stops_is_stalled() {
        let body = bytes(200_000);
        let (_mock, env) = served(Served::Stall {
            send: 70_000,
            body: body.clone(),
        })
        .await;
        let got = download_within(
            &env.fetch,
            &env.job,
            &entry("yaml", &body),
            &env.to,
            &plenty(),
            Duration::from_millis(500),
        )
        .await;
        assert_eq!(got, Err(Reason::Stalled));
        assert_eq!(std::fs::metadata(&env.to).unwrap().len(), 70_000);
    }

    #[tokio::test]
    async fn a_document_that_stops_is_stalled() {
        let mock = MockRegistry::start(vec![(
            "/yaml".into(),
            Served::Stall {
                send: 10,
                body: bytes(100),
            },
        )])
        .await;
        let env = env(&mock);
        let url = url::Url::parse(&document_url("yaml")).unwrap();
        let scope = JobScope::new(&[("GET", url)], "/workspace/.package-job", false).unwrap();
        let job = env.broker.user_job(scope).unwrap();
        let got = document_within(
            &env.fetch,
            job.lease(),
            "yaml",
            &env.to,
            &plenty(),
            Duration::from_millis(500),
        )
        .await;
        assert_eq!(got, Err(Reason::Stalled));
    }

    #[tokio::test]
    async fn a_slow_download_that_keeps_coming_is_not_stalled() {
        let body = bytes(10_000);
        let (_mock, env) = served(Served::Drip {
            piece: 1000,
            pause: Duration::from_millis(100),
            body: body.clone(),
        })
        .await;
        // The whole takes about twice the stall time, each piece a fifth of it.
        download_within(
            &env.fetch,
            &env.job,
            &entry("yaml", &body),
            &env.to,
            &plenty(),
            Duration::from_millis(500),
        )
        .await
        .unwrap();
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

    #[tokio::test]
    async fn stop_before_the_head_ends_the_request() {
        let (mock, env) = served(Served::Silent).await;
        let entry = entry("yaml", b"x");
        let disk = plenty();
        {
            let download = env.get(&entry, &disk);
            tokio::pin!(download);
            tokio::select! {
                got = &mut download => panic!("no head was sent: {got:?}"),
                sent = until(|| !mock.requests().is_empty()) => assert!(sent),
            }
        }
        assert!(
            until(|| mock.given_up() == 1).await,
            "the request is still open"
        );
    }

    #[tokio::test]
    async fn no_free_space_stores_nothing() {
        let body = bytes(10_000);
        let (_mock, env) = served(Served::Ok(body.clone())).await;
        let got = env
            .get(&entry("yaml", &body), &DiskSpace::new(|_| Ok(0)))
            .await;
        assert_eq!(got, Err(Reason::StorageFull));
        assert_eq!(std::fs::metadata(&env.to).unwrap().len(), 0);
    }

    #[tokio::test]
    async fn a_length_that_would_eat_the_reserve_is_refused_before_a_byte() {
        let body = bytes(10_000);
        let (_mock, env) = served(Served::Ok(body.clone())).await;
        let disk = DiskSpace::new(|_| Ok(RESERVE_BYTES + 9_999));
        let got = env.get(&entry("yaml", &body), &disk).await;
        assert_eq!(got, Err(Reason::StorageFull));
        assert_eq!(std::fs::metadata(&env.to).unwrap().len(), 0);
    }

    #[tokio::test]
    async fn the_room_of_other_writes_is_left_to_them() {
        let body = bytes(10_000);
        let (_mock, env) = served(Served::Ok(body.clone())).await;
        let disk = DiskSpace::new(|_| Ok(RESERVE_BYTES + 10_000));
        let entry = entry("yaml", &body);
        let other = disk.claim(env.to.parent().unwrap(), 1).unwrap();
        assert_eq!(env.get(&entry, &disk).await, Err(Reason::StorageFull));
        drop(other);
        std::fs::remove_file(&env.to).unwrap();
        env.get(&entry, &disk).await.unwrap();
    }

    #[tokio::test]
    async fn the_reserve_is_checked_again_while_writing() {
        let body = bytes(12 << 20);
        let (_mock, env) = served(Served::Ok(body.clone())).await;
        // Room at the start; something else then fills the disk.
        let asked = Arc::new(AtomicUsize::new(0));
        let disk = DiskSpace::new(move |_| {
            Ok(match asked.fetch_add(1, Ordering::SeqCst) {
                0 => u64::MAX,
                _ => RESERVE_BYTES - 1,
            })
        });
        let got = env.get(&entry("yaml", &body), &disk).await;
        assert_eq!(got, Err(Reason::StorageFull));
        let written = std::fs::metadata(&env.to).unwrap().len();
        assert!(written < 6 << 20, "{written}");
    }

    #[tokio::test]
    async fn an_existing_file_is_not_written_over() {
        let body = bytes(100);
        let (_mock, env) = served(Served::Ok(body.clone())).await;
        std::fs::write(&env.to, b"mine").unwrap();
        let got = env.get(&entry("yaml", &body), &plenty()).await;
        assert!(matches!(got, Err(Reason::Io(_))), "{got:?}");
        assert_eq!(std::fs::read(&env.to).unwrap(), b"mine");
    }

    #[test]
    fn a_full_disk_is_storage_full() {
        let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
        assert_eq!(write_failed(full), Reason::StorageFull);
    }

    #[tokio::test]
    async fn a_blocked_registry_is_not_asked() {
        let (mock, env) = served(Served::Ok(Vec::new())).await;
        env.broker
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
        let got = env.get(&entry("yaml", b"x"), &plenty()).await;
        assert_eq!(got, Err(Reason::Blocked));
        assert!(mock.requests().is_empty());
    }

    #[tokio::test]
    async fn an_address_outside_the_job_is_refused() {
        let (mock, env) = served(Served::Ok(Vec::new())).await;
        let got = env.get(&entry("other", b"x"), &plenty()).await;
        assert_eq!(got, Err(Reason::Blocked));
        assert!(mock.requests().is_empty());
    }
}
