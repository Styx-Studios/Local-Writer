//! LocalWriter desktop app.
//!
//! Usage: `localwriter [--control <port>] [--sample] [files…]`; `--help` prints `USAGE`.
//!
//! `--control <port>` (or `LOCALWRITER_CONTROL_PORT`) starts a localhost JSON-lines control server:
//! `{"id":1,"key":"…","method":"engine.execute","params":{"command":"text.insert","params":{"text":"Hi"}}}`.
//! Every request needs the key the app writes to `<settings>/control-key.<instance>` (removed on
//! exit). See `docs/control-protocol.md`.
#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

mod animations;
#[cfg(target_os = "macos")]
mod apple_events;
mod args;
mod clipboard;
mod control_server;
mod default_apps;
mod file_dialogs;
#[cfg(any(target_os = "macos", test))]
mod indirect_validation;
mod language;
mod legacy;
mod logging;
mod prefs;
mod prefs_merge;
mod print;
mod region;
#[cfg(test)]
mod test_temp;
#[cfg(target_os = "macos")]
mod traffic_lights;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use craft_platform::graphics::{FailureText, Launch, OpenGlProbe};
use localwriter_engine::Session;
use localwriter_ui_egui::{
    Services, WordApp,
    window_geometry::{RawWindowState, WindowGeometry, off_screen_rescue, take_rescue},
};

use prefs::Prefs;

/// How long one phase of the end of the session may take before it stops waiting for the recovery
/// copies. There are two phases and the system gives about five seconds for everything; a copy that
/// takes longer goes on being written for as long as the process lives.
const SESSION_END_WAIT: Duration = Duration::from_millis(1500);

/// The app and what the desktop keeps around it.
struct App {
    app: WordApp,
    /// The restored window geometry (or, with none, the default: no position) until the first frame
    /// that knows the monitor has checked it.
    restored: Option<WindowGeometry>,
    /// The control server's key file, removed on exit.
    key_file: Option<control_server::KeyFile>,
    /// The file dialogs the app asked for.
    dialogs: file_dialogs::Launcher,
    /// The host's answer for this frame. `InputState` still describes the last painted frame on a
    /// hidden logic tick.
    window: RawWindowState,
    /// `None` in a run without preferences.
    prefs: Option<Prefs>,
    /// The documents opened from Finder.
    #[cfg(target_os = "macos")]
    finder: fmv_macos_events::Inbox,
}

impl App {
    fn save_prefs(&mut self, wait: Duration) {
        if let Some(prefs) = &mut self.prefs {
            prefs.save(serde_json::to_value(self.app.prefs()), wait);
        }
    }

    /// What is left to do once the windows may close: `on_exit`, which macOS can skip.
    fn finish(&mut self) {
        print::finish_pending_jobs();
        self.app.session.finish_recovery();
        self.save_prefs(prefs::LOCK_WAIT);
        self.remove_key_file();
    }

    fn remove_key_file(&self) {
        if let Some(key_file) = &self.key_file {
            key_file.remove();
        }
    }

    /// The session of the system ends and nobody will answer a question: the changed documents go to
    /// their recovery copies and the preferences to their file. Runs inside the system's message: no
    /// dialog, and no wait without an end.
    fn save_for_session_end(&mut self, wait: Duration) {
        let deadline = Instant::now() + wait;
        let (app, prefs) = (&mut self.app, &mut self.prefs);
        let ours = prefs.is_some().then(|| serde_json::to_value(app.prefs()));
        // The preferences are written while the first copy is, on the recovery's thread.
        let left = app.save_for_session_end(deadline, || {
            if let (Some(prefs), Some(ours)) = (prefs, ours) {
                prefs.save(ours, prefs::LOCK_WAIT_AT_SESSION_END);
            }
        });
        if left.missing > 0 {
            log::warn!("the session ends with {} changed documents not copied yet", left.missing);
        }
        if left.protected > 0 {
            log::warn!("the session ends with {} changed documents that have a password and so no recovery copy", left.protected);
        }
    }
}

