//! Home (spec §7.4): the pinned surfaces, read before the agent starts, and the trusted
//! pin/unpin. The conversation feed: what the runtime pushes ([`crate::ui::conversation`]),
//! merged and published for the UI, and the UI's composer.

use std::sync::{Arc, Mutex, Weak};

use tokio::sync::watch;

use crate::agent::SubmitOutcome;
use crate::app::{App, AppError, AppStatus};
use crate::broker::{ApprovalAnswer, ApprovalId, GrantScope, NoticeGrant};
use crate::datadir::{read_instructions, write_instructions, MAX_INSTRUCTIONS_BYTES};
use crate::gateway::BudgetLimits;
use crate::surfaces::read_home;
use crate::ui::api::types::{
    UiAudit, UiBudget, UiConversation, UiGrant, UiInbox, UiLive, UiSecret, UiSurface,
    UiSurfaceInput,
};
use crate::ui::conversation::{live_from, ConvHolder, FeedEntry, UiPush, EARLIER_PAGE};
use crate::ui::inbox::{approval_view, grant_view, notice_view};

/// Most audit rows [`App::activity`] returns.
pub const MAX_ACTIVITY: usize = 1_000;

const LOG: &str = "pidroid::ui";

impl App {
    /// Home: the pinned surfaces in order. [`App::start`] loads it before any boot; every pin,
    /// unpin and data update publishes it again.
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
                    // The agent is gone: no run, streamed text or slot outlives it.
                    feed.live.send_replace(Arc::new(UiLive::default()));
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

