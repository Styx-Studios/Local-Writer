//! The program started as `craft_platform::graphics::Launch` starts it to try the OpenGL driver: a copy with
//! `--probe-opengl-driver` alone on its command line. It has to answer in one line and end, having done nothing
//! else of `main`.
//!
//! No window may ever open here, not even with a `main` that forgets the probe: the program is run only once its
//! source has the probe as its first statement, and to a `main` without it the argument is an unknown option, refused
//! (exit code 2) before anything with an effect.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::run::{Profile, Running};

/// `craft_platform` doesn't publish the text of its answers, only what every one of them begins with.
const ANSWER: &str = "craft-opengl-probe:";
/// The copy ends by itself in 15 s, with a driver that hangs.
const DEADLINE: Duration = Duration::from_secs(20);

#[test]
fn the_copy_that_tries_the_opengl_driver_answers_and_does_nothing_else() {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // Before the program is run at all.
    assert_eq!(craft_platform::graphics::main_answers_first(include_str!("../../src/main.rs")), Ok(()));
    let profile = Profile::new();
    let mut command = profile.program();
    command.arg("--probe-opengl-driver").env("CRAFT_OPENGL_PROBE", "1").stderr(std::process::Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    let mut copy = command.spawn().expect("the program starts");
    let mut stdout = copy.stdout.take().expect("stdout is a pipe");
    let mut copy = Running(Some(copy));
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || {
        let mut said = Vec::new();
        let read = stdout.read_to_end(&mut said).map(|_| String::from_utf8_lossy(&said).into_owned());
        // Nobody listens any more when the test already failed for the time.
        let _ = tell.send(read);
    });
    let started = Instant::now();
    let ended = loop {
        if let Some(status) = copy.0.as_mut().and_then(|copy| copy.try_wait().expect("the copy")) {
            break status;
        }
        assert!(started.elapsed() < DEADLINE, "the copy did not end in {DEADLINE:?}");
        std::thread::sleep(Duration::from_millis(20));
    };
    let said = told.recv_timeout(Duration::from_secs(5)).expect("the pipe closes with the copy").expect("the pipe is read");
    assert!(said.lines().any(|line| line.starts_with(ANSWER)), "no answer ({ended}): {said:?}");
    // The driver may keep a cache of its own there.
    let made: Vec<_> = profile.entries().into_iter().filter(|name| name.to_lowercase().contains("local")).collect();
    assert!(made.is_empty(), "the copy made a folder of the app: {made:?}");
}
