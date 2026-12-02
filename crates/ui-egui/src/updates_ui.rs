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
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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

#[cfg(test)]
mod tests {
    use super::check_at_start;
    use crate::UiState;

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
