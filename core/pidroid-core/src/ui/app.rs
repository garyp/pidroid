//! Home (spec §7.4): the pinned surfaces, read before the agent starts, and the trusted
//! pin/unpin.

use std::sync::Arc;

use tokio::sync::watch;

use crate::app::{App, AppError};
use crate::surfaces::read_home;
use crate::ui::api::types::{UiSurface, UiSurfaceInput};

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
