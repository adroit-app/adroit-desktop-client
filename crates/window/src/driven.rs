//! The streams of the sessions the servers drive through their agents'
//! protocols: the list of them each link tells of, and one stream for each
//! session the window sends to or follows, whose replies come back as
//! messages.

use std::collections::HashMap;
use std::rc::Rc;

use adroit_client_core::msg::Msg;
use adroit_connect::streams::{Sending, session};
use adroit_model::EnvironmentId;
use adroit_protocol::SessionRequest;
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
