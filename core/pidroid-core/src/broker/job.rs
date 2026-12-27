//! A **user job**: work the user started on a trusted screen, run in the runtime under a lease
//! that allows what its [`JobScope`] names and nothing else. It needs no grant and never raises
//! a card, and no allow grant widens it, so whatever the runtime does with the lease stays inside
//! what the user typed. A deny the user saved still refuses it. The lease ends when the
//! [`UserJob`] is dropped.

use std::sync::Arc;

use super::path::{self, ResourcePath, Root};
use super::{Authorized, Broker, DenyReason, Leases, LiveCall, Mode, Request};

/// The tool name a job's lease carries.
pub const USER_JOB_TOOL: &str = "user:job";

/// What a user job may do: the page requests named, and anything under one folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobScope {
    pages: Vec<(&'static str, ResourcePath)>,
    folder: ResourcePath,
    local: bool,
}

impl JobScope {
    /// A scope over `pages` (a method and a URL; the query does not count) and the VFS folder
    /// `folder`. With `local`, the pages' host may be on a private or local network: set it only
    /// for a host the user typed.
    pub fn new(
        pages: &[(&'static str, url::Url)],
        folder: &str,
        local: bool,
    ) -> Result<Self, path::PathError> {
        let pages = pages
            .iter()
            .map(|(method, url)| Ok((*method, path::net(url)?)))
            .collect::<Result<_, path::PathError>>()?;
        Ok(Self {
            pages,
            folder: path::fs(folder)?,
            local,
        })
    }

    /// Whether the job may make `req`.
    pub(crate) fn allows(&self, req: &Request) -> bool {
        match req.path().root() {
            Root::Net => {
                !req.always_ask()
                    && self.pages.iter().any(|(method, page)| {
                        req.method().is_some_and(|m| m.eq_ignore_ascii_case(method))
                            && req.path() == page
                    })
            }
            Root::Fs => {
                let folder = self.folder.to_string();
                let folder = folder.trim_end_matches('/');
                let at = req.path().to_string();
                at == folder || at.starts_with(&format!("{folder}/"))
            }
            _ => false,
        }
    }

    pub(crate) fn local(&self) -> bool {
        self.local
    }
}

/// A live user job. Its lease ends when this is dropped.
pub struct UserJob {
    broker: Arc<Broker>,
    task: String,
    lease: String,
}

impl UserJob {
    /// The lease token the runtime names on the job's host calls.
    pub fn lease(&self) -> &str {
        &self.lease
    }
}

impl Drop for UserJob {
    fn drop(&mut self) {
        if let Err(e) = self.broker.cancel_task(&self.task) {
            log::warn!(target: "pidroid::broker", "ending a user job: {e}");
        }
    }
}

impl Broker {
    /// Starts a user job limited to `scope`.
    pub fn user_job(self: &Arc<Self>, scope: JobScope) -> Result<UserJob, getrandom::Error> {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b)?;
        let lease: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let task = format!("user-job:{}", &lease[..16]);
        let mut tokens = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        tokens.by_task.insert(task.clone(), lease.clone());
        tokens.by_token.insert(
            lease.clone(),
            LiveCall {
                task: task.clone(),
                tool: USER_JOB_TOOL.to_owned(),
                conversation: None,
                thread: None,
                job: Some(Arc::new(scope)),
            },
        );
        drop(tokens);
        Ok(UserJob {
            broker: self.clone(),
            task,
            lease,
        })
    }

    /// The decision on `req` of a user job: its scope, then the user's saved denies.
    pub(super) fn decide_job(
        &self,
        job: &JobScope,
        req: &Request,
    ) -> Result<Authorized, DenyReason> {
        if !job.allows(req) {
            return Err(DenyReason::Default);
        }
        match self
            .policy
            .with_tx(|tx| self.evaluate(tx, req, Leases::None, None, false))
        {
            Ok((Mode::Deny, Some(_))) => Err(DenyReason::Grant),
            Ok((Mode::Deny, None)) => Err(DenyReason::Default),
            Ok(_) => Ok(Authorized { grant_id: None }),
            Err(e) => {
                log::error!(target: "pidroid::broker", "a job check failed closed: {e}");
                Err(DenyReason::Default)
            }
        }
    }

    /// The scope of the user job `call` names; `None` for any other call or none.
    pub(crate) fn job_scope(&self, call: Option<&str>) -> Option<Arc<JobScope>> {
        call.and_then(|t| self.lease_call(t)).and_then(|c| c.job)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broker::{Defaults, ManualClock};
    use crate::policy::PolicyStore;

    fn url(s: &str) -> url::Url {
        url::Url::parse(s).unwrap()
    }

    fn broker() -> (tempfile::TempDir, Arc<Broker>) {
        let dir = tempfile::tempdir().unwrap();
        let clock = Arc::new(ManualClock::new(1_795_780_800_000));
        let policy = PolicyStore::open(&dir.path().join("policy.db")).unwrap();
        let b = Broker::new(policy, Defaults::default(), clock);
        (dir, b)
    }

    fn scope() -> JobScope {
        JobScope::new(
            &[("GET", url("https://example.com/o/r/info/refs"))],
            "/workspace/.job/1",
            false,
        )
        .unwrap()
    }

    #[test]
    fn a_job_may_do_what_its_scope_names_and_nothing_else() {
        let (_dir, b) = broker();
        let job = b.user_job(scope()).unwrap();
        let may = |r: Request| b.authorize(&r, None, Some(job.lease())).is_ok();
        let get = |u: &str| Request::net("GET", u).unwrap();
        assert!(may(get(
            "https://example.com/o/r/info/refs?service=git-upload-pack"
        )));
        assert!(!may(get("https://example.com/o/r2/info/refs")));
        assert!(!may(get("https://example.com/o/r/info/refs/x")));
        assert!(!may(get("https://other.example/o/r/info/refs")));
        assert!(!may(Request::net(
            "POST",
            "https://example.com/o/r/info/refs"
        )
        .unwrap()));
        let write = |p: &str| Request::fs(path::Verb::Write, p).unwrap();
        assert!(may(write("/workspace/.job/1/a/b")));
        assert!(may(write("/workspace/.job/1")));
        assert!(!may(write("/workspace/.job/10/a")));
        assert!(!may(write("/workspace/.job")));
        assert!(!may(write("/files/a")));
    }

    #[test]
    fn a_grant_does_not_widen_a_job() {
        let (_dir, b) = broker();
        let page = Request::net("GET", "https://other.example/a").unwrap();
        b.admin()
            .set(grant(&page, crate::broker::Mode::Allow))
            .unwrap();
        assert!(b.authorize(&page, None, None).is_ok());
        let job = b.user_job(scope()).unwrap();
        assert!(b.authorize(&page, None, Some(job.lease())).is_err());
        assert_eq!(b.check(&page, Some(job.lease())), crate::broker::Mode::Deny);
    }

    #[test]
    fn a_saved_deny_refuses_a_job() {
        let (_dir, b) = broker();
        let page = Request::net("GET", "https://example.com/o/r/info/refs").unwrap();
        let mut deny = grant(&page, crate::broker::Mode::Deny);
        deny.path = path::net_origin(&url("https://example.com/")).unwrap();
        deny.matching = path::Match::Prefix;
        b.admin().set(deny).unwrap();
        let job = b.user_job(scope()).unwrap();
        let refused = b.authorize(&page, None, Some(job.lease())).unwrap_err();
        assert!(
            matches!(refused, crate::broker::CapabilityError::Denied { .. }),
            "{refused:?}"
        );
        assert_eq!(b.check(&page, Some(job.lease())), crate::broker::Mode::Deny);
    }

    fn grant(page: &Request, mode: crate::broker::Mode) -> crate::broker::GrantSpec {
        crate::broker::GrantSpec {
            verb: page.verb(),
            path: page.path().clone(),
            matching: path::Match::Exact,
            kind: crate::broker::GrantKind::Plain,
            mode,
            scope: crate::broker::GrantScope::Always,
            conversation: None,
            label: None,
        }
    }

    #[test]
    fn a_dropped_job_names_nothing() {
        let (_dir, b) = broker();
        let job = b.user_job(scope()).unwrap();
        let lease = job.lease().to_owned();
        assert!(b.job_scope(Some(&lease)).is_some());
        drop(job);
        assert!(b.job_scope(Some(&lease)).is_none());
        assert!(b.lease_task(&lease).is_none());
    }
}
