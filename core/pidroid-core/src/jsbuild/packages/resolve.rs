//! The lock of a consumer's `package.json`, made by the converter (`Op::Resolve`) from the stored
//! packages or from the registry's documents
//! (`docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md` §5.1). What the stored files,
//! the documents and the converter's answer hold is another's.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{self, StreamExt as _, TryStreamExt as _};

use pidroid_convert_wire::{
    write_resolve_header, write_resolve_record, write_stored_header, ResolveKind, ResolveRecord,
    Resolved,
};

use super::fetch::{self, write_failed, Reason};
use super::{name_ok, target, Declared, FetchEnv, PackageStore, StopOnDrop, StoredPackage};
use crate::broker::{JobScope, UserJob};
use crate::convert::{self, Converter};
use crate::egress::PrivateFetch;

/// The most requests to the registry at once. It bounds the sockets open and the documents being
/// written; unmeasured.
pub const FETCHES: usize = 8;

/// The longest the converter may give no answer, which is how long one round may take: it answers at the round's
/// end. It keeps a converter that hangs from holding the one-build turn and the proposing call. Unmeasured.
const QUIET: Duration = Duration::from_secs(120);

/// What a lock is made for.
pub struct Wanted<'a> {
    pub package_json: &'a [u8],
    /// The packages PiDroid provides: name to running version.
    pub shared: &'a BTreeMap<String, String>,
    /// A lock to start from.
    pub previous: Option<&'a [u8]>,
    /// Choose the registry's newest versions, whatever is on the phone.
    pub latest: bool,
}

/// Why there is no lock.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError {
    /// The packages cannot be used.
    #[error("{0}")]
    Refused(String),
    #[error("npm could not be reached ({0})")]
    Offline(String),
    #[error("the npm registry is blocked in Settings → Permissions")]
    Blocked,
    #[error("there is not enough free storage")]
    StorageFull,
    #[error("These packages' listings need more memory than this phone has free.")]
    Memory,
    #[error("it was stopped")]
    Stopped,
    /// Not the packages' fault: it may work when asked again.
    #[error("{0}")]
    Failed(String),
}

/// One record of the converter's input: in hand, or with its body, or a stored package's
/// `package.json`, in a file.
enum Item {
    Record(ResolveRecord),
    Document { name: String, path: PathBuf },
    Stored(StoredPackage),
}

/// The converter's input, each record made as it is reached, so no file is held before its turn.
struct Records {
    items: Box<dyn Iterator<Item = Item> + Send>,
    now: Box<dyn Read + Send>,
}

impl Records {
    fn open(item: Item) -> io::Result<Box<dyn Read + Send>> {
        Ok(match item {
            Item::Record(record) => {
                let mut bytes = Vec::new();
                write_resolve_record(&mut bytes, &record)?;
                Box::new(io::Cursor::new(bytes))
            }
            Item::Document { name, path } => Self::with_file(&path, |header, length| {
                write_resolve_header(header, ResolveKind::Document, &name, length)
            })?,
            Item::Stored(package) => {
                Self::with_file(&package.files.join("package.json"), |header, length| {
                    let integrity = package.integrity.sri();
                    let (name, version) = (&package.name, &package.version);
                    write_stored_header(header, name, version, &integrity, length)
                })?
            }
        })
    }

    /// The header `header` writes for a file of the length it is given, and then the file.
    fn with_file(
        path: &Path,
        header: impl FnOnce(&mut Vec<u8>, u64) -> io::Result<()>,
    ) -> io::Result<Box<dyn Read + Send>> {
        let file = File::open(path)?;
        let length = file.metadata()?.len();
        let mut head = Vec::new();
        header(&mut head, length)?;
        Ok(Box::new(io::Cursor::new(head).chain(file.take(length))))
    }
}

impl Read for Records {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let read = self.now.read(buf)?;
            if read > 0 || buf.is_empty() {
                return Ok(read);
            }
            match self.items.next() {
                Some(item) => self.now = Self::open(item)?,
                None => return Ok(0),
            }
        }
    }
}

/// The records that say what is wanted.
fn asked(wanted: &Wanted<'_>) -> Vec<Item> {
    let mut items = vec![ResolveRecord::Root(wanted.package_json.to_vec())];
    items.extend(
        wanted
            .shared
            .iter()
            .map(|(name, version)| ResolveRecord::Shared {
                name: name.clone(),
                version: version.clone(),
            }),
    );
    items.extend(
        wanted
            .previous
            .map(|lock| ResolveRecord::Previous(lock.to_vec())),
    );
    items.into_iter().map(Item::Record).collect()
}

