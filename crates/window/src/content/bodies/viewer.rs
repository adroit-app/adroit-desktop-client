//! A window showing a file in its viewer.

use std::path::PathBuf;

use dioxus::prelude::*;

use crate::content::WindowId;
use crate::themes::Document;
use crate::viewers;

/// A window's viewer, handed the actions sent to this window alone.
#[component]
pub(crate) fn ViewerWindow(
    window: WindowId,
    path: PathBuf,
    root: PathBuf,
    theme: ReadSignal<Document>,
    left_at: Signal<viewers::LeftAt>,
    commands: ReadSignal<Option<(WindowId, viewers::Command)>>,
    on_close: EventHandler<()>,
    on_link: EventHandler<PathBuf>,
) -> Element {
    let command = use_memo(move || commands().filter(|(w, _)| *w == window).map(|(_, c)| c));
    rsx! {
        div { class: "win-viewer",
            viewers::Viewer {
                path,
                root,
                theme,
                command,
                on_close,
                on_link,
                left: Some((window, left_at)),
            }
        }
    }
}
