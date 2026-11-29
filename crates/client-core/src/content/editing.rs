//! A window switched between a file's viewer and the editor on the file,
//! whose Neovim keeps the file while the window shows the viewer, so what
//! was written in it and not saved is still there when it comes back.

use std::path::{Path, PathBuf};

use adroit_model::EnvironmentId;

use super::{Area, Tab, settled, shows_prompt};
use crate::effect::Effect;
use crate::state::ViewState;
use crate::viewers::{FileKind, is_text};

/// Whether a viewer of the window shows the file at `path`, of an
/// environment `local` to this computer or not: the viewers read this
/// computer's files.
fn viewed(path: &Path, local: bool) -> bool {
    local && FileKind::of(path).has_viewer()
}

/// Switch the focused window between the viewer of the file it shows and
/// the editor on it.
pub(crate) fn switch_editing(state: &mut ViewState) -> Vec<Effect> {
    let view = &mut state.content;
    let Some(window) = view.windows.focused_window() else {
        return Vec::new();
    };
    match view.windows.shows(window).cloned() {
        Some(Tab::Viewer(environment, path)) if is_text(&path) => {
            view.windows
                .replace_window(window, Tab::Editor(environment, path));
            view.focus = Area::Console;
        }
        Some(Tab::Editor(environment, path))
            if viewed(&path, state.hosts.is_local(&environment)) =>
        {
            view.windows
                .replace_window(window, Tab::Viewer(environment, path));
        }
        _ => {}
    }
    Vec::new()
}

/// The editor on the file at `path` of `environment` quit: the windows that
/// showed it show the file's viewer, and close where it has none.
pub(crate) fn editor_quit(
    state: &mut ViewState,
    environment: EnvironmentId,
    path: PathBuf,
) -> Vec<Effect> {
    let local = state.hosts.is_local(&environment);
    let view = &mut state.content;
    let editor = Tab::Editor(environment.clone(), path.clone());
    if viewed(&path, local) {
        view.windows
            .replace(&editor, Tab::Viewer(environment, path));
    } else {
        view.windows.close_showing(|tab| *tab == editor);
    }
    view.focus = settled(view.focus, shows_prompt(view.active()));
    Vec::new()
}