impl eframe::App for App {
    /// Advances one desktop frame: polls Finder events on macOS, runs the app and its file dialogs,
    /// fits or rescues the window and maximizes it after opening, then gates a close or quit request
    /// on unsaved changes and active printing.
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        apple_events::poll(&self.finder, &mut self.app, ctx);
        self.app.logic(ctx);
        self.dialogs.show(frame);
        let window = self.window;
        // A window whose position was saved on a monitor that no longer exists — a
        // tablet-as-display driver (spacedesk), an unplugged TV or projector — restores into
        // that dead area: the process lives, the window is nowhere. The size-comparison
        // rescue can't notice when the dead and the living monitors are the same size, so
        // winit's monitor list decides: on no monitor at all, the window comes back to the
        // centre of the one the host reports for it, leaving full screen if it was on the
        // dead one (a full-screen window cannot be moved).
        if let Some(native) = frame.winit_window() {
            // The window's rectangles arrive in egui points — the OS scale times the UI zoom
            // (egui-winit's `pixels_per_point`), so the monitor rectangles must be divided by
            // the same pair or a zoomed interface misreads where the window is.
            let scale = native.scale_factor() as f32 * ctx.zoom_factor();
            // winit reports monitors in physical pixels of the desktop space the window's outer
            // rectangle (points) also lives in; the window's own scale converts the two.
            let monitors: Vec<egui::Rect> = native
                .available_monitors()
                .map(|m| {
                    let p = m.position();
                    let s = m.size();
                    egui::Rect::from_min_size(
                        egui::pos2(p.x as f32 / scale, p.y as f32 / scale),
                        egui::vec2(s.width as f32 / scale, s.height as f32 / scale),
                    )
                })
                .collect();
            let current = native.current_monitor().map(|m| {
                let p = m.position();
                let s = m.size();
                egui::Rect::from_min_size(
                    egui::pos2(p.x as f32 / scale, p.y as f32 / scale),
                    egui::vec2(s.width as f32 / scale, s.height as f32 / scale),
                )
            });
            if let Some(at) = off_screen_rescue(&window, &monitors, current) {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(at));
                if window.fullscreen == Some(true) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                }
            }
        }
        // A window that doesn't fit on its screen (the default size on a laptop) shrinks to fit
        // there, so all of the scroll bar can be dragged (#1215). Checked on the frame that first
        // knows the monitor: the off-screen check below takes the pending geometry then.
        if let Some((pos, size)) = self.restored.and_then(|g| g.fit_on_monitor(&window)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
        }
        // The geometry saved for the next start is the active window's.
        let prev = self.app.ui.window;
        // Another document window's state is the one it last painted with: the host reports only
        // the root window's for this frame.
        let active = self.app.active_viewport();
        let tracked = if active == egui::ViewportId::ROOT {
            window
        } else {
            ctx.input_for(active, |i| RawWindowState::from_viewport(Some(i.viewport()), Some(i.viewport_rect())))
        };
        self.app.ui.window = WindowGeometry::track(prev, &tracked);
        // The first frame, once the monitor is known (as `take_rescue` waits for): maximize a
        // window that opened at its normal size so it never flashed on screen half-opened.
        let maximize = self.restored.and_then(|g| g.maximize_after_open()).filter(|_| window.monitor_size.is_some());
        if let Some(pos) = take_rescue(&mut self.restored, &window) {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
        }
        if let Some(command) = maximize {
            ctx.send_viewport_cmd(command);
        }
        // The window's close button: with other windows open only this window closes (the app
        // handles that while drawing it); the last one quits, asking first about unsaved changes
        // (`WordApp::close_requested`).
        let closing = ctx.input(|i| i.viewport().close_requested());
        if closing && (self.app.closes_a_window() || !self.app.close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        } else if (closing || self.app.quit_requested) && !self.app.printing.busy() {
            // On macOS, letting eframe drop the window inside `-[NSApplication run]` aborts in
            // `-[_NSTouchBarFinderObservation invalidate]`. Command-Q calls `terminate:`. Once
            // the close is allowed, take that path instead of dropping the window on this turn.
            #[cfg(target_os = "macos")]
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.app.quit_requested = false;
                schedule_macos_terminate(self);
            }
            #[cfg(not(target_os = "macos"))]
            if self.app.quit_requested {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.app.close_while_hidden(ctx);
        if let Some(prefs) = &mut self.prefs {
            prefs.tick(&self.app, ctx, Instant::now());
        }
    }
    /// Records this frame's native window state before forwarding the hook, so logic never reads a
    /// stale inner rectangle from a hidden tick.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // Keep this frame's native window state. `logic` must not read the last painted
        // `InputState` when a hidden Wayland tick reports no fresh inner rect.
        self.window = RawWindowState::from_raw(raw);
        self.app.raw_input_hook(ctx, raw);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.app.ui(ui);
        self.dialogs.show(frame);
    }
    fn on_exit(&mut self) {
        self.finish();
    }
    /// The person logs off or shuts Windows down. The app never holds that: what can be written in the
    /// time given is written, in both phases, as another program may still cancel after the first.
    fn on_session_end(&mut self, ending: &eframe::SessionEnding) {
        let started = Instant::now();
        match ending.phase {
            eframe::SessionEndPhase::Query => self.save_for_session_end(SESSION_END_WAIT),
            eframe::SessionEndPhase::Ending => {
                self.save_for_session_end(SESSION_END_WAIT);
                // The process ends here, with no `on_exit`.
                self.remove_key_file();
            }
            eframe::SessionEndPhase::Cancelled => {}
        }
        log::info!("end of the session, {:?}: {} ms", ending.phase, started.elapsed().as_millis());
    }
}

