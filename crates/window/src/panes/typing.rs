//! What the prompt hands on: what is written, taken to send to the tab it
//! was written for, and the console shown live again.

use adroit_client_core::console::reader;
use adroit_client_core::content::Tab;
use adroit_client_core::msg::Msg;
use adroit_client_core::prompt::send::Taken;
use dioxus::prelude::*;
use tokio::sync::oneshot;

use crate::prompts::Op;
use crate::shell::Ui;

/// Where a prompt sent through a remote connection goes.
#[derive(Debug, PartialEq, Eq)]
enum RemoteSend {
    /// To the session or draft shown.
    Here,
    /// Nothing is open: to a scratch draft made for it, as on this computer.
    Scratch,
    /// Nowhere; it stays in the prompt.
    Kept,
}

fn remote_send(shown: Option<&Tab>) -> RemoteSend {
    match shown {
        Some(Tab::Driven(_, _) | Tab::Draft { .. }) => RemoteSend::Here,
        None => RemoteSend::Scratch,
        Some(_) => RemoteSend::Kept,
    }
}

impl Ui {
    /// Take what is written from the prompt to send. Taken now, so what is
    /// typed while it is sent stays for the next prompt; it goes to the tab
    /// it was written for, though another be shown by now.
    pub(crate) fn take_prompt(&self) {
        let (app, ui) = (self.app, self.clone());
        spawn(async move {
            if let Some(status) = app.remote_status_of(&app.active_environment()) {
                let refused = if !status.writable || !*app.drafts_ready.peek() {
                    Some("Wait until the work machine is connected to send the prompt")
                } else {
                    match remote_send(app.active().as_ref()) {
                        RemoteSend::Here | RemoteSend::Scratch => None,
                        RemoteSend::Kept => {
                            Some("Open a session or draft before sending a remote prompt")
                        }
                    }
                };
                if let Some(why) = refused {
                    app.status(Some(why.into()));
                    app.dispatch(Msg::PromptRetained);
                    return;
                }
            }
            let (give, given) = oneshot::channel();
            let taken = match ui.consoles.prompts.send(Op::Take(give)) {
                Ok(()) => given.await.ok(),
                Err(_) => None,
            };
            let Some((shown, text, images)) =
                taken.filter(|(_, text, images)| !text.trim().is_empty() || !images.is_empty())
            else {
                app.dispatch(Msg::PromptEmpty);
                return;
            };
            let nv = ui.consoles.nvim.peek().clone();
            if let Some(nv) = nv {
                let _ = nv.stop_writing().await;
            }
            // Sent with nothing open, a prompt starts a scratch session, as
            // a draft there would.
            let tab = match shown {
                None => {
                    let scratch = app.config.peek().scratch.clone();
                    app.dispatch(Msg::Draft {
                        worktree: scratch.clone(),
                        write: false,
                    });
                    app.active()
                        .unwrap_or_else(|| Tab::draft(app.environment(), scratch))
                }
                Some(shown) => shown,
            };
            let agent = app.agent_of(Some(&tab));
            let taken = Taken {
                tab: Some(tab),
                text,
                images,
                agent,
            };
            app.dispatch(Msg::PromptTaken(Box::new(taken)));
        });
    }

    /// Show the console live again: a session left scrolled back would show
    /// its jump-to-bottom line live, moving with its layout.
    pub(crate) fn console_live(&self) {
        if let Some(p) = self.active_pane().filter(|p| p.takes_mouse()) {
            p.key(&reader::newest());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adroit_model::EnvironmentId;

    #[test]
    fn a_remote_prompt_goes_to_the_session_or_draft_it_was_written_for() {
        assert_eq!(
            remote_send(Some(&Tab::Driven(EnvironmentId::unbound(), "s".into()))),
            RemoteSend::Here
        );
        assert_eq!(
            remote_send(Some(&Tab::draft(
                EnvironmentId::unbound(),
                std::path::PathBuf::from("/w")
            ))),
            RemoteSend::Here
        );
    }

    #[test]
    fn a_remote_prompt_sent_with_nothing_open_starts_a_scratch_session() {
        assert_eq!(remote_send(None), RemoteSend::Scratch);
    }

    #[test]
    fn a_remote_prompt_is_kept_while_neither_a_session_nor_a_draft_is_shown() {
        assert_eq!(
            remote_send(Some(&Tab::Terminal(EnvironmentId::unbound(), 1))),
            RemoteSend::Kept
        );
    }
}
