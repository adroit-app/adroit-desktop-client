//! The streams of a link that carry one JSON object a message: a session's,
//! the list of sessions, and the server's files.

use std::marker::PhantomData;
use std::sync::Arc;

pub use adroit_link::Opener;
use adroit_link::{Stream, StreamReceiver, StreamSender};
use adroit_protocol::{
    FileReply, FileRequest, SessionReply, SessionRequest, SessionsReply, StreamName,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

/// A stream on which `O` is sent and `I` received, one JSON object each.
pub struct Messages<O, I> {
    sender: Sending<O>,
    receiver: StreamReceiver,
    _in: PhantomData<fn() -> I>,
}

/// The sending half of [`Messages`], which any number of tasks share.
pub struct Sending<O> {
    sender: Arc<StreamSender>,
    _out: PhantomData<fn(O)>,
}

impl<O> Clone for Sending<O> {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            _out: PhantomData,
        }
    }
}

impl<O: Serialize> Sending<O> {
    pub async fn send(&self, message: &O) -> Result<(), String> {
        let bytes = serde_json::to_vec(message).map_err(|e| e.to_string())?;
        self.sender.send(bytes).await.map_err(|e| e.to_string())
    }
}

impl<O: Serialize, I: DeserializeOwned> Messages<O, I> {
    pub fn new(stream: Stream) -> Self {
        let (sender, receiver) = stream.split();
        Self {
            sender: Sending {
                sender: Arc::new(sender),
                _out: PhantomData,
            },
            receiver,
            _in: PhantomData,
        }
    }

    pub fn sending(&self) -> Sending<O> {
        self.sender.clone()
    }

    pub async fn send(&self, message: &O) -> Result<(), String> {
        self.sender.send(message).await
    }

    /// The next message, none once the stream ended.
    pub async fn next(&mut self) -> Result<Option<I>, String> {
        match self.receiver.recv().await.map_err(|e| e.to_string())? {
            Some(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(|e| format!("the server sent what does not read: {e}")),
            None => Ok(None),
        }
    }
}

pub type SessionStream = Messages<SessionRequest, SessionReply>;
pub type FileStream = Messages<FileRequest, FileReply>;
/// The sessions the server drives: the client sends nothing on it.
pub type SessionsStream = Messages<(), SessionsReply>;

/// Opens the stream of the session `id`.
pub fn session(opener: &Opener, id: &str) -> Result<SessionStream, String> {
    let name = StreamName::Session(id.to_string()).to_string();
    opener
        .open(name)
        .map(Messages::new)
        .map_err(|e| e.to_string())
}

/// Opens the stream that lists the sessions the server drives, then tells
/// of each that starts or changes.
pub fn sessions(opener: &Opener) -> Result<SessionsStream, String> {
    opener
        .open(StreamName::Sessions.to_string())
        .map(Messages::new)
        .map_err(|e| e.to_string())
}

/// Opens the stream of the server's files.
pub fn files(opener: &Opener) -> Result<FileStream, String> {
    opener
        .open(StreamName::File.to_string())
        .map(Messages::new)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use adroit_protocol::{EventKind, SessionEvent};

    #[tokio::test]
    async fn a_session_s_requests_and_replies_go_as_one_object_a_message() {
        let (link, mut served) = crate::testing::linked(None).await;
        let mut session = session(&link.opener(), "s1").unwrap();
        session
            .send(&SessionRequest::Subscribe { from: 3 })
            .await
            .unwrap();
        let mut far = served.stream().await;
        assert_eq!(far.name(), "session/s1");
        let asked: SessionRequest =
            serde_json::from_slice(&far.recv().await.unwrap().unwrap()).unwrap();
        assert_eq!(asked, SessionRequest::Subscribe { from: 3 });
        let event = SessionReply::Event(SessionEvent {
            seq: 3,
            at: 1,
            kind: EventKind::TurnStarted { turn: "t".into() },
        });
        far.send(serde_json::to_vec(&event).unwrap()).await.unwrap();
        assert_eq!(session.next().await.unwrap(), Some(event));
        far.send(b"not json").await.unwrap();
        assert!(session.next().await.is_err());
    }

    #[tokio::test]
    async fn the_sessions_stream_lists_then_tells_of_changes() {
        let (link, mut served) = crate::testing::linked(None).await;
        let mut sessions = sessions(&link.opener()).unwrap();
        let far = served.stream().await;
        assert_eq!(far.name(), "sessions");
        let summary = adroit_protocol::SessionSummary {
            id: "s1".into(),
            agent: "codex".into(),
            dir: "/w".into(),
            name: None,
            conversation: None,
            running: true,
            working: false,
            waiting: false,
            last: 0,
            ..Default::default()
        };
        let listed = SessionsReply::Listed {
            sessions: vec![summary.clone()],
        };
        far.send(serde_json::to_vec(&listed).unwrap())
            .await
            .unwrap();
        assert_eq!(sessions.next().await.unwrap(), Some(listed));
        let changed = SessionsReply::Changed { session: summary };
        far.send(serde_json::to_vec(&changed).unwrap())
            .await
            .unwrap();
        assert_eq!(sessions.next().await.unwrap(), Some(changed));
    }

    #[tokio::test]
    async fn the_file_stream_is_opened_under_its_name() {
        let (link, mut served) = crate::testing::linked(None).await;
        let files = files(&link.opener()).unwrap();
        files
            .sending()
            .send(&FileRequest::Stat {
                id: "1".into(),
                path: "/w/a".into(),
            })
            .await
            .unwrap();
        assert_eq!(served.stream().await.name(), "file");
    }
}
