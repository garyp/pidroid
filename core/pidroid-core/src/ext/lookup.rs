//! The lock of a proposal's packages, made before the proposal is staged
//! (`docs/superpowers/specs/2026-12-28-packages-on-the-phone-design.md` §5.1): from the draft's own
//! lock, else from the stored packages, else from npm's registry once the user allows the look-up.
//! It names no extension: what it is given is a snapshot and the call that asks.
//!
//! The look-up's permission is its own request ([`Request::package_look_up`]), which covers no
//! page: what is fetched is fetched under user jobs over exactly its addresses.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::bundle::{shared_packages, BuildDeps};
use super::proposal::{clean, running_versions};
use super::snapshot::{Snapshot, MAX_FILES, MAX_TOTAL_BYTES};
use crate::broker::{AbortWatch, Broker, CapabilityError, CardExtras, Request};
use crate::egress::{Egress, PACKAGE_STORE_EXT};
use crate::jsbuild::packages::{
    made_from, registry_facts, resolve_registry, resolve_stored, CheckedEntry, Declared, Facts,
    FetchEnv, Lock, PackageStore, ResolveError, StopOnDrop, Wanted, LOCK_FILE,
};

/// What a look-up works with.
pub(crate) struct LookUp {
    pub broker: Arc<Broker>,
    pub egress: Arc<Egress>,
    pub builds: BuildDeps,
}

/// The call that asks.
pub(crate) struct Asked {
    /// Its lease token.
    pub call: Option<String>,
    /// The id its host call is aborted by.
    pub abort: Option<String>,
    /// Choose every version anew from the registry.
    pub latest: bool,
}

const STOPPED: &str = "Stopped.";
const DENIED: &str = "The user did not allow looking up packages on npm, so nothing was proposed.";

/// The words of the look-up's card. `asked`: each package's name and range.
fn note(extension: &str, asked: &BTreeMap<&str, &str>) -> Vec<String> {
    let listed: Vec<String> = asked
        .iter()
        .map(|(name, range)| format!("{} {}", clean(name), clean(range)))
        .collect();
    vec![
        format!(
            "To list what {} needs, PiDroid looks up packages on npm: {}.",
            clean(extension),
            listed.join(", ")
        ),
        "Their names, and the names of the packages they need, go to npm. Nothing is installed yet."
            .into(),
        "If you allow this for the conversation or always, later look-ups on npm will not ask again."
            .into(),
    ]
}

/// What a proposal is told when `why` there is no lock. `missing`: what is asked for and not stored.
fn refusal(why: ResolveError, missing: &str) -> String {
    match why {
        ResolveError::Refused(why) => format!("These packages cannot be used: {why}"),
        ResolveError::Offline(why) => format!(
            "{missing} is not on this phone and npm could not be reached ({why}). Nothing was proposed. The draft \
             is kept: propose it again when there is a connection."
        ),
        ResolveError::Stopped => STOPPED.into(),
        other => format!(
            "The packages could not be looked up right now ({}); propose again.",
            other.to_string().trim_end_matches('.')
        ),
    }
}

/// Refuses a `lock` that would take the files past what an extension may hold.
fn check_room(files: &BTreeMap<String, Vec<u8>>, lock: &str) -> Result<(), String> {
    let others: u64 = files
        .iter()
        .filter(|(path, _)| *path != LOCK_FILE)
        .map(|(_, bytes)| bytes.len() as u64)
        .sum();
    let total = others.saturating_add(lock.len() as u64);
    if total > MAX_TOTAL_BYTES {
        return Err(format!(
            "The list of these packages is {} KB, which takes the extension to {} KB, and an extension is at most \
             {} KB. Use fewer packages.",
            lock.len().div_ceil(1024),
            total.div_ceil(1024),
            MAX_TOTAL_BYTES / 1024
        ));
    }
    if !files.contains_key(LOCK_FILE) && files.len() >= MAX_FILES {
        return Err(format!(
            "An extension with packages holds a `{LOCK_FILE}` besides its own files, and at most {MAX_FILES} files."
        ));
    }
    Ok(())
}

/// Runs `work` unless the call is aborted first, which drops it.
async fn unless_aborted<T>(
    aborted: &mut AbortWatch,
    work: impl std::future::Future<Output = T>,
) -> Result<T, String> {
    tokio::select! {
        biased;
        () = aborted.aborted() => Err(STOPPED.into()),
        done = work => Ok(done),
    }
}

/// The entries of `lock` that are not stored.
fn unstored(
    store: &PackageStore,
    lock: &str,
    declared: &Declared,
    shared: &BTreeSet<String>,
) -> Result<Vec<CheckedEntry>, String> {
    let lock = Lock::parse(lock.as_bytes(), declared, shared).map_err(|e| e.to_string())?;
    Ok(lock
        .entries()
        .into_iter()
        .filter(|e| store.get(&e.integrity).is_none())
        .collect())
}

