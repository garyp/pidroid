//! The extension kind of review (`crate::review`): a proposal of `propose_extension`, staged by the store. Preparing
//! runs the tests and builds the card ([`super::proposal`]); applying installs the staged snapshot and loads it, and
//! removes it again if it does not load.

use std::sync::Arc;

use crate::agent::{Agent, AgentError};
use crate::ext::bundle::{test_proposal, BuildFail, Staged, Tested};
use crate::ext::proposal::{self, ProposalAnchor, ProposalCard};
use crate::ext::{api_stamp, ExtError, ExtensionStore, TestError};
use crate::policy::NoticeKind;
use crate::review::{Failure, Kind, Prepared, Review, State};

/// What the card and the notices call an item of this kind.
const NOUN: &str = "extension";

/// Whether the card `card_json` is of a change to an installed extension; `None` when it cannot be read. With the name
/// turned off, the version it changes is the diff's base alone.
pub(crate) fn card_updates(card_json: &str) -> Option<bool> {
    let card: serde_json::Value = serde_json::from_str(card_json).ok()?;
    Some(!card["previous"].is_null() || !card["diff_base"].is_null())
}

/// Whether the card `card_json` is of an extension with packages, which is installed beside the agent
/// ([`crate::ext::install`]).
pub(crate) fn card_has_packages(card_json: &str) -> bool {
    serde_json::from_str::<ProposalCard>(card_json).is_ok_and(|card| card.packages.is_some())
}

/// The extension reviews of `agent`.
pub(crate) struct Extensions<'a> {
    pub agent: &'a Agent,
}

/// Where `review` was proposed, for its card.
pub(crate) fn anchor(review: &Review) -> Option<ProposalAnchor> {
    review
        .origin
        .conversation
        .clone()
        .zip(review.origin.call_id.clone())
        .map(|(conversation_id, call_id)| ProposalAnchor {
            conversation_id,
            call_id,
        })
}

/// What [`check`] says of a waiting review against what is installed now.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Standing {
    Current,
    /// The card compares with the same version, turned on or off since, or names no diff: build it again.
    Rebuild,
    /// What it compares with is gone or another version runs: its diff would be stale.
    Withdraw(String),
}

/// How waiting proposal `review` stands against the versions installed now.
pub(crate) fn check(store: &ExtensionStore, review: &Review) -> Result<Standing, ExtError> {
    let now = store.base_of(&review.item)?;
    if now == review.base {
        // A stored card without a diff digest names no diff to page.
        let paged = review.card_json.as_deref().is_none_or(|json| {
            serde_json::from_str::<ProposalCard>(json).is_ok_and(|c| !c.diff_digest.is_empty())
        });
        return Ok(if paged {
            Standing::Current
        } else {
            Standing::Rebuild
        });
    }
    let name = &review.item;
    // `<version>:<digest>|on` or `|off`, empty with none installed.
    let compared = |base: &str| base.rsplit_once('|').map(|(v, _)| v.to_owned());
    let Some(was) = compared(&review.base) else {
        return Ok(Standing::Withdraw(format!(
            "{name} has been installed since."
        )));
    };
    let still_there = store
        .all_versions()?
        .iter()
        .any(|v| v.name == *name && format!("{}:{}", v.version, v.digest) == was);
    if !still_there {
        return Ok(Standing::Withdraw(format!(
            "The version of {name} it would update is no longer installed."
        )));
    }
    if now.ends_with("|on") && compared(&now).is_some_and(|v| v != was) {
        return Ok(Standing::Withdraw(format!(
            "Another version of {name} is turned on now."
        )));
    }
    Ok(Standing::Rebuild)
}

/// The card `review` holds, if it reads.
fn card_on(review: &Review) -> Option<ProposalCard> {
    serde_json::from_str(review.card_json.as_deref()?).ok()
}

