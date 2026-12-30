//! The sign-ins to MCP servers that wait for the code their page gives.
//!
//! They belong to the process and not to a connection: the code may come from
//! another window than the one that opened the page.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};

use super::mcp_servers::Started;
use crate::provider_cli::mcp::{AwaitsCode, CodeError, SignInByCode};
use crate::provider_cli::{CliAdapter, Site};

/// After this long without a code nobody is on the page any more.
const ABANDONED: Duration = Duration::from_secs(15 * 60);

/// One server on one account, or in one project.
#[derive(Clone, Eq, Hash, PartialEq)]
struct Of {
    provider: &'static str,
    account: PathBuf,
    project: Option<PathBuf>,
    server: String,
}

impl Of {
    fn new(cli: &dyn CliAdapter, site: &Site, id: &str) -> Self {
        Self { provider: cli.about().id, account: site.folder.clone(), project: site.project().map(Into::into), server: id.into() }
    }
}

type Codes = mpsc::Receiver<(String, oneshot::Sender<Result<(), String>>)>;

struct Waiting {
    page: String,
    codes: mpsc::Sender<(String, oneshot::Sender<Result<(), String>>)>,
    /// Dropped with this, it ends the sign-in, also while a code is verified.
    _until: oneshot::Sender<()>,
}

#[derive(Default)]
pub struct McpSignIns {
    /// One starts at a time, so that two windows get the same page.
    starting: tokio::sync::Mutex<()>,
    waiting: Mutex<HashMap<Of, Waiting>>,
}

impl McpSignIns {
    fn waiting(&self) -> MutexGuard<'_, HashMap<Of, Waiting>> {
        self.waiting.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Start a sign-in, or go on with the one that waits.
    pub async fn start(self: &Arc<Self>, cli: &dyn CliAdapter, by: &dyn SignInByCode, site: &Site, id: &str) -> Result<Started, String> {
        let of = Of::new(cli, site, id);
        let _one = self.starting.lock().await;
        let running = self.waiting().get(&of).filter(|waiting| !waiting.codes.is_closed()).map(|waiting| waiting.page.clone());
        let page = match running {
            Some(page) => page,
            None => {
                let sign_in = by.start(site, id).await?;
                let page = sign_in.page().to_string();
                let (codes, entered) = mpsc::channel(1);
                let (until, ended) = oneshot::channel();
                self.waiting().insert(of, Waiting { page: page.clone(), codes, _until: until });
                tokio::spawn(Arc::clone(self).attend(sign_in, entered, ended));
                page
            }
        };
        Ok(Started { started: true, url: Some(page), asks_for_code: true })
    }

    /// Hand the codes over until one signs in, the sign-in is over, or it is
    /// cancelled.
    async fn attend(self: Arc<Self>, sign_in: Box<dyn AwaitsCode>, mut codes: Codes, mut ended: oneshot::Receiver<()>) {
        let mut last = None;
        loop {
            let (code, answer) = tokio::select! {
                _ = &mut ended => break,
                entered = tokio::time::timeout(ABANDONED, codes.recv()) => match entered {
                    Ok(Some(entered)) => entered,
                    _ => break,
                },
            };
            let done = tokio::select! {
                _ = &mut ended => break,
                done = sign_in.enter(&code) => done,
            };
            let done = match done {
                Err(CodeError::Refused(why)) => {
                    let _ = answer.send(Err(why));
                    continue;
                }
                Err(CodeError::Over(why)) => Err(why),
                Ok(()) => Ok(()),
            };
            last = Some((answer, done));
            break;
        }
        drop(codes);
        self.waiting().retain(|_, waiting| !waiting.codes.is_closed());
        sign_in.close().await;
        if let Some((answer, done)) = last {
            let _ = answer.send(done);
        }
    }

    /// Verify a code. The error is for the user; after one that does not say
    /// to start again, another code can be entered.
    pub async fn enter(&self, cli: &dyn CliAdapter, site: &Site, id: &str, code: &str) -> Result<(), String> {
        let over = || "This sign-in has ended. Start the sign-in again.".to_string();
        let codes = self.waiting().get(&Of::new(cli, site, id)).map(|waiting| waiting.codes.clone()).ok_or_else(over)?;
        let (answer, done) = oneshot::channel();
        codes.send((code.into(), answer)).await.map_err(|_| over())?;
        done.await.map_err(|_| over())?
    }

    pub fn cancel(&self, cli: &dyn CliAdapter, site: &Site, id: &str) {
        self.waiting().remove(&Of::new(cli, site, id));
    }
}
