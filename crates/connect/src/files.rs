//! The server's files, asked over the link's file stream: each request goes
//! under an id its answer comes back with, and a file watched is told when
//! it changes. A file's contents cross the stream as base64 and are text
//! here.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use adroit_link::Opener;
use adroit_protocol::{FileReply, FileRequest, FileStat, FileVersion, SearchMatch};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use tokio::sync::{broadcast, oneshot};

use crate::streams::Sending;

/// How long a request waits for its answer.
const ANSWER: Duration = Duration::from_secs(30);

type Waiting = Arc<Mutex<HashMap<String, oneshot::Sender<FileReply>>>>;

/// A file watched changed: its path, and its version now, none once it is
/// gone.
pub type Changed = (String, Option<FileVersion>);

/// How a write came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Written {
    /// Written; the file is at this version now.
    Done(FileVersion),
    /// Not written: the file is no longer at the version it was read at.
    Conflict(Option<FileVersion>),
}

/// The server's files, on one stream of a link.
#[derive(Clone)]
pub struct Files {
    sending: Sending<FileRequest>,
    waiting: Waiting,
    next: Arc<AtomicU64>,
    changes: broadcast::Sender<Changed>,
}

impl Files {
    /// Opens the file stream on the link `opener` opens on.
    pub fn open(opener: &Opener) -> Result<Self, String> {
        let mut stream = crate::streams::files(opener)?;
        let waiting = Waiting::default();
        let (changes, _) = broadcast::channel(256);
        let files = Self {
            sending: stream.sending(),
            waiting: waiting.clone(),
            next: Arc::default(),
            changes: changes.clone(),
        };
        tokio::spawn(async move {
            while let Ok(Some(reply)) = stream.next().await {
                match reply {
                    FileReply::Changed { path, version } => {
                        let _ = changes.send((path, version));
                    }
                    reply => {
                        let answered = id_of(&reply)
                            .and_then(|id| lock(&waiting).remove(id))
                            .map(|waiting| waiting.send(reply));
                        if answered.is_none() {
                            tracing::debug!("an answer no request waits for");
                        }
                    }
                }
            }
            lock(&waiting).clear();
        });
        Ok(files)
    }

    /// Each change of a file watched, from now on.
    pub fn changes(&self) -> broadcast::Receiver<Changed> {
        self.changes.subscribe()
    }

    async fn ask(&self, request: impl FnOnce(String) -> FileRequest) -> Result<FileReply, String> {
        let id = self.next.fetch_add(1, Ordering::Relaxed).to_string();
        let (answer, answered) = oneshot::channel();
        lock(&self.waiting).insert(id.clone(), answer);
        if let Err(error) = self.sending.send(&request(id.clone())).await {
            lock(&self.waiting).remove(&id);
            return Err(error);
        }
        let reply = tokio::time::timeout(ANSWER, answered)
            .await
            .map_err(|_| {
                lock(&self.waiting).remove(&id);
                "the server did not answer in time".to_string()
            })?
            .map_err(|_| "the link to the server went away".to_string())?;
        match reply {
            FileReply::Failed { error, .. } => Err(error),
            reply => Ok(reply),
        }
    }

    pub async fn stat(&self, path: &str) -> Result<Option<FileStat>, String> {
        let path = path.to_string();
        match self.ask(|id| FileRequest::Stat { id, path }).await? {
            FileReply::Stat { stat, .. } => Ok(stat),
            reply => Err(unexpected(&reply)),
        }
    }

    pub async fn read(&self, path: &str) -> Result<(String, FileVersion), String> {
        let (contents, version) = self.contents(path).await?;
        let bytes = BASE64
            .decode(contents)
            .map_err(|error| format!("the server sent contents that are not base64: {error}"))?;
        let text =
            String::from_utf8(bytes).map_err(|_| "the file is not UTF-8 text".to_string())?;
        Ok((text, version))
    }

    /// The bytes of the file at `path`, of any kind, in base64 as the server
    /// sends them.
    pub async fn read_base64(&self, path: &str) -> Result<String, String> {
        self.contents(path).await.map(|(contents, _)| contents)
    }

    async fn contents(&self, path: &str) -> Result<(String, FileVersion), String> {
        let path = path.to_string();
        match self.ask(|id| FileRequest::Read { id, path }).await? {
            FileReply::Read {
                contents, version, ..
            } => Ok((contents, version)),
            reply => Err(unexpected(&reply)),
        }
    }

    /// Writes `contents` to `path`, only where the file is still at
    /// `expected`, or absent where `expected` is none.
    pub async fn write(
        &self,
        path: &str,
        contents: String,
        expected: Option<FileVersion>,
    ) -> Result<Written, String> {
        let path = path.to_string();
        let contents = BASE64.encode(contents);
        let reply = self
            .ask(|id| FileRequest::Write {
                id,
                path,
                contents,
                expected,
            })
            .await?;
        match reply {
            FileReply::Written { version, .. } => Ok(Written::Done(version)),
            FileReply::Conflict { current, .. } => Ok(Written::Conflict(current)),
            reply => Err(unexpected(&reply)),
        }
    }

    pub async fn watch(&self, paths: Vec<String>) -> Result<(), String> {
        self.done(|id| FileRequest::Watch { id, paths }).await
    }

