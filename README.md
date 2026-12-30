<p align="center">
  <img src="assets/app-icon/hicolor/256x256/apps/com.local.localwriter.png" width="96" height="96" alt="Local Writer icon">
</p>

<h1 align="center">Local Writer</h1>

<p align="center">
  A word processor for Windows and Linux that reads and writes .docx. Works offline, needs no account, written in Rust.<br>
  <a href="https://github.com/Styx-Studios/Local-Writer/releases/latest">Download</a> ·
  <a href="ROADMAP.md">Roadmap and status</a> ·
  <a href="#where-it-comes-from">Where it comes from</a> ·
  <a href="#how-it-is-made">How it is made</a>
</p>

<!-- README-SHOT: a real document open in the current shell; dark and light -->

## What it does

- A familiar workflow: the ribbon, styles with a live gallery, lists, tables, references, track
  changes and comments, and mail merge.
- Opens and saves `.docx`, and also `.odt`, `.rtf`, `.html`, `.md` (its pictures are saved in a folder beside
  it), `.tex` (LaTeX) and `.txt`;
  opens legacy 97-2003 `.doc`.
- Exports PDF with real, selectable text, links and bookmarks. Prints.
- Spelling and grammar checks that work offline.
- An optional AI assistant with your own provider: it reads the document and, when you ask, rewrites
  it, or just the selected passage, with real formatting as one undo step, and tells you when it did
  not change anything.
- Runs the same commands from the command line, or lets an AI agent drive the open app over MCP
  ([docs/mcp.md](docs/mcp.md)).

What works well, what is weak and what is planned is in the [roadmap](ROADMAP.md).

### Keyboard only and screen readers

`Tab` and `Shift+Tab` walk every control of each screen and dialog, and `Space` or `Enter` activates the focused
one; a test walks them on every change, so a control that Tab cannot reach fails the build. Controls announce a
name and a role to screen readers through AccessKit (UI Automation on Windows, AT-SPI on Linux). We have not yet
run the app end to end with NVDA, Narrator or Orca: if something reads wrong or cannot be reached, please open an
issue.

Two places differ, on purpose. In the document, `Tab` types a tab (or indents) like in any word processor, so
the test lifts that one lock to walk the rest of the screen; `F6` and `Shift+F6` move the keyboard from the
document through the open panes and back, and `Alt` shows the ribbon's key tips. The document text and the
caret are exposed to screen readers as text, not only painted. The title-bar close box of a dialog takes no
`Tab` stop (`Esc` closes the dialog), and the box that records a shortcut in Customize Keyboard keeps `Tab` for
the shortcut, so the controls after it are not walked by the test.

## Download

Windows 10 version 1709 or later, 64-bit: `.msi` installer for all users (needs admin), `-user` `.msi`
installer for your account only (no admin), or portable `.zip`. Without a graphics card that DirectX 12 or
OpenGL can use, the processor draws the window, more slowly; if nothing can draw it, the app says so and
does not open. Linux (x86_64): `.AppImage`, `.deb`, `.rpm`, Arch
`.pkg.tar.zst` or `.tar.gz`, and the command-line tool on its own. All in
[Releases](https://github.com/Styx-Studios/Local-Writer/releases/latest). macOS is not published.

Each release has a `SHA256SUMS.txt` with the SHA-256 of every file. To check a download, compare
its hash with the file's line there (`sha256sum <file>` on Linux, `Get-FileHash <file>` in
PowerShell). The in-app updater makes the same check and refuses a file that doesn't match.

## Network and privacy

- Your documents never leave the computer.
- On start, the app asks GitHub if a newer version exists. If you accept an update, it downloads it
  from this repository's releases. "Check for updates at startup" in File › Options turns the check
  off.
- The AI assistant does nothing until you add a provider and your own key (any OpenAI-compatible
  service, or a local server such as llama.cpp or Ollama). The text you send goes only to that
  provider.
- No account, analytics or crash reporting.

