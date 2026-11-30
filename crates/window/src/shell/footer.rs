//! The foot of the window: the status bar with the mode the keys are in and
//! the keys that matter where the keys are, from the bindings in force.

use adroit_client_core::actions::Action;
use adroit_client_core::console::route::{self, Footing};
use adroit_client_core::content::Area;
use adroit_client_core::keymap::{Chord, Context};
use dioxus::prelude::*;

use super::Ui;
use super::status_bar::StatusBar;
use crate::components::KeyHint;

#[component]
pub(crate) fn Footer() -> Element {
    let ui = use_context::<Ui>();
    let app = ui.app;
    let area = app.content.read().focus;
    let (reading, passing, repeating) = {
        let console = app.console.read();
        (console.reading, console.direct, console.repeat.is_some())
    };
    let reader_mode = reading.then(|| {
        let _ = (ui.consoles.reader_frame)();
        (ui.consoles.reader)()
            .map(|r| r.state().mode().to_string())
            .unwrap_or_default()
    });
    let active = app.content.read().active().cloned();
    // The picker holds every key while it is open, the console's too.
    let (mode, class) = Footing {
        picking: app.picker.read().open.is_some(),
        area,
        shown: active.as_ref(),
        direct: passing,
        reading: reader_mode.as_deref(),
        prompt: app.prompt.read().mode,
        repeating,
    }
    .mode();
    let km = app.chrome.read().keymap.clone();
    let k_moves = km.keys_for_all(
        Context::Global,
        &[
            Action::WindowLeft,
            Action::WindowDown,
            Action::WindowUp,
            Action::WindowRight,
        ],
    );
    // Moving windows between tabs has no Neovim key to remember it by.
    let k_to_tab = km.keys_for(Context::Global, &Action::WindowToTab);
    let k_merge = km.keys_for(Context::Global, &Action::TabMergeLast);
    // The footer names the keys that work where the keys are now.
    let k_waiting_next = km.keys_in(route::footer_contexts(area), &Action::WaitingNext);
    let k_read = km.keys_for(Context::Global, &Action::ConsoleRead);
    let k_ctrl_q = km.keys_for(
        Context::Global,
        &Action::ConsoleSend(Chord::parse("Ctrl+q").ok()),
    );
    rsx! {
        StatusBar { mode, class,
            if let Some(k) = k_moves {
                KeyHint { keys: k, does: "move" }
            }
            if let Some(k) = k_to_tab {
                KeyHint { keys: k, does: "to new tab" }
            }
            if let Some(k) = k_merge {
                KeyHint { keys: k, does: "merge into tab before" }
            }
            if let Some(k) = k_waiting_next {
                KeyHint { keys: k, does: "next waiting" }
            }
            if area == Area::Sidebar && app.tree.read().filtering {
                KeyHint { keys: "Enter", does: "keep the filter" }
                KeyHint { keys: "Esc", does: "clear it" }
            }
            if area == Area::Console && reading {
                KeyHint { keys: "v V", does: "select" }
                KeyHint { keys: "y", does: "copy" }
                KeyHint { keys: "/", does: "search" }
                KeyHint { keys: "q", does: "live" }
            } else if area == Area::Console && passing {
                KeyHint { keys: "Esc", does: "stop passing keys" }
                KeyHint { keys: "Ctrl-c", does: "send Esc" }
            } else if area == Area::Console {
                if let Some(k) = k_read {
                    KeyHint { keys: k, does: "read" }
                }
                if let Some(k) = k_ctrl_q {
                    KeyHint { keys: k, does: "send Ctrl-q" }
                }
            }
        }
    }
}
