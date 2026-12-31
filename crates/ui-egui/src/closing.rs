//! What a close would lose, and what is written when there is no time to ask.
//!
//! A person's close asks about the documents, and first ends what is begun over them: a list or a menu is put
//! away, what is typed in a field goes to the document ([`WordApp::waits_for_a_field`]), and a dialog changed
//! since it came up holds the close, which says so over the page ([`WordApp::held_by_a_dialog`]).
//!
//! An update closes the app through the normal path, whose question covers the documents alone, so it
//! waits while anything else would go too, and says what for ([`WordApp::open_work`]). The end of the Windows
//! session asks nothing at all: what can be written then is written
//! ([`WordApp::save_for_session_end`]).

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::{Duration, Instant};

use craft_update::updater::{Action, Updater};
use localwriter_engine::recovery::SessionEndCopies;

use crate::dialogs_insert::InsertDialog;
use crate::dialogs_review::{RestrictPane, ReviewDialog};
use crate::{WordApp, colors, dialogs::Dialog, file_browser, panes};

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

/// The passes in which a dialog settles what it shows: it measures, and gives the keyboard to a control.
const SETTLES: u8 = 3;

/// Takes what a dialog holds without keeping a copy of it.
struct Digest(DefaultHasher);

impl std::fmt::Write for Digest {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.write(s.as_bytes());
        Ok(())
    }
}

impl Digest {
    fn add(&mut self, held: &dyn std::fmt::Debug) {
        if std::fmt::Write::write_fmt(self, format_args!("{held:?};")).is_err() {
            // Another number than any other time: what can't be told counts as changed.
            Instant::now().hash(&mut self.0);
        }
    }
}

/// What a close would lose of `dialog`, as a number to compare. Not the page of it that shows, what is picked or looked for
/// in its lists, nor what it was given to work on: Paste Special carries the clipboard, which can be megabytes.
fn content(dialog: &Dialog) -> u64 {
    let mut held = Digest(DefaultHasher::new());
    match dialog {
        Dialog::PasteSpecial { choice, .. } => choice.hash(&mut held.0),
        // A list of thousands of people.
        Dialog::RecipientList { fields, rows, filter, .. } => {
            (fields, rows).hash(&mut held.0);
            held.add(&(&filter.rules, &filter.sort));
        }
        Dialog::Paragraph { .. } => {
            let mut dialog = dialog.clone();
            if let Dialog::Paragraph { tab, .. } = &mut dialog {
                *tab = 0;
            }
            held.add(&dialog);
        }
        Dialog::Borders { form } => {
            let mut form = form.clone();
            form.tab = 0;
            held.add(&form);
        }
        Dialog::Link { url, text, pick, .. } => held.add(&(url, text, pick)),
        Dialog::Bookmark { name, .. } => name.hash(&mut held.0),
        Dialog::TableStyle { name, based_on, regions, .. } => held.add(&(name, based_on, regions)),
        Dialog::DefineList { form } => held.add(&form.levels),
        Dialog::Insert(form) => match &**form {
            InsertDialog::Symbol(f) => held.add(&(&f.font, f.selected, f.special)),
            _ => held.add(form),
        },
        Dialog::Review(form) => match &**form {
            ReviewDialog::AutoCorrect(f) => held.add(&(&f.options, &f.from, &f.to, &f.exception)),
            ReviewDialog::Compare(_) => held.add(form),
        },
        // What these change is changed at once; only what is being typed waits.
        Dialog::CustomizeKeyboard { form } => form.pressed.hash(&mut held.0),
        Dialog::CustomizeRibbon { form } => form.renaming.hash(&mut held.0),
        Dialog::Organizer { form } => form.rename.hash(&mut held.0),
        Dialog::CustomProperties(form) => {
            // A click on a row fills the boxes with it.
            let row = form.props.get(form.selected).is_some_and(|p| p.name == form.name && p.value == form.value);
            held.add(&(&form.props, (!row).then_some((&form.name, &form.value))));
        }
        _ => held.add(dialog),
    }
    held.0.finish()
}

