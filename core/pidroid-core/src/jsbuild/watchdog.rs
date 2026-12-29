//! The boot watchdog: an overlay generation that keeps PiDroid from starting is set aside, and the
//! original code boots instead.
//!
//! Every start ([`crate::agent::Agent::start`]) that boots an overlay generation first writes a start counter for it to
//! `<data>/js/overlay/boot.json` (temp, fsync, rename, directory sync), so a boot that never returns (a crash, a loop, a
//! kill) still counts. A boot that gets as far as the runtime answering its first call ([`BootWatchdog::record_ok`])
//! resets the counter. At [`MAX_FAILED_BOOTS`] counted starts in a row with no good boot, the next start does not boot the
//! generation: it falls back to the base ([`GenerationStore::fall_back_to_base`]) and the generation is parked.
//!
//! What counts and what does not:
//!
//! - Only overlay generations count. A start on the base alone never counts, and clears whatever the file held.
//! - A start that fails because the build could not be made right now (a converter timeout, a full disk:
//!   [`BootWatchdog::forgive`]) is not a code fault and is taken back off the count.
//! - Only [`crate::agent::Agent::start`] counts. A restart onto a new generation while the app runs (the install path,
//!   [`super::install`]) answers for itself: it reverts, parks a code fault and tells the user, so the watchdog neither
//!   counts it nor files a second notice.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::generations::{replace_atomic, GenerationStore};

/// Counted starts in a row, without a good boot, after which the generation is set aside.
pub const MAX_FAILED_BOOTS: u32 = 2;

const FILE: &str = "boot.json";

/// Why a generation is being set aside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParkReason {
    pub generation: u64,
    /// How many starts in a row did not finish.
    pub failed_boots: u32,
}

impl ParkReason {
    /// What Settings shows next to the parked generation.
    pub fn text(&self) -> String {
        format!(
            "it kept PiDroid from starting ({} starts in a row did not finish)",
            self.failed_boots
        )
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    generation: u64,
    /// Starts of `generation` since its last good boot.
    starts: u32,
}

/// The start counter of the active overlay generation.
#[derive(Debug, Clone)]
pub struct BootWatchdog {
    path: PathBuf,
}

/// What [`BootWatchdog::begin`] decided for this start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begun {
    /// No overlay is active: the base boots, uncounted.
    BaseOnly,
    /// The overlay generation boots; its start is recorded.
    Overlay(u64),
    /// The generation kept the app from starting: it is parked and the base boots.
    FellBack(ParkReason),
}

impl BootWatchdog {
    /// The watchdog of the data directory `root` (`<root>/js/overlay/boot.json`; the overlay directory must exist, as
    /// [`GenerationStore::open`] makes it).
    pub fn new(root: &Path) -> Self {
        Self {
            path: root.join("js").join("overlay").join(FILE),
        }
    }

    fn read(&self) -> State {
        match std::fs::read(&self.path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                // Replaced atomically, so this is not a torn write; the next start overwrites it.
                log::warn!(target: "pidroid::jsbuild", "boot watchdog state is unreadable ({e}); counting from zero");
                State::default()
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => State::default(),
            Err(e) => {
                log::warn!(target: "pidroid::jsbuild", "reading the boot watchdog state: {e}");
                State::default()
            }
        }
    }

    fn write(&self, state: State) -> io::Result<()> {
        replace_atomic(
            &self.path,
            &serde_json::to_vec(&state).map_err(io::Error::other)?,
        )
    }

    /// [`Self::write`] for a state that lowers the count. When it cannot be written (a full disk), the file is removed
    /// instead, which still works there: a count that should be lower must not stay to set the generation aside.
    fn write_or_clear(&self, state: State) -> io::Result<()> {
        self.write(state).or_else(|e| {
            log::warn!(target: "pidroid::jsbuild", "writing the boot watchdog state: {e}; forgetting the count");
            self.clear()
        })
    }

