//! What a piece of a document names in the document it is in: media keys, list and style ids,
//! notes, comments, revisions… [`walk`] shows every one of them to a [`Refs`], which reads them
//! (a copy taking along what it uses) or changes them (the paste, to what they are called in the
//! document they land in). A new object or property that names something gets its call here.

use std::sync::Arc;

use crate::control::ControlWrap;
use crate::graphic::{Embedded, GraphicItem};
use crate::para::{InlineObject, MAX_GROUP_CHILDREN, OBJ};
use crate::props::{CharProps, ParaProps, PropChange, TableProps};
use crate::section::SectionProps;
use crate::{Block, Paragraph};

/// A visitor of what a piece of a document names in it. A method that returns `false` takes the
/// object holding the name out of the text: it would show nothing, or something else.
pub(crate) trait Refs {
    /// A key of `Document::media`.
    fn media(&mut self, _key: &mut String) -> bool {
        true
    }
    /// An object kept from a file, by its parts in `Document::passthrough`. `false` lets go of
    /// the kept object, not of the picture or drawing that shows it.
    fn embedded(&mut self, _source: &mut Arc<Embedded>) -> bool {
        true
    }
    /// A `Numbering::nums` id (0: no list).
    fn list(&mut self, _num: &mut u32) {}
    /// A style id.
    fn style(&mut self, _id: &mut Option<String>) {}
    /// The `Document::parts` id of a footnote or endnote.
    fn note(&mut self, _id: &mut u32) -> bool {
        true
    }
    /// The `Document::parts` id of a text box's story.
    fn text_box(&mut self, _id: &mut Option<u32>) {}
    /// A `Document::comments` id, on the mark where the commented text starts or on the one where
    /// it ends.
    fn comment(&mut self, _id: &mut u32, _start: bool) -> bool {
        true
    }
    /// An index in `Document::revisions`.
    fn revision(&mut self, _index: &mut Option<u32>) {}
    /// A section's headers and footers are `Document::parts` ids.
    fn section(&mut self, _section: &mut SectionProps) {}
    /// A drawing id connectors use, on the shape (`glued` false) or on a connector's end. `false`
    /// loosens the end.
    fn shape(&mut self, _id: &mut u32, _glued: bool) -> bool {
        true
    }
    /// The number that pairs the ends of an editable range.
    fn editable_range(&mut self, _id: &mut u32) {}
    /// A field code (`CITATION` names a `Document::sources` tag).
    fn field(&mut self, _instr: &mut String) {}
    /// Whether a field shows its code: how it is seen here, not part of the document.
    fn shows_code(&mut self, _on: &mut bool) {}
}

/// Show `r` everything `block` names, the tables' cells included. What text boxes and notes hold
/// is in other stories: walking those is the visitor's job.
pub(crate) fn walk(block: &mut Block, r: &mut dyn Refs) {
    let mut todo = vec![block];
    while let Some(b) = todo.pop() {
        match b {
            Block::Para(p) => walk_para(p, r),
            Block::Table(t) => {
                table_props(&mut t.props, r);
                controls(&mut t.controls, r);
                for row in &mut t.rows {
                    if let Some(x) = row.props.exceptions.as_deref_mut() {
                        table_props(x, r);
                    }
                    change(&mut row.props.fmt_change, r, &mut |old, r| {
                        if let Some(x) = old.exceptions.as_deref_mut() {
                            table_props(x, r);
                        }
                    });
                    controls(&mut row.controls, r);
                    for cell in &mut row.cells {
                        change(&mut cell.props.fmt_change, r, &mut |_, _| {});
                        controls(&mut cell.controls, r);
                    }
                }
                // Last first, so they come off the stack in document order.
                let cells = t.rows.iter_mut().rev().flat_map(|row| row.cells.iter_mut().rev());
                todo.extend(cells.flat_map(|c| c.blocks.iter_mut().rev()).map(Arc::make_mut));
            }
        }
    }
}

fn walk_para(p: &mut Paragraph, r: &mut dyn Refs) {
    para_props(&mut p.props, r);
    char_props(&mut p.mark, r);
    for run in &mut p.runs {
        char_props(&mut run.props, r);
    }
    if let Some(s) = p.section.as_deref_mut() {
        section(s, r);
    }
    let gone: Vec<usize> = p.objects.iter_mut().enumerate().filter_map(|(i, o)| (!object(o, r, 0)).then_some(i)).collect();
    if gone.is_empty() {
        return;
    }
    let at = p.object_offsets();
    for off in gone.iter().rev().filter_map(|i| at.get(*i)) {
        // An object's own place in the text: always a range `delete` takes.
        let _ = p.delete(*off, off + OBJ.len_utf8());
    }
    p.touch();
}

