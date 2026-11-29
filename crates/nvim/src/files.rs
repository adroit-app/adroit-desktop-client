//! A server's files as `adroit://<environment>/<path>` buffers of the
//! editor's Neovim: read and written through the server's file API, each
//! write carrying the version it was read at.

use std::sync::Arc;

use adroit_protocol::FileVersion;
use rmpv::Value;

/// A file of an environment's server, as a buffer names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uri {
    pub environment: String,
    /// The file's absolute path on the server.
    pub path: String,
}

const SCHEME: &str = "adroit://";

impl Uri {
    pub fn parse(name: &str) -> Option<Self> {
        let rest = name.strip_prefix(SCHEME)?;
        let (environment, path) = rest.split_once('/')?;
        (!environment.is_empty()).then(|| Self {
            environment: environment.to_string(),
            path: format!("/{path}"),
        })
    }
}

impl std::fmt::Display for Uri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{SCHEME}{}/{}",
            self.environment,
            self.path.trim_start_matches('/')
        )
    }
}

/// How a write came out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wrote {
    Written(FileVersion),
    /// The file changed on the server since it was read: what it holds now,
    /// none where it is gone.
    Conflict(Option<(String, FileVersion)>),
}

/// A line a search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub uri: Uri,
    pub line: u64,
    pub text: String,
}

/// Where the editor's buffers are read from and written to.
#[async_trait::async_trait]
pub trait FileService: Send + Sync {
    /// The file's contents and their version, none for a file not there yet.
    async fn read(&self, uri: &Uri) -> Result<Option<(String, FileVersion)>, String>;
    async fn write(
        &self,
        uri: &Uri,
        contents: String,
        expected: Option<FileVersion>,
    ) -> Result<Wrote, String>;
    async fn search(
        &self,
        environment: &str,
        root: &str,
        pattern: &str,
    ) -> Result<Vec<Hit>, String>;
}

fn version_value(version: &FileVersion) -> Value {
    Value::Map(vec![
        (Value::from("sha256"), Value::from(version.sha256.clone())),
        (Value::from("modified"), Value::from(version.modified)),
    ])
}

fn version_of(value: &Value) -> Option<FileVersion> {
    let map = value.as_map()?;
    let field = |name: &str| {
        map.iter()
            .find(|(k, _)| k.as_str() == Some(name))
            .map(|(_, v)| v)
    };
    Some(FileVersion {
        sha256: field("sha256")?.as_str()?.to_string(),
        modified: field("modified")?.as_u64()?,
    })
}

fn map(fields: Vec<(&str, Value)>) -> Value {
    Value::Map(
        fields
            .into_iter()
            .map(|(k, v)| (Value::from(k), v))
            .collect(),
    )
}

/// Answers the editor's request `name` with `args` from `files`; none for a
/// request that is not about files.
pub(crate) async fn answer(
    files: &Arc<dyn FileService>,
    name: &str,
    args: &[Value],
) -> Option<Result<Value, Value>> {
    let text = |i: usize| args.get(i).and_then(Value::as_str).map(str::to_string);
    let uri = || {
        text(0)
            .and_then(|name| Uri::parse(&name))
            .ok_or_else(|| Value::from("not an adroit:// buffer"))
    };
    let answered = match name {
        "adroit_file_read" => {
            async {
                let uri = uri()?;
                let read = files.read(&uri).await.map_err(Value::from)?;
                Ok(match read {
                    Some((contents, version)) => map(vec![
                        ("contents", Value::from(contents)),
                        ("version", version_value(&version)),
                    ]),
                    None => map(vec![("contents", Value::from(""))]),
                })
            }
            .await
        }
        "adroit_file_write" => {
            async {
                let uri = uri()?;
                let contents = text(1).unwrap_or_default();
                let expected = args.get(2).and_then(version_of);
                let wrote = files
                    .write(&uri, contents, expected)
                    .await
                    .map_err(Value::from)?;
                Ok(match wrote {
                    Wrote::Written(version) => map(vec![("written", version_value(&version))]),
                    Wrote::Conflict(Some((contents, version))) => map(vec![(
                        "conflict",
                        map(vec![
                            ("contents", Value::from(contents)),
                            ("version", version_value(&version)),
                        ]),
                    )]),
                    Wrote::Conflict(None) => map(vec![("conflict", map(Vec::new()))]),
                })
            }
            .await
        }
        "adroit_file_search" => {
            async {
                let (Some(environment), Some(root), Some(pattern)) = (text(0), text(1), text(2))
                else {
                    return Err(Value::from(
                        "a search names its environment, root and pattern",
                    ));
                };
                let hits = files
                    .search(&environment, &root, &pattern)
                    .await
                    .map_err(Value::from)?;
                Ok(Value::Array(
                    hits.into_iter()
                        .map(|hit| {
                            map(vec![
                                ("filename", Value::from(hit.uri.to_string())),
                                ("lnum", Value::from(hit.line)),
                                ("text", Value::from(hit.text)),
                            ])
                        })
                        .collect(),
                ))
            }
            .await
        }
        _ => return None,
    };
    Some(answered)
}

#[cfg(test)]
mod editing;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_buffer_names_its_environment_and_the_absolute_path_on_the_server() {
        let uri = Uri::parse("adroit://work-mac/home/me/a.rs").unwrap();
        assert_eq!(
            uri,
            Uri {
                environment: "work-mac".into(),
                path: "/home/me/a.rs".into()
            }
        );
        assert_eq!(uri.to_string(), "adroit://work-mac/home/me/a.rs");
        assert_eq!(Uri::parse("adroit:///a"), None);
        assert_eq!(Uri::parse("file:///a"), None);
        assert_eq!(Uri::parse("adroit://local"), None);
    }

    #[test]
    fn a_version_goes_to_lua_and_back_as_it_was() {
        let version = FileVersion::of("text", 7);
        assert_eq!(version_of(&version_value(&version)), Some(version));
        assert_eq!(version_of(&Value::Nil), None);
    }
}
