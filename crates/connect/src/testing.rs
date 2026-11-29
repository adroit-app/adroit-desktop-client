//! Servers for tests: Adroit Link endpoints that hand each control stream
//! and every stream but a terminal's to the test, and carry each terminal
//! stream to a terminal host's socket, as Adroit Server does.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use adroit_link::{Accepted, Connection, Identity, Origin, PeerFile, Server, Stream};
use adroit_protocol::StreamName;
use tokio::io::DuplexStream;
use tokio::sync::mpsc;

/// The streams a client opened on a test's server, in the order it opened
/// them: each control stream as bytes, and every other stream but a
/// terminal's as it is.
pub struct Controls {
    controls: mpsc::UnboundedReceiver<DuplexStream>,
    others: mpsc::UnboundedReceiver<Stream>,
}

impl Controls {
    /// The next control stream a client opened.
    pub async fn next(&mut self) -> DuplexStream {
        tokio::time::timeout(Duration::from_secs(10), self.controls.recv())
            .await
            .expect("no control stream was opened")
            .expect("the server stopped")
    }

    /// The next stream a client opened that is neither a control stream nor
    /// a terminal's.
    pub async fn stream(&mut self) -> Stream {
        tokio::time::timeout(Duration::from_secs(10), self.others.recv())
            .await
            .expect("no stream was opened")
            .expect("the server stopped")
    }
}

/// Where the streams of a test's server go.
#[derive(Clone)]
struct Sent {
    controls: mpsc::UnboundedSender<DuplexStream>,
    others: mpsc::UnboundedSender<Stream>,
}

fn channels() -> (Sent, Controls) {
    let (controls, controls_rx) = mpsc::unbounded_channel();
    let (others, others_rx) = mpsc::unbounded_channel();
    (
        Sent { controls, others },
        Controls {
            controls: controls_rx,
            others: others_rx,
        },
    )
}

/// A client's link to a server of its own, in memory, and the streams the
/// client opens on it.
pub async fn linked(terminal: Option<PathBuf>) -> (Connection, Controls) {
    let (near, far) = tokio::io::duplex(1 << 20);
    let server = Server::new(Identity::generate(), peers());
    let known = server.identity().fingerprint();
    let (sent, controls) = channels();
    tokio::spawn(async move {
        let (read, write) = adroit_link::byte_stream(far);
        serve(&server, read, write, Origin::SameUser, sent, terminal).await;
    });
    let (read, write) = adroit_link::byte_stream(near);
    let connection = adroit_link::connect(read, write, &Identity::generate(), known)
        .await
        .unwrap();
    (connection, controls)
}

/// Peers kept in a folder of their own, for as long as the process runs.
fn peers() -> Arc<PeerFile> {
    let dir = tempfile::tempdir().unwrap().keep();
    Arc::new(PeerFile::open(dir.join("peers.json")).unwrap())
}

async fn serve<R: adroit_link::WireRead, W: adroit_link::WireWrite>(
    server: &Server,
    read: R,
    write: W,
    origin: Origin,
    sent: Sent,
    terminal: Option<PathBuf>,
) {
    let Ok(Accepted::Link(mut connection)) = server.accept(read, write, origin).await else {
        return;
    };
    while let Some(stream) = connection.accept().await {
        carry(stream, &sent, terminal.as_deref());
    }
}

/// A server on this machine, listening in a folder of its own as Adroit
/// Server does.
#[cfg(unix)]
pub struct FakeServer {
    dir: PathBuf,
    _owned: Option<tempfile::TempDir>,
    controls: Controls,
    task: tokio::task::JoinHandle<()>,
}

#[cfg(unix)]
impl FakeServer {
    /// Starts a server whose terminal streams go to the terminal host at
    /// `terminal`, or are reset where there is none.
    pub fn start(terminal: Option<PathBuf>) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("adroit-s-")
            .tempdir_in(adroit_sys::local::temp_dir())
            .unwrap();
        adroit_sys::fs::set_mode(dir.path(), 0o700).unwrap();
        let mut server = Self::start_in(dir.path(), terminal);
        server._owned = Some(dir);
        server
    }

    /// Starts a server as [`FakeServer::start`] does, listening in `dir`,
    /// which the test keeps, as Adroit Server listens in its instance's.
    pub fn start_in(dir: &Path, terminal: Option<PathBuf>) -> Self {
        let identity = Identity::generate();
        adroit_link::local::publish(dir, &identity).unwrap();
        let peers = Arc::new(PeerFile::open(dir.join("peers.json")).unwrap());
        let server = Arc::new(Server::new(identity, peers));
        let listener =
            tokio::net::UnixListener::bind(dir.join(adroit_link::local::SOCKET_FILE)).unwrap();
        let (sent, controls) = channels();
        let task = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let (server, sent, terminal) = (server.clone(), sent.clone(), terminal.clone());
                tokio::spawn(async move {
                    let origin = adroit_link::local::origin_of(&socket).unwrap();
                    let (read, write) = adroit_link::byte_stream(socket);
                    serve(&server, read, write, origin, sent, terminal).await;
                });
            }
        });
        Self {
            dir: dir.to_path_buf(),
            _owned: None,
            controls,
            task,
        }
    }

    /// The folder holding its `server.json` and its socket.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The next control stream a client opened.
    pub async fn control(&mut self) -> DuplexStream {
        self.controls.next().await
    }

    /// The next stream a client opened that is neither a control stream nor
    /// a terminal's.
    pub async fn stream(&mut self) -> Stream {
        self.controls.stream().await
    }
}

#[cfg(unix)]
impl Drop for FakeServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn carry(stream: Stream, sent: &Sent, terminal: Option<&Path>) {
    match (stream.name().parse(), terminal) {
        (Ok(StreamName::Control), _) => {
            let _ = sent.controls.send(adroit_link::pipe(stream));
        }
        (Ok(StreamName::Terminal(_)), Some(terminal)) => {
            let terminal = terminal.to_path_buf();
            tokio::spawn(async move {
                let Ok(mut host) = adroit_sys::local::connect(&terminal).await else {
                    stream.reset("no terminal host");
                    return;
                };
                let mut near = adroit_link::pipe(stream);
                let _ = tokio::io::copy_bidirectional(&mut near, &mut host).await;
            });
        }
        (Ok(StreamName::Terminal(_)), None) => stream.reset("no terminal host"),
        _ => {
            let _ = sent.others.send(stream);
        }
    }
}