    /// Shows up to [`EARLIER_PAGE`] more entries: held ones the conversation leaves out
    /// first ([`crate::ui::conversation::MAX_SNAPSHOT_ITEMS`]), else a page from the runtime before the oldest held one
    /// (which needs a running agent). Returns `false` when nothing was added: nothing can load
    /// (`UiConversation::can_load_earlier` is unset), or the page was empty.
    pub async fn load_earlier(&self) -> Result<bool, AppError> {
        let oldest = {
            let mut holder = self.feed.holder();
            if holder.reveal_earlier() {
                self.feed
                    .conversation
                    .send_replace(Arc::new(holder.snapshot()));
                return Ok(true);
            }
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

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl App {
    /// The Inbox: pending approvals and notices while the agent runs; empty otherwise.
    pub fn watch_inbox(&self) -> watch::Receiver<Arc<UiInbox>> {
        self.inbox.subscribe()
    }

    /// Answers approval `id` from the trusted UI and delivers the answer to its parked call.
    /// A second answer to the same approval is [`crate::broker::BrokerError::AlreadyAnswered`]
    /// (the UI treats it as done).
    pub async fn answer_approval(&self, id: &str, answer: ApprovalAnswer) -> Result<(), AppError> {
        let slot = self.agent.read().await;
        let agent = self.running(&slot)?;
        Ok(agent
            .approvals()
            .answer(&ApprovalId(id.to_owned()), answer)
            .await?)
    }

    /// Dismisses Inbox notice `id`.
    pub async fn dismiss_notice(&self, id: i64) -> Result<(), AppError> {
        let slot = self.agent.read().await;
        Ok(self.running(&slot)?.dismiss_notice(id)?)
    }

    /// Grants a `CapabilityRequired` notice's capability (read from the stored notice) for
    /// `scope` over every use (`Target::Any`, ruling 1c-R13) and dismisses the notice, in one
    /// transaction. Returns the grant's id. `Invalid`: `Once` (only an approval mints a lease),
    /// a notice that is gone (answered already) or of another kind, or a capability denied now.
    pub async fn grant_from_notice(&self, id: i64, scope: GrantScope) -> Result<i64, AppError> {
        if scope == GrantScope::Once {
            return Err(AppError::Invalid(
                "a notice grant lasts 1 hour or always".into(),
            ));
        }
        let slot = self.agent.read().await;
        let agent = self.running(&slot)?;
        match agent.grants().broker.grant_from_notice(id, scope)? {
            NoticeGrant::Granted(grant) => Ok(grant),
            NoticeGrant::Refused(why) => Err(AppError::Invalid(why)),
        }
    }

    /// The grants in force (consumed and expired ones left out), oldest first.
    pub async fn grants(&self) -> Result<Vec<UiGrant>, AppError> {
        let now = self.cfg.agent.clock.now_ms();
        let slot = self.agent.read().await;
        let grants = self.running(&slot)?.grants().list()?;
        Ok(grants
            .iter()
            .filter(|g| !g.consumed && g.expires_ms.is_none_or(|e| e > now))
            .map(grant_view)
            .collect())
    }

    /// Removes grant `id` (an unknown id: nothing happens).
    pub async fn revoke_grant(&self, id: i64) -> Result<(), AppError> {
        let slot = self.agent.read().await;
        Ok(self.running(&slot)?.grants().revoke(id)?)
    }

    /// The newest `limit` (at most [`MAX_ACTIVITY`]) audit rows, newest first. Their
    /// `detail_json` holds values the runtime influenced (extension names, origins, paths):
    /// the UI renders it as untrusted plain text.
    pub async fn activity(&self, limit: usize) -> Result<Vec<UiAudit>, AppError> {
        let slot = self.agent.read().await;
        let rows = self.running(&slot)?.audit_tail(limit.min(MAX_ACTIVITY))?;
        Ok(rows
            .into_iter()
            .map(|r| UiAudit {
                id: r.id,
                at_ms: to_i64(r.at_ms),
                kind: r.kind,
                detail_json: r.detail.to_string(),
            })
            .collect())
    }

    /// Today's model use, its limits and the session's spend. `usage_json` comes from the
    /// runtime (`harness.usage()`, model and tool names included): the UI renders it as
    /// untrusted plain text, never as Markdown or a link.
    pub async fn budget(&self) -> Result<UiBudget, AppError> {
        let slot = self.agent.read().await;
        let agent = self.running(&slot)?;
        let status = agent.budget().status();
        let usage = agent.usage().await?;
        Ok(UiBudget {
            day: status.day,
            requests: to_i64(status.requests),
            bytes: to_i64(status.bytes),
            limit_requests: status.limits.daily_requests.map(to_i64),
            limit_bytes: status.limits.daily_bytes.map(to_i64),
            usage_json: usage.to_string(),
        })
    }

    /// Sets the daily model limits (`None`: no limit); they apply from the next request.
    pub async fn set_budget_limits(
        &self,
        requests: Option<u64>,
        bytes: Option<u64>,
    ) -> Result<(), AppError> {
        let slot = self.agent.read().await;
        self.running(&slot)?.budget().set_limits(BudgetLimits {
            daily_requests: requests,
            daily_bytes: bytes,
        })?;
        Ok(())
    }

    /// The sealed secrets' bindings, by name. Never their values.
    pub async fn secrets(&self) -> Result<Vec<UiSecret>, AppError> {
        let slot = self.agent.read().await;
        let list = self
            .running(&slot)?
            .secrets()
            .list()
            .map_err(crate::agent::AgentError::from)?;
        Ok(list
            .into_iter()
            .map(|b| UiSecret {
                provider: b.name == self.cfg.agent.provider.provider,
                name: b.name,
                origins: b.origins,
                header: b.header,
            })
            .collect())
    }

    /// Removes secret `name`; egress stops using it from its next hop. The provider key is
    /// refused: it is replaced with [`App::set_provider_key`], never removed.
    pub async fn remove_secret(&self, name: &str) -> Result<(), AppError> {
        if name == self.cfg.agent.provider.provider {
            return Err(AppError::ProviderKey(format!(
                "{name:?} is the model provider's key: replace it with set_provider_key"
            )));
        }
        let slot = self.agent.read().await;
        self.running(&slot)?
            .secrets()
            .remove(name)
            .map_err(crate::agent::AgentError::from)?;
        Ok(())
    }

    /// The user's standing instructions (`<data>/config/instructions.md`); `""` when none are
    /// set. Works whether or not the agent runs.
    pub async fn instructions(&self) -> Result<String, AppError> {
        let root = self.cfg.agent.data_dir.clone();
        tokio::task::spawn_blocking(move || read_instructions(&root))
            .await
            .map_err(|e| AppError::Io(format!("reading the instructions: {e}")))?
            .map_err(|e| AppError::Io(format!("reading the instructions: {e}")))
    }

    /// Replaces the user's standing instructions with `text`, atomically (F1: only this trusted
    /// path writes them; the runtime reads them on its next request). Over
    /// [`MAX_INSTRUCTIONS_BYTES`] (32 KiB of UTF-8) is [`AppError::Invalid`] and changes
    /// nothing. Works whether or not the agent runs.
    pub async fn set_instructions(&self, text: &str) -> Result<(), AppError> {
        if text.len() > MAX_INSTRUCTIONS_BYTES {
            return Err(AppError::Invalid(format!(
                "the instructions are {} bytes, over the 32 KiB cap",
                text.len()
            )));
        }
        let root = self.cfg.agent.data_dir.clone();
        let text = text.to_owned();
        tokio::task::spawn_blocking(move || write_instructions(&root, &text))
            .await
            .map_err(|e| AppError::Io(format!("saving the instructions: {e}")))?
            .map_err(|e| AppError::Io(format!("saving the instructions: {e}")))
    }

    /// Spawns the task that recomputes the Inbox on every change of the running agent's
    /// approvals or notices, and reloads Home on every change of its pinned surfaces
    /// ([`crate::surfaces::SurfaceStore::changes`]: pins, unpins and `pidroid:surface` data
    /// updates). It ends once the agent's broker, policy store or surface store is gone.
    pub(crate) fn spawn_inbox(
        &self,
        mut approvals: watch::Receiver<u64>,
        mut notices: watch::Receiver<u64>,
        mut surfaces: watch::Receiver<u64>,
    ) {
        let app: Weak<App> = self.me.clone();
        tokio::spawn(async move {
            // Both at first: a change made before this task first ran is not missed.
            let (mut inbox, mut home) = (true, true);
            loop {
                let Some(a) = app.upgrade() else { return };
                if inbox {
                    approvals.borrow_and_update();
                    notices.borrow_and_update();
                    a.refresh_inbox().await;
                }
                if home {
                    // A pin, unpin or `pidroid:surface` data update.
                    surfaces.borrow_and_update();
                    a.reload_home();
                }
                drop(a);
                (inbox, home) = (false, false);
                tokio::select! {
                    r = approvals.changed() => if r.is_err() { return } else { inbox = true },
                    r = notices.changed() => if r.is_err() { return } else { inbox = true },
                    r = surfaces.changed() => if r.is_err() { return } else { home = true },
                }
            }
        });
    }

    /// Reads the Inbox from the running agent and publishes it, telling the platform when the
    /// pending approvals changed. Does nothing unless the agent runs (leaving `Running`
    /// publishes an empty Inbox, [`App::clear_inbox`]); a read error keeps the last Inbox.
    async fn refresh_inbox(&self) {
        let slot = self.agent.read().await;
        let Some(agent) = slot.as_ref() else { return };
        let mut last = self.inbox_lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.status() != AppStatus::Running {
            return;
        }
        let read = agent
            .approvals()
            .pending()
            .and_then(|p| Ok((p, agent.notices()?)));
        let (pending, notices) = match read {
            Ok(r) => r,
            Err(e) => {
                log::error!(target: LOG, "reading the Inbox: {e}");
                return;
            }
        };
        let inbox = UiInbox {
            approvals: pending.iter().map(approval_view).collect(),
            notices: notices.iter().map(notice_view).collect(),
        };
        self.inbox.send_replace(Arc::new(inbox));
        let ids: Vec<String> = pending.iter().map(|p| p.id.0.clone()).collect();
        if last.as_ref() != Some(&ids) {
            self.cfg.platform.approvals(&pending);
            *last = Some(ids);
        }
    }

    /// Publishes an empty Inbox and tells the platform no approval is pending (the agent left
    /// `Running`).
    pub(crate) fn clear_inbox(&self) {
        let mut last = self.inbox_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.inbox.send_if_modified(|cur| {
            let empty = cur.approvals.is_empty() && cur.notices.is_empty();
            if !empty {
                *cur = Arc::new(UiInbox::default());
            }
            !empty
        });
        if last.as_ref().is_none_or(|ids| !ids.is_empty()) {
            self.cfg.platform.approvals(&[]);
            *last = Some(Vec::new());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The agent's push sender dropping (the agent stopped) clears the live state: no busy
    /// run, streamed text or slot stays on screen.
    #[tokio::test]
    async fn live_cleared_when_agent_gone() {
        let feed = Arc::new(ConvFeed::default());
        let mut live = feed.live.subscribe();
        let push = UiPush::parse(
            r#"{"before":null,"live":{"busy":true,"streaming":"half an ans","slots":[
                {"callId":"c1","name":"read","status":"running"}]}}"#,
        )
        .unwrap();
        let (tx, rx) = watch::channel(Some(Arc::new(push)));
        feed.forward(rx);
        live.wait_for(|l| l.busy).await.unwrap();
        drop(tx);
        let cleared = live.wait_for(|l| !l.busy).await.unwrap().clone();
        assert_eq!(*cleared, UiLive::default());
    }
}