    /// Counts a start of generation `gen`, durably, before its boot begins.
    pub fn record_start(&self, gen: u64) -> io::Result<()> {
        let s = self.read();
        let starts = if s.generation == gen {
            s.starts.saturating_add(1)
        } else {
            1
        };
        self.write(State {
            generation: gen,
            starts,
        })
    }

    /// Generation `gen` booted (its host check and a first call succeeded): the count starts again.
    pub fn record_ok(&self, gen: u64) -> io::Result<()> {
        let s = self.read();
        if s.generation == gen && s.starts > 0 {
            self.write_or_clear(State {
                generation: gen,
                starts: 0,
            })?;
        }
        Ok(())
    }

    /// Takes the latest counted start of `gen` back: it failed for a reason that is not the generation's code.
    pub fn forgive(&self, gen: u64) -> io::Result<()> {
        let s = self.read();
        if s.generation == gen && s.starts > 0 {
            self.write_or_clear(State {
                generation: gen,
                starts: s.starts - 1,
            })?;
        }
        Ok(())
    }

    /// Forgets the count if it is generation `gen`'s, which is then as new to the watchdog.
    pub fn forget(&self, gen: u64) -> io::Result<()> {
        if self.read().generation == gen {
            self.clear()?;
        }
        Ok(())
    }