/// Builds the card of `review`'s staged files again, keeping the test line `tests`. It compares files: call it on a
/// blocking thread.
fn build_card(store: &ExtensionStore, review: &Review, tests: String) -> Result<String, String> {
    let snap = store.staged(&review.id).map_err(|e| e.to_string())?;
    // What only the proposal could ask the registry is carried over.
    let facts = card_on(review)
        .and_then(|c| c.packages)
        .map(|p| p.registry)
        .unwrap_or_default();
    let mut card: ProposalCard = proposal::card(store, &snap, &facts)?;
    card.tests = tests;
    card.anchor = anchor(review);
    serde_json::to_string(&card).map_err(|e| e.to_string())
}

/// Puts a new card on waiting `review`, against what is installed now. It compares files: call it on a blocking thread,
/// holding no agent slot.
pub(crate) fn rebuild(store: &ExtensionStore, review: &Review) -> Result<(), String> {
    store.before_diff_build();
    let tests = card_on(review).map(|c| c.tests).unwrap_or_default();
    // Read before the card: a change while it is built shows as one more to build.
    let base = store.base_of(&review.item).map_err(|e| e.to_string())?;
    let card = build_card(store, review, tests)?;
    store
        .recard(&review.id, &card, &base)
        .map_err(|e| e.to_string())
}

/// [`rebuild`] on a blocking thread, unless one for this review is under way.
fn rebuild_in_background(store: &Arc<ExtensionStore>, review: Review) {
    if !store.start_rebuild(&review.id) {
        return;
    }
    let store = store.clone();
    tokio::task::spawn_blocking(move || {
        let built = rebuild(&store, &review);
        store.end_rebuild(&review.id);
        if let Err(e) = built {
            log::error!(target: "pidroid::review", "review {}: {e}", review.id);
            return;
        }
        // What is installed may have changed again while it was built, and been passed over as under way.
        let stale = store.review(&review.id).and_then(|r| check(&store, &r));
        if matches!(stale, Ok(Standing::Rebuild)) {
            store.touch();
        }
    });
}

impl Extensions<'_> {
    fn store(&self) -> &ExtensionStore {
        self.agent.extensions()
    }

    /// Brings every waiting card up to date with what is installed: withdrawn with a notice, or built again in the
    /// background, which shows as a change of the store. It compares nothing, so the Inbox is not held up.
    pub(crate) fn settle(&self) {
        let reviews = match self.store().reviews() {
            Ok(r) => r,
            Err(e) => return log::error!(target: "pidroid::review", "reading the reviews: {e}"),
        };
        for review in reviews {
            if review.state != State::Waiting || review.card_json.is_none() {
                continue;
            }
            match self.stand(&review) {
                Ok(Standing::Rebuild) => rebuild_in_background(self.agent.extensions(), review),
                Ok(_) => {}
                Err(e) => log::error!(target: "pidroid::review", "review {}: {e}", review.id),
            }
        }
    }

    /// [`check`], withdrawing a review that says so. A card to [`rebuild`] is the caller's to have built.
    pub(crate) fn stand(&self, review: &Review) -> Result<Standing, String> {
        let standing = check(self.store(), review).map_err(|e| e.to_string())?;
        if let Standing::Withdraw(why) = &standing {
            self.withdraw(review, why)?;
        }
        Ok(standing)
    }

    /// Whether `review` changes an installed extension, as its card `card_json` says; without a card, whether
    /// another version is installed.
    fn is_update(&self, review: &Review, card_json: Option<&str>) -> bool {
        match card_json.and_then(card_updates) {
            Some(update) => update,
            None => self.store().all_versions().is_ok_and(|all| {
                all.iter()
                    .any(|v| v.name == review.item && v.version != review.version)
            }),
        }
    }

    fn version_text(review: &Review) -> String {
        format!("{NOUN} {} {}", review.item, review.version)
    }

    /// What the conversation is told was proposed.
    fn proposal_text(&self, review: &Review, card_json: Option<&str>) -> String {
        if self.is_update(review, card_json) {
            let (item, version) = (&review.item, &review.version);
            format!("proposal to update {NOUN} {item} to {version}")
        } else {
            format!("proposal to install {}", Self::version_text(review))
        }
    }

    /// Ends the review of an installed version and tells the conversation that proposed it.
    fn finish(&self, review: &Review) -> Result<(), ExtError> {
        let (item, version) = (&review.item, &review.version);
        let (note, line) = if self.is_update(review, review.card_json.as_deref()) {
            (
                format!("The user updated {NOUN} {item} to {version}, which you proposed. It is now active."),
                format!("You updated {item} to {version}."),
            )
        } else {
            (
                format!("The user installed {NOUN} {item} {version}, which you proposed. It is now active."),
                format!("You installed {item} {version}."),
            )
        };
        self.store().finish(&review.id, Some((&note, &line)))
    }
}

