//! The content as the window draws it: the tabs bar, the windows of the
//! shown tab with the borders between them, and what each kind of window
//! shows, read from the content slice and what the work host listed.

mod bodies;
mod tabs_bar;
mod view;
mod window;

pub(crate) use adroit_client_core::content::*;
pub(crate) use tabs_bar::*;
pub(crate) use view::*;

fn short(path: &std::path::Path) -> String {
    adroit_client_core::picker::short(path, &crate::paths::home())
}

/// The name of the session `tab` shows when the server drives it, as the
/// server lists it.
fn driven_title(app: crate::bridge::AppCtx, tab: &Tab) -> Option<String> {
    use dioxus::prelude::*;
    match tab {
        Tab::Driven(environment, id) => app.driven.read().get(environment, id).map(|d| d.title()),
        _ => None,
    }
}
