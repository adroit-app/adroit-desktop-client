//! The streams of the sessions the servers drive through their agents'
//! protocols: the list of them each link tells of, and one stream for each
//! session the window sends to or follows, whose replies come back as
//! messages.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adroit_client_core::msg::Msg;
use adroit_connect::files::Files;
use adroit_connect::streams::{Sending, session};
use adroit_model::EnvironmentId;
use adroit_protocol::{PromptImage, SessionRequest};
use dioxus::prelude::*;

use crate::bridge::AppCtx;
use crate::link::Link;

/// The stream of each session the window sends to, by its environment and
/// id, numbered so that one ending does not take a later one with it.
#[derive(Default)]
pub(crate) struct Streams {
    open: HashMap<(EnvironmentId, String), (u64, Sending<SessionRequest>)>,
    opened: u64,
}

/// Dispatch what `link`'s server says of the sessions it drives, for as long
/// as the window keeps `link`.
pub(crate) fn listen(app: AppCtx, environment: EnvironmentId, link: &Rc<Link>) {
    let Some(mut sessions) = link.take_sessions() else {
        return;
    };
    let link = Rc::downgrade(link);
    spawn(async move {
        while let Some(reply) = sessions.recv().await {
            if link.upgrade().is_none() {
                break;
            }
            app.dispatch(Msg::Sessions {
                environment: environment.clone(),
                reply,
            });
        }
    });
}

/// The sending end of the stream of the session `id`, opened, with its
/// replies dispatched, when it is not open yet; none while the link is not
/// connected.
fn stream_of(
    app: AppCtx,
    environment: &EnvironmentId,
    id: &str,
) -> Option<Sending<SessionRequest>> {
    let key = (environment.clone(), id.to_string());
    if let Some((_, sending)) = app.driven_streams().peek().open.get(&key) {
        return Some(sending.clone());
    }
    let opener = app.link_in(environment).opener()?;
    let mut stream = match session(&opener, id) {
        Ok(stream) => stream,
        Err(error) => {
            tracing::warn!(%environment, id, %error, "the session's stream did not open");
            return None;
        }
    };
    let sending = stream.sending();
    let number = {
        let mut streams = app.driven_streams();
        let mut streams = streams.write();
        streams.opened += 1;
        let number = streams.opened;
        streams.open.insert(key.clone(), (number, sending.clone()));
        number
    };
    spawn(async move {
        loop {
            match stream.next().await {
                Ok(Some(reply)) => app.dispatch(Msg::Driven {
                    environment: key.0.clone(),
                    session: key.1.clone(),
                    reply,
                }),
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(environment = %key.0, id = key.1, %error, "the session's stream broke");
                    break;
                }
            }
        }
        let mut streams = app.driven_streams();
        let mut streams = streams.write();
        if streams.open.get(&key).is_some_and(|(n, _)| *n == number) {
            streams.open.remove(&key);
        }
    });
    Some(sending)
}

/// Send `request` to the session `id` of `environment`; one that cannot go
/// is said in the status line.
pub(crate) fn drive(app: AppCtx, environment: EnvironmentId, id: String, request: SessionRequest) {
    let Some(sending) = stream_of(app, &environment, &id) else {
        app.notice("The session's server is not connected; nothing was sent".into());
        return;
    };
    spawn(async move {
        if let Err(error) = sending.send(&request).await {
            app.driven_streams()
                .write()
                .open
                .remove(&(environment.clone(), id.clone()));
            app.notice(format!("The session was not reached: {error}"));
        }
    });
}

