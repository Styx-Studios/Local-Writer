# craft-mcp

The MCP plumbing of the Craft apps, shared so a second app is agent-native in a day instead of a
sprint.

The apps are agent-native: each exposes what it can do as **commands** (id, label, parameter
description, enabled state), and an agent drives it through a [Model
Context Protocol](https://modelcontextprotocol.io) server on stdio. This crate holds the part that
is the same in every app:

| module | what it is |
|---|---|
| `jsonrpc` | Newline-delimited JSON-RPC 2.0 framing, the MCP revisions this crate speaks, the bounded line reader. |
| `server` | `Server<H>` over stdio in front of a `Handler` the app implements (its tools, resources, prompts and the calls that run them). |
| `script` | `run --script job.json`: a JSON array or JSON Lines of steps, and the `"$N.path"` references between them. |
| `automation` | The `--automation-read-root` / `--automation-write-root` flags and the containment check they promise. |
| `control_auth` | The token every connection to an app's control channel sends first: the server's handshake (`Gate`), the per-port token file (`ServerToken`, `TokenDir`), the client's lookup (`TokenSource`) and the `--control-token` flag. |
| `remote` | The bridge to a running app over its loopback JSON control channel (`mcp --connect PORT`), with or without the token. |

The app still owns its commands, document model, renders and control channel (this crate gives
it the channel's authentication). This crate never
draws anything and keeps no state beyond one server's connection.

## Adopting it in an app

1. Vendor this crate at `libs/craft-libs/crates/mcp` (see the suite's `local-libs` protocol) and
   add it to the root `Cargo.toml`:
   ```toml
   craft-mcp = { path = "libs/craft-libs/crates/mcp/" }
   ```
2. Implement `Handler` over what the app already has. `call_tool` is the only required method;
   the tool schemas are the app's own (`tools()` returns them as MCP wants them).
3. Serve it from the app's CLI:
   ```rust
   let mut server = craft_mcp::Server::new(my_handler);
   server.serve(std::io::stdin().lock(), std::io::stdout().lock())?;
   ```
4. Take the same flags as the rest of the suite:
   ```rust
   let (roots, rest) = craft_mcp::automation::RootFlags::take(&args)?;
   ```
5. Read a batch or a job with `script::parse_commands` and substitute `"$N"` with `script::resolve`.
6. Document the server in the app's `docs/mcp.md` and point an MCP client at it; the same client
   configuration shape works for every app of the suite.

`Local Vector` (`local-vector`) is the reference implementation: its `crates/mcp` shows the full
surface (commands, resources, prompts, completion, progress and cancellation) on top of the
same ideas. Its engine already enforces the automation roots process-wide, so it uses
`RootFlags` only to read the command line the same way; an app without that uses `Roots` too.

## Flags (the suite contract)

```text
--automation-read-root DIR   (repeatable; --flag=DIR also works)
--automation-write-root DIR
```

- A path inside any of its kind's folders is allowed; `--root` itself counts as inside.
- A kind left out grants none of its access: read roots grant no writes, write roots grant no reads.
- The folders must exist when given; links are followed; a Windows device name (`NUL`) or an
  alternate data stream (`x.svg:evil`) is refused.
- `mcp --connect PORT` takes a bare port (loopback), `HOST:PORT`, or `localhost:PORT`; a host that
  isn't loopback is refused.
- A loopback port is **not authentication**: anything on the machine, and a web page posting to
  `127.0.0.1`, reaches it. A control channel that can write files or run commands requires a token
  (below).

## Authenticated control channel (`control_auth`)

The first line of every connection is
`{"id":…,"method":"auth","params":{"token":"…"}}`. The right token is answered
`{"id":…,"ok":true,"result":{"authenticated":true}}`; anything else (a wrong or missing token, a
line that is not JSON, another method, more than 4096 bytes before the newline, no complete line
within 10 s) gets `{"ok":false,"error":"authentication required"}` and the connection is closed
before anything it sent runs. This is the wire format Local Sheets and Local Slides already speak.

- **The token** (`Token`) has at least 16 bytes and no control characters; a generated one is
  256 random bits from the operating system (`getrandom`), as 64 hex characters. `Debug` never
  shows it (nor does that of `TokenSource`), and `==` compares in constant time.
- **Where it comes from** (`ServerToken::establish`): `--control-token VALUE` (`take_token_flag`:
  a missing value, a value starting with `--`, a short one or the flag twice is an error, and
  the message never repeats the value), else the app's variable (`<APP>_CONTROL_TOKEN`, from
  `ChannelName`; an invalid one is an error), else a generated one written to the user's folder:
  `%USERPROFILE%\.<app>` on Windows, `$XDG_RUNTIME_DIR/<app>` or `~/.cache/<app>` elsewhere
  (0700, file 0600), file `control-<port>.token`. The port is the one the listener really has, so
  `--control 0` writes a file the client finds; a listener that is not on loopback is refused. A
  folder or file that is a link (a junction too) is refused for writing and reading; a leftover
  file is replaced, never reused. A chosen token writes no file.
- **The file's life**: the app keeps the `ServerToken` in its own state, which the main thread
  drops on the way out, and gives the `Gate` a clone of the token. Dropping it removes the file,
  unless another instance has since rewritten it. A destructor never runs in a thread that never
  ends (the accept loop), nor when the process is killed or leaves by `std::process::exit`: there
  the file stays until the next server on the same port replaces it, and an exit path that skips
  destructors calls `ServerToken::remove_file` first.
- **Waiting connections** have a pool of their own (`AuthLimits::max_pending`, 16): past it a new
  connection is answered `{"ok":false,"error":"busy: too many connections waiting to authenticate"}`
  and closed. They never take a place of the app's own connection limit, and none holds a thread
  past `AuthLimits::timeout` (a total, not per read; at most `MAX_AUTH_TIMEOUT`, one hour). An authenticated connection is handed over
  with `idle_timeout` (600 s) as its read timeout, set on `reader.get_ref()` (on Windows a timeout
  set on the other handle of a `try_clone` pair does not apply to the reader), and
  `write_timeout` (30 s).
- **The app still owns** its line limit after the token, its limit of authenticated connections,
  and its request loop.
- **The client** (`TokenSource::for_app`) reads the file the user named, else the variable (read
  once, when the source is made), else the file for the port (read again at every reconnection,
  so a restarted app's new token is found). The token is only sent to loopback, and a
  host name (`localhost`) only to its IPv4 loopback addresses: the apps listen on `127.0.0.1`,
  and anything on the machine may listen on `[::1]` at the same port (`[::1]` is tried when
  written as such). A failed connection moves on to the next address; the token is written on the
  first connection made and nowhere else.
- **Tests of an app** use `ServerToken::establish_with` and
  `TokenSource::Lookup(Lookup::files_only(&name, Some(dir)))` with `TokenDir::at` on a temporary
  folder: `TokenDir::for_user` reads `USERPROFILE`/`HOME`, the user's real ones (the suite's
  window-test script does not change `USERPROFILE`), and `Lookup::for_app` reads the machine's
  `<APP>_CONTROL_TOKEN`.

The server, in the app (one thread per admitted connection; the app keeps its own limit for
authenticated ones):

```rust
use craft_mcp::control_auth::{ChannelName, Gate, ServerToken, take_token_flag};

let (flag, args) = take_token_flag(std::env::args().skip(1).collect())?;
let name = ChannelName::new("localsheets")?;
let listener = std::net::TcpListener::bind(("127.0.0.1", port))?;
// Kept in the app's state (here: `main`'s), dropped by the main thread on the way out, which
// removes the file. Not moved into the accept thread: that thread never ends.
let token = ServerToken::establish(&name, &listener, flag)?;
if let Some(file) = token.file() {
    eprintln!("localsheets: control token in {}", file.display()); // never the token itself
}
let gate = Gate::new(token.token().clone());
std::thread::spawn(move || {
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            // Out of sockets or handles: wait instead of spinning on the error.
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        };
        let Some(admitted) = gate.admit(stream) else { continue }; // answered `busy`
        std::thread::spawn(move || {
            let Ok(conn) = admitted.handshake() else { return }; // refused and closed
            let (reader, writer) = conn.into_parts();
            serve_requests(reader, writer); // the app's own loop and limits
        });
    }
});
run_the_app(); // returns when the window closes; then `token` is dropped and its file goes
// An exit path that skips destructors (`std::process::exit`) calls `token.remove_file()` first.
```

The client (`mcp --connect PORT`, a CLI):

```rust
use craft_mcp::control_auth::{ChannelName, TokenSource};
use craft_mcp::remote::{Remote, normalize_addr};

let name = ChannelName::new("localsheets")?;
let addr = normalize_addr(&connect)?;
let mut app = Remote::lazy_authenticated(&addr, TokenSource::for_app(&name, token_file));
let state = app.call("document.inspect", serde_json::json!({}))?;
```

## Deliberate limits

- The stdio server is single-threaded: one request at a time, answered before the next line is
  read. No cancellation, no progress notifications, no "busy" replies. An app that needs those
  grows them on top (Local Vector's own server is the worked example); a new app should not need
  them on day one.
- `script::resolve` binds at most 256 MiB of copied values per step and walks at most 64 levels
  deep; `parse_commands` takes at most 100 000 steps and `read_source` 64 MiB of text. Scripts are
  untrusted input.

## Provenance and licence

Adapted from **`storytold/vectorcraft`** (`crates/mcp`, `docs/mcp.md`, `docs/control-protocol.md`)
and **`storytold/wordcraft`** (the `mcp --connect` bridge and `run --script`), both
`MIT OR Apache-2.0`. What changed: the app-specific tools, resources, prompts, cancellation and
progress were left behind; the protocol framing, the automation-root containment and the step
references are theirs. `script::resolve` and its tests are Local Vector's
`crates/engine/src/steps.rs`, which is itself vectorcraft's, moved here so every app shares one
implementation.

This crate is `MIT OR Apache-2.0`, as the rest of the suite. The vendored copy is the mirror; the
source of truth is the suite's `local-libs` repository (`crates/mcp`), replicated by `sync.ps1`.
