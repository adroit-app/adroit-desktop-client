//! The editor's Neovim on a server's files, with the server played by a
//! map of files in memory.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use adroit_protocol::FileVersion;
use rmpv::Value;

use super::*;
use crate::Embedded;

/// Files kept in memory, and every write asked of them.
#[derive(Default)]
struct Kept {
    files: Mutex<HashMap<String, (String, FileVersion)>>,
    writes: Mutex<Vec<(String, String, Option<FileVersion>)>>,
}

impl Kept {
    fn put(&self, path: &str, contents: &str, modified: u64) -> FileVersion {
        let version = FileVersion::of(contents, modified);
        self.files
            .lock()
            .unwrap()
            .insert(path.into(), (contents.into(), version.clone()));
        version
    }
}

#[async_trait::async_trait]
impl FileService for Kept {
    async fn read(&self, uri: &Uri) -> Result<Option<(String, FileVersion)>, String> {
        Ok(self.files.lock().unwrap().get(&uri.path).cloned())
    }

    async fn write(
        &self,
        uri: &Uri,
        contents: String,
        expected: Option<FileVersion>,
    ) -> Result<Wrote, String> {
        self.writes
            .lock()
            .unwrap()
            .push((uri.path.clone(), contents.clone(), expected.clone()));
        let current = self.files.lock().unwrap().get(&uri.path).cloned();
        if current.as_ref().map(|(_, v)| v) != expected.as_ref() {
            return Ok(Wrote::Conflict(current));
        }
        Ok(Wrote::Written(self.put(&uri.path, &contents, 99)))
    }

    async fn search(
        &self,
        environment: &str,
        root: &str,
        pattern: &str,
    ) -> Result<Vec<Hit>, String> {
        let files = self.files.lock().unwrap();
        let mut hits: Vec<Hit> = files
            .iter()
            .filter(|(path, _)| path.starts_with(root))
            .flat_map(|(path, (contents, _))| {
                contents
                    .lines()
                    .enumerate()
                    .filter(|(_, line)| line.contains(pattern))
                    .map(|(n, line)| Hit {
                        uri: Uri {
                            environment: environment.into(),
                            path: path.clone(),
                        },
                        line: n as u64 + 1,
                        text: line.into(),
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        hits.sort_by(|a, b| a.uri.path.cmp(&b.uri.path));
        Ok(hits)
    }
}

async fn editor(kept: Arc<Kept>) -> Embedded {
    Embedded::spawn_editor(&crate::program(), &["--clean"], 80, 24, kept, |_| {})
        .await
        .expect("nvim runs")
}

fn uri(path: &str) -> Uri {
    Uri {
        environment: "work".into(),
        path: path.into(),
    }
}

#[tokio::test]
async fn a_file_is_read_into_its_buffer_and_written_with_the_version_it_was_read_at() {
    let kept = Arc::new(Kept::default());
    let read = kept.put("/w/a.rs", "one\ntwo\n", 1);
    let e = editor(kept.clone()).await;
    e.open(&uri("/w/a.rs")).await.unwrap();
    assert_eq!(
        e.eval("getline(1, '$')").await,
        Value::Array(vec![Value::from("one"), Value::from("two")])
    );
    assert_eq!(e.eval("&modified").await, Value::from(0));
    assert_eq!(e.eval("&filetype").await, Value::from("rust"));
    e.exec("vim.fn.setline(1, 'uno'); vim.cmd.write()", Vec::new())
        .await
        .unwrap();
    assert_eq!(
        kept.writes.lock().unwrap().last().cloned(),
        Some(("/w/a.rs".into(), "uno\ntwo\n".into(), Some(read)))
    );
    assert_eq!(e.eval("&modified").await, Value::from(0));
}

#[tokio::test]
async fn a_file_an_agent_wrote_meanwhile_is_shown_beside_as_a_diff_and_w_bang_writes_over_it() {
    let kept = Arc::new(Kept::default());
    kept.put("/w/a.txt", "one\n", 1);
    let e = editor(kept.clone()).await;
    e.open(&uri("/w/a.txt")).await.unwrap();
    let theirs = kept.put("/w/a.txt", "agent's\n", 2);
    e.exec("vim.fn.setline(1, 'mine'); vim.cmd.write()", Vec::new())
        .await
        .unwrap();
    assert!(e.settles("winnr('$')", Value::from(2)).await);
    assert_eq!(e.eval("&diff").await, Value::from(1));
    assert_eq!(
        e.eval("getline(1, '$')").await,
        Value::Array(vec![Value::from("agent's")]),
        "the server's side is the new window"
    );
    assert_eq!(
        kept.files.lock().unwrap()["/w/a.txt"].0,
        "agent's\n",
        "nothing written over"
    );
    e.exec("vim.cmd.wincmd('p'); vim.cmd('write!')", Vec::new())
        .await
        .unwrap();
    assert_eq!(
        kept.writes.lock().unwrap().last().cloned(),
        Some(("/w/a.txt".into(), "mine\n".into(), Some(theirs)))
    );
    assert_eq!(kept.files.lock().unwrap()["/w/a.txt"].0, "mine\n");
}

#[tokio::test]
async fn a_change_on_the_server_reads_an_unchanged_buffer_again_and_spares_a_changed_one() {
    let kept = Arc::new(Kept::default());
    kept.put("/w/a.txt", "one\n", 1);
    kept.put("/w/b.txt", "bee\n", 1);
    let e = editor(kept.clone()).await;
    e.open(&uri("/w/b.txt")).await.unwrap();
    e.exec("vim.fn.setline(1, 'mine')", Vec::new())
        .await
        .unwrap();
    e.open(&uri("/w/a.txt")).await.unwrap_or(());
    e.exec("vim.cmd('hide edit adroit://work/w/a.txt')", Vec::new())
        .await
        .unwrap();
    kept.put("/w/a.txt", "two\n", 2);
    kept.put("/w/b.txt", "agent's\n", 2);
    e.file_changed(&uri("/w/a.txt")).await.unwrap();
    e.file_changed(&uri("/w/b.txt")).await.unwrap();
    assert_eq!(e.eval("getline(1)").await, Value::from("two"));
    assert_eq!(
        e.eval("getbufline('adroit://work/w/b.txt', 1)").await,
        Value::Array(vec![Value::from("mine")])
    );
}

#[tokio::test]
async fn grep_asks_the_server_s_search_into_the_quickfix_list() {
    let kept = Arc::new(Kept::default());
    kept.put("/w/a.txt", "needle\nhay\n", 1);
    kept.put("/w/sub/b.txt", "hay\nneedle here\n", 1);
    kept.put("/elsewhere/c.txt", "needle\n", 1);
    let e = editor(kept.clone()).await;
    e.open(&uri("/w/a.txt")).await.unwrap();
    e.exec("vim.cmd('Grep needle')", Vec::new()).await.unwrap();
    assert_eq!(
        e.eval("map(getqflist(), {_, h -> [bufname(h.bufnr), h.lnum]})")
            .await,
        Value::Array(vec![
            Value::Array(vec![Value::from("adroit://work/w/a.txt"), Value::from(1)]),
            Value::Array(vec![
                Value::from("adroit://work/w/sub/b.txt"),
                Value::from(2)
            ]),
        ])
    );
}
