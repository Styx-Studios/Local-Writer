//! What a close would lose, and what is written when there is no time to ask.
//!
//! An update closes the app through the normal path, whose question covers the documents alone, so it
//! waits while anything else would go too ([`WordApp::holds_open_work`]). The end of the Windows
//! session asks nothing at all: what can be written then is written
//! ([`WordApp::save_for_session_end`]).

use std::time::{Duration, Instant};

use craft_update::updater::{Action, Updater};
use localwriter_engine::recovery::SessionEndCopies;

use crate::{WordApp, colors, dialogs::Dialog, dialogs_review::RestrictPane, file_browser, panes};

/// How long background work that reports nothing new still holds an update. It should end by itself; a
/// server or a program that never answers must not hold every update from then on.
const STUCK: Duration = Duration::from_secs(10 * 60);

/// The background work as it was last seen, and since when it has said the same.
#[derive(Default)]
pub(crate) struct Progress(Option<(String, Instant)>);

impl Progress {
    /// Takes what the work says at `now`; whether it is still worth waiting for.
    fn moving(&mut self, says: String, now: Instant) -> bool {
        if says.is_empty() {
            self.0 = None;
            return false;
        }
        match &self.0 {
            Some((last, since)) if *last == says => now.saturating_duration_since(*since) < STUCK,
            _ => {
                self.0 = Some((says, now));
                true
            }
        }
    }
}

/// Whether `dialog` holds what the person typed or chose, or a question that waits for them. One that
/// only shows something, or looks for it, does not.
fn holds(dialog: &Dialog) -> bool {
    match dialog {
        Dialog::WordCount { .. }
        | Dialog::Zoom { .. }
        | Dialog::ManageStyles { .. }
        | Dialog::Commands { .. }
        | Dialog::Icons { .. }
        | Dialog::About { .. }
        | Dialog::DiscardRecovery { .. }
        | Dialog::CheckErrors { .. } => false,
        Dialog::RenameDocument { .. }
        | Dialog::Font { .. }
        | Dialog::Paragraph { .. }
        | Dialog::Tabs { .. }
        | Dialog::Borders { .. }
        | Dialog::Find { .. }
        | Dialog::InsertTable { .. }
        | Dialog::PageSetup { .. }
        | Dialog::Link { .. }
        | Dialog::Bookmark { .. }
        | Dialog::Watermark { .. }
        | Dialog::Phonetic { .. }
        | Dialog::NewStyle { .. }
        | Dialog::ModifyStyle { .. }
        | Dialog::TableStyle { .. }
        | Dialog::Insert(_)
        | Dialog::Refs(_)
        | Dialog::PasteSpecial { .. }
        | Dialog::SaveChanges { .. }
        | Dialog::RecipientList { .. }
        | Dialog::SelectTable { .. }
        | Dialog::InsertMergeField { .. }
        | Dialog::FieldCode { .. }
        | Dialog::MergeRecords { .. }
        | Dialog::FindRecipient { .. }
        | Dialog::MergeRule { .. }
        | Dialog::MatchFields { .. }
        | Dialog::TableProperties { .. }
        | Dialog::CellMargins { .. }
        | Dialog::Password { .. }
        | Dialog::EncryptPassword { .. }
        | Dialog::DefineList { .. }
        | Dialog::TrackOptions { .. }
        | Dialog::Review(_)
        | Dialog::CustomizeKeyboard { .. }
        | Dialog::CustomizeRibbon { .. }
        | Dialog::Control { .. }
        | Dialog::Enclose { .. }
        | Dialog::NoteOptions { .. }
        | Dialog::Templates { .. }
        | Dialog::Organizer { .. }
        | Dialog::Layout(_)
        | Dialog::CustomProperties(_) => true,
    }
}

/// What one window has open over its page, whichever window is drawn.
struct Open<'a> {
    dialog: Option<&'a Dialog>,
    colors: Option<&'a colors::ColorsDialog>,
    restrict: &'a RestrictPane,
    file_dialog: bool,
    file_browser: &'a file_browser::State,
    /// A command waits for a save.
    awaiting_save: bool,
}