impl Kind for Extensions<'_> {
    fn reviews(&self) -> Result<Vec<Review>, String> {
        self.store().reviews().map_err(|e| e.to_string())
    }

    fn outdated(&self, review: &Review) -> bool {
        review.card_json.is_none() || review.stamp != api_stamp()
    }

    async fn prepare(&self, review: &Review) -> Prepared {
        let store = self.store();
        let snap = match store.staged(&review.id) {
            Ok(s) => s,
            Err(ExtError::Io(e)) => return Prepared::Later(e),
            Err(e) => return Prepared::Gone(e.to_string()),
        };
        match store.check_stage(&review.item, &review.version) {
            Ok(()) => {}
            Err(e @ (ExtError::Policy(_) | ExtError::Io(_))) => {
                return Prepared::Later(e.to_string())
            }
            Err(e) => return Prepared::Gone(e.to_string()),
        }
        let tests = self.agent.extension_tests();
        let build = test_proposal(tests, store.builds(), self.agent.build_deps(), snap.clone());
        let run = match build.await {
            Ok(Tested::Files) => Some(tests.run(&snap).await),
            Ok(Tested::Built(run)) => Some(run),
            Ok(Tested::AfterDownload) => None,
            Err(BuildFail::Version(e)) => Some(Err(TestError::Failed(e))),
            Err(BuildFail::Later(e)) => return Prepared::Later(e),
            Err(e @ BuildFail::Memory { .. }) => return Prepared::Later(e.to_string()),
        };
        let (tests, failed) = match run {
            None => (proposal::TESTS_AFTER_DOWNLOAD.to_owned(), None),
            Some(Ok(report)) if report.ok() => (report.card_text(), None),
            Some(Ok(report)) => {
                let why = format!(
                    "Its tests fail on this version of PiDroid ({} of {}):{}",
                    report.failed_count,
                    report.passed_count + report.failed_count,
                    proposal::failure_list(&report)
                );
                ("failed".into(), Some(why))
            }
            Some(Err(TestError::Failed(r))) => (
                "failed".into(),
                Some(format!("Its tests could not run: {r}")),
            ),
            Some(Err(TestError::Unavailable(r) | TestError::ConverterFailed(r))) => {
                return Prepared::Later(r)
            }
        };
        let (store, built) = (self.agent.extensions().clone(), review.clone());
        let card = tokio::task::spawn_blocking(move || build_card(&store, &built, tests)).await;
        let card = match card {
            Ok(card) => card,
            Err(e) => return Prepared::Later(e.to_string()),
        };
        match card {
            Ok(card_json) => match failed {
                None => Prepared::Ready {
                    card_json,
                    stamp: api_stamp(),
                },
                Some(reason) => Prepared::Blocked {
                    card_json,
                    reason,
                    stamp: api_stamp(),
                },
            },
            Err(e) => Prepared::Gone(e),
        }
    }

    async fn apply(&self, review: &Review) -> Result<(), Failure> {
        self.apply_built(review, None).await
    }

    async fn recover(&self, review: &Review) -> Result<Option<Failure>, String> {
        let store = self.store();
        let placed = store
            .all_versions()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|v| v.name == review.item && v.version == review.version);
        let half_done = match placed {
            Some(v) if v.active => {
                self.finish(review).map_err(|e| e.to_string())?;
                return Ok(None);
            }
            Some(v) => {
                store
                    .delete(&v.name, Some(&v.version))
                    .map_err(|e| e.to_string())?;
                true
            }
            None => false,
        };
        // The version the card compared with was on, and the half done one had taken its place. With nothing placed,
        // as in a download, what is off now the user turned off.
        let has_packages = review.card_json.as_deref().is_some_and(card_has_packages);
        if let Some((was, _)) = review
            .base
            .strip_suffix("|on")
            .and_then(|b| b.split_once(':'))
            .filter(|_| half_done || !has_packages)
        {
            if !store
                .all_versions()
                .map_err(|e| e.to_string())?
                .iter()
                .any(|v| v.name == review.item && v.active)
            {
                if let Err(e) = self.agent.activate(&review.item, was).await {
                    log::error!(target: "pidroid::review", "turning {} {was} back on: {e}", review.item);
                }
            }
        }
        Ok(Some(Failure {
            reason: "PiDroid stopped while installing this.".into(),
            retry: true,
        }))
    }

    fn put_up(
        &self,
        review: &Review,
        card_json: &str,
        stamp: &str,
        blocked: Option<&str>,
    ) -> Result<(), String> {
        let note = blocked.map(|reason| {
            format!(
                "Your {} can no longer be installed. {reason}\nYou can fix it and propose it again.",
                self.proposal_text(review, Some(card_json))
            )
        });
        self.store()
            .put_up(&review.id, card_json, stamp, blocked.zip(note.as_deref()))
            .map_err(|e| e.to_string())
    }

    fn failed(&self, review: &Review, failure: &Failure, blocked: bool) -> Result<(), String> {
        let (item, version) = (&review.item, &review.version);
        let attempt = if self.is_update(review, review.card_json.as_deref()) {
            format!("Updating {NOUN} {item} to {version}")
        } else {
            format!("Installing {}", Self::version_text(review))
        };
        let note = format!(
            "{attempt} failed, and nothing was changed: {}",
            failure.reason
        );
        self.store()
            .fail(
                &review.id,
                &failure.reason,
                failure.retry,
                blocked,
                Some(&note),
            )
            .map_err(|e| e.to_string())
    }

    fn withdraw(&self, review: &Review, reason: &str) -> Result<(), String> {
        self.withdraw_from(State::Waiting, review, reason)
    }

    fn discard(&self, review: &Review) {
        self.store().refuse(&review.id);
    }
}

