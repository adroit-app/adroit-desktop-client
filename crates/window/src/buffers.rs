//! The editor's `adroit://` buffers, read, written and searched over the
//! file stream of the link to each buffer's environment.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

use adroit_connect::files::{Files, Written};
use adroit_model::EnvironmentId;
use adroit_nvim::{FileService, Hit, Uri, Wrote};
use adroit_protocol::FileVersion;
use tokio::sync::watch;

/// What a buffer calls the environment of a window opened without a binding,
/// whose id is empty: environments are otherwise named by their ids, which
/// never read so.
const UNBOUND: &str = "unbound";

/// The name a buffer of `environment`'s files carries.
pub(crate) fn uri_name(environment: &EnvironmentId) -> String {
    if environment.is_unbound() {
        UNBOUND.into()
    } else {
        environment.to_string()
    }
}

/// The environment a buffer's name names.
pub(crate) fn environment_named(name: &str) -> EnvironmentId {
    if name == UNBOUND {
        EnvironmentId::unbound()
    } else {
        EnvironmentId::new(name)
    }
}

/// The buffer of the file at `path` of `environment`.
pub(crate) fn uri_of(environment: &EnvironmentId, path: &Path) -> Uri {
    Uri {
        environment: uri_name(environment),
        path: path.to_string_lossy().into_owned(),
    }
}

/// The file stream of each environment's link, as each link renews it.
pub(crate) type Streams = BTreeMap<EnvironmentId, watch::Receiver<Option<Files>>>;

/// The file streams the editors' buffers are read through, shared with the
/// editors' Neovims, which ask from tasks of their own, and the version of
/// each file a buffer last read or wrote.
#[derive(Clone, Default)]
pub(crate) struct Shelf {
    streams: Arc<Mutex<Streams>>,
    held: Arc<Mutex<HashMap<String, FileVersion>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Shelf {
    /// Read through `streams` from now on.
    pub(crate) fn replace(&self, streams: Streams) {
        *lock(&self.streams) = streams;
    }

    /// Whether the file of `uri` at `version` is what its buffer last read
    /// or wrote: a change the server tells of the buffer's own write has
    /// nothing new to read.
    pub(crate) fn holds(&self, uri: &Uri, version: Option<&FileVersion>) -> bool {
        version.is_some() && lock(&self.held).get(&uri.to_string()) == version
    }

    fn hold(&self, uri: &Uri, version: &FileVersion) {
        lock(&self.held).insert(uri.to_string(), version.clone());
    }

    fn files(&self, environment: &str) -> Result<Files, String> {
        let environment = environment_named(environment);
        let streams = lock(&self.streams);
        let stream = streams
            .get(&environment)
            .ok_or_else(|| format!("the window shows no environment {environment}"))?;
        stream
            .borrow()
            .clone()
            .ok_or_else(|| "the environment's server is not connected".to_string())
    }
}

#[async_trait::async_trait]
impl FileService for Shelf {
    async fn read(&self, uri: &Uri) -> Result<Option<(String, FileVersion)>, String> {
        let files = self.files(&uri.environment)?;
        if files.stat(&uri.path).await?.is_none() {
            return Ok(None);
        }
        let (contents, version) = files.read(&uri.path).await?;
        self.hold(uri, &version);
        Ok(Some((contents, version)))
    }

    async fn write(
        &self,
        uri: &Uri,
        contents: String,
        expected: Option<FileVersion>,
    ) -> Result<Wrote, String> {
        let files = self.files(&uri.environment)?;
        match files.write(&uri.path, contents, expected).await? {
            Written::Done(version) => {
                self.hold(uri, &version);
                Ok(Wrote::Written(version))
            }
            Written::Conflict(None) => Ok(Wrote::Conflict(None)),
            // The diff shows what the server holds, so it is read: the
            // conflict tells only its version.
            Written::Conflict(Some(_)) => Ok(Wrote::Conflict(Some(files.read(&uri.path).await?))),
        }
    }

