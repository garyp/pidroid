//! The lock of a consumer's `package.json`, made by the converter from the stored packages
//! (`Op::Resolve`, `docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md` §5.1). What
//! the stored files and the converter's answer hold is another's.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use pidroid_convert_wire::{
    write_resolve_header, write_resolve_record, ResolveKind, ResolveRecord, Resolved,
};

use super::PackageStore;
use crate::convert::{self, Converter};

/// The longest the converter may give no answer.
const QUIET: Duration = Duration::from_secs(120);

/// What a lock is made for.
pub struct Wanted<'a> {
    pub package_json: &'a [u8],
    /// The packages PiDroid provides: name to running version.
    pub shared: &'a BTreeMap<String, String>,
    /// A lock to start from.
    pub previous: Option<&'a [u8]>,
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

/// One record of the converter's input: in hand, or with its body in a file.
enum Item {
    Record(ResolveRecord),
    File {
        kind: ResolveKind,
        name: String,
        path: PathBuf,
    },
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
            Item::File { kind, name, path } => {
                let file = File::open(path)?;
                let length = file.metadata()?.len();
                let mut header = Vec::new();
                write_resolve_header(&mut header, kind, &name, length)?;
                Box::new(io::Cursor::new(header).chain(file.take(length)))
            }
        })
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

/// A record of every package on the phone.
fn stored(store: &PackageStore) -> Result<Vec<Item>, ResolveError> {
    let packages = store
        .list()
        .map_err(|e| ResolveError::Failed(format!("the stored packages could not be read: {e}")))?;
    Ok(packages
        .into_iter()
        .filter_map(|package| {
            let path = package.files.join("package.json");
            path.is_file().then(|| Item::File {
                kind: ResolveKind::Stored,
                name: package.integrity.sri(),
                path,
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
        items: Box::new(
            items
                .into_iter()
                .chain([Item::Record(ResolveRecord::End)]),
        ),
        now: Box::new(io::empty()),
    };
    convert::resolve(converter, Box::new(records), QUIET, stop)
}

/// The lock, from stored packages alone; `None` when they are not enough. Blocking.
pub fn resolve_stored(
    store: &PackageStore,
    converter: &dyn Converter,
    wanted: &Wanted<'_>,
    stop: &AtomicBool,
) -> Result<Option<String>, ResolveError> {
    let mut items = asked(wanted);
    items.extend(stored(store)?);
    // What is refused from the stored packages alone may not be with the registry's listings.
    Ok(match round(converter, items, stop)? {
        Resolved::Lock(lock) => Some(lock),
        Resolved::Missing(_) | Resolved::Refused(_) => None,
    })
}
