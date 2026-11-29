//! A server the window reaches over Adroit Link, on this machine or paired
//! on another, and the checks made before the window uses its hosts.

use crate::Target;
use adroit_link::{Connection, Fingerprint, Identity, Opener, PairError, PairingCode};
use adroit_protocol::conversation;
use adroit_protocol::{Hello, RemoteInfo, SPOKEN, StreamName, agree};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(15);

/// The hosts a server's hello names, accepted only when the window speaks
/// their protocols and, on a reconnection, they are the hosts it saw before.
pub(crate) fn admit(hello: &Hello, expected: Option<&RemoteInfo>) -> Result<RemoteInfo, String> {
    let (Some(work), Some(terminal)) = (&hello.endpoint, &hello.terminal) else {
        return Err("the server did not say which hosts it runs".into());
    };
    let info = RemoteInfo {
        instance: work.instance.clone(),
        work: work.clone(),
        terminal: terminal.clone(),
    };
    info.validate()?;
    if agree(SPOKEN, &hello.speaks).is_none()
        || !info
            .work
            .protocols
            .iter()
            .any(|v| SPOKEN.iter().any(|ours| ours.0 == *v))
        || !info
            .terminal
            .protocols
            .iter()
            .any(|v| adroit_term::SPEAKS.contains(v))
    {
        return Err("remote host protocols are incompatible".into());
    }
    if let Some(expected) = expected
        && (expected.instance != info.instance || expected.terminal != info.terminal)
    {
        return Err(
            "remote terminal identity or generation changed; open a new connection explicitly"
                .into(),
        );
    }
    Ok(info)
}

/// Where this user keeps the key it links with: one for every client
/// instance, since any of them may open an environment that was paired.
pub fn client_key() -> PathBuf {
    adroit_model::paths::state_dir().join("adroit/link/client.key")
}

/// The folder the server of the instance `work` on this machine keeps its
/// `server.json` and its socket in.
pub fn local_server_dir(work: &str) -> PathBuf {
    adroit_model::paths::remote_dir(&adroit_model::paths::instance_dir(
        &adroit_model::paths::state_dir(),
        work,
    ))
}

/// How far a pairing has come, as the person pairing is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingStep {
    /// The server does not accept pairing requests now; the client keeps
    /// asking until it does.
    NotAccepting,
    /// The server's operator sees the request and is to type `code`.
    Shown { code: String },
    /// The operator typed another code; the request is made again with a
    /// new one.
    Mismatched,
}

/// Asks the server at `address`, at the link's default port when it names
/// none, to pair under `name`, telling `step` how far it has come, and
/// returns the target that reaches it once the operator typed the code shown.
pub async fn pair_with(
    address: &str,
    name: Option<&str>,
    step: impl FnMut(PairingStep),
) -> Result<Target, String> {
    let address = crate::with_default_port(address);
    if !crate::valid_address(&address) {
        return Err(
            "give the work machine's host name or IP address, such as work-box.local or work-box.local:7413"
                .into(),
        );
    }
    let identity = Identity::load_or_create(client_key()).map_err(|e| e.to_string())?;
    let name = name.map_or_else(host_name, str::to_string);
    pair_as(&identity, &address, &name, step).await
}

/// This computer's name, as a server's operator is shown it.
fn host_name() -> String {
    adroit_sys::host_name()
        .map(|name| name.trim_end_matches(".local").to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "this computer".into())
}

