//! The command line, read whole before anything with an effect: `--version`, `--help` and an option
//! the app does not have print and end, with no folder moved, no dictionary written, no log and no
//! window.

use std::ffi::OsString;
use std::path::PathBuf;

/// What to open, and how.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub files: Vec<String>,
    /// Files whose names aren't valid Unicode, such as a Latin-1 one (#1440).
    pub other_files: Vec<PathBuf>,
    pub sample: bool,
    pub control_port: Option<u16>,
}

/// What the command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Asked {
    Open(Request),
    Version,
    Help,
    /// Nothing opens: what to say on standard error, before exit code 2.
    Refused(String),
}

/// Reads the arguments after the program's name.
///
/// What begins with `-` is an option, and one the app doesn't have is refused: taken for a file, it
/// would open a window. After `--` everything is a file, so `-- -draft.docx` opens one whose name
/// begins with `-`. A `-` alone is a file name, as the app reads no document from standard input.
/// `--version` and `--help` win over what is wrong elsewhere on the line.
pub fn read(args: impl IntoIterator<Item = OsString>) -> Asked {
    let mut request = Request::default();
    let mut refused: Option<String> = None;
    let mut only_files = false;
    let mut args = args.into_iter().zip(1usize..).peekable();
    while let Some((arg, n)) = args.next() {
        let text = arg.to_str();
        if only_files || !is_option(&arg) {
            match text {
                Some(file) => request.files.push(file.to_owned()),
                None => request.other_files.push(arg.into()),
            }
            continue;
        }
        let problem = match text {
            Some("--") => {
                only_files = true;
                continue;
            }
            Some("--version") => return Asked::Version,
            Some("--help" | "-h") => return Asked::Help,
            Some("--sample") => {
                request.sample = true;
                continue;
            }
            // A flag after `--control` stays a flag; a bad or missing port is an error (#1426).
            Some("--control") => match port(args.next_if(|(next, _)| !is_flag(next))) {
                Ok(port) => {
                    request.control_port = Some(port);
                    continue;
                }
                Err(why) => why,
            },
            Some(a) if a.starts_with("--control=") => format!("--control takes its port as the next argument (argument {n})"),
            // Its name alone, never what is stuck to it (`--opton=secret`).
            _ => format!("unknown option {} (localwriter --help lists them)", craft_mcp::control_auth::option_name(&arg.to_string_lossy())),
        };
        refused.get_or_insert(problem);
    }
    refused.map_or(Asked::Open(request), Asked::Refused)
}

/// Whether `arg` begins with `-` and says more than that.
fn is_option(arg: &OsString) -> bool {
    arg.len() > 1 && arg.as_encoded_bytes().starts_with(b"-")
}

/// Whether the argument after `--control` is another option rather than its port: `-5` is a port,
/// and a wrong one.
fn is_flag(arg: &OsString) -> bool {
    arg.as_encoded_bytes().strip_prefix(b"-").is_some_and(|rest| !rest.first().is_some_and(u8::is_ascii_digit))
}

