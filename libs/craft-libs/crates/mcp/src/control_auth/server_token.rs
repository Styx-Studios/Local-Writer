//! The server's token, and the life of the file it was written to.

use std::ffi::OsString;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};

use super::token_file::{loopback_port, read_token_file};
use super::{ChannelName, Token, TokenDir, parse_env_value};

/// The token a control server requires, and the file it was written to, if any.
///
/// Keep it in the app's own state as long as the listener lives, and give the [`super::Gate`] a
/// copy (`Gate::new(server.token().clone())`). Dropping it removes the file it wrote, as does
/// [`ServerToken::remove_file`]: best effort, and only while the file still holds this token and is
/// not a link, so a newer instance that took the same port keeps its own.
///
/// A destructor only runs where the value is dropped: not in a thread that never ends, nor when
/// the process is killed or leaves by `std::process::exit`. Then the file stays until the next
/// server on the same port replaces it; call [`ServerToken::remove_file`] on such an exit path.
#[derive(Debug)]
pub struct ServerToken {
    token: Token,
    file: Option<PathBuf>,
}

impl ServerToken {
    /// The token for the server on `listener`: `flag` (from [`super::take_token_flag`]) if given,
    /// else the app's environment variable ([`ChannelName::env_var`]), else a generated one written
    /// to the user's [`TokenDir`] under the listener's real port. A chosen token writes no file.
    /// An environment variable that holds an invalid token is an error, not a fallback; so is a
    /// listener that is not on loopback.
    pub fn establish(name: &ChannelName, listener: &TcpListener, flag: Option<Token>) -> std::io::Result<Self> {
        Self::establish_in(name, listener, flag, |var| std::env::var_os(var))
    }

    /// [`ServerToken::establish`] with the environment read through `var` (tests: never the
    /// process's own). Four parameters: the three of `establish` and the environment seam.
    pub(crate) fn establish_in(
        name: &ChannelName,
        listener: &TcpListener,
        flag: Option<Token>,
        var: impl Fn(&str) -> Option<OsString>,
    ) -> std::io::Result<Self> {
        let chosen = match flag {
            Some(token) => Some(token),
            None => {
                let env_var = name.env_var();
                parse_env_value(&env_var, var(&env_var)).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?
            }
        };
        Self::establish_with(listener, chosen, TokenDir::for_user_in(name, cfg!(windows), &var).as_ref())
    }

    /// [`ServerToken::establish`] with the chosen token and the folder given: `chosen` is used as
    /// is; with none, a generated token goes to `dir` (no `dir` is an error, so the app never runs
    /// with a token nobody can read). An app's own tests use this with [`TokenDir::at`] on a
    /// temporary folder: [`TokenDir::for_user`] reads `USERPROFILE`/`HOME`, the user's real ones.
    pub fn establish_with(listener: &TcpListener, chosen: Option<Token>, dir: Option<&TokenDir>) -> std::io::Result<Self> {
        Self::establish_at(listener.local_addr()?, chosen, dir)
    }

    /// [`ServerToken::establish_with`] for a listener bound at `at` (tests: an address no listener
    /// has).
    pub(crate) fn establish_at(at: SocketAddr, chosen: Option<Token>, dir: Option<&TokenDir>) -> std::io::Result<Self> {
        loopback_port(at)?;
        if let Some(token) = chosen {
            return Ok(Self { token, file: None });
        }
        let dir = dir.ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "no user folder for the control token"))?;
        let token = Token::generate()?;
        let file = dir.write_at(at, &token)?;
        Ok(Self { token, file: Some(file) })
    }

    pub fn token(&self) -> &Token {
        &self.token
    }

    /// The file the generated token was written to; `None` for a chosen token.
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }
}

impl ServerToken {
    /// Remove the file this token was written to, for an exit path that runs no destructor. Best
    /// effort: a file that is gone, a link, or holds another instance's token stays. The drop does
    /// the same; calling both is harmless.
    pub fn remove_file(&self) {
        let Some(path) = &self.file else { return };
        if read_token_file(path).is_ok_and(|on_disk| on_disk == self.token) {
            // Best effort: nothing to do about a file that cannot be removed on the way out.
            let _ = std::fs::remove_file(path);
        }
    }
}

impl Drop for ServerToken {
    fn drop(&mut self) {
        self.remove_file();
    }
}
