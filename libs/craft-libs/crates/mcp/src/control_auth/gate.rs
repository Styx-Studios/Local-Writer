//! The server side of the handshake.
//!
//! The accepting thread hands every new connection to [`Gate::admit`], which takes one of the
//! gate's own places for connections still waiting to authenticate (or answers [`super::BUSY`]
//! and closes). The connection's thread then calls [`Admitted::handshake`]: it reads the first
//! line within [`AuthLimits::timeout`] and at most [`super::MAX_AUTH_LINE`] bytes, answers it,
//! and gives the place back however it ends. Only an [`Authenticated`] connection reaches the
//! app, so a stranger never takes a place of the app's own connection limit, nor holds a thread
//! past the timeout.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use super::{BUSY, MAX_AUTH_LINE, Token, check_first_line, refused};

/// How the gate treats connections that have not authenticated yet, and the timeouts an
/// authenticated one is handed over with. [`Gate::with_limits`] reads zeros as documented on each
/// field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthLimits {
    /// How long a new connection may take to send its first line, in all (not per read). Zero is
    /// raised to 1 ms, and more than [`MAX_AUTH_TIMEOUT`] lowered to it.
    pub timeout: Duration,
    /// Connections waiting to authenticate at once; past this a new one is answered `busy`. Zero
    /// is raised to 1.
    pub max_pending: usize,
    /// How long a refused connection is drained, so the peer can read the refusal before the
    /// close. Zero: no drain; more than [`MAX_REFUSED_GRACE`] is lowered to it.
    pub refused_grace: Duration,
    /// The read timeout an authenticated connection is left with. `None` or `Some(ZERO)`: none.
    pub idle_timeout: Option<Duration>,
    /// The write timeout an authenticated connection is left with. `None` or `Some(ZERO)`: none.
    pub write_timeout: Option<Duration>,
}

/// The longest [`AuthLimits::timeout`]: a stranger never holds a waiting place longer.
pub const MAX_AUTH_TIMEOUT: Duration = Duration::from_secs(3600);
/// The longest [`AuthLimits::refused_grace`].
pub const MAX_REFUSED_GRACE: Duration = Duration::from_secs(10);

impl AuthLimits {
    /// These limits with the zeros read as each field documents.
    fn normalized(self) -> Self {
        let nonzero = |d: Option<Duration>| d.filter(|d| !d.is_zero());
        Self {
            timeout: self.timeout.clamp(Duration::from_millis(1), MAX_AUTH_TIMEOUT),
            max_pending: self.max_pending.max(1),
            refused_grace: self.refused_grace.min(MAX_REFUSED_GRACE),
            idle_timeout: nonzero(self.idle_timeout),
            write_timeout: nonzero(self.write_timeout),
        }
    }
}

impl Default for AuthLimits {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
            max_pending: 16,
            refused_grace: Duration::from_millis(250),
            idle_timeout: Some(Duration::from_secs(600)),
            write_timeout: Some(Duration::from_secs(30)),
        }
    }
}

/// Why a handshake failed. The peer was answered [`super::REFUSED`] and the connection closed in
/// every case but [`HandshakeError::Io`] (when the answer could not be written).
#[derive(Debug)]
pub enum HandshakeError {
    /// A first line that is not the `auth` request with the right token (wrong, missing, not
    /// JSON, another method).
    Refused,
    /// [`super::MAX_AUTH_LINE`] bytes without a newline.
    TooLong,
    /// No complete first line within [`AuthLimits::timeout`].
    TimedOut,
    /// The peer closed before a complete first line.
    Closed,
    /// The socket failed.
    Io(std::io::Error),
}

/// The server's half of the handshake, shared by the accepting thread and the connections.
#[derive(Debug, Clone)]
pub struct Gate {
    token: Arc<Token>,
    pending: Arc<AtomicUsize>,
    limits: AuthLimits,
}

impl Gate {
    /// A gate for `token` with [`AuthLimits::default`].
    pub fn new(token: Token) -> Self {
        Self::with_limits(token, AuthLimits::default())
    }

    pub fn with_limits(token: Token, limits: AuthLimits) -> Self {
        Self { token: Arc::new(token), pending: Arc::new(AtomicUsize::new(0)), limits: limits.normalized() }
    }

    /// The limits in force (zeros already read as [`AuthLimits`] documents).
    pub fn limits(&self) -> AuthLimits {
        self.limits
    }

    /// Connections waiting to authenticate now.
    pub fn pending(&self) -> usize {
        self.pending.load(Ordering::Acquire)
    }