fn list(store: &PackageStore) -> Result<Vec<StoredPackage>, ResolveError> {
    store
        .list()
        .map_err(|e| ResolveError::Failed(format!("the stored packages could not be read: {e}")))
}

/// A record of every package on the phone, for its version to be preferred over others the
/// registry lists.
fn held(store: &PackageStore) -> Result<Vec<Item>, ResolveError> {
    Ok(list(store)?
        .into_iter()
        .map(|package| {
            Item::Record(ResolveRecord::Held {
                integrity: package.integrity.sri(),
            })
        })
        .collect())
}

/// One run of the converter over `items`.
fn round(
    converter: &dyn Converter,
    items: Vec<Item>,
    stop: &AtomicBool,
) -> Result<Resolved, ResolveError> {
    let records = Records {
        items: Box::new(items.into_iter().chain([Item::Record(ResolveRecord::End)])),
        now: Box::new(io::empty()),
    };
    convert::resolve(converter, Box::new(records), QUIET, stop)
}

impl From<Reason> for ResolveError {
    fn from(reason: Reason) -> Self {
        match reason {
            Reason::Blocked => Self::Blocked,
            Reason::Offline(why) => {
                log::warn!(target: "pidroid::packages", "npm could not be reached: {why}");
                Self::Offline("no connection".into())
            }
            Reason::Stalled => Self::Offline("it stopped answering".into()),
            Reason::StorageFull => Self::StorageFull,
            Reason::Stopped => Self::Stopped,
            other => Self::Failed(other.to_string()),
        }
    }
}

/// A user job that may `GET` these addresses of the registry and nothing else. It ends with the job.
pub(super) fn get_job(env: &FetchEnv, urls: &[String]) -> Result<UserJob, ResolveError> {
    let failed = |why: String| ResolveError::Failed(why);
    let pages = urls
        .iter()
        .map(|url| Ok(("GET", url::Url::parse(url)?)))
        .collect::<Result<Vec<_>, url::ParseError>>()
        .map_err(|e| failed(e.to_string()))?;
    // A job names a folder; nothing is written to this one.
    let scope = JobScope::new(&pages, "/workspace/.package-job", false).map_err(|e| failed(e.0))?;
    env.broker
        .user_job(scope)
        .map_err(|e| failed(e.to_string()))
}

async fn fetch_one(
    fetch: &PrivateFetch,
    job: &UserJob,
    store: &PackageStore,
    name: String,
    to: PathBuf,
) -> Result<(String, Option<PathBuf>), ResolveError> {
    let found = fetch::document(fetch, job.lease(), &name, &to, store.disk()).await?;
    Ok((name, found.then_some(to)))
}

/// Fetches the documents of `names` into `folder` and adds them to `documents`, `None` for a name the registry
/// does not have.
async fn fetch_documents(
    store: &PackageStore,
    env: &FetchEnv,
    names: Vec<String>,
    folder: &Path,
    documents: &mut BTreeMap<String, Option<PathBuf>>,
) -> Result<(), ResolveError> {
    for name in &names {
        // Before it is part of an address.
        if !name_ok(name) {
            let shown: String = name.chars().take(214).collect();
            return Err(ResolveError::Refused(format!(
                "{} is not a package name.",
                shown.escape_debug()
            )));
        }
        if documents.contains_key(name) {
            return Err(ResolveError::Failed(format!(
                "the converter asked for {name} again"
            )));
        }
    }
    let urls: Vec<String> = names.iter().map(|n| fetch::document_url(n)).collect();
    // Over this round's addresses, so no lease outlasts its round.
    let job = get_job(env, &urls)?;
    let first = documents.len();
    let requests: Vec<_> = names
        .into_iter()
        .enumerate()
        // Named by number: a package name is no file name.
        .map(|(i, name)| {
            let to = folder.join((first + i).to_string());
            fetch_one(&env.fetch, &job, store, name, to)
        })
        .collect();
    let fetched: Vec<_> = stream::iter(requests)
        .buffer_unordered(FETCHES)
        .try_collect()
        .await?;
    documents.extend(fetched);
    Ok(())
}

