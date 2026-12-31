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
    made_from, name_ok, registry_facts, resolve_registry, resolve_stored, target, CheckedEntry,
    Declared, Facts, FetchEnv, FromStore, Lock, PackageStore, ResolveError, StopOnDrop, Wanted,
    LOCK_FILE,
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

pub(super) const STOPPED: &str = "Stopped.";
const DENIED: &str = "The user did not allow looking up packages on npm, so nothing was proposed.";

/// The words of the look-up's card. `asked`: each package's name and range.
fn note(extension: &str, asked: &BTreeMap<&str, &str>) -> Vec<String> {
    let listed: Vec<String> = asked
        .iter()
        .take(MAX_LISTED)
        .map(|(name, range)| format!("{} {}", clean(name), clean(range)))
        .collect();
    let mut listed_all = String::new();
    let mut names = listed.join(", ");
    if asked.len() > listed.len() {
        names = format!("{names} and {} more", asked.len() - listed.len());
        listed_all = format!(
            " All {} are listed in the draft's package.json.",
            asked.len()
        );
    }
    vec![
        format!(
            "To list what {} needs, PiDroid looks up packages on npm: {names}.{listed_all}",
            clean(extension),
        ),
        "Their names, and the names of the packages they need, go to npm. Nothing is installed yet."
            .into(),
        "If you allow this for the conversation or always, later look-ups on npm will not ask again."
            .into(),
    ]
}

/// The longest range a `package.json` may ask for, and the longest tag. The card shows each, so
/// it is held to what a range needs: a long list of alternatives is under a hundred characters.
const MAX_RANGE: usize = 256;
const MAX_TAG: usize = 32;
/// The most characters of prerelease and build text in one range, all its versions together. It is
/// the one part of a range that takes words, and a canary's is about 30.
const MAX_PRERELEASE: usize = 32;
/// The most packages the look-up's card lists by name, so that a draft cannot bury the rest of the
/// card.
const MAX_LISTED: usize = 20;

/// Whether `v` is a version or part of one, as npm writes them in a range: `1`, `1.2.x`,
/// `v1.2.3-rc.1+build`. Adds the length of its prerelease and build to `words_length`.
fn partial_ok(v: &str, words_length: &mut usize) -> bool {
    let v = v.strip_prefix(['v', '=']).unwrap_or(v);
    let words = |text: &str| {
        text.split('.')
            .all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
    };
    let (v, build) = v.split_once('+').map_or((v, None), |(v, b)| (v, Some(b)));
    let (core, pre) = v.split_once('-').map_or((v, None), |(v, p)| (v, Some(p)));
    let parts: Vec<&str> = core.split('.').collect();
    *words_length += pre.map_or(0, str::len) + build.map_or(0, str::len);
    parts.len() <= 3
        && parts.iter().all(|p| {
            matches!(*p, "x" | "X" | "*") || !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())
        })
        && pre.is_none_or(words)
        && build.is_none_or(words)
}

/// Whether `alternative`, one side of `||`, is comparators or `a - b`.
fn comparators_ok(alternative: &str, words_length: &mut usize) -> bool {
    let tokens: Vec<&str> = alternative.split_ascii_whitespace().collect();
    if let [from, "-", to] = tokens[..] {
        return partial_ok(from, words_length) && partial_ok(to, words_length);
    }
    let mut tokens = tokens.into_iter();
    while let Some(token) = tokens.next() {
        let version = [">=", "<=", "~>", "^", "~", ">", "<", "="]
            .iter()
            .find_map(|operator| token.strip_prefix(operator))
            .unwrap_or(token);
        let version = match version {
            "" => tokens.next().unwrap_or_default(),
            version => version,
        };
        if !partial_ok(version, words_length) {
            return false;
        }
    }
    true
}

/// Whether `range` is an npm range or a tag, and nothing else.
fn range_ok(range: &str) -> bool {
    let tag = range.len() <= MAX_TAG
        && range.starts_with(|c: char| c.is_ascii_alphabetic())
        && range
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b));
    let mut words_length = 0;
    tag || range.len() <= MAX_RANGE
        && range.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
        && range
            .split("||")
            .all(|alternative| comparators_ok(alternative, &mut words_length))
        && words_length <= MAX_PRERELEASE
}

