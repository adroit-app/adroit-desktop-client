//! Starting terminals with a pane of their own, so their program starts in
//! the theme's colours: a shell or a Neovim asked for, a login, a clone, an
//! agent's own TUI. The work host starts each with its program held; the
//! window attaches, tells it the theme's colours, and has the host let the
//! program go.

use std::path::PathBuf;
use std::sync::Arc;

use adroit_client_core::content::{Area, Opening, Tab, TerminalAsk, file_name};
use adroit_client_core::msg::Msg;
use adroit_client_core::tree::Place;
use adroit_model::naming::fresh_name;
use adroit_protocol::{Answer, Ask, HostPath, Request, TerminalStart};
use adroit_term::{Pane, Size};
use dioxus::prelude::*;

use crate::bridge::AppCtx;
use crate::console::Hub;
use crate::shell::Ui;
use adroit_model::EnvironmentId;

/// This program, as another window of it is started.
pub(crate) fn adroit_program() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| "adroit".into())
}

/// Attach to the terminal `id`, which the host started with its program
/// held, as `tab` shows it at `size`, so it is told the theme's colours;
/// then have the host let the program go.
async fn attach_held(
    app: AppCtx,
    hub: &Hub,
    id: u128,
    tab: Tab,
    size: Size,
) -> adroit_term::Result<()> {
    let palette = hub.palette.peek().clone();
    let wake = hub.wake.clone();
    let woken = tab.clone();
    // Claimed before waiting, so the console shown does not attach beside it
    // and have one pane replaced by the other.
    let claimed = hub.attaching.borrow_mut().insert(tab.clone());
    let pane = Pane::attach(
        &hub.daemon(tab.environment()),
        id,
        size,
        &palette,
        move || {
            let _ = wake.send(woken.clone());
        },
    )
    .await;
    // The colours are told before the program goes; whatever came of the
    // attach, it is not left waiting for a window that cannot show it.
    let fenced = match &pane {
        Ok(pane) => pane.fenced().await,
        Err(_) => Ok(()),
    };
    app.tell_host_in(tab.environment(), Request::Release { id });
    if claimed {
        hub.attaching.borrow_mut().remove(&tab);
    }
    let pane = pane?;
    fenced?;
    // A theme chosen while the session was being started passed it by.
    let now = hub.palette.peek().clone();
    if now != palette {
        pane.set_palette(&now);
    }
    hub.panes.borrow_mut().insert(tab, Arc::new(pane));
    Ok(())
}

impl Ui {
    /// Start a shell or a Neovim as asked, on the host of the environment
    /// its place is in, named apart from those in its worktree, and show it
    /// where it was asked for.
    pub(crate) fn start_terminal(&self, ask: TerminalAsk) {
        let app = self.app;
        let TerminalAsk {
            place: p,
            runs,
            file,
            opening,
            focus: take_keys,
        } = ask;
        let environment = p.environment.clone();
        let names: Vec<String> = {
            let hosts = app.hosts.peek();
            adroit_client_core::tree::terminals(hosts.work(&environment))
                .iter()
                .filter(|s| s.cwd == p.worktree)
                .map(|s| s.name.clone())
                .collect()
        };
        let taken: Vec<&str> = names.iter().map(String::as_str).collect();
        let base = match (&file, runs) {
            (Some(f), _) => file_name(f),
            (None, runs) => adroit_model::base_name(runs, &[]),
        };
        let name = fresh_name(&base, &taken);
        let size = *self.local.console_size.peek();
        let start = TerminalStart {
            name,
            cwd: HostPath::local(&p.worktree),
            program: runs,
            file,
            cols: size.cols,
            rows: size.rows,
        };
        let hub = self.hub.clone();
        spawn(async move {
            let asked = app.ask_in(&environment, Ask::StartTerminal(Box::new(start)));
            let terminal = match asked.await {
                Answer::Terminal { terminal } => terminal,
                Answer::Failed { text } => {
                    app.status(Some(format!("cannot start {base}: {text}")));
                    return;
                }
                answer => {
                    app.status(Some(format!("cannot start {base}: {answer}")));
                    return;
                }
            };
            let id = terminal.id;
            let tab = Tab::Terminal(environment.clone(), id);
            if let Err(e) = attach_held(app, &hub, id, tab.clone(), size).await {
                app.status(Some(format!("cannot start {base}: {e}")));
                return;
            }
            app.dispatch(Msg::TerminalOpened {
                environment,
                terminal,
            });
            app.dispatch(Msg::Show {
                thing: tab,
                place: Some(p),
                how: Some(opening),
            });
            if take_keys {
                app.dispatch(Msg::Focus(Area::Console));
            }
        });
    }