/// The lock, from the registry's documents, taking versions on the phone where they satisfy.
/// Dropping the future ends its requests and its converter and leaves nothing in the store.
pub async fn resolve_registry(
    store: &Arc<PackageStore>,
    env: &FetchEnv,
    wanted: &Wanted<'_>,
) -> Result<String, ResolveError> {
    let folder = store
        .staging()
        .map_err(|e| ResolveError::from(write_failed(e)))?;
    let stop = StopOnDrop::default();
    let mut documents = BTreeMap::new();
    loop {
        let mut items = asked(wanted);
        items.extend(documents.iter().map(
            |(name, path): (&String, &Option<PathBuf>)| match path {
                Some(path) => Item::Document {
                    name: name.clone(),
                    path: path.clone(),
                },
                None => Item::Record(ResolveRecord::NotFound { name: name.clone() }),
            },
        ));
        let (converter, stopped) = (env.converter.clone(), stop.flag());
        let on_phone = (!wanted.latest).then(|| store.clone());
        let answer = tokio::task::spawn_blocking(move || {
            if let Some(store) = on_phone {
                items.extend(held(&store)?);
            }
            round(&*converter, items, &stopped)
        })
        .await
        .map_err(|e| ResolveError::Failed(e.to_string()))??;
        match answer {
            Resolved::Lock(lock) => return Ok(lock),
            Resolved::Refused(why) | Resolved::Unmet { why, .. } => {
                return Err(ResolveError::Refused(why))
            }
            // Nothing asked for would ask the same again.
            Resolved::Missing(names) if names.is_empty() => {
                return Err(ResolveError::Failed("the converter gave no lock".into()))
            }
            Resolved::Missing(names) => {
                fetch_documents(store, env, names, folder.path(), &mut documents).await?;
            }
        }
    }
}

/// What the stored packages give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FromStore {
    Lock(String),
    /// They are not enough; `package` is the one they fall short of, where that is known.
    Short {
        package: Option<String>,
        /// A lock that does without the root's optional dependencies the stored packages cannot
        /// give, where only those are missing: npm may have them.
        without: Option<String>,
    },
}

/// The lock, from stored packages alone, reading those of the names resolution asks for. Blocking.
pub fn resolve_stored(
    store: &PackageStore,
    converter: &dyn Converter,
    wanted: &Wanted<'_>,
    stop: &AtomicBool,
) -> Result<FromStore, ResolveError> {
    let mut stored: BTreeMap<String, Vec<StoredPackage>> = BTreeMap::new();
    for package in list(store)? {
        if package.files.join("package.json").is_file() {
            stored
                .entry(package.name.clone())
                .or_default()
                .push(package);
        }
    }
    // Nested ones are done without; what `package.json` itself asks for is worth asking npm for.
    let declared = Declared::parse(wanted.package_json).ok();
    let left_out = |lock: &str| {
        let lock: serde_json::Value = serde_json::from_str(lock).ok()?;
        declared
            .as_ref()?
            .optional_dependencies
            .iter()
            .filter(|(alias, _)| !wanted.shared.contains_key(*alias))
            .find(|(alias, _)| {
                lock["packages"]
                    .get(format!("node_modules/{alias}"))
                    .is_none()
            })
            .map(|(alias, range)| target(alias, range).0.to_owned())
    };
    let mut names = BTreeSet::new();
    loop {
        let mut items = asked(wanted);
        for name in &names {
            match stored.get(name) {
                Some(packages) => items.extend(packages.iter().cloned().map(Item::Stored)),
                // None here: an optional package is done without.
                None => items.push(Item::Record(ResolveRecord::NotFound {
                    name: String::clone(name),
                })),
            }
        }
        // What is refused from the stored packages alone may not be with the registry's listings.
        return Ok(match round(converter, items, stop)? {
            Resolved::Lock(lock) => match left_out(&lock) {
                None => FromStore::Lock(lock),
                package => FromStore::Short {
                    package,
                    without: Some(lock),
                },
            },
            Resolved::Unmet { package, .. } => FromStore::Short {
                package: Some(package),
                without: None,
            },
            Resolved::Refused(_) => FromStore::Short {
                package: None,
                without: None,
            },
            Resolved::Missing(missing) => {
                let mut new = false;
                for name in missing {
                    new |= names.insert(name);
                }
                // A name asked for again has stored packages that say nothing usable.
                if new {
                    continue;
                }
                FromStore::Short {
                    package: None,
                    without: None,
                }
            }
        });
    }
}