async fn pair_as(
    identity: &Identity,
    address: &str,
    name: &str,
    step: impl FnMut(PairingStep),
) -> Result<Target, String> {
    // Asking again each second must not repeat what was said already.
    let telling = std::sync::Mutex::new((None::<PairingStep>, step));
    let tell = |now: PairingStep| {
        let mut telling = telling.lock().unwrap_or_else(|e| e.into_inner());
        let (told, step) = &mut *telling;
        if told.as_ref() != Some(&now) {
            step(now.clone());
            *told = Some(now);
        }
    };
    let asking = async {
        let mut code = PairingCode::generate();
        loop {
            let stream = tcp(address).await?;
            let shown = PairingStep::Shown {
                code: code.to_string(),
            };
            let (read, write) = adroit_link::byte_stream(stream);
            let asked = adroit_link::pair(read, write, identity, name, &code, || tell(shown)).await;
            match asked {
                // No exchange ran, so the same code may be offered again.
                Err(PairError::Closed | PairError::Busy) => {
                    tell(PairingStep::NotAccepting);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                // A code is tried once; the next try asks with a new one.
                Err(PairError::Mismatch) => {
                    tell(PairingStep::Mismatched);
                    code = PairingCode::generate();
                }
                Err(PairError::Refused) => {
                    return Err(
                        "the work machine refused the request, or stopped allowing pairing".into(),
                    );
                }
                // The server proved it knew the code, so its key is known;
                // whether it let this client in, only linking tells.
                Err(PairError::Unconfirmed(server)) => {
                    let linked = linked_over_tcp(identity, address, server).await;
                    return took(&linked).map(|()| server);
                }
                done => return done.map_err(|e| e.to_string()),
            }
        }
    };
    let server = tokio::time::timeout(PAIRING_WAIT, asking)
        .await
        .map_err(|_| "the work machine did not pair in time".to_string())??;
    Ok(Target::Native {
        address: address.into(),
        server: server.to_string(),
    })
}

/// Whether a pairing whose last answer was lost took, by whether the server
/// let the client's key link.
fn took(linked: &Result<Connection, adroit_link::Error>) -> Result<(), String> {
    match linked {
        Ok(_) => Ok(()),
        Err(adroit_link::Error::Refused(_)) => {
            Err("the work machine did not finish pairing; pair again with a new code".into())
        }
        Err(error) => Err(format!(
            "the work machine may have paired, but cannot be asked to find out: {error}"
        )),
    }
}

async fn tcp(address: &str) -> Result<tokio::net::TcpStream, String> {
    tokio::time::timeout(DEADLINE, tokio::net::TcpStream::connect(address))
        .await
        .map_err(|_| format!("cannot reach {address}: timed out"))?
        .map_err(|e| format!("cannot reach {address}: {e}"))
}

async fn linked_over_tcp(
    identity: &Identity,
    address: &str,
    server: Fingerprint,
) -> Result<Connection, adroit_link::Error> {
    let stream = tcp(address)
        .await
        .map_err(|e| adroit_link::Error::Io(std::io::Error::other(e)))?;
    let (read, write) = adroit_link::byte_stream(stream);
    adroit_link::connect(read, write, identity, server).await
}

/// How long the client waits for the operator to type its code.
const PAIRING_WAIT: Duration = Duration::from_secs(5 * 60);

/// A private folder for forwarded sockets, where their paths stay within
/// the platform's small limit.
fn private_sockets() -> Result<tempfile::TempDir, String> {
    let sockets = tempfile::Builder::new()
        .prefix("adroit-c-")
        .tempdir_in(adroit_sys::local::temp_dir())
        .map_err(|e| e.to_string())?;
    adroit_sys::fs::set_mode(sockets.path(), 0o700).map_err(|e| e.to_string())?;
    Ok(sockets)
}

/// How a server is reached.
#[derive(Debug, Clone)]
enum Way {
    /// On this machine, through the socket in the folder that holds its
    /// `server.json`; its key is registered with no pairing.
    Local {
        dir: PathBuf,
        /// What starts the server when none answers there.
        #[cfg(unix)]
        start: Option<crate::Starter>,
    },
    /// Paired, at an address that is shared by every clone, so a move tells
    /// each of them.
    Paired {
        address: Arc<std::sync::Mutex<String>>,
        server: Fingerprint,
    },
}

/// A server the window links to.
#[derive(Debug, Clone)]
pub struct Remote {
    way: Way,
    identity: Identity,
    sockets: Arc<tempfile::TempDir>,
}

impl Remote {
    /// The server `target` names; this machine's is the one of the instance
    /// `work`.
    pub fn new(target: &Target, work: &str) -> Result<Self, String> {
        Self::with_key(target, work, &client_key())
    }

    pub fn with_key(target: &Target, work: &str, key: &Path) -> Result<Self, String> {
        target.validate()?;
        let way = match target {
            Target::Local => Way::Local {
                dir: local_server_dir(work),
                #[cfg(unix)]
                start: Some(crate::local_server::starter_of(work)),
            },
            Target::Native { address, server } => Way::Paired {
                address: Arc::new(std::sync::Mutex::new(address.clone())),
                server: server.parse().map_err(|_| "invalid work machine key")?,
            },
        };
        Self::reached(way, key)
    }

    /// The server on this machine whose `server.json` and socket are in
    /// `dir`.
    pub fn local_in(dir: impl Into<PathBuf>, key: &Path) -> Result<Self, String> {
        Self::reached(
            Way::Local {
                dir: dir.into(),
                #[cfg(unix)]
                start: None,
            },
            key,
        )
    }

    /// The server on this machine whose `server.json` and socket are in
    /// `dir`, which `start` starts when none answers there.
    #[cfg(unix)]
    pub fn local_started(
        dir: impl Into<PathBuf>,
        key: &Path,
        start: crate::Starter,
    ) -> Result<Self, String> {
        Self::reached(
            Way::Local {
                dir: dir.into(),
                start: Some(start),
            },
            key,
        )
    }

    fn reached(way: Way, key: &Path) -> Result<Self, String> {
        let identity = Identity::load_or_create(key).map_err(|e| e.to_string())?;
        Ok(Self {
            way,
            identity,
            sockets: Arc::new(private_sockets()?),
        })
    }

    /// Whether the server is this machine's own.
    pub fn is_local(&self) -> bool {
        matches!(self.way, Way::Local { .. })
    }

    /// The server is kept at `address` now, which every clone tries from the
    /// next connection on; nothing for this machine's own.
    pub fn moved_to(&self, address: &str) {
        if let Way::Paired { address: kept, .. } = &self.way {
            *kept.lock().unwrap() = address.to_string();
        }
    }

    /// How the server is named to the user.
    pub fn name(&self) -> String {
        match &self.way {
            Way::Local { .. } => "this computer".into(),
            Way::Paired { address, .. } => address.lock().unwrap().clone(),
        }
    }

    /// The terminal host, through the socket each of whose connections is
    /// carried as a terminal stream of the link.
    pub fn terminal(&self) -> adroit_term::Daemon {
        adroit_term::Daemon::forwarded(self.sockets.path().join("terminal.sock"))
    }

    /// Links to the server and checks its hosts are ones the window can work
    /// with and, on a reconnection, the ones it saw before.
    pub async fn connect(&self, expected: Option<&RemoteInfo>) -> Result<Tunnel, String> {
        let connection = self.link().await?;
        let control = Control(connection.opener());
        let terminal = self.terminal();
        let forwarding = forward(control.0.clone(), terminal.socket())?;
        let hello = tokio::time::timeout(DEADLINE, async {
            conversation::Connection::open_unscoped(control.open()?)
                .await
                .map(|connection| connection.hello)
        })
        .await
        .map_err(|_| "the server's work host did not say hello in time".to_string())?
        .map_err(|e| format!("cannot greet the server's work host: {e}"))?;
        if hello.mutation_epoch.is_none() {
            return Err("the server's work host takes no changes from this connection".into());
        }
        let info = admit(&hello, expected)?;
        tokio::time::timeout(DEADLINE, terminal.sessions())
            .await
            .map_err(|_| "remote terminal handshake timed out".to_string())?
            .map_err(|e| e.to_string())?;
        Ok(Tunnel {
            info,
            control,
            reached: self.name(),
            _forwarding: forwarding,
            _connection: connection,
        })
    }

    async fn link(&self) -> Result<Connection, String> {
        match &self.way {
            #[cfg(unix)]
            Way::Local { dir, start } => self.link_locally(dir, start.as_ref()).await,
            #[cfg(not(unix))]
            Way::Local { dir } => self.link_locally(dir).await,
            Way::Paired { address, server } => {
                let address = address.lock().unwrap().clone();
                linked_over_tcp(&self.identity, &address, *server)
                    .await
                    .map_err(|error| self.explain(&address, error))
            }
        }
    }

    /// Links to the server in `dir`, started by `start` when none answers
    /// there and waited for until it does.
    #[cfg(unix)]
    async fn link_locally(
        &self,
        dir: &Path,
        start: Option<&crate::Starter>,
    ) -> Result<Connection, String> {
        let unanswered = match self.answered_in(dir).await {
            Ok(answered) => return answered,
            Err(unanswered) => unanswered,
        };
        let unstarted = |e: &dyn std::fmt::Display| {
            format!(
                "no Adroit Server runs on this computer ({e}); start it with `adroit-server remote gateway`"
            )
        };
        let Some(start) = start else {
            return Err(unstarted(&unanswered));
        };
        start
            .start()
            .map_err(|e| unstarted(&format_args!("{unanswered}, and it cannot be started: {e}")))?;
        let deadline = tokio::time::Instant::now() + crate::local_server::START_WAIT;
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            match self.answered_in(dir).await {
                Ok(answered) => return answered,
                Err(unanswered) if tokio::time::Instant::now() >= deadline => {
                    return Err(format!(
                        "this computer's Adroit Server was started, but did not answer in time ({unanswered})"
                    ));
                }
                Err(_) => {}
            }
        }
    }

    /// The link to the server in `dir` once its socket answers; why it did
    /// not otherwise.
    #[cfg(unix)]
    async fn answered_in(&self, dir: &Path) -> Result<Result<Connection, String>, std::io::Error> {
        let server = adroit_link::local::server_in(dir).map_err(std::io::Error::other)?;
        let socket =
            tokio::net::UnixStream::connect(dir.join(adroit_link::local::SOCKET_FILE)).await?;
        let (read, write) = adroit_link::byte_stream(socket);
        Ok(adroit_link::connect(read, write, &self.identity, server)
            .await
            .map_err(|e| format!("cannot link to this computer's Adroit Server: {e}")))
    }

    #[cfg(not(unix))]
    async fn link_locally(&self, dir: &Path) -> Result<Connection, String> {
        Err(format!(
            "Adroit Server does not run on this system yet, so none answers in {}; add a work machine instead",
            dir.display()
        ))
    }

    /// Has the server restart its work host.
    pub async fn restart_work(&self) -> Result<(), String> {
        Err(UNSUPPORTED.into())
    }

    /// Has the server update Adroit there; what came of it.
    pub async fn update(&self) -> Result<String, String> {
        Err(UNSUPPORTED.into())
    }

    fn explain(&self, address: &str, error: adroit_link::Error) -> String {
        match error {
            adroit_link::Error::Refused(_) => format!(
                "the work machine at {address} refused this client's key: it no longer knows this computer. Pair again from the environment's heading in the tree"
            ),
            adroit_link::Error::Stranger { .. } => {
                format!("the machine at {address} is not the paired work machine: its key differs")
            }
            error => format!("cannot reach the work machine at {address}: {error}"),
        }
    }
}

