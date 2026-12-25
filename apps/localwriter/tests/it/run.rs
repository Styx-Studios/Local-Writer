//! Runs the app's program in a profile of the test's own, with a command line that ends before any
//! window: the person's folders, keychain and dictionaries are never reached, and what the program
//! leaves behind can be looked at.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// An empty profile inside `target/`, gone with the test.
pub struct Profile(PathBuf);

impl Profile {
    pub fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let name = format!("profile-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::create_dir_all(&folder).expect("a profile for the test");
        Self(folder)
    }

    /// The program, to be given its arguments, with nothing of the person's in its environment.
    pub fn program(&self) -> Command {
        let mut program = Command::new(env!("CARGO_BIN_EXE_localwriter"));
        for name in ["HOME", "APPDATA", "LOCALAPPDATA", "USERPROFILE", "TEMP", "TMP", "TMPDIR", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME"]
        {
            program.env(name, &self.0);
        }
        // Some folders are asked of Windows itself, whatever the environment says. These are the ways
        // of the updater and of the AI's store to other ones.
        program.env("CRAFT_UPDATE_TEST_DIR", &self.0).env("LOCAL_AI_TEST_DIR", &self.0);
        // With no display, an app that tries to open a window fails at once instead (Linux).
        for name in ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
            program.env_remove(name);
        }
        for name in ["PROFILE_DIR", "CONTROL_PORT", "NO_PREFS", "LANGUAGE"] {
            program.env_remove(format!("LOCALWRITER_{name}")).env_remove(format!("LOCALOFFICE_{name}"));
        }
        program.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        program
    }

    /// What is in the profile, by name.
    pub fn entries(&self) -> Vec<String> {
        let entries = std::fs::read_dir(&self.0).expect("the profile");
        entries.map(|entry| entry.expect("an entry of the profile").file_name().to_string_lossy().into_owned()).collect()
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // Windows keeps the name of a deleted file while another program (an antivirus) has it open.
        for _ in 0..40 {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Err(_) => std::thread::sleep(Duration::from_millis(25)),
            }
        }
        eprintln!("left behind: {}", self.0.display());
    }
}

/// The program, ended whatever becomes of the test.
pub struct Running(pub Option<Child>);

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Runs the program with `args`, which must end before a window.
pub fn app<A: AsRef<OsStr> + std::fmt::Debug>(profile: &Profile, args: &[A]) -> Output {
    run(profile, args, |_| {})
}

/// [`app`], with `more` of the environment.
pub fn run<A: AsRef<OsStr> + std::fmt::Debug>(profile: &Profile, args: &[A], more: impl FnOnce(&mut Command)) -> Output {
    reads_the_command_line_first();
    let mut program = profile.program();
    more(&mut program);
    let mut running = Running(Some(program.args(args).spawn().expect("the program starts")));
    let deadline = Instant::now() + Duration::from_secs(30);
    while running.0.as_mut().is_some_and(|child| child.try_wait().expect("the program").is_none()) {
        assert!(Instant::now() < deadline, "localwriter {args:?} was still running after 30 s: it started the app");
        std::thread::sleep(Duration::from_millis(20));
    }
    running.0.take().expect("the program ran").wait_with_output().expect("what the program said")
}

/// Before the program is run at all: a `main` that acts before it reads its arguments would reach the
/// person's folders on Windows, whatever the environment, or open a window.
fn reads_the_command_line_first() {
    let source = include_str!("../../src/main.rs");
    let main = source.split_once("\nfn main() -> ExitCode {\n").expect("`main`").1;
    let at = |what: &str| main.find(what).unwrap_or_else(|| panic!("`main` has no {what}"));
    let read = at("args::read(");
    for later in ["legacy::migrate_all()", "ensure_bundled()", "attach_dir(", "run_to_exit_code("] {
        assert!(read < at(later), "{later} comes before the command line is read");
    }
}
