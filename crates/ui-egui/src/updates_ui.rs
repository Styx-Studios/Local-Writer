//! Software updates, background check at startup, and startup prompt modal.

use crate::{UiState, WordApp};

use craft_update::updater::{Action, Status, Updater};

pub(crate) struct Runtime {
    updater: Updater,
    /// The desktop app turns the check at start on; tests leave it off.
    startup_check: bool,
    check_requested: bool,
    /// The context of the last frame, to wake the UI when a check is queued from a menu callback.
    repaint: Option<egui::Context>,
    pub(crate) manual_window_open: bool,
    pub(crate) status_message: Option<String>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            updater: Updater::new(&craft_update::suite::LOCALWRITER, env!("CARGO_PKG_VERSION")),
            startup_check: false,
            check_requested: false,
            repaint: None,
            manual_window_open: false,
            status_message: None,
        }
    }
}

impl WordApp {
    /// Whether the app asks for a newer release when it starts (off until the desktop app turns it on).
    pub fn set_startup_update_check(&mut self, on: bool) {
        self.updates_rt.startup_check = on;
    }
}

pub(crate) fn check(app: &mut WordApp) {
    app.updates_rt.check_requested = true;
    if let Some(ctx) = &app.updates_rt.repaint {
        ctx.request_repaint();
    }
}

/// Whether the check at start runs: the option, on by default. The decision is a function of its
/// own because really calling the check goes to the network, which tests don't.
fn check_at_start(ui: &UiState, startup_check: bool) -> bool {
    startup_check && ui.check_updates_at_startup
}

pub(crate) fn tick(app: &mut WordApp, ctx: &egui::Context) {
    let run_start = check_at_start(&app.ui, app.updates_rt.startup_check);
    let rt = &mut app.updates_rt;
    rt.repaint = Some(ctx.clone());
    if std::mem::take(&mut rt.check_requested) {
        rt.updater.check_now(ctx);
    } else if run_start {
        rt.updater.check_at_start(ctx);
    }
    rt.updater.tick(ctx);
}

pub(crate) fn show(app: &mut WordApp, ctx: &egui::Context) {
    // The restart helper is scheduled before the app closes, so no update starts over unsaved work.
    let clean = !(app.session.dirty || app.save_unconfirmed() || app.printing.busy() || crate::panes::has_comment_drafts(app));
    match app.updates_rt.updater.show_if(ctx, clean) {
        Action::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
        Action::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        Action::None => {}
    }
    // The window answers Help ▸ Check for Updates, so it follows the updater's status.
    let rt = &mut app.updates_rt;
    (rt.manual_window_open, rt.status_message) = match rt.updater.status() {
        Status::Idle => (false, None),
        Status::Checking => (true, None),
        Status::UpToDate => {
            (true, Some(tl!("Local Writer {version} is currently the newest version available.").replace("{version}", env!("CARGO_PKG_VERSION"))))
        }
        Status::Failed(e) => (true, Some(tl!("Could not check for updates:\n{error}").replace("{error}", e))),
    };

    if app.updates_rt.manual_window_open {
        let mut open = true;
        let mut close = false;
        egui::Window::new(tl!("Check for Updates"))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                if let Some(msg) = &app.updates_rt.status_message {
                    ui.label(msg);
                } else {
                    ui.label(tl!("Checking for updates…"));
                }
                ui.add_space(4.0);
                // Which repository is asked (a quiet line; also true while checking or after a failure).
                let source = craft_update::suite::LOCALWRITER.repo;
                ui.label(egui::RichText::new(crate::i18n::fmt(tl!("Source: github.com/{repo}"), &[("repo", source)])).small().weak());
                ui.add_space(8.0);
                // A plain row: `with_layout` would take the whole free height of the screen.
                ui.horizontal(|ui| {
                    if ui.button(tl!("Close")).clicked() {
                        close = true;
                    }
                });
            });
        if !open || close {
            app.updates_rt.manual_window_open = false;
            app.updates_rt.status_message = None;
        }
    }

    // Closing the window dismisses the outcome it showed.
    if !app.updates_rt.manual_window_open {
        app.updates_rt.updater.dismiss_status();
    }
}