/// Quit the way Command-Q does, on the next turn of the main queue.
///
/// Called when the window is closing. Doing it on the next turn lets the close
/// button's display cycle finish while the window still exists; `terminate:`
/// then ends the process. Preferences are written and the control key file is
/// removed first, as `on_exit` does, because a fallback [`std::process::exit`]
/// skips `on_exit`. A second close while a quit is already scheduled is ignored.
#[cfg(target_os = "macos")]
fn schedule_macos_terminate(app: &mut App) {
    use std::sync::atomic::{AtomicBool, Ordering};
    if app.app.printing.busy() {
        return;
    }
    static QUIT: AtomicBool = AtomicBool::new(false);
    if QUIT.swap(true, Ordering::Relaxed) {
        return;
    }
    log::info!("window close: quitting");
    // This path can bypass on_exit. Join the owned workers before termination and cleanup.
    app.finish();
    dispatch2::DispatchQueue::main().exec_async(|| {
        if let Some(mtm) = objc2::MainThreadMarker::new() {
            objc2_app_kit::NSApplication::sharedApplication(mtm).terminate(None);
        }
        // `terminate:` does not return when it succeeds. If it did, leave anyway:
        // staying up after the close was cancelled would trap the user in the window.
        std::process::exit(0);
    });
}

/// Fonts the user added (#582) live in `fonts` in the settings folder `dir`: load them, and store
/// fonts added later there.
fn load_user_fonts(dir: &Path) {
    let dir = dir.join("fonts");
    let (loaded, skipped) = localwriter_fonts::FontDb::global().load_user_fonts(&dir);
    if !loaded.is_empty() || !skipped.is_empty() {
        log::info!("user fonts: {} loaded, {} skipped from {}", loaded.len(), skipped.len(), dir.display());
    }
}

/// Native file dialogs, shown without blocking the window (`file_dialogs`, #94), File › Print
/// through the system spooler (`print`), the system clipboard's text, formatted copies,
/// pictures and format names (`clipboard`, #45, #584, #687, #833), the system's animation setting
/// (`animations`), and making LocalWriter the default app for Word documents (`default_apps`, #295).
fn services(file_dialog: file_dialogs::Hook, ctx: &egui::Context) -> Services {
    Services {
        file_dialog: Some(file_dialog),
        printers: Some(print::discover()),
        print_native: Some(print::submit()),
        clipboard_picture: Some(Box::new(clipboard::picture)),
        make_default_app: default_apps::hook(),
        // Personal templates live in `Templates` in the settings folder (#2852), made on first save.
        templates_dir: localwriter_control_key::settings_dir().map(|d| d.join("Templates")),
        animations_enabled: Some(animations::hook(ctx)),
        clipboard_text: Some(Box::new(clipboard::text)),
        clipboard_html: Some(Box::new(clipboard::html)),
        set_clipboard_html: Some(Box::new(clipboard::set_html)),
        clipboard_rtf: Some(Box::new(clipboard::rtf)),
        clipboard_formats: Some(Box::new(clipboard::formats)),
        ..Default::default()
    }
}

