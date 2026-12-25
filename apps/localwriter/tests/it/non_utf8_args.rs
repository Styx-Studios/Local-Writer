//! An argument that isn't valid Unicode, such as a Latin-1 file name, never panics the app (#1440).

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use crate::run::{Profile, app};

/// The file opens once the window is up (`open_non_unicode`, unit-tested in `main.rs`). Not on
/// macOS, where the app opens its window without a display variable and so keeps running.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_file_with_such_a_name_starts_the_app() {
    let out = app(&Profile::new(), &["--sample".into(), OsString::from_vec(b"caf\xe9.docx".to_vec())]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panic"), "stderr: {stderr}");
    // It went on to open the window, which fails without a display.
    assert!(stderr.contains("Error: "), "stderr: {stderr}");
    assert_eq!(out.status.code(), Some(1), "stderr: {stderr}");
}

/// Told by its place: what isn't text is not printed.
#[test]
fn a_control_port_that_isnt_unicode_is_an_error_telling_where() {
    let out = app(&Profile::new(), &["--sample".into(), "--control".into(), OsString::from_vec(b"79\xe981".to_vec())]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "stderr: {stderr}");
    assert_eq!(stderr, "localwriter: argument 3, the port of --control, is not valid Unicode\n");
}