    async fn search(
        &self,
        environment: &str,
        root: &str,
        pattern: &str,
    ) -> Result<Vec<Hit>, String> {
        let files = self.files(environment)?;
        let (matches, _) = files.search(root, pattern).await?;
        Ok(matches
            .into_iter()
            .map(|found| Hit {
                uri: Uri {
                    environment: environment.to_string(),
                    path: found.path,
                },
                line: found.line,
                text: found.text,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use adroit_protocol::{FileReply, FileRequest, FileStat, SearchMatch};

    use super::*;

    fn b64(text: &str) -> String {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(text)
    }

    fn unb64(contents: &str) -> String {
        use base64::Engine;
        String::from_utf8(
            base64::engine::general_purpose::STANDARD
                .decode(contents)
                .unwrap(),
        )
        .unwrap()
    }

    /// Answers each request on the file stream as `answer` says.
    fn serve(
        mut stream: adroit_link::Stream,
        answer: impl Fn(FileRequest) -> FileReply + Send + 'static,
    ) {
        tokio::spawn(async move {
            while let Ok(Some(bytes)) = stream.recv().await {
                let reply = answer(serde_json::from_slice(&bytes).unwrap());
                stream
                    .send(serde_json::to_vec(&reply).unwrap())
                    .await
                    .unwrap();
            }
        });
    }

    /// A shelf holding the file stream of the environment `there`, answered
    /// as `answer` says.
    async fn shelf(
        answer: impl Fn(FileRequest) -> FileReply + Send + 'static,
    ) -> (Shelf, adroit_link::Connection) {
        let (link, mut served) = adroit_connect::testing::linked(None).await;
        let files = Files::open(&link.opener()).unwrap();
        serve(served.stream().await, answer);
        let shelf = Shelf::default();
        let (_, stream) = watch::channel(Some(files));
        shelf.replace(BTreeMap::from([(EnvironmentId::new("there"), stream)]));
        (shelf, link)
    }

    fn uri(path: &str) -> Uri {
        Uri {
            environment: "there".into(),
            path: path.into(),
        }
    }

    fn stat() -> FileStat {
        FileStat {
            kind: adroit_protocol::FileKind::File,
            size: 3,
            modified: 1,
        }
    }

    #[test]
    fn the_unbound_environment_is_named_by_a_word_no_id_reads_as() {
        let unbound = EnvironmentId::unbound();
        assert_eq!(uri_name(&unbound), "unbound");
        assert_eq!(environment_named("unbound"), unbound);
        let there = EnvironmentId::new("0c2ccb69a1994ab1aec7d27c0dfe8bd1");
        assert_eq!(environment_named(&uri_name(&there)), there);
        assert_eq!(
            uri_of(&unbound, Path::new("/w/a.rs")).to_string(),
            "adroit://unbound/w/a.rs"
        );
    }

    #[tokio::test]
    async fn a_file_not_there_reads_as_none_and_one_there_as_its_contents() {
        let version = FileVersion::of("one", 1);
        let (shelf, _link) = shelf({
            let version = version.clone();
            move |request| match request {
                FileRequest::Stat { id, path } if path == "/w/a" => FileReply::Stat {
                    id,
                    stat: Some(stat()),
                },
                FileRequest::Stat { id, .. } => FileReply::Stat { id, stat: None },
                FileRequest::Read { id, .. } => FileReply::Read {
                    id,
                    contents: b64("one"),
                    version: version.clone(),
                },
                request => panic!("unasked {request:?}"),
            }
        })
        .await;
        assert_eq!(shelf.read(&uri("/w/new")).await, Ok(None));
        assert!(!shelf.holds(&uri("/w/a"), Some(&version)));
        assert_eq!(
            shelf.read(&uri("/w/a")).await,
            Ok(Some(("one".into(), version.clone())))
        );
        assert!(shelf.holds(&uri("/w/a"), Some(&version)), "read");
        assert!(!shelf.holds(&uri("/w/a"), Some(&FileVersion::of("other", 3))));
        assert!(!shelf.holds(&uri("/w/a"), None), "gone");
    }

    #[tokio::test]
    async fn a_conflict_carries_what_the_server_holds_now() {
        let theirs = FileVersion::of("theirs", 2);
        let (shelf, _link) = shelf({
            let theirs = theirs.clone();
            move |request| match request {
                FileRequest::Write { id, path, .. } if path == "/w/gone" => {
                    FileReply::Conflict { id, current: None }
                }
                FileRequest::Write { id, .. } => FileReply::Conflict {
                    id,
                    current: Some(theirs.clone()),
                },
                FileRequest::Read { id, .. } => FileReply::Read {
                    id,
                    contents: b64("theirs"),
                    version: theirs.clone(),
                },
                request => panic!("unasked {request:?}"),
            }
        })
        .await;
        let ours = Some(FileVersion::of("one", 1));
        assert_eq!(
            shelf.write(&uri("/w/a"), "ours".into(), ours.clone()).await,
            Ok(Wrote::Conflict(Some(("theirs".into(), theirs))))
        );
        assert_eq!(
            shelf.write(&uri("/w/gone"), "ours".into(), ours).await,
            Ok(Wrote::Conflict(None))
        );
    }

    #[tokio::test]
    async fn a_write_and_a_search_go_to_the_buffer_s_environment() {
        let (shelf, _link) = shelf(|request| match request {
            FileRequest::Write { id, contents, .. } => FileReply::Written {
                id,
                version: FileVersion::of(unb64(&contents), 2),
            },
            FileRequest::Search { id, root, .. } => FileReply::Matches {
                id,
                matches: vec![SearchMatch {
                    path: format!("{root}/b.rs"),
                    line: 3,
                    text: "fn b()".into(),
                }],
                truncated: false,
            },
            request => panic!("unasked {request:?}"),
        })
        .await;
        assert_eq!(
            shelf.write(&uri("/w/a"), "two".into(), None).await,
            Ok(Wrote::Written(FileVersion::of("two", 2)))
        );
        assert!(
            shelf.holds(&uri("/w/a"), Some(&FileVersion::of("two", 2))),
            "written"
        );
        assert_eq!(
            shelf.search("there", "/w", "fn").await,
            Ok(vec![Hit {
                uri: uri("/w/b.rs"),
                line: 3,
                text: "fn b()".into(),
            }])
        );
        assert!(shelf.search("elsewhere", "/w", "fn").await.is_err());
    }
}