/// Every kind of object is listed, so a new one does not build until someone decides what it
/// names. `false`: the object goes.
pub(crate) fn object(o: &mut InlineObject, r: &mut dyn Refs, depth: usize) -> bool {
    match o {
        InlineObject::Image { media, ole, .. } => {
            if ole.as_mut().is_some_and(|e| !r.embedded(e)) {
                *ole = None;
            }
            if r.media(media) {
                return true;
            }
            // An object kept from a file has more to lose than its picture. It names none from
            // then on: under the same key may be another's.
            media.clear();
            ole.is_some()
        }
        InlineObject::Graphic { graphic, .. } => {
            if graphic.source.is_some() || graphic.items.iter().any(|i| matches!(i, GraphicItem::Image { .. })) {
                let g = Arc::make_mut(graphic);
                g.items.retain_mut(|i| match i {
                    GraphicItem::Image { media, .. } => r.media(media),
                    GraphicItem::Shape { .. } | GraphicItem::Path { .. } | GraphicItem::Text { .. } => true,
                });
                if g.source.as_mut().is_some_and(|e| !r.embedded(e)) {
                    g.source = None;
                }
            }
            true
        }
        InlineObject::Shape { story, extra, .. } => {
            r.text_box(story);
            r.shape(&mut extra.id, false);
            for end in [&mut extra.start, &mut extra.end] {
                if end.as_mut().is_some_and(|e| !r.shape(&mut e.id, true)) {
                    *end = None;
                }
            }
            true
        }
        InlineObject::Group { children, canvas, .. } => {
            let had = !children.is_empty();
            // Groups hold pictures and shapes; a group in a group is a hostile file's.
            children.truncate(MAX_GROUP_CHILDREN);
            children.retain_mut(|c| depth < 8 && object(&mut c.obj, r, depth + 1));
            !had || !children.is_empty() || canvas.is_some()
        }
        InlineObject::NoteRef { id, .. } => r.note(id),
        InlineObject::CommentStart { id } => r.comment(id, true),
        InlineObject::CommentEnd { id } => r.comment(id, false),
        InlineObject::PermStart { id, .. } | InlineObject::PermEnd { id } => {
            r.editable_range(id);
            true
        }
        InlineObject::Field { instr, code, .. } => {
            r.field(instr);
            r.shows_code(code);
            true
        }
        InlineObject::FieldStart { instr, .. } => {
            r.field(instr);
            true
        }
        InlineObject::ControlStart { control } => {
            if let Some(c) = &mut control.run_props {
                char_props(c, r);
            }
            true
        }
        InlineObject::Ruby { props, .. } => {
            char_props(props, r);
            true
        }
        // Bookmarks and the fields that show them go by name, in every document.
        InlineObject::BookmarkStart { .. }
        | InlineObject::BookmarkEnd { .. }
        | InlineObject::FieldEnd
        | InlineObject::ControlEnd
        | InlineObject::Equation { .. }
        | InlineObject::PositionalTab { .. }
        | InlineObject::Opaque { .. } => true,
    }
}

fn controls(c: &mut ControlWrap, r: &mut dyn Refs) {
    for props in c.open.iter_mut().filter_map(|c| c.run_props.as_mut()) {
        char_props(props, r);
    }
}

pub(crate) fn char_props(c: &mut CharProps, r: &mut dyn Refs) {
    r.style(&mut c.style);
    r.revision(&mut c.ins);
    r.revision(&mut c.del);
    change(&mut c.fmt_change, r, &mut char_props);
}

pub(crate) fn para_props(p: &mut ParaProps, r: &mut dyn Refs) {
    r.style(&mut p.style);
    if let Some(n) = &mut p.numbering {
        r.list(&mut n.num);
    }
    if let Some(c) = &mut p.num_change {
        let mut rev = Some(c.rev);
        r.revision(&mut rev);
        match rev {
            Some(v) => c.rev = v,
            None => p.num_change = None,
        }
    }
    change(&mut p.fmt_change, r, &mut para_props);
}

fn table_props(t: &mut TableProps, r: &mut dyn Refs) {
    r.style(&mut t.style);
    change(&mut t.fmt_change, r, &mut table_props);
}

fn section(s: &mut SectionProps, r: &mut dyn Refs) {
    r.section(s);
    change(&mut s.fmt_change, r, &mut section);
}

/// A tracked formatting change: its revision, and what the formatting before it names. Dropped
/// when its revision is.
fn change<T>(c: &mut Option<Box<PropChange<T>>>, r: &mut dyn Refs, old: &mut dyn FnMut(&mut T, &mut dyn Refs)) {
    let Some(x) = c.as_deref_mut() else { return };
    let mut rev = Some(x.rev);
    r.revision(&mut rev);
    match rev {
        Some(v) => {
            x.rev = v;
            old(&mut x.old, r);
        }
        None => *c = None,
    }
}
