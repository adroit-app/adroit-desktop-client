//! This computer's Adroit Server, started from the programs a release
//! carries when none answers.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The program Adroit Server is.
const SERVER: &str = "adroit-server";

/// Where the link endpoint of the default instance listens, as the
/// server's own default port: the one clients pairing with this computer
/// are told to reach.
const DEFAULT_LISTEN: &str = "127.0.0.1:7413";

/// Where the endpoint of any other instance listens: a free port, as only
/// one instance can hold the default one and the window links over the
/// instance's socket.
const OTHER_LISTEN: &str = "127.0.0.1:0";

/// How long a server just started is waited for to answer.
pub(crate) const START_WAIT: Duration = Duration::from_secs(30);

/// The folder of programs a release whose executable is `exe` carries:
/// `bin/` beside it, as the Linux tarball holds them, or
/// `Contents/Resources/bin/` beside `Contents/MacOS/` in the macOS app.
/// Only a folder holding Adroit Server counts.
pub fn carried_programs(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let beside = dir.join("bin");
    let in_app = dir
        .parent()
        .map(|contents| contents.join("Resources").join("bin"));
    let server = format!("{SERVER}{}", std::env::consts::EXE_SUFFIX);
    std::iter::once(beside)
        .chain(in_app)
        .find(|bin| bin.join(&server).is_file())
}

/// The command that starts the server of the instance `work` for the
/// window: the one the release whose executable is `exe` carries, with the
/// programs it carries first on `path` so the sessions it runs find the
/// `adroit` beside it, else `adroit-server` found on `PATH`.
///
/// The link endpoint keeps the work and terminal hosts up and starts the
/// keeper itself, so it is the one program to start.
pub fn server_command(exe: Option<&Path>, work: &str, path: Option<OsString>) -> Command {
    let carried = exe.and_then(carried_programs);
    let program = carried.as_ref().map_or_else(
        || PathBuf::from(SERVER),
        |bin| bin.join(format!("{SERVER}{}", std::env::consts::EXE_SUFFIX)),
    );
    let listen = if work == adroit_model::paths::DEFAULT_INSTANCE {
        DEFAULT_LISTEN
    } else {
        OTHER_LISTEN
    };
    let mut command = Command::new(program);
    command
        .args(["remote", "gateway", "--listen", listen])
        .env("ADROIT_INSTANCE", work)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(bin) = carried {
        let rest = path.iter().flat_map(std::env::split_paths);
        if let Ok(joined) = std::env::join_paths(std::iter::once(bin).chain(rest)) {
            command.env("PATH", joined);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own group, so a signal sent to the window's leaves it running.
        command.process_group(0);
    }
    command
}

/// What starts this computer's server when none answers.
#[derive(Clone)]
pub struct Starter {
    start: Arc<dyn Fn() -> std::io::Result<()> + Send + Sync>,
    /// When it last started one, so the windows and retries that all find
    /// none answering start it once.
    started: Arc<Mutex<Option<Instant>>>,
}

impl std::fmt::Debug for Starter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Starter").finish_non_exhaustive()
    }
}

impl Starter {
    /// Starts what `start` starts.
    pub fn new(start: impl Fn() -> std::io::Result<()> + Send + Sync + 'static) -> Self {
        Self {
            start: Arc::new(start),
            started: Arc::new(Mutex::new(None)),
        }
    }

    /// Starts the server of the instance `work` as [`server_command`] names
    /// it for this executable, left running when the window ends.
    pub fn bundled(work: &str) -> Self {
        let work = work.to_string();
        Self::new(move || {
            let exe = std::env::current_exe().ok();
            let mut child =
                server_command(exe.as_deref(), &work, std::env::var_os("PATH")).spawn()?;
            // Reaped when it ends, so it never lingers as a zombie.
            std::thread::spawn(move || child.wait());
            Ok(())
        })
    }

    /// Starts the server unless it was started within [`START_WAIT`]; true
    /// when this call started it.
    pub(crate) fn start(&self) -> std::io::Result<bool> {
        let mut started = self.started.lock().unwrap_or_else(|e| e.into_inner());
        if started.is_some_and(|at| at.elapsed() < START_WAIT) {
            return Ok(false);
        }
        (self.start)()?;
        *started = Some(Instant::now());
        Ok(true)
    }
}