/// Window, Dock and taskbar icon.
fn app_icon() -> Option<egui::IconData> {
    #[cfg(target_os = "macos")]
    let png: &[u8] = include_bytes!("../../../assets/app-icon/localwriter-macos-512.png");
    #[cfg(not(target_os = "macos"))]
    let png: &[u8] = include_bytes!("../../../assets/app-icon/hicolor/256x256/apps/com.local.localwriter.png");
    eframe::icon_data::from_png_bytes(png).map_err(|e| log::warn!("app icon: {e}")).ok()
}

const USAGE: &str = "\
localwriter — the Local Writer desktop app

USAGE:
  localwriter [--sample] [--control PORT] [--] [FILE…]

OPTIONS:
  --sample            open the sample document
  --control PORT      start the localhost control server on PORT, for agents and scripts
                      (or set LOCALWRITER_CONTROL_PORT); see docs/control-protocol.md
  --                  everything after it is a file, a name that begins with - too
  --version           print the version
  -h, --help          print this help
";

/// The commit the build came from (short), or `dev`.
fn build_sha() -> &'static str {
    option_env!("LOCALWRITER_BUILD_SHA").or(option_env!("LOCALOFFICE_BUILD_SHA")).map(|s| s.get(..8).unwrap_or(s)).unwrap_or("dev")
}

