//! Home (spec §7.4): the pinned surfaces, read before the agent starts, and the trusted
//! pin/unpin. The conversation feed: what the runtime pushes ([`crate::ui::conversation`]),
//! merged and published for the UI, and the UI's composer.

use std::sync::{Arc, Mutex};

use tokio::sync::watch;

use crate::agent::SubmitOutcome;
use crate::app::{App, AppError};
use crate::surfaces::read_home;
use crate::ui::api::types::{UiConversation, UiLive, UiSurface, UiSurfaceInput};
use crate::ui::conversation::{live_from, ConvHolder, FeedEntry, UiPush, EARLIER_PAGE};

const LOG: &str = "pidroid::ui";

impl App {
    /// Home: the pinned surfaces in order. [`App::start`] loads it before any boot; every pin
    /// and unpin publishes it again.
    pub fn watch_home(&self) -> watch::Receiver<Arc<Vec<UiSurface>>> {
        self.home.subscribe()
    }

    /// Pins `s` last on Home (checked by [`crate::surfaces::SurfaceStore::pin`]) and returns
    /// its id. Needs a running agent, which owns the store.
    pub async fn pin_surface(&self, s: UiSurfaceInput) -> Result<String, AppError> {
        let now = self.cfg.agent.clock.now_ms();
        let id = {
            let slot = self.agent.read().await;
            self.running(&slot)?.surfaces().pin(&s.into(), now)?
        };
        self.reload_home();
        Ok(id)
    }

    /// Removes surface `id` from Home. Needs a running agent.
    pub async fn unpin_surface(&self, id: &str) -> Result<(), AppError> {
        {
            let slot = self.agent.read().await;
            self.running(&slot)?.surfaces().unpin(id)?;
        }
        self.reload_home();
        Ok(())
    }

    /// Reads Home from `<data>/db` (no `DataDir`: it may run before the agent starts) and
    /// publishes it, one reload at a time. A failing read (another version, say) logs and publishes an empty Home;
    /// the agent's start then fails with the same error.
    pub(crate) fn reload_home(&self) {
        let _one = self.home_lock.lock().unwrap_or_else(|e| e.into_inner());
        let home = match read_home(&self.cfg.agent.data_dir.join("db")) {
            Ok(rows) => rows.into_iter().map(UiSurface::from).collect(),
            Err(e) => {
                log::error!(target: LOG, "reading Home: {e}");
                vec![]
            }
        };
        self.home.send_replace(Arc::new(home));
    }
}

/// The conversation feed of an [`App`]: the held entries and what the UI watches. One per
/// process; it outlives agent restarts.
pub(crate) struct ConvFeed {
    holder: Mutex<ConvHolder>,
    conversation: watch::Sender<Arc<UiConversation>>,
    live: watch::Sender<Arc<UiLive>>,
}

impl Default for ConvFeed {
    fn default() -> Self {
        Self {
            holder: Mutex::new(ConvHolder::default()),
            conversation: watch::Sender::new(Arc::new(UiConversation::default())),
            live: watch::Sender::new(Arc::new(UiLive::default())),
        }
    }
}

impl ConvFeed {
    /// Spawns the task that forwards a booted agent's pushes ([`crate::agent::Agent::ui_window`])
    /// into the holder. It ends when the agent is gone.
    pub(crate) fn forward(self: &Arc<Self>, mut rx: watch::Receiver<Option<Arc<UiPush>>>) {
        let feed = self.clone();
        tokio::spawn(async move {
            // The window merged last: a live-only push carries it on, and it is not merged again.
            let mut merged: Option<Arc<Vec<FeedEntry>>> = None;
            loop {
                let push = rx.borrow_and_update().clone();
                if let Some(push) = push {
                    feed.apply(&push, &mut merged);
                }
                if rx.changed().await.is_err() {
                    return;
                }
            }
        });
    }

    /// Merges `push`'s window (publishing the conversation when it changed) and publishes its
    /// live state.
    fn apply(&self, push: &UiPush, merged: &mut Option<Arc<Vec<FeedEntry>>>) {
        if let Some(entries) = &push.entries {
            if !merged.as_ref().is_some_and(|m| Arc::ptr_eq(m, entries)) {
                *merged = Some(entries.clone());
                let mut holder = self.holder.lock().unwrap_or_else(|e| e.into_inner());
                if holder.merge_window(push.before.clone(), entries.to_vec()) {
                    self.conversation.send_replace(Arc::new(holder.snapshot()));
                }
            }
        }
        self.live
            .send_replace(Arc::new(live_from(push.live.clone())));
    }

    fn holder(&self) -> std::sync::MutexGuard<'_, ConvHolder> {
        self.holder.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl App {
    /// The conversation: the held entries assembled into items. Changes when a push or
    /// [`App::load_earlier`] changes them.
    pub fn watch_conversation(&self) -> watch::Receiver<Arc<UiConversation>> {
        self.feed.conversation.subscribe()
    }

    /// The conversation's live state, published on every push.
    pub fn watch_live(&self) -> watch::Receiver<Arc<UiLive>> {
        self.feed.live.subscribe()
    }

    /// Loads up to [`EARLIER_PAGE`] entries before the oldest held one. Returns `false` when
    /// nothing was added: nothing can load (`UiConversation::can_load_earlier` is unset), or
    /// the page was empty. Needs a running agent.
    pub async fn load_earlier(&self) -> Result<bool, AppError> {
        let oldest = {
            let holder = self.feed.holder();
            match holder.oldest() {
                Some(id) if holder.can_load_earlier() => id.to_owned(),
                _ => return Ok(false),
            }
        };
        let (entries, more) = {
            let slot = self.agent.read().await;
            self.running(&slot)?
                .entries_before(&oldest, EARLIER_PAGE)
                .await?
        };
        let mut holder = self.feed.holder();
        // A push replaced the held entries meanwhile: this page no longer joins them.
        if holder.oldest() != Some(oldest.as_str()) {
            return Ok(true);
        }
        let added = holder.prepend_page(entries, more);
        self.feed
            .conversation
            .send_replace(Arc::new(holder.snapshot()));
        Ok(added)
    }

    /// Submits text from the composer under a fresh request id (`"ui_"` and 16 random hex
    /// digits) and waits until it is answered or parks.
    pub async fn submit_text(&self, text: &str) -> Result<SubmitOutcome, AppError> {
        let mut b = [0u8; 8];
        getrandom::fill(&mut b).map_err(|e| AppError::Invalid(format!("random: {e}")))?;
        let id = b.iter().fold(String::from("ui_"), |mut s, b| {
            s.push_str(&format!("{b:02x}"));
            s
        });
        self.submit(text, &id).await
    }
}