impl Open<'_> {
    fn holds(&self) -> bool {
        self.dialog.is_some_and(holds)
            || self.colors.is_some()
            || (self.restrict.open && self.restrict.asking)
            || self.file_dialog
            || self.file_browser.open.is_some()
            || self.awaiting_save
    }
}

impl WordApp {
    /// The update card for this frame (`show` is [`Updater::show_if`]).
    pub(crate) fn update_step(&mut self, ctx: &egui::Context, show: impl FnOnce(&mut Updater, &egui::Context, bool) -> Action) {
        // The restart helper is scheduled before the app closes, so no update starts over open work.
        let can_start = !self.holds_open_work(ctx, Instant::now());
        match show(&mut self.updates_rt.updater, ctx, can_start) {
            Action::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            // The whole app, not the window the card is in: a close of one of several windows closes
            // only that one, and the update would wait for the others. The guarded path asks about
            // unsaved work as for any other quit.
            Action::Close => {
                self.quit();
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
            Action::None => {}
        }
    }

    /// Whether closing the app now would lose something the person started. Each line ends by itself in
    /// a bounded time or is on the screen for the person to end: what can stay for good out of sight is
    /// not here, or an update would never install and nobody would know why. What a close loses all the
    /// same is in `AGENTS.md`.
    pub(crate) fn holds_open_work(&mut self, ctx: &egui::Context, now: Instant) -> bool {
        let says = self.background_work();
        let working = self.closing_progress.moving(says, now);
        // A stroke of ink, a drag or a slider; text being typed in a pane, which the click on the card
        // ends (a comment typed goes to the document then).
        let hands = ctx.input(|i| i.pointer.any_down()) || ctx.text_edit_focused();
        // The app does not close while it prints either: it says so and stays.
        let printing = self.printing.busy();
        self.has_unsaved_documents() || printing || working || hands || self.asking()
    }

    /// Something typed, chosen or asked waits for the person, in any window.
    fn asking(&self) -> bool {
        let drawn = Open {
            dialog: self.dialog.as_ref(),
            colors: self.colors.as_ref(),
            restrict: &self.restrict,
            file_dialog: self.file_dialog.is_some(),
            file_browser: &self.file_browser,
            awaiting_save: self.awaiting_save.is_some(),
        };
        let others = self.windows.others().map(|w| Open {
            dialog: w.dialog.as_ref(),
            colors: w.colors.as_ref(),
            restrict: &w.restrict,
            file_dialog: w.file_dialog.is_some(),
            file_browser: &w.file_browser,
            awaiting_save: w.awaiting_save.is_some(),
        });
        drawn.holds() || others.into_iter().any(|w| w.holds()) || self.zotero.alert_open() || self.ai.dialog_open()
    }

    /// What the work on other threads says of itself, empty when there is none: an answer of the
    /// assistant, a command of Zotero's.
    fn background_work(&self) -> String {
        let zotero = self.zotero.progress().unwrap_or_default();
        self.ai.progress() + &zotero
    }

    /// The session of the system ends and nobody will answer a question: every changed document goes to
    /// its recovery copy, with the comments typed and not yet sent, which stay in their fields: another
    /// program may still cancel the end. `meanwhile` runs while the first copy is being written. Runs inside the system's message: no dialog, and nothing is waited for
    /// after `deadline`. Returns what has no copy.
    pub fn save_for_session_end(&mut self, deadline: Instant, meanwhile: impl FnOnce()) -> SessionEndCopies {
        let drafts = std::iter::once(&self.comment_drafts).chain(self.parked.values().map(|p| &p.comment_drafts));
        let unsent: Vec<_> = drafts.filter_map(panes::CommentDrafts::unsent).collect();
        self.session.save_recovery_now(&unsent, deadline, meanwhile)
    }
}

#[cfg(test)]
#[path = "closing_tests.rs"]
mod tests;
