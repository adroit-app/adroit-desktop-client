//! The editor: a Neovim for each file of a server the window edits, its
//! `adroit://` buffer read and written over the link to the file's
//! environment and read again when the server says the file changed. A
//! Neovim runs until it quits, whether or not a window shows it, so a file
//! written in and not saved is not lost with its tab.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use adroit_client_core::msg::Msg;
use adroit_connect::files::Files;
use adroit_model::EnvironmentId;
use adroit_nvim::{Embedded, Event as NvimEvent, Uri};
use dioxus::prelude::*;
use tokio::sync::{broadcast, mpsc, watch};

use crate::bridge::AppCtx;
use crate::buffers::{Shelf, uri_of};
use crate::style::use_cell_height;
use crate::view::ScreenView;

/// A file edited: its environment and its absolute path on that
/// environment's server.
pub(crate) type Edited = (EnvironmentId, PathBuf);

/// The editors' Neovims, shared by the windows that show them.
#[derive(Clone)]
pub(crate) struct Editors {
    running: Rc<RefCell<HashMap<Edited, Arc<Embedded>>>>,
    starting: Rc<RefCell<HashSet<Edited>>>,
    shelf: Shelf,
    /// Moves when an editor draws, starts or quits.
    pub(crate) frame: Signal<u64>,
    /// The theme's palette, whose lightness each editor starts in.
    palette: Signal<adroit_term::Palette>,
}

/// The editors, kept for as long as the window is open, started in the
/// lightness of `palette`.
pub(crate) fn use_editors(palette: Signal<adroit_term::Palette>) -> Editors {
    let frame = use_signal(|| 0);
    use_hook(move || Editors {
        running: Rc::default(),
        starting: Rc::default(),
        shelf: Shelf::default(),
        frame,
        palette,
    })
}

impl Editors {
    /// Every editor's Neovim that runs.
    pub(crate) fn each(&self) -> Vec<Arc<Embedded>> {
        self.running.borrow().values().cloned().collect()
    }

    /// The Neovim editing `edited`, once it has started.
    pub(crate) fn get(&self, edited: &Edited) -> Option<Arc<Embedded>> {
        self.running.borrow().get(edited).cloned()
    }

    /// Start a Neovim `cols` by `rows` on `edited`, unless one runs or is
    /// starting.
    pub(crate) fn start(&self, app: AppCtx, edited: Edited, cols: u16, rows: u16) {
        if self.running.borrow().contains_key(&edited)
            || !self.starting.borrow_mut().insert(edited.clone())
        {
            return;
        }
        // Read through every link the window holds now, so a buffer of
        // another environment opened in this Neovim reads too.
        self.shelf.replace(app.file_streams());
        let stream = app.file_streams().remove(&edited.0);
        let editors = self.clone();
        spawn(async move { editors.run(app, edited, cols, rows, stream).await });
    }

    async fn run(
        self,
        app: AppCtx,
        edited: Edited,
        cols: u16,
        rows: u16,
        stream: Option<watch::Receiver<Option<Files>>>,
    ) {
        let mut frame = self.frame;
        let uri = uri_of(&edited.0, &edited.1);
        let (told, mut events) = mpsc::unbounded_channel();
        let started = Embedded::spawn_editor(
            &adroit_nvim::program(),
            &[],
            cols,
            rows,
            Arc::new(self.shelf.clone()),
            move |event| {
                let _ = told.send(event);
            },
        )
        .await;
        self.starting.borrow_mut().remove(&edited);
        let embedded = match started {
            Ok(embedded) => Arc::new(embedded),
            Err(error) => {
                app.notice(format!("cannot start the editor: {error}"));
                app.dispatch(Msg::EditorQuit {
                    environment: edited.0,
                    path: edited.1,
                });
                return;
            }
        };
        let light = !self.palette.peek().is_dark();
        let _ = embedded.set_light(light).await;
        if let Err(error) = embedded.open(&uri).await {
            app.notice(format!("cannot open {uri}: {error}"));
        }
        self.running
            .borrow_mut()
            .insert(edited.clone(), embedded.clone());
        *frame.write() += 1;
        let watching = stream.map(|stream| {
            let (embedded, uri, shelf) = (embedded.clone(), uri.clone(), self.shelf.clone());
            spawn(async move { watch_file(stream, shelf, &embedded, &uri).await })
        });
        while let Some(event) = events.recv().await {
            if event == NvimEvent::Redraw {
                *frame.write() += 1;
            }
        }
        if let Some(watching) = watching {
            watching.cancel();
        }
        if let Some(files) = app.file_streams().remove(&edited.0)
            && let Some(files) = files.borrow().clone()
        {
            spawn(async move {
                let _ = files.unwatch(vec![uri.path]).await;
            });
        }
        self.running.borrow_mut().remove(&edited);
        *frame.write() += 1;
        app.dispatch(Msg::EditorQuit {
            environment: edited.0,
            path: edited.1,
        });
    }
}

