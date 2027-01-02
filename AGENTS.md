# AGENTS.md — Local Writer

Independent fork of wordcraft (ArtCraft), rebranded for João's Local suite.
Pure Rust + egui. No account, no telemetry, no dependency on third-party servers.

## How work reaches `main` (common to every Local app)

This repository is one of the Local apps. The suite-wide rules live in the maintainer's private
`dev-notes` repository (`AGENTS.md`, `MEMORY.md`, `docs/git-protocol.md`, `docs/planos/padrao-craft.md`).
**If you are an agent and that repository is not on this machine, stop and ask the maintainer before
changing anything:** the rules below are the summary, not the whole.

- **Never in the main checkout.** Work in a worktree `<root>/worktree-claude/<repo>-<topic>` on a
  branch `claude/<topic>`, created from an up-to-date `origin/main`; push the branch. The main
  checkout stays clean on `main`. Nothing is committed directly to `main`.
- **Commits:** in Portuguese, one intent per commit, no `Co-Authored-By`. Everything published in the
  repository (README, ROADMAP, docs, code comments, this file) is in English.
- **Local gate before every push:** `cargo xtask ci` (format, clippy with `-D warnings`, build, unit
  and kittest tests, the app's own checks, `cargo deny`, the `local-libs` mirror check). Never
  `cargo fmt --all`: it reformats the vendored code in `libs/`. Changed `packaging/`? The gate still
  runs: tests read the `.wxs`, `.desktop` and metainfo files.
- **Release only through `release.sh`** (`Styx-Studios-Crates/scripts/release.sh <app> <branch> <X.Y.Z>`
  in `dev-notes`): it merges the green branch, bumps the version, waits for CI on `main` and pushes
  the tag; GitHub Actions builds and publishes. Never create a tag or a release by hand. Changes that
  do not alter the binary (docs, this file, README, workflows, `deny.toml`) need no release: open a
  pull request from the `claude/<topic>` branch, wait for green CI and merge it; no version bump, no tag.
- **Delivery standard** for code and UI:
  - a clean-context review of each unit before the next one;
  - a test that fails without the change for every bug, and a test for every new function;
    `cargo test` never reads or writes the user's real settings, files or AI connections;
  - UI: a visual pass in light and dark, at the window's minimum width and at about 1100 px, using
    mouse **and** keyboard;
  - accessibility: every new or touched control has a name, the right role and works from the
    keyboard (visible focus, Tab order, Enter/Space, Esc), with an automatic kittest check on the
    AccessKit tree;
  - docs that the change made false (README, ROADMAP, this file) fixed in the same change.
- **Dependencies:** every added, removed or updated dependency needs the committed `Cargo.lock` and a
  line in the suite's dependency inventory (kept in a private repository of the organization). No git dependencies.
- **Shared code** (`craft-update`, `craft-mcp`, `craft-ai-ui`, `craft-icons`, `craft-palette` under
  `libs/craft-libs/crates/`, the fonts under `assets/craft-fonts/`, and `libs/local-ai/` where the app
  has it): these are mirrors of `Styx-Studios/local-libs` and `Styx-Studios/local-ai`. Change them at
  the source and sync; `scripts/check-mirror.sh` fails otherwise.
- **Secrets:** never read, copy or print keys, keystores, passphrases or `.env` files.

## Rules
- **No git sources:** no dependency may point to `git+` (CI checks this).
  Everything comes from crates.io (pinned by the lock) or from `libs/` (vendored forks at the
  exact revs the upstream pins).
- **Disk:** on the maintainer's workstation the `target/` policy of `dev-notes` (`MEMORY.md` §4) applies; elsewhere, `cargo clean` when done.

## Structure
- `crates/` — engine and modules (`localwriter-*`)
- `apps/localwriter` — desktop app; `apps/localwriter-cli` — CLI/MCP
- `apps/localwriter/src/legacy.rs` — what the Local Word → Local Writer rename left behind (the app was called Local Word,
  id `localoffice`): at startup it moves the old-name folders (preferences, updater data and cache, AI
  connections, portable), once and without overwriting, copies the keychain keys once (a marker beside the connections file; without a destination, so `local-ai` sends them only to the preset of the connection's own provider until retyped) and reads `LOCALOFFICE_*` where `LOCALWRITER_*`
  is not set. None of this is deleted: the old stays behind. The MSI keeps UpgradeCode and GUIDs; the old ProgIds leave
  with the old product (MajorUpgrade) and the `LocalWriter.*` ones come in
- `libs/` — vendored forks: `craft-libs` (b926b5c), `egui` (079906a), `winit` (3fd7ae6),
  `winprint.rs` (f084d35) and `winprint-gdi` (417ac3c - craft-libs pins two revs of
  winprint.rs; gdi only exists in the old rev), `local-ai` (BYOK — API key/config;
  source in `C:\Dev\Styx-Studios-Crates\local-ai`)
- `i18n/locales/` — translation catalogs (common.tsv + localwriter.tsv per locale,
  from craft-i18n @ 9205108), embedded by `crates/ui-egui/build.rs`
- `assets/craft-fonts/` — CJK/Arabic/etc. fonts (craft-fonts @ b076417, build input
  `CRAFT_FONTS_DIR`)
- `packaging/` — Windows (WiX/MSI), Linux (AppImage/deb/rpm/FHS tar with `install.sh`), Arch (PKGBUILD), macOS
- `xtask/` — build/CI tasks (`cargo xtask ci`, `fmt`)
- `scripts/check-mirror.sh` — checks the crates and assets (`craft-fonts`) mirrored from `local-libs` against the source (CI and `xtask ci`)

## Opening the window (`apps/localwriter/src/main.rs`)
- **The first statement of `main` answers the OpenGL probe**, and nothing may come before it: the copy of the app that
  tries the driver runs `main` down to there. A unit test checks the source, and `tests/it/opengl_probe_copy.rs` runs the
  copy (only once the source has passed). Then the command line (`args.rs`): what only prints or is refused (an unknown
  option, named without what is stuck to it, code 2) ends before any folder is moved, any dictionary written or any log
  opened; `tests/it` holds it to that in a profile of its own. After `--` everything is a file.
- **`craft_platform::graphics::Launch`** opens the window: on Windows it chooses the backends (DirectX 12 with the system's
  own shader compiler; OpenGL only where DirectX 12 has no usable GPU and the driver loads in a copy; `WGPU_BACKEND` decides
  alone) and starts a second time when the first finds no graphics. When nothing opens it says so in the language of
  the preferences (`language.rs`; on stderr with `--control`), the exit code is not 0, and `logs/graphics.log` in the settings
  folder has the record. The app's own is `indirect_validation.rs` alone (macOS on Intel).
- **Preferences** (`prefs.rs`) are merged into `ui.json` a few seconds after they change, when the session of the system
  ends and at exit, always under the file's lock and through a temporary file: another window's changes are kept.
- **No test reaches the system of whoever runs it**: an app is made without the network, the AI connections and the
  voice, and only `main` calls `WordApp::use_system` (`crates/ui-egui/src/system.rs`). `system_tests.rs` reads the sources
  and lists the files that may name each way to the system. A `Session` made by itself has no voice either.

## Who a key is for (`crates/ui-egui/src/answer_keys.rs`)
- **One answer per key press.** Every dialog, question and list says it is up (`answer_keys::asking`, `list_open`), and only the
  one on top gets `Enter` (`enter`) and `Escape` (`escape`). A key held since before it came up does not answer it. A new
  dialog uses `dialogs.rs`'s `default_key_pressed` and `cancel_key_pressed`, never `key_pressed` on its own.
- **`keys::document_hears`** is the one place that says whether the page and the shortcuts hear the keyboard: not behind a
  dialog, a question or the update card. An open menu keeps what is typed, Delete and the arrows from the page, and a
  shortcut puts it away and runs (`menu_keeps_keys`). `file.*` and what needs no document also run from the File page.
- **A dialog takes the keyboard as it opens** (its first control), but for Find and Replace, which shares it with the page:
  the shortcuts work beside it unless one of its controls has the keyboard. `give_the_keyboard` does it and takes it from the page
  in the same pass, so a key typed right then is the dialog's. A number that gets it so is all selected.
  A question refused (a wrong password) gives the keyboard back to its field.
- **A popup with a field draws once more after the press outside that closes it**, with the keyboard already taken from the field,
  so what was typed goes in, whichever button it was (`widgets.rs`, `collapsed_group`). The groups of the ribbon don't fold or unfold
  while one of their fields has the keyboard, whatever the window's width does (`ribbon_fit::keep`).
- **A length field is `DragValue::length(points, unit)`** (`options.rs`): its limits are in points, whatever the interface unit is, and hold
  for what is typed or dragged. A length the document already has outside them stays: egui clamps it by default and calls that a
  change, so showing the field would edit the document. `length_tests.rs` goes through every unit.
  A `Slider` with steps or fixed decimals does the same with the number it rounds: over a value of the document or of the settings it
  takes `.clamping(SliderClamping::Edits)`.
- **What is being typed, dragged or picked in a field is kept under `dialogs::in_this_window(ctx, …)`**, not a bare `Id::unique`: egui's
  memory is one for all windows, and another one that shows the same field would erase it or take it. A bare one is for what the
  windows share (textures, measured widths, the recent colors) and for an id that names its document (`comment_reply_open`). The
  drafts of the Options page (`options.rs`) are still under bare ones.
- **A text that goes into the document as its field loses the keyboard is kept with the place it is for** (`field_drafts.rs`):
  `typed_in` before the field is drawn, `typed_in_field` after. Never in egui's memory alone, nor delivered only by `lost_focus`: a
  press on the page selects something else at once, egui takes the keyboard from the field as the button comes up, and by then the
  field is another object's or is not drawn. A text goes to its place, selected or not, as its field loses the keyboard or is no longer
  drawn, and before a close, a save and the copy at the end of the session. One nobody types in for 10 seconds goes too, for the recovery
  copy, in the same step to undo; a number does not, as half of one is another size. While it waits, the document counts as changed.
  `Esc` puts back what was there, with no step left. A text the document refuses stays in its field, is offered again
  by the next Enter there, by a save and by a close, and is told in the question about closing, where Save lets go of it. A new field of this kind is a new
  `Place`. The boxes of the ribbon that apply with Enter alone (font, size, record number) are not of this kind: left without Enter, they
  go back to what the document has.
- **Nothing changes a document before it has what is typed in its fields**: a place is a position, and another change moves it.
  `WordApp::execute` gives it before every command (Undo, Repeat and macros are `.pure()` and still change the document, so there is no list
  of which). What goes to the `Session` without `execute` calls `give_typed` itself, and `every_way_around_execute_is_known` fails when
  a new one appears. The draft also keeps the `rev` it was typed over: with another one it is not written, and the status bar shows the text.
- **What refuses a close and what asks about it are one function**, `WordApp::unsaved`: with two, a document that one counts and the other
  does not can't be closed, and nothing says why. A command the question held back goes on by `go_on` or `go_on_saved`, never by
  `execute_user`: they say over the page why it did not run. A field for a number is disabled with its command (`widgets::enabled`).
- **Whether a field still has the keyboard is `widgets::keeps_keyboard`**, never `Response::has_focus`: that one is false while another
  window of the system is in front, and a draft dropped then is a text lost. In a test with windows, `focus(id)` tells the one that had
  the focus that it lost it, as the system does.
- **Every way out of the app goes through `WordApp::quit`** (File › Exit, the X, `Alt+F4`): it waits for the field being typed, also
  in another window. `ask_before_quit` alone skips that.
- **The shortcuts about files work with the keyboard in a text field** (`keys::field_shortcuts`): the field gives its text first, then the
  command runs and the field has the keyboard back, also when what it brought up (the print page, "Save changes?", the list of files) is
  given up (`Begun::from`, `back_to_the_field`); Find and Replace, whose place the question takes, comes back too. The rest are the field's,
  but for the ones egui erases with (`Ctrl+W`, `Ctrl+U`, `Ctrl+H`, `Ctrl+K`), which do that on a Mac alone. Over a dialog that only shows
  something (`closing::holds` says which) `Ctrl+W` closes as the window's button does; over the others it says why the document stays. A
  save by its shortcut does not send the reply being typed (`CommentDrafts::replying`, with the window of its field): it stays a draft in
  its field, in the recovery copy and in what a close asks about.
- **Search (`Alt+Q`)** lists a command's whole name first, then what can run now, then the rest (`commands_for`); accents don't count.
- **Files with a password opened together are asked about one after the other** (`locked_files`), one at a time in the whole app,
  whichever window asks. A file leaves the queue when it is answered (`password_answered`): "Save changes?", another dialog or the
  end of the window that asked only delay its question.
- **`Ctrl+V` comes one way or the other, never both** (the egui fork's S5): as `Event::Paste` (text) or `Event::PasteImage` (pixels) when
  the clipboard has them, else as the key, which runs `edit.paste` from the keymap: copied files, and a picture or a shape copied here, whose
  copy leaves the clipboard's text empty. A picture runs `edit.paste` too, which reads it from the system with its limits, and takes the
  event's pixels only when it finds none. Nothing pastes on the release of the key. Our old copy never goes in for files copied later.
- **A held shortcut runs once**, but for what `keys::repeats` lists: moving, erasing, undo and redo, size and zoom.

## Copying between documents (`crates/doc/src/carry.rs`, `refs.rs`)
- **A paragraph names what its document keeps elsewhere** (a picture's key, a list, a style, a note, a comment, a revision, the parts of
  a chart…), and the same name is something else in another document. So a `Fragment` carries what it uses, taken when it is copied
  (`copy_range`, `fragment_of`; bytes are shared, not copied), and `Document::localize` settles it where it lands: what is missing goes
  in under a free name. A style that is already there, by id or by name, is that document's.
- **A new object or property that names something gets its call in `refs.rs`**, which lists every kind of object: the copy and the paste
  both follow it. In `carry.rs` it is taken in `Take`, given its name here in `Settle`, and joined in `Carried::join` (the Spike).
- **A command that pastes calls `paste::settle` before it changes the fragment** (`paste::insert` does it too: settling twice is harmless).
  Never build a `Fragment` from blocks of a document by hand: without what it carries, its names are taken for the ones where it lands.
- **Which document a copy is from is `Document::identity`**, not a file name: clones (Undo, a second window, a save under way) are the same
  document, and one that starts its own life gets its own (`Session::set_document`, `DocState::new`). In its own document a copy brings
  nothing: the same list, the same note; only what is gone since comes back. Whether something is still there is asked about the
  document as it was before the paste (`Ids::had`), and a comment or a tracked change is the same one only with the same author and date: Undo
  frees numbers, and the next thing takes them.
- A picture whose bytes are nowhere is left out, and the status bar says so; with nothing else to paste, the selection stays. A comment
  goes to another document only when all the text it is on does (both of its marks, or the one mark of a comment on a point of the text). Headers and footers don't come with a section break, and
  bookmarks go by name. Text alone is `text_in`: `copy_range` looks for all that the text uses.
- The HTML a copy gives other programs (`Session::clipboard_html`) has its pictures, up to 8 MB of them (`copy_html`); the one that
  Copy and Cut return, which an agent reads, has only their descriptions.
- **Saving the document never destroys what can be brought back; what leaves it has only what shows.** A copy, HTML and Markdown have
  the pixels of a cropped picture that are shown (`cut_picture` in `crates/formats/src/model.rs`), and its description when it can't be
  decoded. ODT and RTF have the whole picture and its crop (`Keep::crops`: `fo:clip`, `\piccropl` and its kin), and both are read back.
- **Compare and Combine mix two documents paragraph by paragraph** (`cmd/compare.rs`), so they work in a draft that has what both use
  (`Document::draft_with`) and then bring here only what the result uses (`take_draft`). Whether two things are the same is asked of
  `same.rs`, by what they are (the bytes of a picture, the text of a note), never by name or number; what is the same stays the
  original's. Accepting all gives the revised text and rejecting all the original: rows and columns have no tracked change, so a table
  with other ones is deleted and inserted whole, and `resolve_all` takes such a table out; so is a paragraph with a section break
  on one side only. A link's address is part of what its text says. A bookmark that both have in paragraphs that don't go together is
  deleted in one and inserted in the other, or a `REF` would show the first. Against a `text` the pictures and the formatting stay.
- **Changes pending before a comparison** (`in_both`): accepting all gives what it gives in the revised document, and rejecting all what it
  gives in the original. So a deletion is the revised one's (and counts), an insertion and a tracked formatting the original's; text that the
  original has as deleted and the revised one has back is there twice, deleted and inserted; where it has the same text live too, that one
  is matched first (`live_ops`). A formatting changed on top of a pending change is one change, from before the first (`Recorder::comparing`).
- **Headers and footers aren't compared**: the original's stay. A section break that only the revised document has cuts one of the
  original's sections, and the first part takes that one's (`keep_headers`), or the pages before the break would have none.
- **A paragraph that goes when a change is resolved leaves the next one as it is** (`remove_empty_para`): a section break on it goes too,
  and its headers pass to the next section. The ends of bookmarks, comments and editable ranges aren't text: the ones that a change took
  go with it (the `.docx` has them inside `w:ins` and `w:del`, as it has text), and the others pass to the next paragraph. At the end of a story or cell it is the last one that stays, so Compare gives it the look of
  the one before it (`last_mark`).

## Saving as Markdown (`crates/engine/src/io/pictures.rs`)
- The text only has paths, so the pictures go in a folder beside it with the file's name (`notes/image1.png` for `notes.md`). Nothing
  there is replaced: a file with the same bytes is used, any other keeps its name and the picture takes the next free one.
  The pictures are written before the text, and one that can't be written fails the save. Only a save to a path does this:
  the bytes that the web and the CLI ask for name the pictures and leave them out.
- Opening a `.md` loads the pictures it leads to, as for HTML: files inside its folder only, never the network (`LocalImages`). One that
  isn't loaded stays in the document as a field with its description and its link (`missing_picture`), and is written as it was. A
  picture that the file being saved leads to already keeps its link, so opening and saving adds no folder.

## Closing the app (`crates/ui-egui/src/closing.rs`)
- **A person's close** (the window's button, `Ctrl+W`, Quit) puts menus and lists away. A text field in use gives its text to the
  document first (`waits_for_a_field`: the close is asked again after a pass without the keyboard there). A dialog changed since
  it came up holds the close, whichever way it was asked: `run()` asks `held_by_a_dialog` for every close of a document. What counts
  is what was typed or chosen (`content`), not the tab shown nor what is on the clipboard, nor a number that only had the keyboard: a
  `DragValue` left with the text it came up with keeps its value, not the two decimals it shows. `hold_close` says why over the page, not on
  the status bar alone. With every window
  minimized no UI runs: `close_while_hidden` answers from the logic and brings back the window that asks. As the windows draw, their list
  and their viewports are lent to the driver: `Windows::viewport` answers from what it kept (`root`), or `bring_back` would act on the
  root's window for the one that asks.
- **An update** closes through the normal path, whose question covers documents alone, so it waits while
  `open_work` gives a reason, which the update card shows (`show_unless`): an unsaved document (a comment being typed included); in any window, the question about saving, a dialog
  with something typed or chosen (`holds` is an exhaustive match: a new dialog has to be placed), a colour being mixed, the
  password that restricts editing, a file dialog or list, a save that a command waits for; the AI's connections and "Write with AI";
  a question of Zotero's; printing; the button of the mouse down or a text field with the keyboard; an answer of the AI or a
  command of Zotero's. Everything there ends by itself or is on the screen. An answer or a command that says nothing
  new for 10 minutes stops counting.
- **The question about saving** goes through `ask_to_save`, which puts the update's offer away: it is drawn over all.
- **The end of the Windows session** asks nothing: `on_session_end` writes a recovery copy of every changed document, whatever
  is left of its interval, and the preferences, waiting 1.5 seconds at most in each of the two phases. A copy the disk refused is tried once in each phase; one still being
  written goes on while the process lives, and the previous one stays whole meanwhile. The comments being typed go to the copy
  alone (`UnsentComments`): the end may be cancelled, and nobody sent them.
- **Recovery copies are shared with the other windows** (`recovery/desktop.rs`): a deletion refused because another process has the
  record (`RecordError::InUse`) is never kept for later, and one tried again takes only the generation it was first for, checked
  under the record's lock (`docs/recovery.md`).
- **What a close still loses.** A person's: a colour being mixed, the password that restricts editing, what is typed in the AI's
  connection form, and what is typed in Find. An update: a question typed and not sent to the AI, the conversation, and an answer not
  inserted; work stopped for more than 10 minutes. The end of the session: that, **a document with a password**
  (a copy would be plain text on the disk; the log has how many), any dialog, a print job on its way, and what is being composed in
  an input method. A power cut or a crash: also up to 10 seconds of changes.

## Agent-native (MCP)
The app is agent-native from its origin (inherited from wordcraft): `crates/mcp` (stdio server + headless/remote
backends), `crates/control-key` (control channel key, in a file or
`LOCALWRITER_CONTROL_KEY`), `localwriter-cli mcp` and `mcp --connect ADDR|PORT`. With `--connect` the
bridge talks to the running app (loopback port; the key only goes to 127.0.0.1) and retries on every
call until it opens. The suite's template lives in **`craft-mcp`** (source `local-libs`, mirror in
`libs/craft-libs/crates/mcp`) and is used here for `--connect` (bare port/loopback). `run --script`
accepts the job (`{file, template, commands, save}`), a list of steps or JSON Lines;
`commands --search TEXT` filters the catalog. Docs: `docs/mcp.md` and `docs/control-protocol.md`.

## Build
```
cargo build --locked          # debug
cargo test --locked           # the vendored fonts are always included (.cargo/config.toml), same as CI
cargo xtask ci                # the local gate: fmt, clippy, tests, i18n, assets, layers,
                              # cargo-deny and local-libs mirrors
packaging/windows/package.ps1 # MSI + portable (Windows)
packaging/linux/package.sh    # AppImage/deb/rpm/tar (Linux)
```

## Vendoring (how it was done; reuse in the next apps)
- `libs/<repo>` = clone of the upstream repo **at the exact rev** the original Cargo.toml
  pins, without `.git`, with the internal git deps rewritten to path (e.g.:
  `libs/craft-libs/crates/print/Cargo.toml` → `../../../winprint.rs/`).
- The root `[patch.crates-io]` points egui/winit to `libs/`, krilla to
  `libs/craft-libs/vendor/krilla/` (craft-libs' patch does not apply when it
  is a path dep of another workspace — only the root patch counts).
- `libs/` keeps its origin style: CI's fmt excludes `libs/`; the assets gate
  (`xtask assets`) does too.
- Icons: `packaging/icons.sh` regenerates everything from `assets/app-icon/localwriter.svg`
  (viewBox 0 0 100 100, with width/height 1024; resvg + xtask ico + iconutil). The outputs are committed.
- Per-file-type icons: `packaging/file-icons.py` generates `assets/file-icons/` (one SVG per format, 32
  and 16 px variants and the proof sheet) and `icons.sh` packs each one's `.ico`; the family rule is in the README there.
  On Windows the `.ico` files are embedded in `localwriter.exe` (ids 2 to 13, table in `build.rs`; the `DefaultIcon` of each
  ProgId in the `.wxs` points to `localwriter.exe,-<id>`); on Linux `package.sh` installs the Word/ODT/RTF group in hicolor.


## Upstream and the `C:\Dev\storytold` folder

Mentions of `storytold/*` in code, comments, docs and attributions (NOTICE/ATTRIBUTION) are historical reference and a license obligation. **Nothing** is read from `C:\Dev\storytold` at build, test or release: everything comes from the repo itself (crates.io pinned by the lock + vendored `libs/`/`vendor/` + CI that fetches craft-fonts/craft-i18n from GitHub). That folder exists only as a local reference for the `sync-upstream` skill.