    pub async fn unwatch(&self, paths: Vec<String>) -> Result<(), String> {
        self.done(|id| FileRequest::Unwatch { id, paths }).await
    }

    async fn done(&self, request: impl FnOnce(String) -> FileRequest) -> Result<(), String> {
        match self.ask(request).await? {
            FileReply::Done { .. } => Ok(()),
            reply => Err(unexpected(&reply)),
        }
    }

    /// The lines under `root` that `pattern` is found in, and whether more
    /// were found than were told.
    pub async fn search(
        &self,
        root: &str,
        pattern: &str,
    ) -> Result<(Vec<SearchMatch>, bool), String> {
        let (root, pattern) = (root.to_string(), pattern.to_string());
        let reply = self
            .ask(|id| FileRequest::Search {
                id,
                root,
                pattern,
                glob: None,
                limit: 1000,
            })
            .await?;
        match reply {
            FileReply::Matches {
                matches, truncated, ..
            } => Ok((matches, truncated)),
            reply => Err(unexpected(&reply)),
        }
    }
}

fn id_of(reply: &FileReply) -> Option<&str> {
    match reply {
        FileReply::Done { id }
        | FileReply::Stat { id, .. }
        | FileReply::Read { id, .. }
        | FileReply::Written { id, .. }
        | FileReply::Conflict { id, .. }
        | FileReply::Matches { id, .. }
        | FileReply::Failed { id, .. } => Some(id),
        FileReply::Changed { .. } => None,
    }
}

fn unexpected(reply: &FileReply) -> String {
    format!("the server answered {reply:?}")
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers each request on the file stream as `answer` says, and tells
    /// what `told` holds once the first request came.
    fn serve(
        mut stream: adroit_link::Stream,
        answer: impl Fn(FileRequest) -> FileReply + Send + 'static,
        told: Vec<FileReply>,
    ) {
        tokio::spawn(async move {
            let mut told = Some(told);
            while let Ok(Some(bytes)) = stream.recv().await {
                let request: FileRequest = serde_json::from_slice(&bytes).unwrap();
                let reply = answer(request);
                stream
                    .send(serde_json::to_vec(&reply).unwrap())
                    .await
                    .unwrap();
                for change in told.take().into_iter().flatten() {
                    stream
                        .send(serde_json::to_vec(&change).unwrap())
                        .await
                        .unwrap();
                }
            }
        });
    }

    #[tokio::test]
    async fn a_read_and_a_write_are_answered_by_their_ids_with_the_contents_in_base64() {
        let (link, mut served) = crate::testing::linked(None).await;
        let files = Files::open(&link.opener()).unwrap();
        let read = FileVersion::of("one", 1);
        let answered = read.clone();
        serve(
            served.stream().await,
            move |request| match request {
                FileRequest::Read { id, path } if path == "/w/binary" => FileReply::Read {
                    id,
                    contents: BASE64.encode([0xff, 0xfe]),
                    version: answered.clone(),
                },
                FileRequest::Read { id, path } => FileReply::Read {
                    id,
                    contents: BASE64.encode(format!("{path}: one")),
                    version: answered.clone(),
                },
                FileRequest::Write { id, expected, .. } if expected.is_none() => {
                    FileReply::Conflict {
                        id,
                        current: Some(answered.clone()),
                    }
                }
                FileRequest::Write { id, contents, .. } => FileReply::Written {
                    id,
                    version: FileVersion::of(BASE64.decode(contents).unwrap(), 2),
                },
                request => panic!("unasked {request:?}"),
            },
            Vec::new(),
        );
        assert_eq!(
            files.read("/w/a").await.unwrap(),
            ("/w/a: one".to_string(), read.clone())
        );
        assert_eq!(
            files.read("/w/binary").await,
            Err("the file is not UTF-8 text".to_string())
        );
        assert_eq!(
            files.read_base64("/w/binary").await,
            Ok(BASE64.encode([0xff, 0xfe]))
        );
        assert_eq!(
            files
                .write("/w/a", "two".into(), Some(read.clone()))
                .await
                .unwrap(),
            Written::Done(FileVersion::of("two", 2))
        );
        assert_eq!(
            files.write("/w/a", "two".into(), None).await.unwrap(),
            Written::Conflict(Some(read))
        );
    }

    #[tokio::test]
    async fn a_failure_is_an_error_and_a_change_is_told_to_whoever_listens() {
        let (link, mut served) = crate::testing::linked(None).await;
        let files = Files::open(&link.opener()).unwrap();
        let mut changes = files.changes();
        serve(
            served.stream().await,
            |request| match request {
                FileRequest::Watch { id, .. } => FileReply::Done { id },
                FileRequest::Stat { id, .. } => FileReply::Failed {
                    id,
                    error: "no such file".into(),
                },
                request => panic!("unasked {request:?}"),
            },
            vec![FileReply::Changed {
                path: "/w/a".into(),
                version: None,
            }],
        );
        files.watch(vec!["/w/a".into()]).await.unwrap();
        assert_eq!(changes.recv().await.unwrap(), ("/w/a".to_string(), None));
        assert_eq!(files.stat("/w/b").await, Err("no such file".to_string()));
    }
}
