//! Servers for tests: Adroit Link endpoints that hand each control stream
//! to the test and carry each terminal stream to a terminal host's socket,
//! as Adroit Server does.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use adroit_link::{Accepted, Connection, Identity, Origin, PeerFile, Server, Stream};
use adroit_protocol::StreamName;
use tokio::io::DuplexStream;
use tokio::sync::mpsc;

/// The control streams a client opened on a test's server, in the order
/// it opened them.
pub struct Controls(mpsc::UnboundedReceiver<DuplexStream>);

impl Controls {
    /// The next control stream a client opened.
    pub async fn next(&mut self) -> DuplexStream {
        tokio::time::timeout(std::time::Duration::from_secs(10), self.0.recv())
            .await
            .expect("no control stream was opened")
            .expect("the server stopped")
    }
}

/// A client's link to a server of its own, in memory, and the control
/// streams the client opens on it.
pub async fn linked(terminal: Option<PathBuf>) -> (Connection, Controls) {
    let (near, far) = tokio::io::duplex(1 << 20);
    let server = Server::new(Identity::generate(), peers());
    let known = server.identity().fingerprint();
    let (sent, controls) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let (read, write) = adroit_link::byte_stream(far);
        serve(&server, read, write, Origin::SameUser, sent, terminal).await;
    });
    let (read, write) = adroit_link::byte_stream(near);
    let connection = adroit_link::connect(read, write, &Identity::generate(), known)
        .await
        .unwrap();
    (connection, Controls(controls))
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
    sent: mpsc::UnboundedSender<DuplexStream>,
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
    dir: tempfile::TempDir,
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
        let identity = Identity::generate();
        adroit_link::local::publish(dir.path(), &identity).unwrap();
        let peers = Arc::new(PeerFile::open(dir.path().join("peers.json")).unwrap());
        let server = Arc::new(Server::new(identity, peers));
        let listener =
            tokio::net::UnixListener::bind(dir.path().join(adroit_link::local::SOCKET_FILE))
                .unwrap();
        let (sent, controls) = mpsc::unbounded_channel();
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
            dir,
            controls: Controls(controls),
            task,
        }
    }

    /// The folder holding its `server.json` and its socket.
    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    /// The next control stream a client opened.
    pub async fn control(&mut self) -> DuplexStream {
        self.controls.next().await
    }
}

#[cfg(unix)]
impl Drop for FakeServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn carry(stream: Stream, controls: &mpsc::UnboundedSender<DuplexStream>, terminal: Option<&Path>) {
    match (stream.name().parse(), terminal) {
        (Ok(StreamName::Control), _) => {
            let _ = controls.send(adroit_link::pipe(stream));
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
        _ => stream.reset("unknown stream"),
    }
}