impl Extensions<'_> {
    /// [`Kind::withdraw`] of a review in state `state`.
    fn withdraw_from(&self, state: State, review: &Review, reason: &str) -> Result<(), String> {
        let note = format!(
            "Your {} was withdrawn: {reason}",
            self.proposal_text(review, review.card_json.as_deref())
        );
        let withdrawn = self
            .store()
            .withdraw(state, &review.id, Some(&note))
            .map_err(|e| e.to_string())?;
        if !withdrawn {
            return Ok(());
        }
        let detail = serde_json::json!({"noun": NOUN, "name": review.item, "version": review.version, "reason": reason});
        self.agent
            .add_notice(NoticeKind::ReviewWithdrawn, detail)
            .map(drop)
            .map_err(|e| e.to_string())
    }

    /// [`Kind::apply`], installing `built` as the version's build: the version then runs from it. What is installed
    /// may have changed since the user approved, above all while packages downloaded: then nothing is installed, and
    /// the review is withdrawn or waits again, as [`check`] says.
    pub(crate) async fn apply_built(
        &self,
        review: &Review,
        built: Option<Staged>,
    ) -> Result<(), Failure> {
        let held = self.agent.hold_versions().await;
        let again = |reason: String| Failure {
            reason,
            retry: true,
        };
        match check(self.store(), review).map_err(|e| again(e.to_string()))? {
            Standing::Current => {}
            Standing::Withdraw(why) => {
                return self
                    .withdraw_from(State::Applying, review, &why)
                    .map_err(again)
            }
            Standing::Rebuild => {
                return Err(again(format!(
                    "{} changed while this was being installed. Look at it again.",
                    review.item
                )))
            }
        }
        let applied = self.place_and_activate(&held, review, built).await;
        drop(held);
        self.agent.activated().await;
        applied
    }

    /// [`Extensions::apply_built`] once the review still stands, with the versions held as they are.
    async fn place_and_activate(
        &self,
        held: &tokio::sync::MutexGuard<'_, ()>,
        review: &Review,
        built: Option<Staged>,
    ) -> Result<(), Failure> {
        let store = self.agent.extensions().clone();
        let (id, bundled) = (review.id.clone(), built.is_some());
        let placed = tokio::task::spawn_blocking(move || store.place(&id, bundled))
            .await
            .map_err(|e| Failure {
                reason: format!("Installing stopped: {e}"),
                retry: true,
            })?
            .map_err(|e| Failure {
                retry: matches!(e, ExtError::Io(_) | ExtError::Policy(_)),
                reason: e.to_string(),
            })?;
        let store = self.store();
        let finish = || {
            self.finish(review).map_err(|e| Failure {
                reason: e.to_string(),
                retry: true,
            })
        };
        let remove = || {
            if let Err(e) = store.delete(&placed.name, Some(&placed.version)) {
                log::error!(target: "pidroid::review", "removing {} {}: {e}", placed.name, placed.version);
            }
        };
        if let Some(built) = built {
            let builds = store.builds();
            let (name, version) = (placed.name.clone(), placed.version.clone());
            let kept =
                tokio::task::spawn_blocking(move || builds.keep(built, &name, &version)).await;
            if let Err(e) = kept.map_err(std::io::Error::other).and_then(|k| k) {
                remove();
                return Err(Failure {
                    reason: self
                        .still_on(&placed.name, format!("Its build could not be kept: {e}")),
                    retry: true,
                });
            }
        }
        let activated = self
            .agent
            .activate_held(held, &placed.name, &placed.version);
        let Err(e) = activated.await else {
            return finish();
        };
        let now = store
            .all_versions()
            .unwrap_or_default()
            .into_iter()
            .find(|v| v.name == placed.name && v.version == placed.version);
        // The load can fail on something after the version became the active one.
        if now.as_ref().is_some_and(|v| v.active) {
            log::warn!(target: "pidroid::review", "{} {}: {e}", placed.name, placed.version);
            return finish();
        }
        // The version's own fault is recorded on it; anything else can pass.
        let retry = now.is_some_and(|v| v.load_error.is_none());
        remove();
        self.agent
            .dismiss_failed_notices(&placed.name, &placed.version);
        let reason = match e {
            AgentError::Extension(ExtError::Invalid(why)) => why,
            e => e.to_string(),
        };
        let reason = self.still_on(&placed.name, reason);
        Err(Failure { reason, retry })
    }

    /// `reason`, saying after a failed update that the user still has the extension.
    pub(crate) fn still_on(&self, name: &str, reason: String) -> String {
        let kept = self.store().all_versions().unwrap_or_default();
        match kept.iter().find(|v| v.name == name && v.active) {
            Some(on) => format!("{reason}\nVersion {} is still on.", on.version),
            None => reason,
        }
    }

    /// The user's no to `review`: it ends and the conversation that proposed it is told.
    pub(crate) fn dismiss(&self, review: &Review) -> Result<(), ExtError> {
        let note = format!(
            "The user dismissed your {}. It was not installed.",
            self.proposal_text(review, review.card_json.as_deref())
        );
        let line = format!("You dismissed {} {}.", review.item, review.version);
        self.store().dismiss(&review.id, Some((&note, &line)))
    }
}
