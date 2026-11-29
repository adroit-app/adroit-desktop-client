//! The adroit window.

pub use adroit_client_core::actions;
mod adding;
mod alerts;
mod bridge;
mod buffers;
mod build;
mod bundled_font;
mod client_keys;
mod client_settings;
mod clipboard;
use adroit_client_core::completion;
mod complete;
mod components;
mod connection;
mod console;
#[cfg(windows)]
mod console_window;
#[cfg(windows)]
pub use console_window::*;
mod console_read;
mod content;
mod conversation;
pub use adroit_client_core::file_icons;
use adroit_client_core::fonts;
pub use adroit_model::files;
mod details;
mod driven;
pub mod editor;
mod editors;
mod environments;
mod feed;
mod hosts;
mod icons;
mod input;
mod installed_fonts;
pub use adroit_client_core::keymap;
mod keys;
use adroit_client_core::keymap::by_action as keys_by_action;
use adroit_client_core::keymap::edit as keys_edit;
use adroit_client_core::keymap::help as keys_help;
mod keys_help_view;
mod keys_pane;
mod layout;
mod link;
mod logins;
pub mod menu_bar;
mod picker;
pub use adroit_client_core::tree::nav;
use adroit_model::paths;
mod panes;
mod pictures;
pub mod prompts;
pub mod rename;
use adroit_client_core::settings;
mod serving_pane;
mod settings_window;
mod shell;
mod style;
mod themes;
mod tree;
mod view;
pub mod viewers;
pub use adroit_client_core::zoom;
mod window_socket;

pub use build::Build;
pub use shell::launch;
pub use window_socket::open_window;

#[cfg(test)]
#[path = "../../connect/tests/support/daemon.rs"]
mod native_test_daemon;