/// Send `request`, a prompt, to the session `id` of `environment` as [`drive`]
/// does, once the image files `images` are read into it from its server, in
/// this order. A file that cannot be read sends nothing: the prompt is told
/// it did not go, and takes back what it held.
pub(crate) fn drive_prompt(
    app: AppCtx,
    environment: EnvironmentId,
    id: String,
    request: SessionRequest,
    images: Vec<PathBuf>,
) {
    let files = app
        .file_streams()
        .remove(&environment)
        .and_then(|files| files.borrow().clone());
    spawn(async move {
        match read_images(files, &images).await {
            Ok(read) => drive(app, environment, id, attached(request, read)),
            Err(error) => {
                app.notice(format!("The prompt was not sent: {error}"));
                app.dispatch(Msg::PromptWent(false));
            }
        }
    });
}

/// The files at `paths`, each its path and its bytes in base64, as `files`
/// reads them on the server that kept them.
async fn read_images(
    files: Option<Files>,
    paths: &[PathBuf],
) -> Result<Vec<(PathBuf, String)>, String> {
    let files = files.ok_or("the session's server is not connected")?;
    let mut read = Vec::with_capacity(paths.len());
    for path in paths {
        let data = files
            .read_base64(&path.to_string_lossy())
            .await
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        read.push((path.clone(), data));
    }
    Ok(read)
}

/// `request` with `images`, each a file's path and its bytes in base64,
/// attached in this order after any it holds; a request that is not a
/// prompt is left as it is.
fn attached(mut request: SessionRequest, images: Vec<(PathBuf, String)>) -> SessionRequest {
    if let SessionRequest::Prompt { images: held, .. } = &mut request {
        held.extend(images.into_iter().map(|(path, data)| PromptImage {
            mime: mime_of(&path).into(),
            data,
        }));
    }
    request
}

/// The type of the image at `path`, by its extension.
fn mime_of(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        _ => "application/octet-stream",
    }
}

/// Ask for the events of the session `id` of `environment` from `from` on.
pub(crate) fn follow(app: AppCtx, environment: EnvironmentId, id: String, from: u64) {
    if let Some(sending) = stream_of(app, &environment, &id) {
        spawn(async move {
            if let Err(error) = sending.send(&SessionRequest::Subscribe { from }).await {
                tracing::warn!(%environment, id, %error, "the session's events were not asked for");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(images: Vec<PromptImage>) -> SessionRequest {
        SessionRequest::Prompt {
            id: "r1".into(),
            text: "look".into(),
            delivery: None,
            images,
        }
    }

    #[test]
    fn images_read_for_a_prompt_go_with_it_in_the_order_attached_each_typed_by_its_extension() {
        let read = vec![
            (PathBuf::from("/kept/b.PNG"), "Ymlu".to_string()),
            (PathBuf::from("/kept/a.jpeg"), "YQ==".to_string()),
            (PathBuf::from("/kept/c.jpg"), "Yw==".to_string()),
        ];
        let image = |mime: &str, data: &str| PromptImage {
            mime: mime.into(),
            data: data.into(),
        };
        assert_eq!(
            attached(prompt(Vec::new()), read),
            prompt(vec![
                image("image/png", "Ymlu"),
                image("image/jpeg", "YQ=="),
                image("image/jpeg", "Yw=="),
            ])
        );
    }

    #[test]
    fn an_image_is_typed_by_its_extension_and_anything_else_as_bytes() {
        let cases = [
            ("a.png", "image/png"),
            ("a.jpg", "image/jpeg"),
            ("a.JPEG", "image/jpeg"),
            ("a.gif", "image/gif"),
            ("a.webp", "image/webp"),
            ("a.tiff", "application/octet-stream"),
            ("a", "application/octet-stream"),
        ];
        for (path, mime) in cases {
            assert_eq!(mime_of(Path::new(path)), mime, "{path}");
        }
    }

    #[test]
    fn a_request_that_is_not_a_prompt_takes_no_images() {
        let interrupt = SessionRequest::Interrupt { id: "r1".into() };
        let read = vec![(PathBuf::from("/kept/a.png"), "YQ==".to_string())];
        assert_eq!(attached(interrupt.clone(), read), interrupt);
    }
}
