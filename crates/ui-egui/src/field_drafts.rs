//! What is being typed in the fields of the panes and of the ribbon that give their text to the document only as they lose the
//! keyboard: the alternative text of an object or a table, and the size of a picture.
//!
//! Each text is kept here with the object it is for, and never in the field: a press of the mouse on the page selects
//! something else at once, while egui takes the keyboard from a field only as the button comes up, and by then the field is of
//! another object or is not drawn at all. So a text goes to the object it was begun for, selected or not, as its field
//! loses the keyboard, as the field is no longer drawn, before any other change to the document (which could move the
//! object), and before a close, a save or a recovery copy.

use egui::{Key, Response, ViewportId};
use localwriter_doc::para::{InlineObject, OBJ};
use localwriter_doc::{Path, Pos, StoryRef};
use localwriter_engine::{CmdError, Selection, Session};
use serde_json::{Value, json};

use crate::WordApp;

/// How long a text stays in its field alone, in milliseconds, once the person stops typing: from then on the document has it,
/// and so does the next recovery copy. The time between those.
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

    /// The selection its command works on; `None` when what was there is gone.
    fn selection(&self, session: &Session) -> Option<Selection> {
        match self {
            Place::Object(pos) | Place::PictureWidth(pos) | Place::PictureHeight(pos) => {
                let object = session.doc.para_at(pos)?.object_at(pos.off).filter(|o| o.is_drawing())?;
                if !matches!(self, Place::Object(_)) && !matches!(object, InlineObject::Image { .. }) {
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

    /// Writes `text` there, as one step to undo, and leaves the selection as it is.
    fn write(&self, session: &mut Session, text: &str) -> Result<(), CmdError> {
        let Some((command, params)) = self.command(text) else { return Ok(()) };
        let Some(there) = self.selection(session) else {
            log::warn!("{command}: what was being described is gone, and the text with it");
            return Ok(());
        };
        let here = std::mem::replace(&mut session.sel, there);
        let written = session.run(command, &params);
        session.sel = here;
        written.map(|_| ())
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
    /// The revision of the document that has what was given so far: what follows is of the same step to undo.
    given: Option<u64>,
}

impl Draft {
    /// The document does not have it.
    fn waits(&self) -> bool {
        self.text != self.now
    }
}

/// The texts begun, in every window.
#[derive(Default)]
pub(crate) struct FieldDrafts(Vec<Draft>);

impl FieldDrafts {
    /// Whether there is a text that `document` does not have yet.
    pub(crate) fn wait(&self, document: u64) -> bool {
        self.0.iter().any(|d| d.document == document && d.waits())
    }
}

fn pass(ctx: &egui::Context) -> (ViewportId, u64) {
    (ctx.viewport_id(), ctx.cumulative_pass_nr())
}

impl WordApp {
    fn field_draft(&self, field: &'static str, place: &Place) -> Option<usize> {
        let (document, window) = (self.session.document_id(), self.windows.shown());
        self.field_drafts.0.iter().position(|d| d.document == document && d.window == window && d.field == field && d.place == *place)
    }

    /// What `field`, about to be drawn for `place`, shows: the text begun there, or `current`, what the document has.
    pub(crate) fn typed_in(&self, field: &'static str, place: &Place, current: &str) -> String {
        let begun = self.field_draft(field, place).and_then(|i| self.field_drafts.0.get(i)).filter(|d| d.waits());
        begun.map_or(current, |d| &d.text).to_string()
    }

    /// After `field` was drawn as `r`, with `text` in it: keeps what is being typed, and gives it to the document as the
    /// field loses the keyboard. Esc puts back what was there.
    pub(crate) fn typed_in_field(&mut self, field: &'static str, place: &Place, r: &Response, text: &str, current: &str) {
        let at = match self.field_draft(field, place) {
            Some(at) => at,
            None if r.changed() => {
                let (document, window) = (self.session.document_id(), self.windows.shown());
                let (was, now) = (current.to_string(), current.to_string());
                let (place, drawn) = (place.clone(), pass(&r.ctx));
                self.field_drafts.0.push(Draft { document, window, field, place, text: String::new(), was, now, drawn, typed: 0.0, given: None });
                self.field_drafts.0.len() - 1
            }
            None => return,
        };
        let Some(draft) = self.field_drafts.0.get_mut(at) else { return };
        if r.changed() || !draft.waits() {
            draft.text = text.to_string();
        }
        if r.changed() {
            draft.typed = crate::now_ms();
        }
        draft.now = current.to_string();
        draft.drawn = pass(&r.ctx);
        if crate::widgets::keeps_keyboard(r) {
            return;
        }
        let mut draft = self.field_drafts.0.remove(at);
        if r.lost_focus() && r.ctx.input(|i| i.key_pressed(Key::Escape)) {
            draft.text.clone_from(&draft.was);
        }
        self.give(&mut draft);
    }

    /// `field` has another value now, which the document takes at once: what was begun in it is over.
    pub(crate) fn forget_typed(&mut self, field: &'static str, place: &Place) {
        if let Some(at) = self.field_draft(field, place) {
            self.field_drafts.0.remove(at);
        }
    }

    fn give(&mut self, draft: &mut Draft) {
        if !draft.waits() || !self.session.is_open(draft.document) {
            return;
        }
        let given = self.session.with_document(draft.document, |session| {
            if draft.given == Some(session.rev()) {
                session.join_next_undo();
            }
            draft.place.write(session, &draft.text)?;
            Ok(session.rev())
        });
        match given.and_then(|r| r) {
            Ok(rev) => draft.given = Some(rev),
            Err(e) => self.status(e.to_string()),
        }
        draft.now.clone_from(&draft.text);
    }

    /// As the drawn window's pass ends: the texts whose field is not on the screen any more go to the document.
    pub(crate) fn give_left_fields(&mut self, ctx: &egui::Context) {
        if self.field_drafts.0.is_empty() {
            return;
        }
        let (window, pass) = (self.windows.shown(), pass(ctx));
        let left = |d: &Draft| if d.window == window { d.drawn != pass } else { !self.windows.has(d.window) };
        let (mut left, kept) = std::mem::take(&mut self.field_drafts.0).into_iter().partition::<Vec<_>, _>(left);
        self.field_drafts.0 = kept;
        for draft in &mut left {
            self.give(draft);
        }
        if !left.is_empty() {
            // The page and the title were drawn without it.
            ctx.request_repaint();
        }
    }

    /// Gives every text that waits for `document` (`None`: for any) to it, before something that has to have them. A field
    /// that is still in use goes on, with the document having what is in it.
    pub(crate) fn give_typed(&mut self, document: Option<u64>) {
        self.give_those(|d| document.is_none_or(|id| id == d.document));
    }

    /// Gives the texts nobody has typed in for a while, for the recovery copies.
    pub(crate) fn give_paused(&mut self, ctx: &egui::Context) {
        let now = crate::now_ms();
        self.give_those(|d| now - d.typed >= PAUSE);
        let next = self.field_drafts.0.iter().filter(|d| d.waits()).map(|d| d.typed + PAUSE - now).min_by(f64::total_cmp);
        if let Some(wait) = next {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.max(0.0) / 1000.0));
        }
    }

    fn give_those(&mut self, which: impl Fn(&Draft) -> bool) {
        let mut drafts = std::mem::take(&mut self.field_drafts.0);
        for draft in drafts.iter_mut().filter(|d| which(d)) {
            self.give(draft);
        }
        self.field_drafts.0 = drafts;
    }

    /// The person stopped typing long ago.
    #[cfg(test)]
    pub(crate) fn pause_typing(&mut self) {
        for draft in &mut self.field_drafts.0 {
            draft.typed -= PAUSE;
        }
    }
}