/// Prints `text` and ends well. Unlike `print!`, a closed standard output can't panic.
fn print_and_exit(text: &str) -> ExitCode {
    match std::io::Write::write_all(&mut std::io::stdout(), text.as_bytes()) {
        Ok(()) => ExitCode::SUCCESS,
        // Whoever read it has gone: `localwriter --help | head -1`.
        Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

/// Says on standard error why nothing opens. Exit code 2 is what tells when nobody reads it.
fn refuse(why: &str) -> ExitCode {
    let _ = std::io::Write::write_fmt(&mut std::io::stderr(), format_args!("localwriter: {why}\n"));
    ExitCode::from(2)
}

/// Open a file whose name isn't valid Unicode (#1440). `file.open` takes its path as text, so it
/// gets the file's bytes under the lossy name, and the document then keeps the real path to save to.
/// The bytes are read as `file.open` reads a path: only a regular file, and at most 2 GB.
fn open_non_unicode(app: &mut WordApp, path: &std::path::Path) {
    let name = path.to_string_lossy();
    let opened = localwriter_engine::io::read_document(path)
        .and_then(|bytes| app.run("file.open", serde_json::json!({"path": name, "data": localwriter_engine::cmd::insert::base64_encode(&bytes)})));
    match opened {
        // Not when it waits for a password: that open names the document itself.
        Ok(r) if r.get("pending").is_none() => app.session.path = Some(path.into()),
        Ok(_) => {}
        Err(e) => log::warn!("{name}: {e}"),
    }
}

/// How the window opens (`craft_platform::graphics`): on Windows never Vulkan, OpenGL only where
/// DirectX 12 has no usable GPU and its driver loads in a copy of the app, shaders compiled with FXC,
/// which needs no DLL of ours (#316, #603), and a second start when the first finds no graphics.
///
/// When nothing opens, a message says so in the current language, unless a program drives the app
/// (`automated`). The record of the start goes to `graphics.log` in `logs`.
fn graphics(opengl: OpenGlProbe, automated: bool, logs: Option<&Path>) -> Launch {
    let text = FailureText::default().translated(|source| localwriter_ui_egui::i18n::t(source).to_owned());
    Launch::new("Local Writer").probe_opengl(opengl).automated(automated).record_in(logs.map(|dir| dir.join("graphics.log"))).failure_text(text)
}

/// What the app is created from, once there is a window.
struct Start {
    request: args::Request,
    /// The settings folder: `None` in a run without preferences.
    settings: Option<PathBuf>,
    restored: Option<WindowGeometry>,
    window_builder: egui::ViewportBuilder,
}

/// Creates the app: restores the preferences, starts the control server when asked, and opens the
/// requested documents or the Start screen.
fn create(cc: &eframe::CreationContext<'_>, start: Start, #[cfg(target_os = "macos")] apple_events: &apple_events::AppleEvents) -> App {
    let Start { request: args::Request { files, other_files, sample, control_port }, settings, restored, window_builder } = start;
    // The system region picks the new document's paper, the units and the decimal separator (#838).
    let region = region::system();
    let doc = if sample { localwriter_engine::sample::sample_document() } else { localwriter_engine::blank_document(&region) };
    let (file_dialog, dialogs) = file_dialogs::hook(&cc.egui_ctx);
    let mut session = Session::new(doc);
    session.system_region = region;
    let mut app = WordApp::new(session, services(file_dialog, &cc.egui_ctx));
    app.use_system();
    let prefs = settings.as_deref().map(|dir| Prefs::load(&mut app, dir));
    // A region chosen in File › Options replaces the system's for the first blank document too (#838).
    if !sample && app.session.prefs.region.is_some() {
        let doc = app.session.blank_document();
        app.session.set_document(doc);
    }
    // Linux: the desktop's light/dark choice, which winit does not report.
    craft_desktop_theme::follow(&cc.egui_ctx);
    // A big dictionary is read while the window already answers; its marks show when it is ready.
    let ctx = cc.egui_ctx.clone();
    localwriter_proof::load_in_background(move || ctx.request_repaint());
    if let Some(dir) = &settings {
        let ctx = cc.egui_ctx.clone();
        if let Err(e) = app.session.enable_recovery(dir.join("recovery"), std::sync::Arc::new(move || ctx.request_repaint())) {
            log::warn!("local recovery unavailable: {e}");
        }
    }
    app.ui.window = restored;
    app.set_window_builder(window_builder);
    app.integrated_titlebar = cfg!(target_os = "macos");
    #[cfg(target_os = "macos")]
    if let Some(bar) = traffic_lights::title_bar() {
        log::info!("title bar: {bar:?}");
        app.mac_titlebar = bar;
    }
    let mut key_file = None;
    if let Some(port) = control_port
        && let Some((rx, file)) = control_server::start(port, cc.egui_ctx.clone(), localwriter_control_key::settings_dir().as_deref())
    {
        app = app.with_control(rx);
        key_file = file;
    }
    // Nothing to open (no files, no sample, no control channel driving the editor): start on
    // File › Home, as Word does (#766), unless the Start screen option is off. Files macOS hands
    // over later open on top of it and close it (`apple_events`).
    if files.is_empty() && other_files.is_empty() && !sample && control_port.is_none() {
        app.start_screen();
    }
    for f in files {
        if let Err(e) = app.run("file.open", serde_json::json!({"path": f})) {
            log::warn!("{f}: {e}");
        }
    }
    for f in other_files {
        open_non_unicode(&mut app, &f);
    }
    App {
        app,
        // With nothing restored, the window the system placed is checked all the same.
        restored: Some(restored.unwrap_or_default()),
        key_file,
        dialogs,
        window: RawWindowState::default(),
        prefs,
        #[cfg(target_os = "macos")]
        finder: apple_events.connect(&cc.egui_ctx),
    }
}

/// Reads the command line, installs logging and the panic hook, moves what an older version left, and
/// opens the window.
fn main() -> ExitCode {
    // First of all. Windows: `Launch` may start a copy of this program just to see whether the OpenGL
    // driver loads; in that copy this ends the process. Whatever came before would run in the copy
    // too: the update helper's arguments, the move of the old folders, the log.
    let opengl = craft_platform::graphics::answer_opengl_probe();

    // Windows: the update helper is a copy of this program started with `--finish-update`.
    #[cfg(windows)]
    if let Some(result) = craft_update::self_update::finish(&craft_update::suite::LOCALWRITER, &std::env::args_os().skip(1).collect::<Vec<_>>()) {
        return if result.is_err() { ExitCode::FAILURE } else { ExitCode::SUCCESS };
    }
    // Before anything with an effect: what only prints (#968), and a command line with something wrong
    // in it (#1426), leave no folder, file or window behind.
    let mut request = match args::read(std::env::args_os().skip(1)) {
        args::Asked::Open(request) => request,
        args::Asked::Version => return print_and_exit(&format!("localwriter {} ({})\n", env!("CARGO_PKG_VERSION"), build_sha())),
        args::Asked::Help => return print_and_exit(USAGE),
        args::Asked::Refused(why) => return refuse(&why),
    };
    request.control_port = request.control_port.or_else(|| legacy::env_var("CONTROL_PORT").and_then(|p| p.parse().ok()));
    // So the panic hook and every start-up warning are recorded (`logging`): kept until the file opens.
    let logger = logging::install();
    logging::install_panic_hook();
    // The product was renamed (Local Word -> Local Writer): move the old-named folders over once,
    // before anything reads them or makes the new ones (the log file included).
    legacy::migrate_all();
    // The suite's bundled spelling dictionaries (Brazilian Portuguese and Spanish) extract into
    // the directory the dictionary search already visits; anything already there wins. A failure
    // only leaves those languages without spelling, so a warning is all it gets.
    if let Err(e) = localwriter_proof::hunspell::ensure_bundled() {
        log::warn!("bundled dictionaries: {e}");
    }
    localwriter_proof::hunspell::use_system_dictionaries();
    // Runs without preferences (agents' test runs) have no settings folder but for the control key.
    let settings = localwriter_control_key::settings_dir().filter(|_| prefs::enabled());
    // The log files live in the settings folder, next to the preferences. Records logged until now
    // are written there first. Runs without preferences log to standard error only, so they don't
    // rotate away the user's own logs.
    let logs = settings.as_deref().map(|dir| dir.join("logs"));
    if let Some(logger) = logger {
        match &logs {
            Some(dir) => match logger.attach_dir(dir) {
                Ok(path) => log::info!("Local Writer {} ({}), log file {}", env!("CARGO_PKG_VERSION"), build_sha(), path.display()),
                // Standard error only by now (`attach_dir` gave up on the file); unlike `eprintln!`, never panics.
                Err(e) => log::warn!("no log file: {e}"),
            },
            None => logger.no_file(),
        }
    }
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Local Writer")
            .with_app_id("com.local.localwriter")
            .with_inner_size([1440.0, 920.0])
            .with_min_inner_size([760.0, 480.0])
            .with_drag_and_drop(true)
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false),
        ..Default::default()
    };
    if let Some(icon) = app_icon() {
        options.viewport = options.viewport.with_icon(icon);
    }
    // Intel Macs: Metal's compiler aborts on wgpu's indirect-validation shaders (#2652).
    #[cfg(target_os = "macos")]
    indirect_validation::configure_indirect_validation(
        &mut options,
        indirect_validation::skips_indirect_validation(true, cfg!(target_arch = "x86_64")),
    );
    if let Some(dir) = &settings {
        load_user_fonts(dir);
    }
    // Windows opened for further documents start like the first one, before its saved place.
    let window_builder = options.viewport.clone();
    let prefs_file = settings.as_deref().map(prefs::file_in);
    let restored = prefs_file.as_deref().and_then(prefs::saved_window);
    if let Some(window) = restored {
        options.viewport = window.apply(options.viewport);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    // winit has no file drag-and-drop on Wayland (only on X11), so dropping files from the file
    // manager showed a "no" cursor. Run through XWayland when it's there; LOCALWRITER_WAYLAND=1
    // keeps the native Wayland backend.
    if std::env::var_os("DISPLAY").is_some() && legacy::env_var_os("WAYLAND").is_none() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            b.with_x11();
        }));
    }
    // Registered before the event loop starts, so it catches the Finder event that launched us as
    // well as later ones. Lives until the event loop returns; the app creator only borrows it.
    #[cfg(target_os = "macos")]
    let apple_events = apple_events::AppleEvents::install();
    #[cfg(target_os = "macos")]
    let apple_events = &apple_events;
    // Said before there is an app to say it: in its language.
    localwriter_ui_egui::i18n::set_current(language::before_the_window(prefs_file.as_deref()));
    let launch = graphics(opengl, request.control_port.is_some(), logs.as_deref());
    let start = Start { request, settings, restored, window_builder };
    launch.run_to_exit_code(
        options,
        Box::new(move |cc| {
            Ok(Box::new(create(
                cc,
                start,
                #[cfg(target_os = "macos")]
                apple_events,
            )))
        }),
    )
}

