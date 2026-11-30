//! Attaching to the shells the window shows, and closing a shell's.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use adroit_client_core::msg::Msg;
use adroit_term::{Pane, Size};
use dioxus::prelude::*;

use crate::bridge::AppCtx;
use crate::console::{Hub, Panes};
use crate::content::Tab;
use crate::shell::Ui;
use adroit_model::EnvironmentId;

/// The daemon's id of the terminal a tab shows; `None` for anything else.
fn kept_id(tab: &Tab) -> Option<u128> {
    match tab {
        Tab::Terminal(_, id) => Some(*id),
        Tab::Draft { .. }
        | Tab::Driven(_, _)
        | Tab::Viewer(_, _)
        | Tab::Editor(_, _)
        | Tab::GitHub { .. } => None,
    }
}

/// Missing panes include an initial attachment that failed during an outage.
pub(super) fn needs_attach(tab: &Tab, panes: &Panes) -> bool {
    kept_id(tab).is_some()
        && panes
            .borrow()
            .get(tab)
            .is_none_or(|pane| pane.exited() && !pane.program_exited())
}

/// The pane a tab shows, attaching to its terminal when there is none yet:
/// `None` until the attach lands, when the tab is woken and `attached` told.
pub(crate) fn ensure_pane(
    app: AppCtx,
    hub: &Hub,
    tab: &Tab,
    size: Size,
    attached: impl FnOnce() + 'static,
) -> Option<Arc<Pane>> {
    if let Some(p) = hub.panes.borrow().get(tab)
        && !p.exited()
    {
        return Some(p.clone());
    }
    // Nothing holds it any more: what stands for it takes the tab once
    // brought back.
    if adroit_client_core::content::waits_to_come_back(&app.hosts.peek(), tab) {
        return None;
    }
    let id = kept_id(tab)?;
    if !hub.attaching.borrow_mut().insert(tab.clone()) {
        return None;
    }
    let hub = hub.clone();
    let tab = tab.clone();
    spawn(async move {
        let wake = hub.wake.clone();
        let me = tab.clone();
        let palette = hub.palette.peek().clone();
        let pane = Pane::attach(
            &hub.daemon(tab.environment()),
            id,
            size,
            &palette,
            move || {
                let _ = wake.send(me.clone());
            },
        )
        .await;
        hub.attaching.borrow_mut().remove(&tab);
        match pane {
            Ok(pane) => {
                hub.failed.borrow_mut().remove(&tab);
                hub.panes.borrow_mut().insert(tab.clone(), Arc::new(pane));
                attached();
                let _ = hub.wake.send(tab);
            }
            Err(error) => {
                let text = error.to_string();
                let before = hub.failed.borrow_mut().insert(tab.clone(), text.clone());
                // A local terminal that cannot be attached to has ended,
                // which its listing tells.
                if app.remote_status_of(tab.environment()).is_some()
                    && before.as_ref() != Some(&text)
                {
                    app.status(Some(format!("cannot attach to the console: {text}")));
                }
            }
        }
    });
    None
}

impl Ui {
    /// End the shell `id` of `environment` and close its windows, showing
    /// another thing of its worktree if no window is left.
    pub(crate) fn end_shell(&self, environment: &EnvironmentId, id: u128) {
        self.app
            .tell_host_in(environment, adroit_protocol::Request::EndTerminal { id });
        close_shell(self.app, &self.hub.panes, environment, id);
    }

    /// Keep the panes of `environment` only of these terminals and those
    /// still live: one ended has nothing to show.
    pub(crate) fn keep_panes(&self, environment: &EnvironmentId, terminals: &BTreeSet<u128>) {
        keep_listed(
            &mut self.hub.panes.borrow_mut(),
            environment,
            terminals,
            |pane| !pane.exited(),
        );
    }
}

/// Keep the panes of `environment` only of these terminals, and
/// those still live: a listing made before one started, or that reaches the
/// window late, does not name it yet.
fn keep_listed<P>(
    panes: &mut HashMap<Tab, P>,
    environment: &EnvironmentId,
    terminals: &BTreeSet<u128>,
    live: impl Fn(&P) -> bool,
) {
    panes.retain(|tab, pane| match tab {
        _ if tab.environment() != environment => true,
        Tab::Terminal(_, id) => terminals.contains(id) || live(pane),
        Tab::Draft { .. }
        | Tab::Driven(_, _)
        | Tab::Viewer(_, _)
        | Tab::Editor(_, _)
        | Tab::GitHub { .. } => true,
    });
}

/// Close a shell's windows, and show another thing of its worktree if no
/// window is left.
pub(crate) fn close_shell(app: AppCtx, panes: &Panes, environment: &EnvironmentId, id: u128) {
    panes
        .borrow_mut()
        .remove(&Tab::Terminal(environment.clone(), id));
    app.dispatch(Msg::ShellClosed {
        environment: environment.clone(),
        id,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use adroit_model::EnvironmentId;

    #[test]
    fn a_failed_first_attach_stays_retryable_without_a_cached_pane() {
        let panes = Panes::default();
        assert!(needs_attach(
            &Tab::Terminal(EnvironmentId::unbound(), 1),
            &panes
        ));
        assert!(!needs_attach(
            &Tab::Driven(EnvironmentId::unbound(), "driven".into()),
            &panes
        ));
        assert!(!needs_attach(
            &Tab::Viewer(EnvironmentId::unbound(), "/tmp/file".into()),
            &panes
        ));
    }

    #[test]
    fn a_live_pane_the_listing_has_yet_to_name_is_kept_until_it_ends() {
        let here = EnvironmentId::unbound();
        let there = EnvironmentId::new("there");
        let terminal = |id| Tab::Terminal(here.clone(), id);
        let elsewhere = Tab::Terminal(there, 3);
        // (shown, live, kept by a listing of terminal 1)
        let cases = [
            (terminal(1), false, true),
            (terminal(2), true, true),
            (terminal(3), false, false),
            (elsewhere, false, true),
        ];
        let mut panes: HashMap<Tab, bool> = cases
            .iter()
            .map(|(tab, live, _)| (tab.clone(), *live))
            .collect();
        keep_listed(&mut panes, &here, &BTreeSet::from([1]), |live| *live);
        for (tab, _, kept) in cases {
            assert_eq!(panes.contains_key(&tab), kept, "{tab:?}");
        }
    }
}