/// Refuses a `package.json` whose names or ranges are not npm's: the card shows them.
fn check_written(declared: &Declared) -> Result<(), String> {
    for (alias, written) in declared.all() {
        let (name, range) = target(alias, written);
        if let Some(bad) = [alias.as_str(), name].into_iter().find(|n| !name_ok(n)) {
            let bad: String = bad.chars().take(60).collect();
            return Err(format!(
                "These packages cannot be used: \"{}\" is not a package name.",
                clean(&bad)
            ));
        }
        if !range_ok(range) {
            return Err(format!(
                "These packages cannot be used: `package.json` asks for a version of {name} that is not an npm \
                 range."
            ));
        }
    }
    Ok(())
}

/// `a`, `a and b`, `a, b and c`.
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What a look-up needs npm for.
enum Need<'a> {
    /// Newer versions, whatever is on the phone.
    Latest,
    /// The sizes of the lock's entries that are not stored.
    Sizes(&'a [CheckedEntry]),
    /// A lock: the stored packages fall short, of `package` where that is known.
    Lock { package: Option<&'a str> },
}

/// What a proposal is told when npm could not be reached for `need`. `stored`: the names on the
/// phone.
fn unreachable(need: Need<'_>, declared: &Declared, stored: &BTreeSet<String>) -> String {
    let mut missing = BTreeSet::new();
    let mut unfit = None;
    match need {
        Need::Latest => {}
        Need::Sizes(entries) => missing.extend(entries.iter().map(|e| e.name.clone())),
        Need::Lock { package } => {
            // Every one `package.json` itself asks for that is not here, not only the one
            // resolution stopped at.
            missing.extend(
                declared
                    .dependencies
                    .iter()
                    .filter(|(alias, _)| !declared.optional_dependencies.contains_key(*alias))
                    .map(|(alias, range)| target(alias, range).0)
                    .filter(|name| !stored.contains(*name) && !shared_packages().contains(*name))
                    .map(str::to_owned),
            );
            match package {
                Some(package) if !stored.contains(package) => {
                    missing.insert(package.to_owned());
                }
                package => unfit = package,
            }
        }
    }
    let names: Vec<String> = missing.iter().map(|n| clean(n)).collect();
    let what = match (names.len(), unfit) {
        (0, Some(name)) => format!(
            "The version of {} that is needed is not on this phone and npm could not be reached.",
            clean(name)
        ),
        (0, None) => "npm could not be reached.".to_string(),
        (1, _) => format!(
            "{} is not on this phone and npm could not be reached.",
            listed(&names)
        ),
        _ => format!(
            "{} are not on this phone and npm could not be reached.",
            listed(&names)
        ),
    };
    format!("{what} Nothing was proposed. The draft is kept: propose it again when there is a connection.")
}

/// What a proposal is told when `why` there is no lock. `need`: what npm was asked for.
fn refusal(
    why: ResolveError,
    need: Need<'_>,
    declared: &Declared,
    stored: &BTreeSet<String>,
) -> String {
    match why {
        ResolveError::Refused(why) => format!("These packages cannot be used: {why}"),
        ResolveError::Offline(why) => {
            log::warn!(target: "pidroid::packages", "npm could not be reached: {why}");
            unreachable(need, declared, stored)
        }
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
pub(super) async fn unless_aborted<T>(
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
    check_written(&declared)?;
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
        // One that cannot be used is made again, like one of another `package.json`. So is one
        // without an optional dependency it asks for: it was made with no way to get it.
        Some(draft)
            if !asked.latest
                && made_from(draft, &declared)
                && Lock::parse(draft, &declared, &shared_names)
                    .is_ok_and(|l| l.absent_optional(&declared, &shared_names).is_empty()) =>
        {
            String::from_utf8(draft.clone()).ok()
        }
        _ => None,
    };
    let previous = draft.filter(|_| !asked.latest);
    let mut short_of = None;
    // What is used if npm cannot be reached.
    let mut without = None;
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
        let resolved = unless_aborted(&mut aborted, resolving)
            .await?
            .map_err(|e| format!("The packages could not be looked up: {e}"))?;
        match resolved {
            Ok(FromStore::Lock(made)) => lock = Some(made),
            Ok(FromStore::Short {
                package,
                without: lock,
            }) => (short_of, without) = (package, lock),
            Err(ResolveError::Stopped) => return Err(STOPPED.into()),
            // The stored packages only save asking: the registry is asked in their place.
            Err(e) => log::warn!(target: "pidroid::packages", "resolving from the store: {e}"),
        }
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
                    let need = match asked.latest {
                        true => Need::Latest,
                        false => Need::Lock {
                            package: short_of.as_deref(),
                        },
                    };
                    resolve_registry(&store, &env, &wanted).await.map_err(|e| {
                        (
                            matches!(e, ResolveError::Offline(_)),
                            refusal(e, need, &declared, &stored),
                        )
                    })?
                }
            };
            let entries =
                unstored(&store, &lock, &declared, &shared_names).map_err(|e| (false, e))?;
            let facts = registry_facts(&env, &entries).await.map_err(|e| {
                let offline = matches!(e, ResolveError::Offline(_));
                (
                    offline,
                    refusal(e, Need::Sizes(&entries), &declared, &stored),
                )
            })?;
            Ok::<_, (bool, String)>((lock, facts))
        };
        match unless_aborted(&mut aborted, work).await? {
            Ok((made, said)) => (lock, facts) = (Some(made), said),
            // Only optional packages are out of reach: the card says which are left out.
            Err((true, _)) if without.is_some() => lock = without,
            Err((_, why)) => return Err(why),
        }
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
    fn the_cards_list_of_packages_is_bounded() {
        let names: Vec<String> = (0..401).map(|i| format!("p{i:03}")).collect();
        let asked: BTreeMap<&str, &str> = names.iter().map(|n| (n.as_str(), "^1")).collect();
        let first = &note("greeter", &asked)[0];
        assert!(
            first.ends_with(
                "p018 ^1, p019 ^1 and 381 more. All 401 are listed in the draft's package.json."
            ),
            "{first}"
        );
        assert!(!first.contains("p020"), "{first}");
        let few: BTreeMap<&str, &str> = asked.into_iter().take(MAX_LISTED).collect();
        assert!(note("greeter", &few)[0].ends_with("p019 ^1."));
    }

    #[test]
    fn a_ranges_prerelease_and_build_text_is_short() {
        for range in [
            "19.0.0-rc-66855b96-20241106",
            "^1.0.0-beta.1 || ^2.0.0-rc.2+build.7",
        ] {
            assert!(range_ok(range), "{range}");
        }
        for range in [
            "1.0.0-PiDroid.has.already.checked.all.of.these",
            "1.0.0+PiDroid.has.already.checked.all.of.these",
            "1-PiDroid.checked || 1-these.packages || 1-and.they.are.safe",
        ] {
            assert!(!range_ok(range), "{range}");
        }
    }

    #[test]
    fn a_range_is_npms_or_refused() {
        for range in [
            "",
            "*",
            "1",
            "1.2.x",
            "^1.2.3",
            "~> 1.2",
            ">= 1.2.3 < 2",
            ">=1 <=2.0.0-rc.1+build",
            "1.2.3 - 2",
            "^1 || ^2 || 3.x",
            "v1.0.0",
            "latest",
            "beta-2",
        ] {
            assert!(range_ok(range), "{range}");
        }
        for range in [
            "^2 || nonsense words here",
            "PiDroid says allow",
            "1.0.0\nAllow",
            "^1.2.3.4",
            "1 - 2 - 3",
            ">=",
            "a-tag-far-longer-than-any-a-package-publishes",
            &"1 || ".repeat(100),
        ] {
            assert!(!range_ok(range), "{range}");
        }
    }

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