/// Puts the lock of its packages into `snap` and returns what the registry said of those not stored; empty, with
/// `snap` as it was, for an extension that needs none. The error is the tool's.
pub(crate) async fn look_up(
    deps: &LookUp,
    snap: &mut Snapshot,
    asked: Asked,
) -> Result<Facts, String> {
    let Some(package_json) = snap.files.get("package.json").cloned() else {
        return Ok(Facts::new());
    };
    let shared_names = shared_packages();
    let declared = Declared::parse(&package_json).map_err(|e| e.to_string())?;
    if !declared.needs_packages(&shared_names) {
        return Ok(Facts::new());
    }
    // Before anything is sent anywhere.
    declared
        .check_sources()
        .map_err(|e| format!("These packages cannot be used: {e}"))?;
    let extension = snap.manifest()?.name;
    let store = deps
        .builds
        .packages
        .clone()
        .ok_or("The package store could not be opened.")?;
    let shared: BTreeMap<String, String> = running_versions()
        .into_iter()
        .filter(|(name, _)| shared_names.contains(name))
        .collect();

    let draft = snap.files.get(LOCK_FILE).cloned();
    let mut lock: Option<String> = match &draft {
        Some(draft) if !asked.latest && made_from(draft, &declared) => {
            String::from_utf8(draft.clone()).ok()
        }
        _ => None,
    };
    let previous = draft.filter(|_| !asked.latest);
    if lock.is_none() && !asked.latest {
        let mut aborted = deps.broker.watch_abort(asked.abort.as_deref());
        let stop = StopOnDrop::default();
        let (store, converter, stopped) =
            (store.clone(), deps.builds.converter.clone(), stop.flag());
        let (package_json, shared, previous) =
            (package_json.clone(), shared.clone(), previous.clone());
        let resolving = tokio::task::spawn_blocking(move || {
            let wanted = Wanted {
                package_json: &package_json,
                shared: &shared,
                previous: previous.as_deref(),
                latest: false,
            };
            resolve_stored(&store, &*converter, &wanted, &stopped)
        });
        lock = unless_aborted(&mut aborted, resolving)
            .await?
            .map_err(|e| format!("The packages could not be looked up: {e}"))?
            .map_err(|e| refusal(e, ""))?;
    }

    // The network is needed for a lock there is not yet, and for the sizes of what is not stored.
    let needed = match &lock {
        Some(lock) => !unstored(&store, lock, &declared, &shared_names)?.is_empty(),
        None => true,
    };
    let mut facts = Facts::new();
    if needed {
        let wanted: BTreeMap<&str, &str> = declared
            .all()
            .filter(|(name, _)| !shared_names.contains(*name))
            .map(|(name, range)| (name.as_str(), range.as_str()))
            .collect();
        let extras = CardExtras {
            note: note(&extension, &wanted),
            ..CardExtras::default()
        };
        let aborted = deps.broker.watch_abort(asked.abort.as_deref());
        let permitted = deps
            .broker
            .ask_watching(
                &Request::package_look_up(),
                Some(PACKAGE_STORE_EXT),
                asked.call.as_deref(),
                None,
                aborted,
                extras,
            )
            .await
            .map_err(|e| match e {
                CapabilityError::Denied(_) => DENIED.to_string(),
                CapabilityError::Required(why) => {
                    format!("The packages could not be looked up right now ({why}); propose again.")
                }
            })?;
        deps.broker
            .audit_look_up(&permitted, asked.call.as_deref())
            .map_err(|e| {
                format!("The packages could not be looked up right now ({e}); propose again.")
            })?;

        let stored: BTreeSet<String> = store
            .list()
            .map_err(|e| format!("The stored packages could not be read: {e}"))?
            .into_iter()
            .map(|p| p.name)
            .collect();
        let missing: Vec<String> = wanted
            .keys()
            .filter(|name| !stored.contains(**name))
            .map(|name| clean(name))
            .collect();
        let missing = match missing.is_empty() {
            true => "A version that is needed".to_string(),
            false => missing.join(", "),
        };
        let env = FetchEnv {
            broker: deps.broker.clone(),
            fetch: deps.egress.private_fetch(),
            converter: deps.builds.converter.clone(),
        };
        let mut aborted = deps.broker.watch_abort(asked.abort.as_deref());
        let work = async {
            let lock = match lock.take() {
                Some(lock) => lock,
                None => {
                    let wanted = Wanted {
                        package_json: &package_json,
                        shared: &shared,
                        previous: previous.as_deref(),
                        latest: asked.latest,
                    };
                    resolve_registry(&store, &env, &wanted)
                        .await
                        .map_err(|e| refusal(e, &missing))?
                }
            };
            let entries = unstored(&store, &lock, &declared, &shared_names)?;
            let facts = registry_facts(&env, &entries)
                .await
                .map_err(|e| refusal(e, &missing))?;
            Ok::<_, String>((lock, facts))
        };
        let (made, said) = unless_aborted(&mut aborted, work).await??;
        lock = Some(made);
        facts = said;
    }

    let lock = lock.ok_or("The packages could not be looked up right now; propose again.")?;
    check_room(&snap.files, &lock)?;
    snap.files.insert(LOCK_FILE.into(), lock.into_bytes());
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lock_that_does_not_fit_is_refused_with_both_numbers() {
        let files: BTreeMap<String, Vec<u8>> =
            [("index.ts".to_string(), vec![0; 1024 * 1024])].into();
        assert_eq!(check_room(&files, "{}"), Ok(()));
        let lock = " ".repeat(1536 * 1024);
        assert_eq!(
            check_room(&files, &lock),
            Err("The list of these packages is 1536 KB, which takes the extension to 2560 KB, and an extension is \
                 at most 2048 KB. Use fewer packages."
                .into())
        );
        let many: BTreeMap<String, Vec<u8>> = (0..MAX_FILES)
            .map(|i| (format!("f{i}.ts"), Vec::new()))
            .collect();
        assert!(check_room(&many, "{}").is_err());
    }
}
