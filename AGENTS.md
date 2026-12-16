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