/// What a person began in one window and a close of it would lose.
#[derive(Default)]
pub(crate) struct Begun {
    /// The dialog that is up, and what it held as it came up.
    dialog: Option<egui::Id>,
    passes: u8,
    was: u64,
    /// The last pass ended with the keyboard in a text field, the page aside.
    pub(crate) field: bool,
    /// A close was asked for: the next pass draws no menu and no list.
    pub(crate) put_lists_away: bool,
    /// This pass is that one.
    pub(crate) lists_away: bool,
    /// The text field that a shortcut about files was pressed in, while what the shortcut brought up has the window.
    pub(crate) from: Option<LeftField>,
}

/// Where the keyboard goes back to.
pub(crate) struct LeftField {
    field: egui::Id,
    document: u64,
    /// Find and Replace, whose place a question took.
    find: Option<Dialog>,
    /// The passes drawn since the window is free again, the field not there yet.
    passes: u8,
}

impl Begun {
    /// The dialog `id` is about to be drawn, as `dialog`.
    pub(crate) fn see(&mut self, ctx: &egui::Context, id: egui::Id, dialog: &Dialog) {
        if self.dialog != Some(id) {
            (self.dialog, self.passes) = (Some(id), 0);
        }
        if self.passes >= SETTLES {
            return;
        }
        // What opened it is still in the first pass's input; from the second on, input is the person's in the dialog.
        let used = |e: &egui::Event| {
            use egui::Event::{AccessKitActionRequest, Cut, Ime, Key, Paste, PointerButton, Text};
            matches!(
                e,
                Text(_) | Paste(_) | Cut | Ime(_) | AccessKitActionRequest(_) | Key { pressed: true, .. } | PointerButton { pressed: true, .. }
            )
        };
        if self.passes > 0 && ctx.input(|i| i.events.iter().any(used)) {
            self.passes = SETTLES;
            return;
        }
        if compared(dialog) {
            self.was = content(dialog);
        }
        self.passes += 1;
    }

    /// No dialog is up.
    pub(crate) fn no_dialog(&mut self) {
        (self.dialog, self.passes) = (None, 0);
    }

    /// Whether the person changed something in `dialog` that a close would lose.
    fn changed(&self, dialog: &Dialog) -> bool {
        match dialog {
            // A password is never written, not even here.
            Dialog::EncryptPassword { password, confirm, .. } => !password.is_empty() || !confirm.is_empty(),
            _ => compared(dialog) && self.passes > 0 && self.was != content(dialog),
        }
    }
}

/// Whether what `dialog` held as it came up says that a person changed it. Not the question of a close itself; and what is
/// looked for, or typed to open something, is no work.
fn compared(dialog: &Dialog) -> bool {
    let other = matches!(
        dialog,
        Dialog::SaveChanges { .. }
            | Dialog::Find { .. }
            | Dialog::FindRecipient { .. }
            | Dialog::SelectTable { .. }
            | Dialog::Password { .. }
            | Dialog::EncryptPassword { .. }
    );
    holds(dialog) && !other
}

/// What a person closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Close {
    App,
    /// The document of the window, and the window with it.
    Document,
}

/// How many fields in a row a close ends: one that takes the keyboard back in every pass must not hold it for good.
const FIELDS: u8 = 3;

/// How long the reason of a close that was held stays on the screen, in milliseconds.
const NOTICE: f64 = 8000.0;

/// The closes asked for that have yet to run, and what one that was held said.
#[derive(Default)]
pub(crate) struct Closing {
    /// The close to ask again once `window` has drawn without the keyboard in its field.
    again: Option<Again>,
    fields: u8,
    notice: Option<Notice>,
    /// A shortcut pressed in a text field, to run once the field has given its text to the document.
    shortcut: Option<Shortcut>,
}

struct Shortcut {
    command: &'static str,
    window: u64,
    field: egui::Id,
    /// The field lost the keyboard, and is drawn in this pass.
    let_go: bool,
}

/// Whether `command` saves the document, and does nothing else with it.
pub(crate) fn saves(command: &str) -> bool {
    matches!(command, "file.save" | "file.saveAs")
}

/// How many passes a field that has to have the keyboard back is waited for.
const RETURNS: u8 = 2;