/// The starter of the server of the instance `work`, one for every remote
/// that reaches it.
pub(crate) fn starter_of(work: &str) -> Starter {
    static STARTERS: Mutex<Vec<(String, Starter)>> = Mutex::new(Vec::new());
    let mut starters = STARTERS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, starter)) = starters.iter().find(|(name, _)| name == work) {
        return starter.clone();
    }
    let starter = Starter::bundled(work);
    starters.push((work.to_string(), starter.clone()));
    starter
}

#[cfg(test)]
mod tests {
    use super::*;

    fn executable_in(dir: &Path, programs: &Path) -> PathBuf {
        std::fs::create_dir_all(programs).unwrap();
        std::fs::write(
            programs.join(format!("{SERVER}{}", std::env::consts::EXE_SUFFIX)),
            "",
        )
        .unwrap();
        std::fs::create_dir_all(dir).unwrap();
        dir.join("adroit-desktop")
    }

    fn env_of(command: &Command, name: &str) -> Option<OsString> {
        command
            .get_envs()
            .find(|(k, _)| *k == name)
            .and_then(|(_, v)| v.map(ToOwned::to_owned))
    }

    #[test]
    fn the_server_a_tarball_carries_in_bin_beside_the_executable_is_started() {
        let root = tempfile::tempdir().unwrap();
        let exe = executable_in(root.path(), &root.path().join("bin"));
        let path = std::env::join_paths(["/usr/bin", "/bin"]).unwrap();
        let command = server_command(Some(&exe), "default", Some(path));
        assert_eq!(
            command.get_program(),
            root.path().join("bin").join(SERVER).as_os_str()
        );
        let path: Vec<PathBuf> =
            std::env::split_paths(&env_of(&command, "PATH").unwrap()).collect();
        assert_eq!(
            path,
            [root.path().join("bin"), "/usr/bin".into(), "/bin".into()]
        );
    }

    #[test]
    fn the_server_the_macos_app_carries_in_its_resources_is_started() {
        let root = tempfile::tempdir().unwrap();
        let contents = root.path().join("Adroit.app/Contents");
        let exe = executable_in(&contents.join("MacOS"), &contents.join("Resources/bin"));
        assert_eq!(carried_programs(&exe), Some(contents.join("Resources/bin")));
    }

    #[test]
    fn with_no_server_carried_the_one_on_path_is_started_on_the_path_as_it_is() {
        let root = tempfile::tempdir().unwrap();
        // A bin/ beside the executable that holds no server is not one.
        std::fs::create_dir_all(root.path().join("bin")).unwrap();
        let exe = root.path().join("adroit-desktop");
        let command = server_command(Some(&exe), "default", Some("/usr/bin".into()));
        assert_eq!(command.get_program(), SERVER);
        assert_eq!(env_of(&command, "PATH"), None);
        assert_eq!(server_command(None, "default", None).get_program(), SERVER);
    }

    #[test]
    fn the_link_endpoint_of_the_work_instance_is_started_for_it() {
        let words = |command: &Command| -> Vec<String> {
            command
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        };
        let default = server_command(None, "default", None);
        assert_eq!(
            words(&default),
            ["remote", "gateway", "--listen", "127.0.0.1:7413"]
        );
        assert_eq!(env_of(&default, "ADROIT_INSTANCE"), Some("default".into()));
        let other = server_command(None, "work", None);
        assert_eq!(
            words(&other),
            ["remote", "gateway", "--listen", "127.0.0.1:0"]
        );
        assert_eq!(env_of(&other, "ADROIT_INSTANCE"), Some("work".into()));
    }

    #[test]
    fn a_server_is_started_once_while_it_is_waited_for() {
        let count = Arc::new(Mutex::new(0));
        let starter = {
            let count = count.clone();
            Starter::new(move || {
                *count.lock().unwrap() += 1;
                Ok(())
            })
        };
        assert!(starter.start().unwrap());
        assert!(!starter.clone().start().unwrap());
        assert_eq!(*count.lock().unwrap(), 1);
    }

    #[test]
    fn a_server_that_could_not_be_started_is_tried_again() {
        let starter = Starter::new(|| Err(std::io::Error::other("no such program")));
        assert!(starter.start().is_err());
        assert!(starter.start().is_err());
    }

    #[test]
    fn every_remote_of_a_work_instance_shares_its_starter() {
        let a = starter_of("shared-test");
        let b = starter_of("shared-test");
        assert!(Arc::ptr_eq(&a.started, &b.started));
        assert!(!Arc::ptr_eq(&a.started, &starter_of("other-test").started));
    }
}
