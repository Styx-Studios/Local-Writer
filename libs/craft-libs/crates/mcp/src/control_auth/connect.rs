//! The client side: where the token may go, and the handshake.
//!
//! The token goes to at most one address per connection, and only to loopback. A host name
//! (`localhost`) is only tried on the IPv4 loopback addresses it resolves to: the apps listen on
//! `127.0.0.1`, and anything else on the machine may listen on `[::1]` at the same port. `[::1]`
//! is tried only when the user wrote that literal.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use serde_json::Value;

use super::{REFUSED, Token, auth_line};

/// The addresses a client may send the token to for `addr` (`HOST:PORT`, as
/// [`crate::remote::normalize_addr`] gives it), in resolver order. An error when none is left.
pub fn loopback_candidates(addr: &str) -> std::io::Result<Vec<SocketAddr>> {
    let host = addr.rsplit_once(':').map_or(addr, |(host, _)| host);
    let literal = host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>().is_ok();
    let resolved: Vec<SocketAddr> = addr.to_socket_addrs()?.collect();
    let kept = filter_candidates(literal, resolved.iter().copied());
    if !kept.is_empty() {
        return Ok(kept);
    }
    let why = match resolved.iter().find(|sa| !sa.ip().is_loopback()) {
        Some(sa) => format!("{addr}: the control channel is loopback only, not {}", sa.ip()),
        None if resolved.is_empty() => format!("cannot resolve {addr}"),
        None => format!("{addr}: a host name is only tried on IPv4 loopback, where the apps listen; use 127.0.0.1"),
    };
    Err(std::io::Error::new(ErrorKind::PermissionDenied, why))
}

/// The resolved addresses that may get the token: loopback only, and IPv4 only unless the user
/// wrote an IP literal (`literal`).
pub(crate) fn filter_candidates(literal: bool, resolved: impl IntoIterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    resolved.into_iter().filter(|sa| sa.ip().is_loopback() && (literal || sa.is_ipv4())).collect()
}

/// The first of `addrs` that `connect` reaches, skipping (without connecting) any address that
/// isn't loopback. Only the connection is tried here, never the token: a failed connection moves
/// on to the next address, and the error of the last attempt is the one returned.
pub fn connect_first<T>(
    label: &str,
    addrs: impl IntoIterator<Item = SocketAddr>,
    mut connect: impl FnMut(&SocketAddr) -> std::io::Result<T>,
) -> std::io::Result<T> {
    let mut tried = None;
    let mut skipped = None;
    for sa in addrs {
        if !sa.ip().is_loopback() {
            skipped.get_or_insert_with(|| {
                std::io::Error::new(ErrorKind::PermissionDenied, format!("{label}: the control channel is loopback only, not {}", sa.ip()))
            });
            continue;
        }
        match connect(&sa) {
            Ok(conn) => return Ok(conn),
            Err(e) => tried = Some(e),
        }
    }
    Err(tried.or(skipped).unwrap_or_else(|| std::io::Error::new(ErrorKind::NotFound, format!("cannot resolve {label}"))))
}

/// Connect to the first of `addrs` that answers ([`connect_first`]), then run `handshake` on that
/// one connection only: a handshake that fails ends here, so the token is written to at most one
/// address.
pub(crate) fn authenticate_first<C>(
    label: &str,
    addrs: impl IntoIterator<Item = SocketAddr>,
    connect: impl FnMut(&SocketAddr) -> std::io::Result<C>,
    handshake: impl FnOnce(&mut C) -> std::io::Result<()>,
) -> std::io::Result<C> {
    let mut conn = connect_first(label, addrs, connect)?;
    handshake(&mut conn)?;
    Ok(conn)
}

/// The timeouts of one authenticated connection.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Dial {
    pub(crate) connect_timeout: Duration,
    pub(crate) handshake_timeout: Duration,
    /// The read timeout the connection is left with once authenticated.
    pub(crate) reply_timeout: Duration,
}

/// A connection to the first of `addrs` that answers, which has sent `token` and had it accepted.
/// The handshake runs outside the connection attempt ([`authenticate_first`]): a refused token is
/// never sent on to the next address.
pub(crate) fn authenticated_connection(
    label: &str,
    addrs: Vec<SocketAddr>,
    token: &Token,
    dial: Dial,
) -> std::io::Result<(BufReader<TcpStream>, TcpStream)> {
    authenticate_first(
        label,
        addrs,
        |sa| {
            let stream = TcpStream::connect_timeout(sa, dial.connect_timeout)?;
            stream.set_nodelay(true)?;
            Ok((BufReader::new(stream.try_clone()?), stream))
        },
        |conn| {
            client_handshake(conn, token, dial.handshake_timeout)?;
            conn.0.get_ref().set_read_timeout(Some(dial.reply_timeout))
        },
    )
}

/// Send the `auth` line on a fresh connection and read the app's answer within `timeout`.
///
/// A refused token is [`ErrorKind::PermissionDenied`]. A server with every waiting place taken
/// answers [`super::BUSY`]; one that closes or resets before answering is reported the same way
/// ([`ErrorKind::ResourceBusy`]): the app is busy, or the port is not the app's.
pub(crate) fn client_handshake(conn: &mut (BufReader<TcpStream>, TcpStream), token: &Token, timeout: Duration) -> std::io::Result<()> {
    let (reader, writer) = conn;
    let mut reply = String::new();
    let sent = writer
        .write_all(format!("{}\n", auth_line(0, token)).as_bytes())
        .and_then(|()| writer.flush())
        .and_then(|()| reader.get_ref().set_read_timeout(Some(timeout)))
        .and_then(|()| Read::take(&mut *reader, 64 * 1024).read_line(&mut reply));
    match sent {
        Ok(0) => return Err(busy("closed the connection")),
        Ok(_) => {}
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset | ErrorKind::BrokenPipe) => {
            return Err(busy(&format!("dropped the connection ({e})")));
        }
        Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => {
            return Err(std::io::Error::new(
                ErrorKind::TimedOut,
                format!("the port took the connection but did not answer the token within {timeout:?} (is it the app's control port?)"),
            ));
        }
        Err(e) => return Err(e),
    }
    let answer = serde_json::from_str::<Value>(reply.trim()).ok();
    if answer.as_ref().and_then(|v| v.get("ok")).and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    match answer.as_ref().and_then(|v| v.get("error")).and_then(Value::as_str) {
        Some(REFUSED) => Err(std::io::Error::new(
            ErrorKind::PermissionDenied,
            "the app refused the control token (is the token variable or the app's token file for this port out of date?)",
        )),
        Some(e) if e.starts_with("busy") => Err(std::io::Error::new(ErrorKind::ResourceBusy, format!("the app answered: {e}"))),
        Some(e) => Err(std::io::Error::other(format!("the app did not accept the connection: {e}"))),
        None => Err(std::io::Error::new(ErrorKind::InvalidData, "the answer to the token is not a control reply")),
    }
}

/// The port took the connection and dropped it before answering the token.
fn busy(what: &str) -> std::io::Error {
    std::io::Error::new(
        ErrorKind::ResourceBusy,
        format!("the port {what} before answering the token: the app is busy, or this is not its control port"),
    )
}
