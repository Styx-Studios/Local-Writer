//! What is being typed in the fields of the panes and of the ribbon that give their text to the document only as they lose the
//! keyboard: the alternative text of an object or a table, and the size of a picture.
//!
//! Each text is kept here with the object it is for, and never in the field: a press of the mouse on the page selects
//! something else at once, while egui takes the keyboard from a field only as the button comes up, and by then the field is of
//! another object or is not drawn at all. So a text goes to the object it was begun for, selected or not, as its field
//! loses the keyboard, as the field is no longer drawn, and before anything else is done to the document.
//!
//! The object is known by its position, which is good only while the document is the one the field was drawn over. So whatever
//! may change a document has the texts given first: [`WordApp::execute`] before every command, and the few that go to the
//! [`Session`] without it (an agent's command for another document, Zotero, the assistant). A text whose document changed all
//! the same is not written anywhere: the status bar says so, with the text.

use egui::{Key, Response, ViewportId};
use localwriter_doc::para::{InlineObject, OBJ};
use localwriter_doc::{Path, Pos, StoryRef};
use localwriter_engine::{CmdError, Selection, Session};
use serde_json::{Value, json};

use crate::WordApp;

/// How long a text stays in its field alone, in milliseconds, once the person stops typing: from then on the document has it,
/// and so does the next recovery copy. The time between those. Not a number: half of one is another size.
const PAUSE: f64 = 10_000.0;

/// What a field is for: where in the document its text goes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Place {
    /// The description of the object at a position.
    Object(Pos),
    TableTitle(StoryRef, Path),
    TableText(StoryRef, Path),
    /// The width of the picture at a position, in the unit of the interface.
    PictureWidth(Pos),
    PictureHeight(Pos),
}

impl Place {
    /// The command that writes there, and its parameters.
    fn command(&self, text: &str) -> Option<(&'static str, Value)> {
        let side = |name: &str| {
            let v: f32 = text.parse().ok()?;
            Some(("picture.size", json!({name: v * crate::options::unit().pt_per_unit()})))
        };
        match self {
            Place::Object(_) => Some(("object.altText", json!({"text": text}))),
            Place::TableTitle(..) => Some(("table.altText", json!({"title": text}))),
            Place::TableText(..) => Some(("table.altText", json!({"text": text}))),
            Place::PictureWidth(_) => side("width"),
            Place::PictureHeight(_) => side("height"),
        }
    }

    /// What its field is called.
    fn name(&self) -> &'static str {
        match self {
            Place::Object(_) => tl!("Alt text"),
            Place::TableTitle(..) => tl!("Title:"),
            Place::TableText(..) => tl!("Description:"),
            Place::PictureWidth(_) => tl!("Width:"),
            Place::PictureHeight(_) => tl!("Height:"),
        }
        .trim_end_matches([':', ' ', '\u{a0}'])
    }

    fn is_number(&self) -> bool {
        matches!(self, Place::PictureWidth(_) | Place::PictureHeight(_))
    }

    /// The selection its command works on; `None` when what was there is gone.
    fn selection(&self, session: &Session) -> Option<Selection> {
        match self {
            Place::Object(pos) | Place::PictureWidth(pos) | Place::PictureHeight(pos) => {
                let object = session.doc.para_at(pos)?.object_at(pos.off).filter(|o| o.is_drawing())?;
                if self.is_number() && !matches!(object, InlineObject::Image { .. }) {
                    return None;
                }
                Some(Selection { anchor: pos.clone(), focus: Pos { off: pos.off + OBJ.len_utf8(), ..pos.clone() } })
            }
            Place::TableTitle(story, table) | Place::TableText(story, table) => {
                session.doc.table(*story, table)?;
                let mut first = table.clone();
                first.0.extend([0, 0, 0]);
                Some(Selection::caret(Pos::new(*story, first, 0)))
            }
        }
    }

    /// Whether the command would work there with the selection as it is.
    fn selected(&self, session: &Session) -> bool {
        match self {
            Place::Object(pos) | Place::PictureWidth(pos) | Place::PictureHeight(pos) => {
                localwriter_engine::cmd::objects::selected(session).is_some_and(|(at, _)| at == *pos)
            }
            Place::TableTitle(story, table) | Place::TableText(story, table) => {
                let focus = &session.sel.focus;
                focus.story == *story && focus.path.cell().is_some_and(|(at, _, _)| at == *table)
            }
        }
    }

    /// Writes `text` there, as one step to undo, and leaves the selection as it is. `Ok(false)` when what was there is gone.
    /// It is not what Repeat repeats, and a macro being recorded has it only if it would find the same object.
    fn write(&self, session: &mut Session, text: &str) -> Result<bool, CmdError> {
        let Some((command, params)) = self.command(text) else { return Ok(true) };
        let Some(there) = self.selection(session) else { return Ok(false) };
        let last = session.last_command.clone();
        let written = if self.selected(session) {
            session.run(command, &params)
        } else {
            let here = std::mem::replace(&mut session.sel, there);
            let recording = session.recording.take();
            let written = session.run(command, &params);
            (session.sel, session.recording) = (here, recording);
            written
        };
        session.last_command = last;
        written.map(|_| true)
    }
}

