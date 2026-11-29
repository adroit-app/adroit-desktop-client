mod log;

const USAGE: &str = "usage: adroit-desktop [--instance NAME] [--new-window]
       adroit-desktop editor [ARGS...]";

/// What this program was asked to do.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    /// Open the window of `instance`, a new one beside an open one when
    /// `new`.
    Window { instance: Option<String>, new: bool },
    /// Take a session's editor input in a window, as `$VISUAL` runs it.
    Editor(Vec<String>),
}

fn command(args: &[String]) -> Result<Command, String> {
    if args.first().is_some_and(|arg| arg == "editor") {
        return Ok(Command::Editor(args[1..].to_vec()));
    }
    let (mut instance, mut new) = (None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--new-window" => new = true,
            "--instance" => match args.next() {
                Some(name) if adroit_model::paths::is_instance(name) => {
                    instance = Some(name.clone())
                }
                _ => return Err("--instance takes an instance's name".into()),
            },
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(Command::Window { instance, new })
}

fn main() {
    log::init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let asked = match command(&args) {
        Ok(asked) => asked,
        Err(text) => {
            eprintln!("adroit-desktop: {text}\n{USAGE}");
            std::process::exit(2);
        }
    };
    #[cfg(windows)]
    if matches!(asked, Command::Window { .. }) && adroit_window::reopened_without_console_window() {
        return;
    }
    match asked {
        Command::Editor(rest) => std::process::exit(adroit_window::editor::cli(&rest)),
        Command::Window { instance, new } => {
            if let Some(instance) = instance {
                // SAFETY: no other thread exists yet.
                unsafe { std::env::set_var("ADROIT_INSTANCE", instance) };
            }
            window(new);
        }
    }
}

fn window(new: bool) {
    match adroit_window::open_window(new) {
        // An open window came to the front.
        Ok(false) => return,
        Ok(true) => {}
        Err(e) => {
            eprintln!("adroit-desktop: cannot open a window: {e}");
            std::process::exit(1);
        }
    }
    // Opened from the Finder, there is no terminal and no PATH of the user's
    // own; the login shell knows where their tools are.
    if std::env::var_os("TERM").is_none()
        && let Some(path) = login_shell().and_then(|shell| login_path(&shell))
    {
        // SAFETY: no other thread exists yet.
        unsafe { std::env::set_var("PATH", path) };
    }
    let names = std::env::vars_os().map(|(k, _)| k.to_string_lossy().into_owned());
    for k in inherited(names) {
        // SAFETY: no other thread exists yet.
        unsafe { std::env::remove_var(k) };
    }
    adroit_window::launch(adroit_window::Build {
        build: build_of(env!("CARGO_PKG_VERSION"), DESCRIBED),
        described: DESCRIBED,
    });
}

/// What git said of the source this was built from, when the build was told.
const DESCRIBED: Option<&str> = option_env!("ADROIT_DESCRIBE");

fn build_of(version: &str, described: Option<&str>) -> String {
    match described {
        Some(d) => format!("{version} ({d})"),
        None => version.into(),
    }
}

/// The user's login shell, as the user database names it.
#[cfg(unix)]
fn login_shell() -> Option<String> {
    // SAFETY: getpwuid returns a pointer into static storage, or null; the
    // name is copied out at once, before anything else can call it.
    unsafe {
        let entry = libc::getpwuid(libc::getuid());
        if entry.is_null() || (*entry).pw_shell.is_null() {
            return None;
        }
        let shell = std::ffi::CStr::from_ptr((*entry).pw_shell)
            .to_string_lossy()
            .into_owned();
        (!shell.is_empty()).then_some(shell)
    }
}

/// Windows keeps no login shell, and a program started there has the PATH
/// the user set.
#[cfg(not(unix))]
fn login_shell() -> Option<String> {
    None
}

/// The `PATH` the user's login `shell` sets up, which a window opened from
/// the Finder does not get: where `nvim`, `git` and the user's tools are.
fn login_path(shell: &str) -> Option<String> {
    let out = std::process::Command::new(shell)
        .args(["-l", "-c", r#"printf '%s' "$PATH""#])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    (out.status.success() && !path.trim().is_empty()).then(|| path.trim().to_string())
}

/// The variables among `names` to remove before the window starts anything.
///
/// Started from a terminal inside an editor, `NVIM` and the like point at
/// that editor, and plugins in the embedded prompt (vim-guise among them)
/// would talk to it instead of their own.
fn inherited(names: impl IntoIterator<Item = String>) -> Vec<String> {
    names
        .into_iter()
        .filter(|n| n == "NVIM" || n == "NVIM_LISTEN_ADDRESS" || n.starts_with("GUISE_"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn with_no_arguments_the_window_of_the_default_instance_opens() {
        assert_eq!(
            command(&[]),
            Ok(Command::Window {
                instance: None,
                new: false
            })
        );
    }

    #[test]
    fn another_window_of_an_instance_opens_as_a_window_starts_one() {
        assert_eq!(
            command(&args(&["--instance", "work", "--new-window"])),
            Ok(Command::Window {
                instance: Some("work".into()),
                new: true
            })
        );
        assert!(command(&args(&["--instance"])).is_err());
        assert!(command(&args(&["--instance", "../x"])).is_err());
        assert!(command(&args(&["--frobnicate"])).is_err());
    }

    #[test]
    fn the_editor_takes_every_word_after_it_as_it_is() {
        assert_eq!(
            command(&args(&["editor", "--wait", "/tmp/f.md"])),
            Ok(Command::Editor(args(&["--wait", "/tmp/f.md"])))
        );
    }

    #[test]
    fn a_build_is_its_version_and_what_git_said() {
        assert_eq!(build_of("0.1.0", None), "0.1.0");
        assert_eq!(build_of("0.1.0", Some("abc")), "0.1.0 (abc)");
    }

    #[test]
    fn the_editor_the_window_was_started_from_is_not_handed_down() {
        let names = args(&["NVIM", "NVIM_LISTEN_ADDRESS", "GUISE_X", "HOME", "PATH"]);
        assert_eq!(
            inherited(names),
            args(&["NVIM", "NVIM_LISTEN_ADDRESS", "GUISE_X"])
        );
    }
}