struct Again {
    what: Close,
    window: u64,
    /// The field lost the keyboard, and has been drawn since.
    let_go: bool,
}

struct Notice {
    window: u64,
    text: String,
    until: f64,
}

/// Whether `dialog` holds what the person typed or chose, or a question that waits for them. One that
/// only shows something, or looks for it, does not.
pub(crate) fn holds(dialog: &Dialog) -> bool {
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
    /// The update card for this frame (`show` is [`Updater::show_unless`]).
    pub(crate) fn update_step(&mut self, ctx: &egui::Context, show: impl FnOnce(&mut Updater, &egui::Context, Option<&str>) -> Action) {
        // The restart helper is scheduled before the app closes, so no update starts over open work.
        let held_by = self.open_work(ctx, Instant::now());
        match show(&mut self.updates_rt.updater, ctx, held_by) {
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

    /// A close `what` was asked for with a text field in use and nothing else to ask about: the field gives its text to the
    /// document as it loses the keyboard, so the close is asked again after that. Whether it waits.
    pub(crate) fn waits_for_a_field(&mut self, what: Close) -> bool {
        let window = if self.begun.field {
            self.windows.shown()
        } else {
            match self.windows.other_with(|w| w.begun.field).filter(|_| what == Close::App) {
                Some(window) => window,
                None => return false,
            }
        };
        let Some(ctx) = self.ctx.clone().filter(|_| self.closing.fields < FIELDS) else { return false };
        self.closing.again = Some(Again { what, window, let_go: false });
        // Minimized, the window would draw when the person brings it back.
        if !self.windows.each_is_drawn() {
            // One window alone is drawn, and the field lets go as its own is.
            self.show_window(window);
        }
        crate::windows::draw_hidden(&ctx);
        true
    }

    /// Whether a close waits for a field.
    pub(crate) fn waits_to_close(&self) -> bool {
        self.closing.again.is_some()
    }

    /// As the drawn window's pass begins: what a close asked for puts away its menus and lists, and takes the
    /// keyboard from the field it waits for.
    pub(crate) fn begin_closing(&mut self, ctx: &egui::Context) {
        self.begun.lists_away = std::mem::take(&mut self.begun.put_lists_away);
        if self.begun.lists_away {
            egui::Popup::close_all(ctx);
        }
        let shown = self.windows.shown();
        if let Some(again) = self.closing.again.as_mut().filter(|again| again.window == shown) {
            ctx.memory_mut(egui::Memory::stop_text_input);
            again.let_go = true;
        }
        if let Some(shortcut) = self.closing.shortcut.as_mut().filter(|s| s.window == shown) {
            ctx.memory_mut(egui::Memory::stop_text_input);
            shortcut.let_go = true;
        }
    }

    /// The shortcut of `command`, about files, was pressed with the keyboard in `field`: a save has to have the text that is there.
    pub(crate) fn after_the_field(&mut self, ctx: &egui::Context, command: &'static str, field: egui::Id) {
        self.closing.shortcut = Some(Shortcut { command, window: self.windows.shown(), field, let_go: false });
        ctx.request_repaint();
    }

    /// As the drawn window's pass ends: runs the shortcut that waited for a field, which then goes on having the keyboard.
    pub(crate) fn run_after_field(&mut self, ctx: &egui::Context) {
        let shown = self.windows.shown();
        let Some(shortcut) = self.closing.shortcut.take_if(|s| s.let_go && s.window == shown) else { return };
        let document = self.session.document_id();
        let mut find = self.dialog.clone().filter(|d| matches!(d, Dialog::Find { .. }));
        if let Err(e) = self.run(shortcut.command, serde_json::json!({})) {
            // The command said so on the status bar.
            log::info!("{}: {e}", shortcut.command);
        }
        let same = self.windows.shown() == shown && self.session.document_id() == document;
        if let Some(Dialog::Find { focus, .. }) = &mut find {
            *focus = false;
        }
        let find = find.filter(|_| !matches!(self.dialog, Some(Dialog::Find { .. })));
        self.begun.from = same.then_some(LeftField { field: shortcut.field, document, find, passes: 0 });
        // Also a box of Find and Replace, and while the system asks where to save. What came up over the document keeps the keyboard.
        if same && !self.ui.backstage && crate::keys::document_hears(self, ctx) && ctx.memory(|m| m.focused().is_none()) {
            ctx.memory_mut(|m| m.request_focus(shortcut.field));
            self.canvas.want_focus = false;
            ctx.request_repaint();
        }
    }

    /// Whether the field in use lets go of the keyboard in this pass only for a save, and has it back right after: nobody left it.
    pub(crate) fn lets_go_to_save(&self) -> bool {
        let shown = self.windows.shown();
        self.closing.shortcut.as_ref().is_some_and(|s| s.let_go && s.window == shown && saves(s.command))
    }

    /// `Ctrl+W` over a dialog that only shows something: the document closes as by its window's button, once the windows have
    /// drawn, and the dialog goes first, since the window may stay with nothing in it.
    pub(crate) fn close_over_what_shows(&mut self, ctx: &egui::Context) {
        self.dialog = None;
        self.closing.again = Some(Again { what: Close::Document, window: self.windows.shown(), let_go: true });
        ctx.request_repaint();
    }

    /// As the drawn window's pass ends.
    pub(crate) fn end_closing(&mut self, ctx: &egui::Context) {
        self.back_to_the_field(ctx);
        self.begun.field = ctx.text_edit_focused();
        // A save is over once it asks nothing, and no field lets go for it.
        if !self.file_dialog_open() && !self.lets_go_to_save() {
            panes::reply_save_is_over(self);
        }
    }

    /// The print page, the question or the list of files that a shortcut brought up is gone, with nothing done about the
    /// document: the field the shortcut was pressed in has the keyboard again, unless the person gave it to something else.
    fn back_to_the_field(&mut self, ctx: &egui::Context) {
        let Some(from) = &mut self.begun.from else { return };
        if from.document != self.session.document_id() {
            self.begun.from = None;
            return;
        }
        let asks = self.dialog.as_ref().is_some_and(|d| !matches!(d, Dialog::Find { .. }));
        if asks || self.ui.backstage || self.file_dialog_open() || self.waits_to_close() || !crate::keys::document_hears(self, ctx) {
            return;
        }
        let Some(from) = &mut self.begun.from else { return };
        if self.dialog.is_none() && from.find.is_some() {
            self.dialog = from.find.take();
            ctx.request_repaint();
            return;
        }
        let field = from.field;
        let page = self.canvas.widget_id.map(|(id, _)| id);
        // The button that answered has it still in the pass it was drawn last.
        let has = ctx.memory(|m| m.focused());
        let free = has.is_none_or(|id| Some(id) == page);
        if has == Some(field) {
            self.begun.from = None;
        } else if free && ctx.viewport(|v| v.this_pass.widgets.contains(field)) {
            self.begun.from = None;
            ctx.memory_mut(|m| m.request_focus(field));
            // The page was to have it.
            (self.canvas.want_focus, self.canvas.focused) = (false, false);
            ctx.request_repaint();
        } else if from.passes < RETURNS {
            // What was over the window was drawn in its place: the field is there in the next pass.
            from.passes += 1;
            self.canvas.want_focus = false;
            ctx.request_repaint();
        } else {
            self.begun.from = None;
            self.canvas.want_focus = free;
            ctx.request_repaint();
        }
    }

    /// After the windows have drawn: the close that waited for a field is asked again.
    pub(crate) fn close_again(&mut self) {
        // The window it waited for closed meanwhile, field and all (an agent closes documents too): nothing is left to let go.
        if let Some(again) = self.closing.again.as_mut().filter(|again| !self.windows.has(again.window)) {
            again.let_go = true;
        }
        let Some(again) = self.closing.again.take_if(|again| again.let_go) else { return };
        self.closing.fields += 1;
        match again.what {
            Close::App => {
                self.quit();
            }
            Close::Document => {
                // Nothing more to close when the window is gone.
                if self.enter_window(again.window)
                    && let Err(e) = self.run("file.close", serde_json::json!({}))
                {
                    self.hold_close(e);
                }
            }
        }
        if self.closing.again.is_none() {
            self.closing.fields = 0;
        }
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }

    /// Whether a dialog changed since it came up holds the close `what`: its window comes forward and says so. Asking
    /// about the document would take the dialog's place, and what is in it with it.
    pub(crate) fn held_by_a_dialog(&mut self, what: Close) -> bool {
        if !self.dialog.as_ref().is_some_and(|d| self.begun.changed(d)) {
            let other = self.windows.other_with(|w| w.dialog.as_ref().is_some_and(|d| w.begun.changed(d)));
            let Some(window) = other.filter(|_| what == Close::App) else { return false };
            self.show_window(window);
        }
        self.hold_close(tl!("Something is still being edited. Finish or cancel it, then close."));
        true
    }

    /// A close does not happen, because of `why`: said over the page, since a dialog's backdrop and the File page cover
    /// the status bar, and on the status bar too.
    pub(crate) fn hold_close(&mut self, why: impl Into<String>) {
        let text = why.into();
        self.status(text.clone());
        self.closing.notice = Some(Notice { window: self.windows.shown(), text, until: crate::now_ms() + NOTICE });
        self.begun.put_lists_away = true;
        self.bring_back();
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
    }

    /// Why the last close was held, for a while, over everything in the window it was asked of.
    pub(crate) fn show_held_close(&mut self, ctx: &egui::Context) {
        let shown = self.windows.shown();
        let Some(notice) = self.closing.notice.as_ref().filter(|n| n.window == shown) else { return };
        let left = notice.until - crate::now_ms();
        if left <= 0.0 {
            self.closing.notice = None;
            return;
        }
        // Clicks go through it: it covers part of the ribbon.
        let area = egui::Area::new(egui::Id::unique("held-close")).order(egui::Order::Tooltip).interactable(false);
        area.anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 48.0)).show(ctx, |ui| {
            egui::Frame::popup(ui.style()).inner_margin(12.0).show(ui, |ui| {
                ui.set_max_width(420.0);
                let said = ui.add(egui::Label::new(&notice.text).selectable(false));
                ctx.accesskit_node_builder(said.id, |node| node.set_live(egui::accesskit::Live::Assertive));
            });
        });
        ctx.request_repaint_after(Duration::from_secs_f64(left / 1000.0));
    }

    /// What the person started that closing the app now would lose, in the words the update's card refuses with: what to do
    /// about it, the nearest to them first. `None`: nothing. Each line ends by itself in
    /// a bounded time or is on the screen for the person to end: what can stay for good out of sight is
    /// not here, or an update would never install and nobody would know why. What a close loses all the
    /// same is in `AGENTS.md`.
    pub(crate) fn open_work(&mut self, ctx: &egui::Context, now: Instant) -> Option<&'static str> {
        let says = self.background_work();
        let working = self.closing_progress.moving(says, now);
        // A stroke of ink, a drag or a slider; text being typed in a pane, which the click on the card
        // ends (a comment typed goes to the document then).
        let hands = ctx.input(|i| i.pointer.any_down()) || ctx.text_edit_focused();
        // The app does not close while it prints either: it says so and stays.
        let printing = self.printing.busy();
        if self.asking() {
            Some(tl!("Answer or close the open dialog first; the update restarts the app."))
        } else if hands {
            Some(tl!("Finish or cancel what you are drawing or typing first; the update restarts the app."))
        } else if self.has_unsaved_documents() {
            Some(tl!("Save or close your documents first; the update restarts the app."))
        } else if printing || working {
            Some(tl!("Wait for the work in progress to finish first; the update restarts the app."))
        } else {
            None
        }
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
        self.give_typed(None);
        let unsent = self.unsent_comments();
        self.session.save_recovery_now(&unsent, deadline, meanwhile)
    }

    /// The comments and replies being typed, in every open document: the recovery copies have them, and nothing else.
    pub(crate) fn unsent_comments(&self) -> Vec<localwriter_engine::recovery::UnsentComments> {
        let drafts = std::iter::once(&self.comment_drafts).chain(self.parked.values().map(|p| &p.comment_drafts));
        drafts.filter_map(panes::CommentDrafts::unsent).collect()
    }
}

#[cfg(test)]
#[path = "closing_tests.rs"]
mod tests;
