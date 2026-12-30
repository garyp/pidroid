//! Reviewed changes (reviewed-change design): what the assistant proposes and the user approves on a card the app
//! draws. A review is built from a snapshot Rust took itself; only the user's answer, through the trusted UI, applies
//! it. This module owns the `reviews` and `review_notes` tables, the states and what moves a review between them, and
//! knows no kind: each kind keeps its snapshots and says how to prepare, describe and apply one (the extension kind is
//! `crate::ext::review`; own code is `crate::jsbuild`'s proposal).

pub(crate) mod diff;
mod store;

use std::future::Future;

pub use store::{
    add_note, all, begin, block, delete, drop_note, fail, get, notes, ready, recard, replaced,
    start_apply, New, Note, Origin, Review, Start, State,
};

/// What preparing a review again came to.
pub(crate) enum Prepared {
    /// The card is built and its checks passed, under `stamp`.
    Ready { card_json: String, stamp: String },
    /// The card is built and its checks failed, under `stamp`: it shows why and cannot be applied.
    Blocked {
        card_json: String,
        reason: String,
        stamp: String,
    },
    /// The checks cannot run now; the next start tries again.
    Later(String),
    /// It can never be shown (its snapshot is damaged, or what it changes is gone).
    Gone(String),
}

/// Why applying failed, in words for the user.
#[derive(Debug)]
pub(crate) struct Failure {
    pub reason: String,
    /// Trying again can help.
    pub retry: bool,
}

/// One kind of review. It keeps the snapshots, and every method that ends or changes a review goes through it, so its
/// files follow the rows.
pub(crate) trait Kind: Send + Sync {
    /// Its reviews, in any state.
    fn reviews(&self) -> Result<Vec<Review>, String>;

    /// Whether waiting review `review` has to be prepared again (no card yet, or checks of another build).
    fn outdated(&self, review: &Review) -> bool;

    /// Builds the card of `review` from its snapshot.
    fn prepare(&self, review: &Review) -> impl Future<Output = Prepared> + Send;

    /// Installs `review`, which is applying, and ends it. On a failure nothing of it stays installed.
    fn apply(&self, review: &Review) -> impl Future<Output = Result<(), Failure>> + Send;

    /// Settles a review the process died applying: ends it if the change is in place, and removes what is half done
    /// otherwise. `Some`: it goes back to waiting, with this said of the attempt.
    fn recover(
        &self,
        review: &Review,
    ) -> impl Future<Output = Result<Option<Failure>, String>> + Send;

    /// Waiting with the card [`Kind::prepare`] built. With `blocked`, why it cannot be applied.
    fn put_up(
        &self,
        review: &Review,
        card_json: &str,
        stamp: &str,
        blocked: Option<&str>,
    ) -> Result<(), String>;

    /// [`fail`], with what the proposing conversation is told.
    fn failed(&self, review: &Review, failure: &Failure, blocked: bool) -> Result<(), String>;

    /// Ends the review for a reason that is not the user's answer, and tells the user.
    fn withdraw(&self, review: &Review, reason: &str) -> Result<(), String>;

    /// Drops a review that never showed a card.
    fn discard(&self, review: &Review);
}

/// Carries out the user's yes on a review that [`start_apply`] moved to applying.
pub(crate) async fn carry_out<K: Kind>(kind: &K, review: &Review) {
    let Err(failure) = kind.apply(review).await else {
        return;
    };
    failed(kind, review, &failure);
}

/// Returns review `review`, which could not be applied, to waiting with why.
pub(crate) fn failed<K: Kind>(kind: &K, review: &Review, failure: &Failure) {
    // Only a failure that trying again cannot help leaves nothing to do but dismiss.
    if let Err(e) = kind.failed(review, failure, !failure.retry) {
        log::error!(target: "pidroid::review", "review {}: {e}", review.id);
    }
}

/// Run once after each start, on the reviews as the last process left them (read before anything can be answered): a
/// review left half way is dropped or goes back to waiting, and a waiting one that is outdated is prepared again. A
/// proposal cut off while being prepared is dropped, as its tool call ended interrupted. One answered or ended since
/// they were read is left alone.
pub(crate) async fn resume<K: Kind>(kind: &K, left: Vec<Review>) {
    for review in left {
        let unchanged = kind.reviews().map(|now| {
            now.iter()
                .any(|r| r.id == review.id && r.state == review.state)
        });
        if !matches!(unchanged, Ok(true)) {
            continue;
        }
        let done = match review.state {
            State::Preparing => {
                kind.discard(&review);
                Ok(())
            }
            State::Applying => match kind.recover(&review).await {
                Ok(Some(failure)) => kind.failed(&review, &failure, false),
                Ok(None) => Ok(()),
                Err(e) => Err(e),
            },
            State::Waiting if kind.outdated(&review) => match kind.prepare(&review).await {
                Prepared::Ready { card_json, stamp } => {
                    kind.put_up(&review, &card_json, &stamp, None)
                }
                // The stamp keeps it from being checked, and reported, again by the same build.
                Prepared::Blocked {
                    card_json,
                    reason,
                    stamp,
                } => kind.put_up(&review, &card_json, &stamp, Some(&reason)),
                Prepared::Later(why) => {
                    log::warn!(target: "pidroid::review", "preparing {}: {why}; at the next start", review.id);
                    Ok(())
                }
                Prepared::Gone(why) => kind.withdraw(&review, &why),
            },
            State::Waiting => Ok(()),
        };
        if let Err(e) = done {
            log::error!(target: "pidroid::review", "resuming review {}: {e}", review.id);
        }
    }
}