// Not on macOS: APFS refuses file names that aren't valid UTF-8, so no such file can exist there.
#[cfg(all(test, unix, not(target_os = "macos")))]
mod non_unicode_tests {
    use super::*;
    use std::os::unix::ffi::OsStringExt;

    #[test]
    fn a_file_whose_name_isnt_unicode_opens_and_saves_back_to_itself() {
        let folder = test_temp::Folder::new("non-utf8");
        let dir = folder.path();
        let path = dir.join(std::ffi::OsString::from_vec(b"caf\xe9.txt".to_vec()));
        std::fs::write(&path, "Bonjour").unwrap();

        let mut app = WordApp::new(Session::new(localwriter_doc::Document::new()), Services::default());
        open_non_unicode(&mut app, &path);
        assert_eq!(app.session.doc.plain_text(localwriter_doc::StoryRef::Body).trim(), "Bonjour");
        assert_eq!(app.session.path.as_deref(), Some(path.as_path()));

        app.run("caret.docEnd", serde_json::json!({})).unwrap();
        app.run("text.insert", serde_json::json!({"text": " encore"})).unwrap();
        app.run("file.save", serde_json::json!({})).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains("Bonjour encore"));
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1, "a second file was written");

        // A file that can't be read is a warning, as one that fails to open by name is.
        open_non_unicode(&mut app, &dir.join(std::ffi::OsString::from_vec(b"gon\xe9.txt".to_vec())));
        assert_eq!(app.session.path.as_deref(), Some(path.as_path()));
    }

    /// A named pipe or a device under such a name is a warning, not a read: the pipe blocked
    /// start-up until something wrote to it, and `/dev/zero` read until memory ran out.
    #[test]
    fn a_pipe_or_device_whose_name_isnt_unicode_is_not_read() {
        let folder = test_temp::Folder::new("non-utf8-dev");
        let dir = folder.path();
        let fifo = dir.join(std::ffi::OsString::from_vec(b"fif\xe9.txt".to_vec()));
        if !std::process::Command::new("mkfifo").arg(&fifo).status().is_ok_and(|s| s.success()) {
            eprintln!("mkfifo unavailable; skipping");
            return;
        }
        let zero = dir.join(std::ffi::OsString::from_vec(b"z\xe9ro.txt".to_vec()));
        std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
        // If the open blocks on the pipe, a writer comes after 10 s, so the test fails rather than hangs.
        let unblock = fifo.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(10));
            let _ = std::fs::OpenOptions::new().write(true).open(unblock);
        });

        let mut app = WordApp::new(Session::new(localwriter_doc::Document::new()), Services::default());
        app.run("text.insert", serde_json::json!({"text": "kept"})).unwrap();
        for p in [&fifo, &zero] {
            let started = std::time::Instant::now();
            open_non_unicode(&mut app, p);
            assert!(started.elapsed() < std::time::Duration::from_secs(5), "{p:?} took {:?}", started.elapsed());
            assert_eq!(app.session.path, None, "{p:?}");
            assert!(app.session.doc.plain_text(localwriter_doc::StoryRef::Body).contains("kept"), "{p:?}");
        }
    }
}

#[cfg(test)]
mod tests;