/// A text begun in a field.
struct Draft {
    document: u64,
    window: u64,
    /// Which of the fields for the same place.
    field: &'static str,
    place: Place,
    text: String,
    /// What the document had as the typing began, for Esc.
    was: String,
    /// What the document has.
    now: String,
    /// The viewport's pass in which the field was last drawn.
    drawn: (ViewportId, u64),
    /// When it was last changed.
    typed: f64,
    /// The revision of the document that `place` is about.
    rev: u64,
    /// The revision of the document that has what was given so far: what follows is of the same step to undo.
    given: Option<u64>,
    /// The document had nothing to save before that step, and was not saved since.
    clean: bool,
    /// Why the document refused it as it is: it stays in its field, and is not offered again until it changes, the person
    /// comes back to the field, or a save or a close has to have it.
    refused: Option<String>,
    /// The question about closing told the person of it, as it is.
    told: bool,
}

/// How a text was taken by its document.
enum Taken {
    Written,
    /// The document changed under it.
    Lost,
    Refused(CmdError),
}

impl Draft {
    /// The document does not have it.
    fn waits(&self) -> bool {
        self.text != self.now
    }

    fn write(&mut self, session: &mut Session) -> Taken {
        let before = session.rev();
        if self.rev != before {
            return Taken::Lost;
        }
        let (joins, saved) = (self.given == Some(before), !session.dirty);
        if joins {
            session.join_next_undo();
        }
        match self.place.write(session, &self.text) {
            Ok(true) => {}
            Ok(false) => return Taken::Lost,
            Err(e) => return Taken::Refused(e),
        }
        if session.rev() != before {
            self.given = Some(session.rev());
            self.clean = if joins { self.clean && !saved } else { saved };
        }
        self.now.clone_from(&self.text);
        Taken::Written
    }

    /// Esc: the document goes back to what it had, and to having nothing to save, when all it had since is this text.
    fn put_back(&mut self, session: &mut Session) {
        self.text.clone_from(&self.was);
        // A macro has the text already, and needs the one that takes it back.
        if self.waits() && self.given == Some(session.rev()) && session.recording.is_none() {
            let saved = !session.dirty;
            session.take_back();
            session.dirty = !self.clean || saved;
            self.now.clone_from(&self.was);
        }
    }
}

/// What the status bar has to say of a text.
struct Said {
    text: String,
    /// When it happened: the status of a command that came after it is shown with it.
    at: f64,
    /// The text is not in its field any more, nor in the document.
    lost: bool,
}

/// The texts begun, in every window.
#[derive(Default)]
pub(crate) struct FieldDrafts {
    texts: Vec<Draft>,
    said: Vec<Said>,
}

impl FieldDrafts {
    /// Whether there is a text that `document` does not have yet.
    pub(crate) fn wait(&self, document: u64) -> bool {
        self.texts.iter().any(|d| d.document == document && d.waits())
    }

    /// Whether there is one that was not refused.
    pub(crate) fn can_give(&self, document: u64) -> bool {
        self.texts.iter().any(|d| d.document == document && d.waits() && d.refused.is_none())
    }