    /// Forgets the count (the base boots, or the generation was set aside).
    pub fn clear(&self) -> io::Result<()> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        }
        crate::datadir::sync_dir(self.path.parent().unwrap_or(Path::new(".")))
    }

    /// The generation the counted starts say to set aside, when there is one: [`MAX_FAILED_BOOTS`] starts in a row
    /// with no good boot between them.
    pub fn should_boot_base(&self) -> Option<ParkReason> {
        let s = self.read();
        (s.starts >= MAX_FAILED_BOOTS).then_some(ParkReason {
            generation: s.generation,
            failed_boots: s.starts,
        })
    }

    /// The decision for one start, made before anything of the JavaScript is loaded: base only (uncounted), the active
    /// overlay (its start counted, durably), or a fall-back to the base when that overlay already failed
    /// [`MAX_FAILED_BOOTS`] starts in a row. The fall-back works however the generation's directory looks, and parks the
    /// generation when it can.
    pub fn begin(&self, store: &GenerationStore, record: bool) -> io::Result<Begun> {
        let Some(active) = store.active_generation() else {
            if let Err(e) = self.clear() {
                log::warn!(target: "pidroid::jsbuild", "clearing the boot watchdog state: {e}");
            }
            return Ok(Begun::BaseOnly);
        };
        if let Some(reason) = self.should_boot_base().filter(|r| r.generation == active) {
            // `active` goes first, so an error after that (a failed directory sync, a park write) still leaves the base
            // booting; the notice is then still owed. Only a generation that is still active is a failure.
            if let Err(e) = store.fall_back_to_base(active, &reason.text()) {
                if store.active_generation() == Some(active) {
                    return Err(e);
                }
                log::warn!(target: "pidroid::jsbuild", "setting generation {active} aside: {e}");
            }
            if let Err(e) = self.clear() {
                log::warn!(target: "pidroid::jsbuild", "clearing the boot watchdog state: {e}");
            }
            return Ok(Begun::FellBack(reason));
        }
        if record {
            self.record_start(active)?;
        }
        Ok(Begun::Overlay(active))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jsbuild::generations::GenMeta;
    use crate::jsbuild::overlay::{Overlay, OverlayEntry};

    fn setup() -> (tempfile::TempDir, GenerationStore, BootWatchdog) {
        let root = tempfile::tempdir().unwrap();
        let store = GenerationStore::open(root.path()).unwrap();
        let dog = BootWatchdog::new(root.path());
        (root, store, dog)
    }

    fn install(store: &GenerationStore, tag: &str) -> u64 {
        let mut o = Overlay::default();
        o.files.insert(
            "src/new.ts".into(),
            OverlayEntry::New {
                bytes: tag.as_bytes().to_vec(),
            },
        );
        store
            .install(
                &o,
                GenMeta {
                    base_commit: "abc".into(),
                    commit: "abc".into(),
                    interface: 3,
                    created_ms: 1,
                    smoke: Default::default(),
                    snapshot_digest: tag.into(),
                    description: tag.into(),
                    changes: Vec::new(),
                },
            )
            .unwrap()
    }

    #[test]
    fn a_start_that_cannot_be_taken_back_is_forgotten() {
        let (root, store, dog) = setup();
        let id = install(&store, "a");
        store.activate(Some(id)).unwrap();
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(id));
        // A directory where the rewrite's temporary file goes fails the write, as a full disk does.
        std::fs::create_dir(root.path().join("js/overlay/boot.tmp")).unwrap();
        dog.forgive(id).unwrap();
        assert!(!root.path().join("js/overlay/boot.json").exists());
    }

    #[test]
    fn one_failed_boot_does_not_park() {
        let (_root, store, dog) = setup();
        let id = install(&store, "one");
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(id));
        // The boot failed: the next start tries the generation again.
        assert_eq!(dog.should_boot_base(), None);
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(id));
        assert_eq!(store.active_generation(), Some(id));
        assert_eq!(store.list()[0].parked, None);
    }

    #[test]
    fn two_failed_boots_park_and_boot_the_base() {
        let (_root, store, dog) = setup();
        let id = install(&store, "one");
        dog.begin(&store, true).unwrap();
        dog.begin(&store, true).unwrap();
        let begun = dog.begin(&store, true).unwrap();
        let Begun::FellBack(reason) = begun else {
            panic!("{begun:?}")
        };
        assert_eq!((reason.generation, reason.failed_boots), (id, 2));
        assert_eq!(store.active_generation(), None);
        assert!(store.active().is_none());
        let list = store.list();
        assert_eq!(list[0].parked.as_deref(), Some(reason.text().as_str()));
        assert!(!list[0].active);
        // The base boots from here on, uncounted.
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::BaseOnly);
    }

    /// A start recorded with no ok, then a new process (a new watchdog over the same directory).
    #[test]
    fn a_crash_counts_as_a_failed_boot() {
        let (root, store, dog) = setup();
        let id = install(&store, "one");
        dog.begin(&store, true).unwrap();
        drop(dog);
        let dog = BootWatchdog::new(root.path());
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(id));
        let dog = BootWatchdog::new(root.path());
        assert!(matches!(
            dog.begin(&store, true).unwrap(),
            Begun::FellBack(_)
        ));
    }

    #[test]
    fn a_good_boot_resets_the_count() {
        let (_root, store, dog) = setup();
        let id = install(&store, "one");
        dog.begin(&store, true).unwrap();
        dog.begin(&store, true).unwrap();
        // The second one got through.
        dog.record_ok(id).unwrap();
        assert_eq!(dog.should_boot_base(), None);
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(id));
        // One failure after a good boot is still one failure.
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(id));
        assert!(matches!(
            dog.begin(&store, true).unwrap(),
            Begun::FellBack(_)
        ));
    }

    /// A parked generation is never booted or activated again, even when `active` still names it.
    #[test]
    fn parked_generation_is_not_reactivated_on_restart() {
        let (root, store, dog) = setup();
        let id = install(&store, "one");
        dog.begin(&store, true).unwrap();
        dog.begin(&store, true).unwrap();
        dog.begin(&store, true).unwrap();
        let store = GenerationStore::open(root.path()).unwrap();
        assert_eq!(store.active_generation(), None);
        assert_eq!(
            store.activate(Some(id)).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        // A crash between the two steps of the fall-back is the other order: parked, `active` still there.
        let two = install(&store, "two");
        store.park(two, "x").unwrap();
        assert_eq!(
            std::fs::read_to_string(store.root().join("active")).unwrap(),
            two.to_string()
        );
        assert_eq!(store.active_generation(), None);
        assert!(store.read_active().unwrap().is_none());
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::BaseOnly);
    }

    #[test]
    fn base_only_boots_are_never_counted() {
        let (_root, store, dog) = setup();
        for _ in 0..5 {
            assert_eq!(dog.begin(&store, true).unwrap(), Begun::BaseOnly);
        }
        assert!(!dog.path.exists());
        assert_eq!(dog.should_boot_base(), None);
        // A stale count (the generation was rolled back to the base after failing once) is forgotten by a base boot.
        let id = install(&store, "one");
        dog.begin(&store, true).unwrap();
        store.activate(None).unwrap();
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::BaseOnly);
        store.activate(Some(id)).unwrap();
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(id));
        assert_eq!(dog.should_boot_base(), None);
    }

    #[test]
    fn a_count_for_another_generation_is_not_this_ones() {
        let (_root, store, dog) = setup();
        let one = install(&store, "one");
        dog.begin(&store, true).unwrap();
        dog.begin(&store, true).unwrap();
        let two = install(&store, "two");
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(two));
        assert_eq!(dog.should_boot_base(), None);
        store.activate(Some(one)).unwrap();
        // `one` starts from zero again (the count followed `two`).
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(one));
    }

    #[test]
    fn a_start_that_was_not_a_code_fault_is_forgiven() {
        let (_root, store, dog) = setup();
        let id = install(&store, "one");
        dog.begin(&store, true).unwrap();
        dog.begin(&store, true).unwrap();
        dog.forgive(id).unwrap();
        assert_eq!(dog.should_boot_base(), None);
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(id));
    }

    /// A park that fails after `active` was removed is a warning: the base boots and the notice is still owed.
    #[test]
    fn a_failing_park_write_still_falls_back() {
        let (_root, store, dog) = setup();
        let id = install(&store, "one");
        dog.begin(&store, true).unwrap();
        dog.begin(&store, true).unwrap();
        store.fail_park(true);
        let begun = dog.begin(&store, true).unwrap();
        assert!(matches!(begun, Begun::FellBack(_)), "{begun:?}");
        assert_eq!(store.active_generation(), None);
        assert_eq!(store.list()[0].parked, None);
        store.fail_park(false);
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::BaseOnly);
        let _ = id;
    }

    /// The fall-back works with the active directory gone or half written.
    #[test]
    fn falling_back_works_on_a_damaged_directory() {
        for damage in ["missing", "half-written"] {
            let (_root, store, dog) = setup();
            let id = install(&store, "one");
            let dir = store.root().join(id.to_string());
            match damage {
                "missing" => std::fs::remove_dir_all(&dir).unwrap(),
                _ => {
                    std::fs::remove_file(dir.join("meta.json")).unwrap();
                    std::fs::write(dir.join("pending"), b"").unwrap();
                }
            }
            dog.begin(&store, true).unwrap();
            dog.begin(&store, true).unwrap();
            assert!(
                matches!(dog.begin(&store, true).unwrap(), Begun::FellBack(_)),
                "{damage}"
            );
            assert_eq!(store.active_generation(), None, "{damage}");
            assert_eq!(
                dog.begin(&store, true).unwrap(),
                Begun::BaseOnly,
                "{damage}"
            );
        }
    }

    /// The state is replaced, never rewritten in place: a torn write leaves a temp file that is not read, and the old
    /// state stands.
    #[test]
    fn watchdog_state_survives_power_loss_mid_write() {
        let (root, store, dog) = setup();
        let id = install(&store, "one");
        dog.begin(&store, true).unwrap();
        let before = std::fs::read(&dog.path).unwrap();
        // The write of the second start died after a few bytes of its temp file, before the rename.
        let tmp = dog.path.with_extension("tmp");
        std::fs::write(&tmp, br#"{"generation":1,"sta"#).unwrap();
        assert_eq!(std::fs::read(&dog.path).unwrap(), before);
        assert_eq!(
            dog.read(),
            State {
                generation: id,
                starts: 1
            }
        );
        // The next open sweeps the leftover, and the count is intact.
        let store = GenerationStore::open(root.path()).unwrap();
        assert!(!tmp.exists());
        assert_eq!(dog.begin(&store, true).unwrap(), Begun::Overlay(id));
        assert_eq!(
            dog.read(),
            State {
                generation: id,
                starts: 2
            }
        );
        // And a write leaves no temp file behind.
        assert!(!tmp.exists());
    }
}