/// Watch the file of `uri` on each file stream `stream` holds, the server
/// replaced or reached again, and tell `embedded` each time it changes to a
/// version other than the one `shelf` says its buffer holds.
async fn watch_file(
    mut stream: watch::Receiver<Option<Files>>,
    shelf: Shelf,
    embedded: &Embedded,
    uri: &Uri,
) {
    let mut again = false;
    loop {
        let Ok(files) = stream.wait_for(Option::is_some).await.map(|f| f.clone()) else {
            return;
        };
        let Some(files) = files else {
            continue;
        };
        let mut changes = files.changes();
        if let Err(error) = files.watch(vec![uri.path.clone()]).await {
            tracing::debug!(%error, %uri, "cannot watch the file");
        }
        // A change made while the file was not watched is read now.
        if again {
            let _ = embedded.file_changed(uri).await;
        }
        again = true;
        loop {
            tokio::select! {
                changed = changes.recv() => match changed {
                    Ok((path, version)) if path == uri.path => {
                        if !shelf.holds(uri, version.as_ref()) {
                            let _ = embedded.file_changed(uri).await;
                        }
                    }
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        let _ = embedded.file_changed(uri).await;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                },
                renewed = stream.changed() => {
                    if renewed.is_err() {
                        return;
                    }
                    break;
                }
            }
        }
    }
}

/// The columns and rows of an editor drawn in a box `width` by `height`.
fn grid_of(width: f64, height: f64, cell_width: f64, cell_height: f64) -> Option<(u16, u16)> {
    // The screen's padding, as `.console-screen` has it.
    let (across, down) = (width - 24.0, height - 10.0);
    (across > 0.0 && down > 0.0).then(|| {
        (
            (across / cell_width).floor().max(10.0) as u16,
            (down / cell_height).floor().max(2.0) as u16,
        )
    })
}