    /// Run `command` in `dir` in a terminal of `environment`'s server and
    /// show it with the keys: the agent's own TUI of the session `session`,
    /// which goes back to its driver once the terminal ends.
    pub(crate) fn run_tui(
        &self,
        environment: EnvironmentId,
        session: String,
        dir: PathBuf,
        command: Vec<String>,
    ) {
        let app = self.app;
        let hub = self.hub.clone();
        let size = *self.local.console_size.peek();
        let failed = {
            let environment = environment.clone();
            let session = session.clone();
            move |error: String| {
                app.dispatch(Msg::TuiFailed {
                    environment: environment.clone(),
                    session: session.clone(),
                    error,
                })
            }
        };
        let mut words = command.into_iter();
        let Some(program) = words.next() else {
            failed("the server named no command".into());
            return;
        };
        let spawn_tui = adroit_term::Spawn {
            program,
            args: words.collect(),
            cwd: dir.clone(),
            env: Vec::new(),
            tags: Vec::new(),
            cols: size.cols,
            rows: size.rows,
        };
        spawn(async move {
            let daemon = hub.daemon(&environment);
            let id = match daemon.spawn(spawn_tui).await {
                Ok(id) => id,
                Err(error) => return failed(error.to_string()),
            };
            let tab = Tab::Terminal(environment.clone(), id);
            let palette = hub.palette.peek().clone();
            let wake = hub.wake.clone();
            let woken = tab.clone();
            let pane = Pane::attach(&daemon, id, size, &palette, move || {
                let _ = wake.send(woken.clone());
            })
            .await;
            let pane = match pane {
                Ok(pane) => pane,
                Err(error) => {
                    let _ = daemon.end(id).await;
                    return failed(error.to_string());
                }
            };
            hub.panes.borrow_mut().insert(tab.clone(), Arc::new(pane));
            app.dispatch(Msg::TuiOpened {
                environment: environment.clone(),
                session: session.clone(),
                terminal: id,
            });
            app.dispatch(Msg::Show {
                thing: tab,
                place: Some(Place::at(&environment, dir)),
                how: Some(Opening::Existing),
            });
            app.dispatch(Msg::Focus(Area::Console));
        });
    }

    /// Open a terminal that runs the CLI's own login where `environment`
    /// runs `profile`, shown with the keys, for the user to log in there;
    /// whether it is logged in is asked again once it ends. One on a work
    /// machine is logged in to there instead.
    pub(crate) fn open_login(
        &self,
        environment: EnvironmentId,
        profile: adroit_model::profile::ProfileId,
    ) {
        let (app, hub) = (self.app, self.hub.clone());
        if let Err(text) =
            crate::logins::login_terminal(app.remote_status_of(&environment).is_some())
        {
            app.status(Some(format!("cannot open the login terminal: {text}")));
            return;
        }
        let size = *self.local.console_size.peek();
        spawn(async move {
            let asked = Ask::OpenLogin {
                profile: profile.clone(),
                cols: size.cols,
                rows: size.rows,
            };
            let terminal = match app.ask_in(&environment, asked).await {
                Answer::Terminal { terminal } => terminal,
                Answer::Failed { text } => {
                    app.status(Some(format!("cannot open the login terminal: {text}")));
                    return;
                }
                answer => {
                    app.status(Some(format!("cannot open the login terminal: {answer}")));
                    return;
                }
            };
            let id = terminal.id;
            crate::logins::ask(app, environment.clone(), profile, Some(id));
            let tab = Tab::Terminal(environment.clone(), id);
            if let Err(e) = attach_held(app, &hub, id, tab.clone(), size).await {
                app.status(Some(format!("cannot open the login terminal: {e}")));
                return;
            }
            app.dispatch(Msg::TerminalOpened {
                environment,
                terminal,
            });
            app.dispatch(Msg::Show {
                thing: tab,
                place: None,
                how: None,
            });
            app.dispatch(Msg::Focus(Area::Console));
        });
    }

    /// Clone `target` with ghq where `environment` runs, in a terminal shown
    /// with the keys for the user to answer what the clone asks; once it
    /// ends having cloned it, the repository's directory is taken for
    /// `then`. A clone that fails leaves its terminal showing why.
    pub(crate) fn clone_repository(
        &self,
        environment: EnvironmentId,
        target: adroit_model::CloneTarget,
        then: adroit_client_core::picker::Then,
    ) {
        let (app, hub) = (self.app, self.hub.clone());
        let size = *self.local.console_size.peek();
        spawn(async move {
            let cannot = |text: String| format!("cannot clone {}: {text}", target.path);
            let asked = Ask::Clone {
                typed: target.typed.clone(),
                cols: size.cols,
                rows: size.rows,
            };
            let terminal = match app.ask_in(&environment, asked).await {
                Answer::Terminal { terminal } => terminal,
                Answer::Failed { text } => {
                    app.status(Some(cannot(text)));
                    return;
                }
                answer => {
                    app.status(Some(cannot(answer.to_string())));
                    return;
                }
            };
            let id = terminal.id;
            let tab = Tab::Terminal(environment.clone(), id);
            if let Err(e) = attach_held(app, &hub, id, tab.clone(), size).await {
                app.status(Some(cannot(e.to_string())));
                return;
            }
            app.dispatch(Msg::TerminalOpened {
                environment: environment.clone(),
                terminal,
            });
            app.dispatch(Msg::Show {
                thing: tab,
                place: None,
                how: None,
            });
            app.dispatch(Msg::Focus(Area::Console));
            let asked = Ask::Cloned {
                path: target.path.clone(),
                after: id,
            };
            if let Answer::Cloned { dir: Some(dir) } = app.ask_in(&environment, asked).await {
                app.dispatch(Msg::Cloned {
                    environment,
                    dir,
                    then,
                });
            }
        });
    }
}
