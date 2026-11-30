//! This window's socket, which it answers: adroit opened again asks it to
//! come forward.

use dioxus::prelude::*;

use super::Ui;
use crate::window_socket::{Request, Response, serve, take_listener};

/// Answer this window's socket, which it claimed as it opened.
pub(crate) fn use_window_socket(ui: &Ui) {
    let app = ui.app;
    use_hook(move || {
        spawn(async move {
            let Some(listener) = take_listener() else {
                app.status(Some("cannot answer window requests: no socket".into()));
                return;
            };
            let mut asked = match serve(listener) {
                Ok(asked) => asked,
                Err(e) => {
                    app.status(Some(format!("cannot answer window requests: {e}")));
                    return;
                }
            };
            while let Some((request, reply)) = asked.recv().await {
                if request == Request::Show {
                    let w = dioxus::desktop::window();
                    w.window.set_visible(true);
                    w.window.set_minimized(false);
                    w.window.set_focus();
                    let _ = reply.send(Response::Shown);
                }
            }
        });
    });
}
