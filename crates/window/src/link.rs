//! How the window reaches the work: over one Adroit Link connection to each
//! environment's server, on this machine or paired on another, connecting
//! again whenever it goes. Each connection opens with hello and with what
//! the window shows, so a host replaced meanwhile sends the whole work and
//! keeps read what the window shows. The link runs on a thread of its own,
//! so the window can wait for the first snapshot before it is drawn.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use adroit_protocol::{Answer, Ask, Request};
use tokio::sync::oneshot;

mod events;
mod links;
mod remote;
mod route;
pub(crate) use events::Events;
pub(crate) use links::*;
pub(crate) use remote::{Phase as RemotePhase, Status as RemoteStatus, journal_root};
pub(crate) use route::*;

/// The builds the programs an environment runs said they are of, each none
/// until it says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Builds {
    pub(crate) work: Option<String>,
    pub(crate) terminal: Option<String>,
}

/// What an ask in flight is answered when the host goes before answering.
pub(crate) const GONE: &str = "The work host went away before it answered; try again";

/// The asks sent and not yet answered, by their numbers.
type Waiting = Arc<Mutex<HashMap<u64, oneshot::Sender<Answer>>>>;

/// The window's end of the link, shared by the windows it opens beside it.
#[derive(Clone)]
pub(crate) struct Link {
    requests: remote::Sender,
    asked: Arc<AtomicU64>,
    waiting: Waiting,
    daemon: adroit_term::Daemon,
    /// The name the environment was last called through the link.
    called: Arc<Mutex<Option<String>>>,
    builds: Arc<Mutex<Builds>>,
}

impl Link {
    /// Keep a link along `route`, keeping the changes it sends in the
    /// journal at `journal`.
    pub(crate) fn selected(
        route: Route,
        journal: PathBuf,
    ) -> (Link, Events, std::sync::mpsc::Receiver<()>) {
        let Route { scope, toward, .. } = route;
        let remote = toward.and_then(|toward| {
            let (target, work) = toward.target();
            adroit_connect::Remote::new(&target, work)
        });
        remote::open(remote, scope, journal)
    }

    pub(crate) fn daemon(&self) -> adroit_term::Daemon {
        self.daemon.clone()
    }
    /// What opens streams on the link, none while it is not connected.
    pub(crate) fn opener(&self) -> Option<adroit_connect::streams::Opener> {
        self.requests.opener()
    }
    /// What the server says of the sessions it drives, on every connection
    /// the link makes; taken once.
    pub(crate) fn take_sessions(
        &self,
    ) -> Option<tokio::sync::mpsc::UnboundedReceiver<adroit_protocol::SessionsReply>> {
        self.requests.take_sessions()
    }
    /// What the programs the link reaches last said they are built as.
    pub(crate) fn builds(&self) -> Builds {
        lock(&self.builds).clone()
    }
    pub(crate) fn remote_status(&self) -> Option<RemoteStatus> {
        Some(self.requests.status())
    }
    /// The server the link reaches, none for one that could not be made out.
    pub(crate) fn remote(&self) -> Option<adroit_connect::Remote> {
        self.requests.remote()
    }
    /// The server's files, renewed with each connection the link makes;
    /// none while it is not connected.
    pub(crate) fn files(
        &self,
    ) -> tokio::sync::watch::Receiver<Option<adroit_connect::files::Files>> {
        self.requests.files()
    }
    /// Whether the link reaches a server on a work machine rather than this
    /// computer's own.
    pub(crate) fn on_work_machine(&self) -> bool {
        self.remote().is_none_or(|remote| !remote.is_local())
    }
    pub(crate) fn retry_remote(&self) {
        self.requests.retry();
    }
    /// Reach the work machine at `address` from now on; nothing for a link
    /// to this computer.
    pub(crate) fn move_remote(&self, address: &str) {
        self.requests.move_to(address);
    }
    pub(crate) fn query_remote(&self, stamp: adroit_protocol::MutationStamp) {
        self.requests.query(stamp);
    }
    pub(crate) fn resolve_remote(
        &self,
        stamp: adroit_protocol::MutationStamp,
        checked: bool,
    ) -> impl Future<Output = Result<(), String>> + use<> {
        let sender = self.requests.clone();
        async move { sender.resolve(stamp, checked).await }
    }
    pub(crate) fn remote_draft(
        &self,
        stamp: adroit_protocol::MutationStamp,
        forget: bool,
        checked: bool,
    ) -> impl Future<Output = Result<(), String>> + use<> {
        let sender = self.requests.clone();
        async move { sender.draft(stamp, forget, checked).await }
    }