    /// Take a place for `stream` among the connections waiting to authenticate. With every place
    /// taken the peer is answered [`super::BUSY`] (no id) and the connection closed: `None`.
    /// Call it on the accepting thread; it never reads and never waits on the peer.
    pub fn admit(&self, stream: TcpStream) -> Option<Admitted> {
        let max = self.limits.max_pending;
        if self.pending.try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < max).then_some(n + 1)).is_err() {
            // A fresh socket's send buffer is empty, so this short line never waits on the peer.
            // Best effort: the connection closes either way, and a peer gone already loses nothing.
            let mut stream = stream;
            let _ = stream.set_write_timeout(Some(self.limits.refused_grace.max(Duration::from_millis(1))));
            let _ = writeln!(stream, "{}", json!({"ok": false, "error": BUSY}));
            let _ = stream.shutdown(Shutdown::Write);
            return None;
        }
        let place = Place(Arc::clone(&self.pending));
        Some(Admitted { stream, place, token: Arc::clone(&self.token), limits: self.limits })
    }
}

/// A place among the waiting connections; dropping it gives the place back.
#[derive(Debug)]
struct Place(Arc<AtomicUsize>);

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A connection that holds a waiting place; [`Admitted::handshake`] it on its own thread.
#[derive(Debug)]
pub struct Admitted {
    stream: TcpStream,
    place: Place,
    token: Arc<Token>,
    limits: AuthLimits,
}

impl Admitted {
    /// Read and answer the first line. `Ok` once the peer sent the right token (it was answered
    /// `{"id":…,"ok":true,"result":{"authenticated":true}}`); `Err` after the refusal was sent and
    /// the connection closed. The waiting place is given back either way.
    pub fn handshake(self) -> Result<Authenticated, HandshakeError> {
        let Self { stream: mut writer, place, token, limits } = self;
        let read = writer.try_clone().map_err(HandshakeError::Io)?;
        let mut reader = BufReader::new(read);
        let deadline = Instant::now().checked_add(limits.timeout).unwrap_or_else(Instant::now);
        let verdict = match read_first_line(&mut reader, deadline) {
            Ok(line) => check_first_line(&line, &token).map_err(|_| HandshakeError::Refused),
            Err(e) => Err(e),
        };
        let result = match verdict {
            Ok(reply) => reader
                .get_ref()
                .set_read_timeout(limits.idle_timeout)
                .and_then(|()| writer.set_write_timeout(limits.write_timeout))
                .and_then(|()| writeln!(writer, "{reply}"))
                .map(|()| Authenticated { reader, writer })
                .map_err(HandshakeError::Io),
            Err(e) => {
                // The connection closes either way; a peer that can't read the reason loses nothing.
                let _ = writer.set_write_timeout(Some(limits.refused_grace.max(Duration::from_millis(1))));
                let _ = writeln!(writer, "{}", refused());
                close_politely(&writer, &mut reader, limits.refused_grace);
                Err(e)
            }
        };
        drop(place);
        result
    }
}

/// Read the first line, newline included, within `deadline` and [`MAX_AUTH_LINE`] bytes.
///
/// The timeout goes on the handle the reader reads (on Windows one set on the other handle of a
/// `try_clone` pair did not apply), and is shortened before every read, so a peer sending one byte
/// at a time can't stretch it.
fn read_first_line(reader: &mut BufReader<TcpStream>, deadline: Instant) -> Result<String, HandshakeError> {
    let mut line = Vec::new();
    while line.last() != Some(&b'\n') {
        if line.len() >= MAX_AUTH_LINE {
            return Err(HandshakeError::TooLong);
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(HandshakeError::TimedOut);
        }
        reader.get_ref().set_read_timeout(Some(left)).map_err(HandshakeError::Io)?;
        let buf = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err(HandshakeError::TimedOut),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(HandshakeError::Io(e)),
        };
        if buf.is_empty() {
            return Err(HandshakeError::Closed);
        }
        let room = MAX_AUTH_LINE - line.len();
        let take = buf.iter().take(room).position(|b| *b == b'\n').map_or(buf.len().min(room), |i| i + 1);
        line.extend_from_slice(&buf[..take]);
        reader.consume(take);
    }
    // Not UTF-8 is not JSON: the same refusal as any other wrong line.
    String::from_utf8(line).map_err(|_| HandshakeError::Refused)
}

/// Close after the refusal so the peer can still read it: send the FIN, then drain what the peer
/// had already sent (a request pipelined after the token) for up to `grace`, at most 64 KiB.
/// Closing with unread input would reset the connection and discard the refusal.
fn close_politely(out: &TcpStream, reader: &mut BufReader<TcpStream>, grace: Duration) {
    const MAX_DRAIN: usize = 64 << 10;
    if out.shutdown(Shutdown::Write).is_err() {
        return;
    }
    let until = Instant::now().checked_add(grace).unwrap_or_else(Instant::now);
    let mut sink = [0u8; 4 << 10];
    let mut drained = 0;
    while drained < MAX_DRAIN {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || reader.get_ref().set_read_timeout(Some(left)).is_err() {
            break;
        }
        match reader.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => drained += n,
        }
    }
}

/// A connection whose peer sent the right token. Read the requests through its reader: it may
/// already hold a request the peer sent in the same write as the token.
#[derive(Debug)]
pub struct Authenticated {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Authenticated {
    /// The buffered reading half and the writing half of the connection.
    pub fn into_parts(self) -> (BufReader<TcpStream>, TcpStream) {
        (self.reader, self.writer)
    }
}