/// A window showing the editor on `path` of `environment`, started for it
/// when none runs, with its command line or message on the last row.
#[component]
pub(crate) fn EditorWindow(
    environment: EnvironmentId,
    path: PathBuf,
    focused: bool,
    cell_width: f64,
    background: String,
) -> Element {
    let app = use_context::<AppCtx>();
    let editors = use_context::<Editors>();
    let ch = use_cell_height();
    let _ = (editors.frame)();
    let mut size = use_signal(|| (0.0f64, 0.0f64));
    let edited: Edited = (environment, path);
    let grid = {
        let (w, h) = size();
        grid_of(w, h, cell_width, ch)
    };
    let editor = editors.get(&edited);
    use_effect(use_reactive(
        (&edited, &grid, &editor.is_some()),
        move |(edited, grid, _)| {
            let Some((cols, rows)) = grid else {
                return;
            };
            match editors.get(&edited) {
                Some(nv) => {
                    let screen = nv.state().screen();
                    if (screen.cols as u16, screen.rows as u16) != (cols, rows) {
                        spawn(async move {
                            let _ = nv.resize(cols, rows).await;
                        });
                    }
                }
                None => editors.start(app, edited, cols, rows),
            }
        },
    ));
    let drawn = editor.map(|nv| {
        let state = nv.state();
        (
            state.screen(),
            state.cmdline().cloned(),
            state.message().map(str::to_string),
        )
    });
    rsx! {
        div {
            class: "console",
            style: "--console-bg:{background};background:{background}",
            onresize: move |e: Event<ResizeData>| {
                e.stop_propagation();
                if let Ok(sz) = e.data().get_content_box_size()
                    && *size.peek() != (sz.width, sz.height)
                {
                    size.set((sz.width, sz.height));
                }
            },
            match drawn {
                Some((screen, cmdline, message)) => {
                    let line_top = 10.0 + screen.rows.saturating_sub(1) as f64 * ch;
                    rsx! {
                        div { class: "console-screen",
                            ScreenView { screen, cell_width, show_cursor: focused && cmdline.is_none() }
                            if let Some(cmd) = cmdline {
                                div { class: "console-reader-line", style: "top:{line_top}px", "{cmd.firstc}{cmd.text}" }
                            } else if let Some(m) = message {
                                div { class: "console-reader-line", style: "top:{line_top}px", "{m}" }
                            }
                        }
                    }
                }
                None => rsx! {
                    crate::components::EmptyState { "Starting the editor…" }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adroit_protocol::{FileReply, FileRequest, FileStat, FileVersion};
    use base64::Engine;

    #[test]
    fn the_editor_fills_its_window_but_for_the_screen_s_padding() {
        assert_eq!(grid_of(824.0, 350.0, 8.0, 17.0), Some((100, 20)));
        // Never so small that Neovim cannot draw.
        assert_eq!(grid_of(40.0, 20.0, 8.0, 17.0), Some((10, 2)));
        // Not measured yet.
        assert_eq!(grid_of(0.0, 0.0, 8.0, 17.0), None);
    }

    /// The text the editor's screen shows.
    fn shown(embedded: &Embedded) -> String {
        let screen = embedded.state().screen();
        screen
            .lines
            .iter()
            .map(|line| {
                line.runs
                    .iter()
                    .map(|run| run.text.as_str())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    async fn until_shown(embedded: &Embedded, text: &str) {
        let shows = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !shown(embedded).contains(text) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(shows.is_ok(), "never showed {text:?}:\n{}", shown(embedded));
    }

    /// A server holding one file, `/w/a.txt`, answering the file stream
    /// `stream`, telling each change `told` hands it and each request it was
    /// asked to `asked`.
    fn serve_one_file(
        mut stream: adroit_link::Stream,
        held: Arc<std::sync::Mutex<(String, FileVersion)>>,
        mut told: mpsc::UnboundedReceiver<FileReply>,
        asked: mpsc::UnboundedSender<FileRequest>,
    ) {
        tokio::spawn(async move {
            loop {
                let reply = tokio::select! {
                    bytes = stream.recv() => {
                        let Ok(Some(bytes)) = bytes else { return };
                        let request: FileRequest = serde_json::from_slice(&bytes).unwrap();
                        let _ = asked.send(request.clone());
                        let mut held = held.lock().unwrap();
                        match request {
                            FileRequest::Stat { id, .. } => FileReply::Stat {
                                id,
                                stat: Some(FileStat {
                                    kind: adroit_protocol::FileKind::File,
                                    size: held.0.len() as u64,
                                    modified: held.1.modified,
                                }),
                            },
                            FileRequest::Read { id, .. } => FileReply::Read {
                                id,
                                contents: base64::engine::general_purpose::STANDARD.encode(&held.0),
                                version: held.1.clone(),
                            },
                            FileRequest::Write { id, contents, .. } => {
                                let contents = String::from_utf8(base64::engine::general_purpose::STANDARD.decode(contents).unwrap()).unwrap();
                                *held = (contents.clone(), FileVersion::of(contents, 2));
                                FileReply::Written { id, version: held.1.clone() }
                            }
                            FileRequest::Watch { id, .. } | FileRequest::Unwatch { id, .. } => {
                                FileReply::Done { id }
                            }
                            request => panic!("unasked {request:?}"),
                        }
                    }
                    Some(change) = told.recv() => change,
                };
                stream
                    .send(serde_json::to_vec(&reply).unwrap())
                    .await
                    .unwrap();
            }
        });
    }

    #[tokio::test]
    async fn a_server_s_file_is_read_written_and_read_again_when_another_changes_it() {
        let (link, mut served) = adroit_connect::testing::linked(None).await;
        let files = Files::open(&link.opener()).unwrap();
        let first = FileVersion::of("one\n", 1);
        let held = Arc::new(std::sync::Mutex::new(("one\n".to_string(), first.clone())));
        let (tell, told) = mpsc::unbounded_channel();
        let (heard, mut asked) = mpsc::unbounded_channel();
        serve_one_file(served.stream().await, held.clone(), told, heard);
        let there = EnvironmentId::new("there");
        let (_streams, stream) = watch::channel(Some(files));
        let shelf = Shelf::default();
        shelf.replace(std::collections::BTreeMap::from([(
            there.clone(),
            stream.clone(),
        )]));
        let embedded = Arc::new(
            Embedded::spawn_editor(
                &adroit_nvim::program(),
                &[],
                60,
                8,
                Arc::new(shelf.clone()),
                |_| {},
            )
            .await
            .unwrap(),
        );
        let uri = uri_of(&there, std::path::Path::new("/w/a.txt"));
        embedded.open(&uri).await.unwrap();
        until_shown(&embedded, "one").await;
        tokio::spawn({
            let (embedded, uri) = (embedded.clone(), uri.clone());
            async move { watch_file(stream, shelf, &embedded, &uri).await }
        });
        embedded.input(":s/one/two/<CR>:w<CR>").await.unwrap();
        let mut writes = Vec::new();
        let mut watched = false;
        while writes.is_empty() || !watched {
            match asked.recv().await.unwrap() {
                FileRequest::Write {
                    contents, expected, ..
                } => writes.push((
                    String::from_utf8(
                        base64::engine::general_purpose::STANDARD
                            .decode(contents)
                            .unwrap(),
                    )
                    .unwrap(),
                    expected,
                )),
                FileRequest::Watch { paths, .. } => {
                    assert_eq!(paths, ["/w/a.txt"]);
                    watched = true;
                }
                _ => {}
            }
        }
        assert_eq!(writes, [("two\n".to_string(), Some(first))]);
        // Told of its own write, the buffer has nothing to read; told of
        // another's, it reads the file again.
        let written = held.lock().unwrap().1.clone();
        let changed = |version| FileReply::Changed {
            path: "/w/a.txt".into(),
            version: Some(version),
        };
        tell.send(changed(written)).unwrap();
        *held.lock().unwrap() = ("three\n".into(), FileVersion::of("three\n", 3));
        tell.send(changed(FileVersion::of("three\n", 3))).unwrap();
        until_shown(&embedded, "three").await;
        let reads = std::iter::from_fn(|| asked.try_recv().ok())
            .filter(|request| matches!(request, FileRequest::Read { .. }))
            .count();
        assert_eq!(reads, 1, "read again once, for the other's change");
        embedded.quit().await.unwrap();
    }
}