    fn say(&mut self, text: String, lost: bool) {
        self.said.push(Said { text, at: crate::now_ms(), lost });
    }

    /// The texts that `document` refused, each with its reason, for the question about closing it: the person knows of them.
    pub(crate) fn tell_refused(&mut self, document: u64) -> Vec<String> {
        let mut lines = Vec::new();
        for draft in self.texts.iter_mut().filter(|d| d.document == document && d.waits()) {
            if let Some(why) = &draft.refused {
                draft.told = true;
                lines.push(crate::refused_line(draft.place.name(), &draft.text, why));
            }
        }
        lines
    }

    /// Lets go of the texts that `document` refused and that the person was told of.
    pub(crate) fn forget_told(&mut self, document: u64) {
        self.texts.retain(|d| d.document != document || d.refused.is_none() || !d.told);
    }

    /// What was lost and nobody was told of yet.
    pub(crate) fn take_lost(&mut self) -> Option<String> {
        let (lost, rest) = std::mem::take(&mut self.said).into_iter().partition::<Vec<_>, _>(|s| s.lost);
        self.said = rest;
        (!lost.is_empty()).then(|| lost.into_iter().map(|s| s.text).collect::<Vec<_>>().join(" "))
    }

    /// Runs `change`, which moves no object, on the document of text `at`: the others typed for that document are still good.
    fn on_its_document<R>(&mut self, at: usize, session: &mut Session, change: impl FnOnce(&mut Draft, &mut Session) -> R) -> Option<R> {
        let draft = self.texts.get_mut(at)?;
        let document = draft.document;
        // An error: the document has closed.
        let (r, before, after) = session
            .with_document(document, |s| {
                let before = s.rev();
                let r = change(draft, s);
                (r, before, s.rev())
            })
            .ok()?;
        for other in self.texts.iter_mut().filter(|d| d.document == document && d.rev == before) {
            other.rev = after;
        }
        Some(r)
    }

    fn give(&mut self, at: usize, session: &mut Session) {
        if !self.texts.get(at).is_some_and(|d| d.waits() && d.refused.is_none()) {
            return;
        }
        match self.on_its_document(at, session, Draft::write) {
            Some(Taken::Lost) => self.lose(at),
            Some(Taken::Refused(e)) => {
                let why = crate::said(&e.to_string());
                self.say(why.clone(), false);
                if let Some(draft) = self.texts.get_mut(at) {
                    (draft.refused, draft.told) = (Some(why), false);
                }
            }
            Some(Taken::Written) | None => {}
        }
    }

    /// Text `at` has no place to go: the person is told, and has it to type again.
    fn lose(&mut self, at: usize) {
        let draft = self.texts.remove(at);
        log::warn!("{:?}: the document changed under what was being typed", draft.place);
        let why = tl!("The document changed before what you typed in a field could be kept. You had typed: {text}");
        self.say(crate::i18n::fmt(why, &[("text", &draft.text)]), true);
    }

    /// Gives the texts that `which` picks to their documents.
    fn give_those(&mut self, session: &mut Session, which: impl Fn(&Draft) -> bool) {
        // From the last: one that is lost leaves the list.
        for at in (0..self.texts.len()).rev() {
            if self.texts.get(at).is_some_and(&which) {
                self.give(at, session);
            }
        }
    }

    /// Gives every text that waits for the active document of `session`, about to change.
    pub(crate) fn give_before(&mut self, session: &mut Session) {
        self.give_for(session, Some(session.document_id()));
    }

    /// Gives every text that waits for `document`, or for any.
    fn give_for(&mut self, session: &mut Session, document: Option<u64>) {
        self.give_those(session, |d| document.is_none_or(|id| id == d.document));
    }
}

fn pass(ctx: &egui::Context) -> (ViewportId, u64) {
    (ctx.viewport_id(), ctx.cumulative_pass_nr())
}

impl WordApp {
    fn field_draft(&self, field: &'static str, place: &Place) -> Option<usize> {
        let (document, window) = (self.session.document_id(), self.windows.shown());
        self.field_drafts.texts.iter().position(|d| d.document == document && d.window == window && d.field == field && d.place == *place)
    }

