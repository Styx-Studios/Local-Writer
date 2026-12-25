//! What the command line prints, and what it refuses, with no window and nothing left behind (#968,
//! #1426).

use crate::run::{Profile, app, run};

#[test]
fn help_and_h_print_the_options_and_exit() {
    for flag in ["--help", "-h"] {
        let out = app(&Profile::new(), &[flag]);
        let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(out.status.success(), "{flag}: status {:?}, stderr: {stderr}", out.status);
        assert!(stdout.starts_with("localwriter — "), "{flag}: stdout: {stdout}");
        for option in ["--sample", "--control PORT", "--version", "-h, --help"] {
            assert!(stdout.contains(option), "{flag}: {option} missing from: {stdout}");
        }
        assert!(stderr.is_empty(), "{flag}: stderr: {stderr}");
    }
}

/// A bad port is an error naming it, and does not fall back to the one of the environment.
#[test]
fn a_bad_port_is_an_error_naming_it() {
    let cases: [(&[&str], &str); 5] = [
        (&["--control", "-99999999999999999999"], ", got \"-99999999999999999999\""),
        (&["--control", "79811"], ", got \"79811\""),
        (&["--control", "abc", "--control", "7981"], ", got \"abc\""),
        (&["--control"], ""),
        (&["--control", "--sample"], ""),
    ];
    for (args, got) in cases {
        let out = run(&Profile::new(), args, |program| {
            program.env("LOCALWRITER_CONTROL_PORT", "7981");
        });
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: stderr: {stderr}");
        assert_eq!(stderr, format!("localwriter: --control needs a port number from 1 to 65535{got}\n"), "{args:?}");
    }
}

/// An unknown option was taken for a file, and opened a window. It is told by its name alone.
#[test]
fn an_unknown_option_is_refused_by_its_name() {
    for args in [&["--smaple"][..], &["letter.docx", "--smaple=C:\\private\\letter.docx"]] {
        let out = app(&Profile::new(), args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(String::from_utf8_lossy(&out.stderr), "localwriter: unknown option --smaple (localwriter --help lists them)\n");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

/// What only prints moves no folder of an older version, writes no dictionary and keeps no log.
#[test]
fn a_command_line_that_opens_nothing_leaves_nothing_behind() {
    for args in [&["--version"][..], &["--control", "--version"], &["--help"], &["--smaple"], &["--control", "abc"]] {
        let profile = Profile::new();
        // The settings of the older version, which the first start moves.
        std::fs::create_dir(profile.path().join(if cfg!(any(windows, target_os = "macos")) { "LocalOffice" } else { "localoffice" })).unwrap();
        let before = profile.entries();
        let out = app(&profile, args);
        assert_eq!(profile.entries(), before, "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        if args.contains(&"--version") {
            assert!(out.status.success() && out.stdout.starts_with(b"localwriter "), "{args:?}");
        }
    }
}