/// The port that follows `--control`, or what is wrong with it.
fn port(value: Option<(OsString, usize)>) -> Result<u16, String> {
    const NEEDS: &str = "--control needs a port number from 1 to 65535";
    let Some((value, n)) = value else { return Err(NEEDS.into()) };
    // Told by its place: what isn't text is not printed, whatever it was meant to be.
    let Some(text) = value.to_str() else { return Err(format!("argument {n}, the port of --control, is not valid Unicode")) };
    text.parse::<std::num::NonZeroU16>().map(std::num::NonZeroU16::get).map_err(|_| format!("{NEEDS}, got {text:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(args: &[&str]) -> Asked {
        read(args.iter().map(OsString::from))
    }

    fn opened(args: &[&str]) -> Request {
        match asked(args) {
            Asked::Open(request) => request,
            other => panic!("{args:?}: {other:?}"),
        }
    }

    fn refused(args: &[&str]) -> String {
        match asked(args) {
            Asked::Refused(why) => why,
            other => panic!("{args:?}: {other:?}"),
        }
    }

    #[test]
    fn files_and_the_known_options_open_the_window() {
        assert_eq!(asked(&[]), Asked::Open(Request::default()));
        let request = opened(&["a.docx", "--sample", "--control", "7981", "b c.docx"]);
        assert_eq!(request.files, ["a.docx", "b c.docx"]);
        assert!(request.sample);
        assert_eq!(request.control_port, Some(7981));
    }

    #[test]
    fn an_unknown_option_is_refused_by_its_name_alone() {
        for (args, name) in [
            (&["--smaple"][..], "--smaple"),
            (&["--smaple=C:\\private\\letter.docx"], "--smaple"),
            (&["-x"], "-x"),
            (&["letter.docx", "--read-only"], "--read-only"),
            (&["--probe-opengl-driver"], "--probe-opengl-driver"),
            // Only `--version` and `--help` themselves.
            (&["--version=1"], "--version"),
            (&["--sample=yes"], "--sample"),
        ] {
            assert_eq!(refused(args), format!("unknown option {name} (localwriter --help lists them)"), "{args:?}");
        }
    }

    #[test]
    fn a_name_that_begins_with_a_dash_opens_after_two_dashes() {
        assert_eq!(opened(&["--", "-draft.docx", "--sample"]).files, ["-draft.docx", "--sample"]);
        assert_eq!(opened(&["./-draft.docx", "-"]).files, ["./-draft.docx", "-"]);
        assert_eq!(refused(&["-draft.docx"]), "unknown option -draft (localwriter --help lists them)");
    }

    #[test]
    fn the_port_is_the_next_argument() {
        assert_eq!(refused(&["--control"]), "--control needs a port number from 1 to 65535");
        assert_eq!(refused(&["--control", "--sample"]), "--control needs a port number from 1 to 65535");
        for bad in ["-5", "0", "79811", "abc", ""] {
            assert_eq!(refused(&["--control", bad]), format!("--control needs a port number from 1 to 65535, got {bad:?}"));
        }
        assert_eq!(refused(&["--control=7981"]), "--control takes its port as the next argument (argument 1)");
        // The first thing wrong is the one told.
        assert_eq!(refused(&["--control", "abc", "--control", "7981", "--nope"]), "--control needs a port number from 1 to 65535, got \"abc\"");
    }

    #[test]
    fn version_and_help_win_over_what_is_wrong() {
        assert_eq!(asked(&["--control", "--version"]), Asked::Version);
        assert_eq!(asked(&["--nope", "a.docx", "-h"]), Asked::Help);
        assert_eq!(asked(&["--help"]), Asked::Help);
    }

    /// Text that isn't Unicode: a file opens by its real path, and anything else is told by its place.
    #[test]
    fn arguments_that_are_not_unicode() {
        #[cfg(unix)]
        let odd = |text: &[u8]| -> OsString { std::os::unix::ffi::OsStringExt::from_vec(text.to_vec()) };
        // A lone surrogate, in the place of the one byte that isn't UTF-8.
        #[cfg(windows)]
        let odd = |text: &[u8]| -> OsString {
            let wide: Vec<u16> = text.iter().map(|&b| if b < 0x80 { u16::from(b) } else { 0xD800 }).collect();
            std::os::windows::ffi::OsStringExt::from_wide(&wide)
        };
        let file = odd(b"caf\xe9.docx");
        let Asked::Open(request) = read([file.clone()]) else { panic!("a file opens") };
        assert_eq!((request.files.len(), request.other_files), (0, vec![PathBuf::from(file)]));
        let port = read(["--sample".into(), "--control".into(), odd(b"79\xe981")]);
        assert_eq!(port, Asked::Refused("argument 3, the port of --control, is not valid Unicode".into()));
        let Asked::Refused(why) = read([odd(b"--opt\xe9secret")]) else { panic!("an option is refused") };
        assert_eq!(why, "unknown option --opt (localwriter --help lists them)");
    }
}