    /// What `field`, about to be drawn for `place`, shows: the text begun there, or `current`, what the document has.
    pub(crate) fn typed_in(&self, field: &'static str, place: &Place, current: &str) -> String {
        let begun = self.field_draft(field, place).and_then(|i| self.field_drafts.texts.get(i));
        begun.filter(|d| d.waits() && d.rev == self.session.rev()).map_or(current, |d| &d.text).to_string()
    }

    /// After `field` was drawn as `r`, with `text` in it: keeps what is being typed, and gives it to the document as the
    /// field loses the keyboard. Esc puts back what was there.
    pub(crate) fn typed_in_field(&mut self, field: &'static str, place: &Place, r: &Response, text: &str, current: &str) {
        let rev = self.session.rev();
        let begun = self.field_draft(field, place);
        if let Some(at) = begun.filter(|at| self.field_drafts.texts.get(*at).is_some_and(|d| d.waits() && d.rev != rev)) {
            self.field_drafts.lose(at);
        }
        let at = match self.field_draft(field, place) {
            Some(at) => at,
            None if r.changed() => {
                let (document, window) = (self.session.document_id(), self.windows.shown());
                let (was, now) = (current.to_string(), current.to_string());
                let (place, drawn) = (place.clone(), pass(&r.ctx));
                self.field_drafts.texts.push(Draft {
                    document,
                    window,
                    field,
                    place,
                    text: current.to_string(),
                    was,
                    now,
                    drawn,
                    typed: 0.0,
                    rev,
                    given: None,
                    clean: false,
                    refused: None,
                    told: false,
                });
                self.field_drafts.texts.len() - 1
            }
            None => return,
        };
        let Some(draft) = self.field_drafts.texts.get_mut(at) else { return };
        if !draft.waits() {
            // The person sees the field over the document as it is.
            draft.rev = rev;
            draft.text = text.to_string();
        }
        if r.changed() {
            draft.text = text.to_string();
            draft.typed = crate::now_ms();
            draft.refused = None;
        }
        if r.gained_focus() {
            // The person is at it again: Enter says again why it is not taken, and so does a pause as long as the first.
            draft.typed = crate::now_ms();
            draft.refused = None;
        }
        draft.now = current.to_string();
        draft.drawn = pass(&r.ctx);
        if crate::widgets::keeps_keyboard(r) {
            return;
        }
        if r.lost_focus() && r.ctx.input(|i| i.key_pressed(Key::Escape)) {
            let _ = self.field_drafts.on_its_document(at, &mut self.session, Draft::put_back);
        }
        self.field_drafts.give(at, &mut self.session);
        // One that was refused stays in its field.
        self.field_drafts.texts.retain(|d| d.waits() || d.drawn != pass(&r.ctx) || d.field != field || d.place != *place);
    }

    /// `field` has another value now, which the document takes at once: what was begun in it is over.
    pub(crate) fn forget_typed(&mut self, field: &'static str, place: &Place) {
        if let Some(at) = self.field_draft(field, place) {
            self.field_drafts.texts.remove(at);
        }
    }

    /// As a window's pass ends: the status bar says what became of the texts that were not taken, along with what the command
    /// that made them go said after it. What is lost comes first, as the bar has room for the first sentences alone, and its
    /// reason, which it ends with, is not said again before it.
    pub(crate) fn say_about_fields(&mut self, ctx: &egui::Context) {
        let said = std::mem::take(&mut self.field_drafts.said);
        let Some(first) = said.first().map(|s| s.at) else { return };
        let after = self.status_msg.iter().filter(|(_, at)| *at >= first).map(|(text, _)| text.clone());
        let (lost, refused) = said.into_iter().partition::<Vec<_>, _>(|s| s.lost);
        let mut all: Vec<String> = Vec::new();
        for text in lost.into_iter().map(|s| s.text).chain(after).chain(refused.into_iter().map(|s| s.text)) {
            if !all.iter().any(|told| told.contains(&text)) {
                all.push(text);
            }
        }
        self.status(all.join(" "));
        // The status bar was drawn without it.
        ctx.request_repaint();
    }