    /// Send `request`, now or once the host answers again.
    pub(crate) fn send(&self, request: Request) {
        self.requests.send(request, &self.waiting);
    }

    /// Tell the host the environment is called `name`, unless the link
    /// already told it so.
    pub(crate) fn call(&self, name: &str) {
        let mut called = lock(&self.called);
        if called.as_deref() != Some(name) {
            *called = Some(name.into());
            self.send(Request::Call { name: name.into() });
        }
    }

    /// Ask `ask`, now or once the host answers again, and what came of it.
    pub(crate) fn ask(&self, ask: Ask) -> impl Future<Output = Answer> + use<> {
        self.ask_with_prompt(ask, None)
    }

    pub(crate) fn ask_with_prompt(
        &self,
        ask: Ask,
        prompt: Option<adroit_connect::journal::PromptContext>,
    ) -> impl Future<Output = Answer> + use<> {
        let asked = self.asked.fetch_add(1, Ordering::Relaxed) + 1;
        let (answer, answered) = oneshot::channel();
        lock(&self.waiting).insert(asked, answer);
        let request = Request::Ask {
            asked,
            ask: Box::new(ask),
        };
        self.requests.send_prompt(request, prompt, &self.waiting);
        async move {
            answered
                .await
                .unwrap_or_else(|_| Answer::Failed { text: GONE.into() })
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Why an ask answered `answer` is not done, to an ask that is only done or
/// failed; nothing when it is done.
pub(crate) fn failure(answer: Answer) -> Option<String> {
    match answer {
        Answer::Done => None,
        answer => Some(refusal(answer)),
    }
}

/// Why `answer`, not the one an ask waited for, is not it: what the host
/// said when it failed, and otherwise the answer itself.
pub(crate) fn refusal(answer: Answer) -> String {
    match answer {
        Answer::Failed { text } => text,
        answer => format!("the work host answered {answer:?}"),
    }
}

/// What the link says again to a host it connects to after the first: what
/// the window shows, when the user last typed and what the environment is
/// called, as it last said them.
#[derive(Debug, Default)]
struct Shown {
    watch: Option<Request>,
    typed: Option<Request>,
    call: Option<Request>,
}

impl Shown {
    fn note(&mut self, request: &Request) {
        match request {
            Request::Watch(_) => self.watch = Some(request.clone()),
            // What was sent when is no longer as long ago when said again.
            Request::Typed { inputs, .. } => {
                self.typed = Some(Request::Typed {
                    inputs: inputs.clone(),
                    entered: Default::default(),
                })
            }
            Request::Call { .. } => self.call = Some(request.clone()),
            _ => {}
        }
    }

    fn again(&self) -> impl Iterator<Item = &Request> {
        self.watch
            .iter()
            .chain(self.typed.iter())
            .chain(self.call.iter())
    }
}

/// The environments the server `target` names serves, the one of the
/// instance `work` on this machine.
pub(crate) async fn served(
    target: &adroit_connect::Target,
    work: &str,
) -> Result<Vec<adroit_protocol::ServedEnvironment>, String> {
    let tunnel = adroit_connect::Remote::new(target, work)?
        .connect(None)
        .await?;
    adroit_protocol::conversation::environments(tunnel.control().map_err(|e| e.to_string())?)
        .await
        .map_err(|e| e.to_string())
}

/// Have the server `target` names, as [`served`] reaches it, forget the
/// environment `id` it serves.
pub(crate) async fn forget_served(
    target: &adroit_connect::Target,
    work: &str,
    id: String,
) -> Result<(), String> {
    let tunnel = adroit_connect::Remote::new(target, work)?
        .connect(None)
        .await?;
    adroit_protocol::conversation::forget_environment(
        tunnel.control().map_err(|e| e.to_string())?,
        &id,
    )
    .await
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
