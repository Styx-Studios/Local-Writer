//! The client side: where the token comes from.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use super::token_file::read_token_file;
use super::{ChannelName, Token, TokenDir, parse_env_value};

/// Where a client finds the token of the app it connects to. `Debug` never shows a token.
#[derive(Debug, Clone)]
pub enum TokenSource {
    /// A token the caller already has.
    Fixed(Token),
    /// Looked up at every (re)connection, so a restarted app's new token is found.
    Lookup(Lookup),
}

/// The places a [`TokenSource::Lookup`] reads, the first that has a token winning: the file the
/// user named, the app's environment variable (read when the lookup is made), the file the app
/// wrote for the port. `Debug` never shows a token.
#[derive(Debug, Clone)]
pub struct Lookup {
    env_var: String,
    /// The variable, parsed: `Ok(None)` when unset or blank, `Err` (without the value) when it is
    /// not a token or not valid text.
    env: Result<Option<Token>, String>,
    file: Option<PathBuf>,
    dir: Option<TokenDir>,
}

impl Lookup {
    /// The usual places for `name`: its environment variable and the user's [`TokenDir`].
    pub fn for_app(name: &ChannelName) -> Self {
        Self::for_app_in(name, |var| std::env::var_os(var))
    }

    /// [`Lookup::for_app`] with the environment read through `var` (tests: never the process's).
    pub(crate) fn for_app_in(name: &ChannelName, var: impl Fn(&str) -> Option<OsString>) -> Self {
        let env_var = name.env_var();
        let env = parse_env_value(&env_var, var(&env_var));
        Self { env, file: None, dir: TokenDir::for_user_in(name, cfg!(windows), &var), env_var }
    }

    /// Only the folder (and the file, with [`Lookup::with_file`]) given: never the environment
    /// nor the user's own folder. For an app's tests, which must not read the machine's
    /// `<APP>_CONTROL_TOKEN` nor its real token files.
    pub fn files_only(name: &ChannelName, dir: Option<TokenDir>) -> Self {
        Self { env_var: name.env_var(), env: Ok(None), file: None, dir }
    }

    /// A token file the user named (`--control-token-file`); it wins over the rest.
    pub fn with_file(mut self, file: Option<PathBuf>) -> Self {
        self.file = file;
        self
    }

    /// Another folder for the per-port files (an app's own, a test's temporary one).
    pub fn with_dir(mut self, dir: Option<TokenDir>) -> Self {
        self.dir = dir;
        self
    }
}

impl TokenSource {
    /// The usual places for `name`: `file` if given, the app's environment variable, then the
    /// user's [`TokenDir`] for the port.
    pub fn for_app(name: &ChannelName, file: Option<PathBuf>) -> Self {
        Self::Lookup(Lookup::for_app(name).with_file(file))
    }

    /// The token for the app on `port`, or a sentence saying where it was looked for. A variable
    /// that is set to something that is not a token is an error, never a fall back to the file.
    pub fn token_for_port(&self, port: u16) -> Result<Token, String> {
        let lookup = match self {
            Self::Fixed(token) => return Ok(token.clone()),
            Self::Lookup(lookup) => lookup,
        };
        if let Some(file) = &lookup.file {
            return read_token_file(file).map_err(|e| format!("no control token in {}: {e}", file.display()));
        }
        match &lookup.env {
            Ok(Some(token)) => return Ok(token.clone()),
            Ok(None) => {}
            Err(e) => return Err(e.clone()),
        }
        let Some(dir) = &lookup.dir else {
            return Err(format!("no control token: set {}", lookup.env_var));
        };
        let path = dir.file_for_port(port);
        read_token_file(&path).map_err(|e| {
            format!("no control token: set {}, or start the app on this machine and user (it writes {}): {e}", lookup.env_var, path.display())
        })
    }
}

/// The token a client sends and how long the app has to answer it.
#[derive(Debug, Clone)]
pub(crate) struct ClientAuth {
    pub(crate) source: TokenSource,
    pub(crate) handshake_timeout: Duration,
}