/// Test hook: the app's updater answers `release` as the newer version, with no network and no
/// pinned-version file of the user's; the next `check` brings up the update card.
#[cfg(test)]
pub(crate) fn offer_for_test(app: &mut WordApp, release: craft_update::Release) {
    let pins = std::env::temp_dir().join("localwriter-offer-for-test-no-such-dir").join("versions.json");
    app.updates_rt.updater = Updater::new(&craft_update::suite::LOCALWRITER, env!("CARGO_PKG_VERSION"))
        .with_source(std::sync::Arc::new(move || Ok(Some(release.clone()))))
        .with_pins_path(pins);
    check(app);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use craft_update::updater::Updater;
    use egui_kittest::kittest::Queryable;

    use super::*;
    use crate::UiState;

    /// An app whose updater answers "nothing newer" without touching the network or the user's
    /// version choices.
    fn app_up_to_date() -> WordApp {
        let mut app = WordApp::new(localwriter_engine::Session::new(localwriter_engine::sample::sample_document()), crate::Services::default());
        let pins = std::env::temp_dir().join("localwriter-updates-ui-tests-no-such-dir").join("versions.json");
        app.updates_rt.updater =
            Updater::new(&craft_update::suite::LOCALWRITER, env!("CARGO_PKG_VERSION")).with_source(Arc::new(|| Ok(None))).with_pins_path(pins);
        app
    }

    fn harness(app: WordApp) -> egui_kittest::Harness<'static, WordApp> {
        egui_kittest::Harness::builder().with_size(egui::vec2(1100.0, 760.0)).build_ui_state(
            |ui, app: &mut WordApp| {
                let ctx = ui.ctx().clone();
                tick(app, &ctx);
                show(app, &ctx);
            },
            app,
        )
    }

    /// Runs frames until the check has answered and the dialog shows the outcome.
    fn answered(h: &mut egui_kittest::Harness<'static, WordApp>) {
        check(h.state_mut());
        for _ in 0..200 {
            h.run_steps(2);
            if h.state().updates_rt.status_message.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        h.run_steps(4);
        assert!(h.state().updates_rt.status_message.is_some(), "the check answered");
    }

    /// Help › Check for Updates opens a small dialog that fits its message and its button, not a
    /// window as big as the screen, and says which repository it asked.
    #[test]
    fn the_check_dialog_shrinks_to_its_content_and_names_the_repo() {
        let mut h = harness(app_up_to_date());
        answered(&mut h);
        let title = h.get_by_label("Check for Updates").rect();
        let message = h.get_by_label_contains("is currently the newest version").rect();
        let close = h.get_by_label("Close").rect();
        let size = egui::Rect::from_min_max(title.min, close.max).size();
        assert!(size.y < 160.0 && size.x < 520.0, "the dialog spans {size:?} from its title to its button: it should hug its content");
        assert!(close.min.y >= message.max.y, "the button sits under the message");
        let repo = craft_update::suite::LOCALWRITER.repo;
        assert!(repo.contains('/'));
        let _line = h.get_by_label_contains(repo);
    }

    /// Visual QA for the request 031 (ignored in CI): the dialog in both themes, to `LOCALWRITER_QA_DIR`
    /// (the temp folder when unset).
    #[test]
    #[ignore = "visual QA: renders the update dialog to PNGs"]
    fn renders_the_update_dialog_for_visual_qa() {
        let _gpu = crate::gpu_lock::gpu_lock();
        let dir = std::env::var_os("LOCALWRITER_QA_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&dir).expect("the QA folder");
        for (name, theme) in [("light", egui::Theme::Light), ("dark", egui::Theme::Dark)] {
            let mut h = harness(app_up_to_date());
            h.ctx.set_theme(theme);
            answered(&mut h);
            let image = h.render().expect("render");
            image.save(dir.join(format!("atualizacoes-{name}.png"))).expect("save");
        }
    }

    /// The check at start is on by default and off with the option; the desktop app's own gate
    /// still turns it off for tests and for hosts that don't ship the updater.
    #[test]
    fn the_startup_check_follows_the_option() {
        let default = UiState::default();
        assert!(default.check_updates_at_startup, "on by default");
        assert!(check_at_start(&default, true));
        assert!(!check_at_start(&default, false), "the desktop app's gate still applies");
        let off = UiState { check_updates_at_startup: false, ..UiState::default() };
        assert!(!check_at_start(&off, true), "off, the check at start doesn't run");
    }
}