    /// As the drawn window's pass ends: the texts whose field is not on the screen any more go to the document.
    pub(crate) fn give_left_fields(&mut self, ctx: &egui::Context) {
        let (window, pass) = (self.windows.shown(), pass(ctx));
        let windows = &self.windows;
        let gone = |d: &Draft| !windows.has(d.window);
        let left = |d: &Draft| if d.window == window { d.drawn != pass } else { gone(d) };
        if !self.field_drafts.texts.iter().any(left) {
            return;
        }
        self.field_drafts.give_those(&mut self.session, left);
        // Its window closed and the document is still open: there is no field to keep a refused text in.
        let session = &self.session;
        let (mut dropped, mut reasons) = (Vec::new(), Vec::new());
        for draft in self.field_drafts.texts.iter().filter(|d| gone(d) && d.waits() && session.is_open(d.document)) {
            let Some(why) = &draft.refused else { continue };
            dropped.push(crate::not_kept_line(draft.place.name(), &draft.text));
            if !reasons.contains(why) {
                reasons.push(why.clone());
            }
        }
        if !dropped.is_empty() {
            dropped.append(&mut reasons);
            self.field_drafts.say(dropped.join(" "), true);
        }
        let before = self.field_drafts.texts.len();
        self.field_drafts.texts.retain(|d| !left(d) || (d.waits() && !gone(d)));
        if self.field_drafts.texts.len() != before {
            // The page and the title were drawn without it.
            ctx.request_repaint();
        }
    }

    /// Gives every text that waits for `document` (`None`: for any) to it, before something that has to have them or that may
    /// change the document. A field that is still in use goes on, with the document having what is in it.
    pub(crate) fn give_typed(&mut self, document: Option<u64>) {
        self.field_drafts.give_for(&mut self.session, document);
    }

    /// Gives the texts of the active document to it, those it refused before too: a save or a close has to have them.
    pub(crate) fn give_again(&mut self) {
        let document = self.session.document_id();
        for draft in self.field_drafts.texts.iter_mut().filter(|d| d.document == document) {
            draft.refused = None;
        }
        self.give_typed(Some(document));
    }

    /// Gives the texts nobody has typed in for a while, for the recovery copies, and forgets those of a document that closed.
    pub(crate) fn give_paused(&mut self, ctx: &egui::Context) {
        let (now, session) = (crate::now_ms(), &self.session);
        self.field_drafts.texts.retain(|d| session.is_open(d.document));
        self.field_drafts.give_those(&mut self.session, |d| !d.place.is_number() && now - d.typed >= PAUSE);
        let waiting = self.field_drafts.texts.iter().filter(|d| d.waits() && d.refused.is_none() && !d.place.is_number());
        if let Some(wait) = waiting.map(|d| d.typed + PAUSE - now).min_by(f64::total_cmp) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.max(0.0) / 1000.0));
        }
    }

    /// `text` is being typed for `place` of the open document, in a field of the drawn window.
    #[cfg(test)]
    pub(crate) fn type_for_test(&mut self, place: Place, text: &str) {
        let (document, window, rev) = (self.session.document_id(), self.windows.shown(), self.session.rev());
        if let Some(draft) = self.field_draft("pane", &place).and_then(|at| self.field_drafts.texts.get_mut(at)) {
            (draft.text, draft.refused) = (text.into(), None);
            return;
        }
        self.field_drafts.texts.push(Draft {
            document,
            window,
            field: "pane",
            place,
            text: text.into(),
            was: String::new(),
            now: String::new(),
            drawn: (ViewportId::ROOT, 0),
            typed: crate::now_ms(),
            rev,
            given: None,
            clean: false,
            refused: None,
            told: false,
        });
    }

    /// The same, in a field of the window that has the first of the texts begun.
    #[cfg(test)]
    pub(crate) fn type_first_window_for_test(&mut self, place: Place, text: &str) {
        self.type_for_test(place, text);
        if let [first, .., last] = self.field_drafts.texts.as_mut_slice() {
            last.window = first.window;
        }
    }

    /// The person stopped typing long ago.
    #[cfg(test)]
    pub(crate) fn pause_typing(&mut self) {
        for draft in &mut self.field_drafts.texts {
            draft.typed -= PAUSE;
        }
    }
}