## Where it comes from

Local Writer is a fork of [WordCraft](https://github.com/storytold/wordcraft) by
[ArtCraft](https://getartcraft.com), licensed MIT or Apache-2.0. The document model, the layout
engine and the `.docx` reader and writer are their work, and so is the decision to write it all in
Rust.

**Why a fork.** We wanted a set of desktop apps that look and behave the same, update the same way,
and follow our own priorities: Windows and Linux first, files that stay local, AI only with your own
key, and agents able to drive every app. A fork lets us decide that without asking the upstream to
change direction.

**What changed here:** name, icon and app identifiers (the app was called Local Word before); the
shell shared by all Local apps (command palette, Automatic/Light/Dark themes, the AI panel, the
update card); our own updater, which checks each download against its SHA-256, and our own release
pipeline; live automation through `craft-mcp`, shared by every Local app.

**What we still take from upstream:** bug fixes that matter to us (crashes, data loss, security,
file compatibility), reviewed one by one and adapted. Each sync is recorded in
[docs/UPSTREAM-SYNC.md](docs/UPSTREAM-SYNC.md).

## How it is made

Local Writer follows the same rules as every Local app: local files and no account, Rust only
(including the UI and the cryptography), one self-contained repository per app, forks with selective
sync, governed dependencies, releases built from a tag, optional AI with your own provider, and MCP
so agents can use the app. Most of the code is written by AI coding agents from written plans,
reviewed by the maintainer and held to the same checks and CI. The reasons for each decision:
[How we make the Local apps](https://github.com/Styx-Studios/.github/blob/main/profile/README.md#how-we-make-the-local-apps).

## Build from source

Rust 1.95 or newer.

```sh
git clone https://github.com/Styx-Studios/Local-Writer
cd Local-Writer
cargo run --release -p localwriter     # the app
cargo xtask ci                         # all local checks
```

How the code is organized: [docs/architecture.md](docs/architecture.md).

## The Local apps

[Local Writer](https://github.com/Styx-Studios/Local-Writer) ·
[Local Sheets](https://github.com/Styx-Studios/Local-Sheets) ·
[Local Slides](https://github.com/Styx-Studios/Local-Slides) ·
[Local PDF](https://github.com/Styx-Studios/Local-PDF) ·
[Local Keys](https://github.com/Styx-Studios/Local-Keys) ·
[Local Image](https://github.com/Styx-Studios/Local-Image) ·
[Local Photo](https://github.com/Styx-Studios/Local-Photo) ·
[Local Raster](https://github.com/Styx-Studios/Local-Raster) ·
[Local Vector](https://github.com/Styx-Studios/Local-Vector) ·
[Local Player](https://github.com/Styx-Studios/Local-Player) ·
[Local Sound](https://github.com/Styx-Studios/Local-Sound) ·
[Local Notebook](https://github.com/Styx-Studios/Local-Notebook) ·
[Local Mind](https://github.com/Styx-Studios/Local-Mindmap) ·
[Local Agenda](https://github.com/Styx-Studios/Local-Agenda) ·
[Local Utils](https://github.com/Styx-Studios/Local-Utils)

## License and credits

MIT or Apache-2.0, at your option ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE),
[NOTICE](NOTICE)). The original WordCraft authors' credits, and every bundled font, icon and image
with its license, are in [ATTRIBUTION.md](ATTRIBUTION.md).

The English spelling dictionary and hyphenation come from Grady Ward's public-domain Moby
Hyphenator II word list. Portuguese spelling uses VERO and Spanish RLA-ES, both bundled; Polish,
Russian, Czech, Italian, Croatian, Turkish and Indonesian read the Hunspell dictionary installed on
the system ([docs/spelling-dictionaries.md](docs/spelling-dictionaries.md)). Polish hyphenation uses the TeX
patterns by Hanna Kołodziejska, Bogusław Jackowski and Marek Ryćko (MIT option). The sample
documents and templates are original text written for Local Writer.
