//! This computer served to others: Adroit Server's own, which the window
//! points to, as the server alone lets other computers pair.

use dioxus::prelude::*;

use crate::components::{SettingGroup, SettingRow};

/// The start of a fingerprint, as the CLI shows it.
pub(crate) fn short(fingerprint: &str) -> &str {
    fingerprint.get(..16).unwrap_or(fingerprint)
}

#[component]
pub(crate) fn ServingPane() -> Element {
    rsx! {
        SettingGroup { title: "Accept connections",
            SettingRow { label: "Serve this computer",
                hint: "Adroit Server serves this computer to others. Run `adroit-server remote gateway` to serve it.",
                span { class: "settings-hint", "On the server" }
            }
            SettingRow { label: "Pair another computer",
                hint: "Run `adroit-server remote pair` here and type the code the other computer shows.",
                span { class: "settings-hint", "On the server" }
            }
            SettingRow { label: "Paired computers",
                hint: "`adroit-server remote devices` lists them, and `adroit-server remote revoke` forgets one.",
                span { class: "settings-hint", "On the server" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fingerprint_is_shown_by_its_start() {
        assert_eq!(short("0123456789abcdef0123"), "0123456789abcdef");
        assert_eq!(short("0123"), "0123");
    }
}