/// What a server is not yet asked over Adroit Link.
const UNSUPPORTED: &str = "Adroit Server cannot be asked this over Adroit Link yet; do it on the work machine with adroit-server";

/// A way to open the work host's conversation on a link, while it lasts.
#[derive(Clone)]
pub struct Control(Opener);

impl Control {
    pub fn new(opener: Opener) -> Self {
        Self(opener)
    }

    /// A new conversation with the work host, as bytes.
    pub fn open(&self) -> std::io::Result<tokio::io::DuplexStream> {
        let stream = self
            .0
            .open(StreamName::Control.to_string())
            .map_err(std::io::Error::other)?;
        Ok(adroit_link::pipe(stream))
    }
}

/// Carries every connection to the socket `path` as a terminal stream of
/// the link `opener` opens on, for as long as it is kept.
fn forward(opener: Opener, path: &Path) -> Result<Forwarding, String> {
    #[cfg(unix)]
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(error.to_string());
        }
        _ => {}
    }
    let listener = adroit_sys::local::Listener::bind(path).map_err(|e| e.to_string())?;
    let next = Arc::new(AtomicU64::new(1));
    let task = tokio::spawn(async move {
        while let Ok(mut local) = listener.accept().await {
            let name = StreamName::Terminal(next.fetch_add(1, Ordering::Relaxed).to_string());
            let Ok(stream) = opener.open(name.to_string()) else {
                return;
            };
            tokio::spawn(async move {
                let mut far = adroit_link::pipe(stream);
                let _ = tokio::io::copy_bidirectional(&mut local, &mut far).await;
            });
        }
    });
    Ok(Forwarding {
        task,
        socket: path.to_path_buf(),
    })
}

struct Forwarding {
    task: tokio::task::JoinHandle<()>,
    socket: PathBuf,
}

impl Drop for Forwarding {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// The way to a linked server's hosts, open while it is kept.
pub struct Tunnel {
    info: RemoteInfo,
    control: Control,
    /// How the server answered, as the user knows it.
    reached: String,
    _forwarding: Forwarding,
    _connection: Connection,
}

impl Tunnel {
    /// The work of the environment `scope` names on the server, its changes
    /// kept in `journal`.
    pub fn work(
        &self,
        journal: Arc<crate::journal::Journal>,
        scope: Option<String>,
    ) -> Result<crate::work::Work, String> {
        crate::work::Work::new(self.control.clone(), self.info.clone(), journal, scope)
    }

    /// Opens streams on the link while it lasts.
    pub fn opener(&self) -> Opener {
        self.control.0.clone()
    }

    /// A new conversation with the work host.
    pub fn control(&self) -> std::io::Result<tokio::io::DuplexStream> {
        self.control.open()
    }

    pub fn info(&self) -> &RemoteInfo {
        &self.info
    }

    /// Where the server answered.
    pub fn reached(&self) -> &str {
        &self.reached
    }
}

#[cfg(test)]
mod tests;
