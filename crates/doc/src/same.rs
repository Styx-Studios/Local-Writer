//! Whether two pieces of one document show the same, whatever what they use is called: a picture
//! with the same bytes under another key, a note with the same text. For comparing two documents
//! in a draft that has both ([`Document::draft_with`]): equal names mean nothing there, and
//! neither do different ones.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use serde::Serialize;
use serde_json::{Value, json};

use crate::carry::{by_id, manifest_of};
use crate::embedded::EmbeddedManifest;
use crate::graphic::Embedded;
use crate::numbering::{AbstractNum, Num};
use crate::refs::{Refs, walk};
use crate::section::SectionProps;
use crate::{Block, Document, InlineObject, Revision, StoryRef, TextBody};

/// Stories in stories, and parts that need parts, are followed this deep; no real file goes further.
const MAX_DEPTH: usize = 16;
/// Most relationships of one object renumbered in its markup.
const MAX_OBJECT_REFS: usize = 64;
/// Two measures closer than this (points, ratios) are one: a file keeps lengths as whole EMU, so what
/// was saved and opened again differs by a hair from what is still open.
const HAIR: f64 = 0.002;

/// Numbers what the blocks of a document use by what it is: the same number, the same thing.
pub struct Same<'a> {
    doc: &'a Document,
    manifest: EmbeddedManifest,
    nums: BTreeMap<u32, &'a Num>,
    abstracts: BTreeMap<u32, &'a AbstractNum>,
    /// The bytes of pictures and parts seen.
    bytes: BTreeMap<&'a [u8], usize>,
    /// Everything else seen, by its outline.
    seen: BTreeMap<String, Vec<(Value, u32)>>,
    count: u32,
    // The numbers of what has been looked at, by its name.
    pictures: BTreeMap<String, usize>,
    stories: BTreeMap<u32, u32>,
    parts: BTreeMap<String, u32>,
    lists: BTreeMap<u32, u32>,
    comments: BTreeMap<u32, u32>,
    /// The stories and the parts being looked at, innermost last: what names itself ends there.
    open_stories: Vec<u32>,
    open_parts: Vec<String>,
}

impl<'a> Same<'a> {
    pub fn new(doc: &'a Document) -> Self {
        Same {
            doc,
            manifest: manifest_of(doc),
            nums: by_id(&doc.numbering.nums, |n| n.id),
            abstracts: by_id(&doc.numbering.abstracts, |a| a.id),
            bytes: BTreeMap::new(),
            seen: BTreeMap::new(),
            count: 0,
            pictures: BTreeMap::new(),
            stories: BTreeMap::new(),
            parts: BTreeMap::new(),
            lists: BTreeMap::new(),
            comments: BTreeMap::new(),
            open_stories: Vec::new(),
            open_parts: Vec::new(),
        }
    }

    /// Whether the two are the same through and through, formatting included, but for a [`HAIR`]
    /// in their measures and for which fields show their codes. Two lists that look
    /// alike are still two (see [`Same::names`]). Headers and footers are not looked at.
    pub fn blocks(&mut self, a: &Block, b: &Block) -> bool {
        let mut bare = |b: &Block| {
            let mut b = b.clone();
            walk(&mut b, self);
            b
        };
        let (x, y) = (bare(a), bare(b));
        (x == y || close(&value(&x), &value(&y))) && Named::of([a]).lists == Named::of([b]).lists
    }

    /// The number of what `o` shows, its size and place included.
    pub fn object(&mut self, o: &InlineObject) -> u32 {
        let mut o = o.clone();
        crate::refs::object(&mut o, self, 0);
        self.number(value(&o))
    }

    /// What the lists and comments that `new` uses are called in `old`, for the ones that `old`
    /// has. Each of its lists is found once, first by the blocks that go together (`pairs`): one
    /// that starts again is another.
    pub fn names(&mut self, old: &[Arc<Block>], new: &[Arc<Block>], pairs: &[(usize, usize)]) -> Names {
        let (ours, theirs) = (Named::of(old.iter().map(|b| &**b)), Named::of(new.iter().map(|b| &**b)));
        let mut names = Names::default();
        let mut free: BTreeMap<u32, VecDeque<u32>> = BTreeMap::new();
        for id in first_of_each(&ours.comments) {
            free.entry(self.remark(id)).or_default().push_back(id);
        }
        // The mark of a comment that is nowhere.
        free.remove(&0);
        for id in first_of_each(&theirs.comments) {
            if let Some(ours) = free.get_mut(&self.remark(id)).and_then(VecDeque::pop_front) {
                names.comments.insert(id, ours);
            }
        }
        let mut taken = BTreeSet::new();
        for (a, b) in pairs.iter().filter_map(|(i, j)| Some((old.get(*i)?, new.get(*j)?))) {
            for (a, b) in Named::of([&**a]).lists.into_iter().zip(Named::of([&**b]).lists) {
                let look = self.list_look(a);
                if look != 0 && look == self.list_look(b) && !taken.contains(&a) && !names.lists.contains_key(&b) {
                    taken.insert(a);
                    names.lists.insert(b, a);
                }
            }
        }
        let mut free: BTreeMap<u32, VecDeque<u32>> = BTreeMap::new();
        for num in first_of_each(&ours.lists).into_iter().filter(|n| !taken.contains(n)) {
            free.entry(self.list_look(num)).or_default().push_back(num);
        }
        // No list at all.
        free.remove(&0);
        for num in first_of_each(&theirs.lists) {
            if !names.lists.contains_key(&num)
                && let Some(ours) = free.get_mut(&self.list_look(num)).and_then(VecDeque::pop_front)
            {
                names.lists.insert(num, ours);
            }
        }
        names
    }

    /// The number of `what`: the one given before to the same, or a new one.
    fn number(&mut self, what: Value) -> u32 {
        let mut shape = String::new();
        outline(&what, &mut shape);
        let alike = self.seen.entry(shape).or_default();
        if let Some((_, n)) = alike.iter().find(|(v, _)| close(v, &what)) {
            return *n;
        }
        self.count = self.count.saturating_add(1);
        alike.push((what, self.count));
        self.count
    }

    fn blob(&mut self, bytes: &'a [u8]) -> usize {
        let next = self.bytes.len().saturating_add(1);
        *self.bytes.entry(bytes).or_insert(next)
    }

    /// What a note or a text box says, formatting included.
    fn story(&mut self, id: u32) -> u32 {
        if let Some(n) = self.stories.get(&id) {
            return *n;
        }
        let doc = self.doc;
        let Some(part) = doc.parts.get(&id) else { return 0 };
        // The number at the start of a note is a mark of the note itself.
        if self.open_stories.contains(&id) || self.open_stories.len() >= MAX_DEPTH {
            return 0;
        }
        self.open_stories.push(id);
        let mut blocks = Vec::with_capacity(part.blocks.len());
        for b in &part.blocks {
            let mut b = (**b).clone();
            walk(&mut b, self);
            blocks.push(value(&b));
        }
        self.open_stories.pop();
        let body = TextBody { next: None, ..part.body };
        let n = self.number(Value::Array(vec![value(&part.kind), value(&body), Value::Array(blocks)]));
        self.stories.insert(id, n);
        n
    }

    /// Part `name` of an embedded object, with the parts it needs.
    fn part(&mut self, name: &str) -> u32 {
        if let Some(n) = self.parts.get(name) {
            return *n;
        }
        if self.open_parts.iter().any(|p| p == name) || self.open_parts.len() >= MAX_DEPTH {
            return 0;
        }
        let doc = self.doc;
        let bytes = doc.passthrough.get(name).map(|b| self.blob(b));
        let info = self.manifest.parts.get(name).cloned().unwrap_or_default();
        self.open_parts.push(name.to_string());
        let mut rels = Vec::with_capacity(info.rels.len());
        for r in &info.rels {
            let target = if r.external { json!(r.target) } else { json!(self.part(&r.target)) };
            rels.push(json!([r.id, r.kind, target]));
        }
        self.open_parts.pop();
        let n = self.number(json!([info.content_type, bytes, rels]));
        self.parts.insert(name.to_string(), n);
        n
    }

    /// How list `num` looks: its levels, without the style one of them numbers (a list that came
    /// from another document left it there) nor what only names the definition.
    fn list_look(&mut self, num: u32) -> u32 {
        if let Some(n) = self.lists.get(&num) {
            return *n;
        }
        let look = self.nums.get(&num).map(|n| {
            let mut n = Num { id: 0, abstract_id: 0, ..(**n).clone() };
            n.level_overrides.iter_mut().for_each(|(_, l)| l.style = None);
            n
        });
        let Some(look) = look else { return 0 };
        let mut def = self.nums.get(&num).and_then(|n| self.abstracts.get(&n.abstract_id)).map(|a| (**a).clone()).unwrap_or_default();
        (def.id, def.nsid, def.tmpl) = (0, None, None);
        def.levels.iter_mut().for_each(|l| l.style = None);
        let n = self.number(Value::Array(vec![value(&look), value(&def)]));
        self.lists.insert(num, n);
        n
    }

    /// Comment `id`: who said what, and when.
    fn remark(&mut self, id: u32) -> u32 {
        if let Some(n) = self.comments.get(&id) {
            return *n;
        }
        let doc = self.doc;
        let Some(c) = doc.comments.get(&id) else { return 0 };
        let said = doc.plain_text(StoryRef::Part(c.part));
        let n = self.number(json!(["comment", c.author, c.date, said.trim()]));
        self.comments.insert(id, n);
        n
    }
}

impl Refs for Same<'_> {
    fn media(&mut self, key: &mut String) -> bool {
        let doc = self.doc;
        let known = self.pictures.get(key.as_str()).copied();
        // Its bytes are looked at once, however many times it is shown.
        let n = known.or_else(|| {
            let n = self.blob(doc.media.get(key.as_str()).filter(|b| !b.is_empty())?);
            self.pictures.insert(key.clone(), n);
            Some(n)
        });
        *key = n.map(|n| n.to_string()).unwrap_or_default();
        true
    }
    fn embedded(&mut self, source: &mut Arc<Embedded>) -> bool {
        let e = Arc::make_mut(source);
        // The ids in the markup are given anew each time the file is saved.
        for (i, r) in e.refs.iter_mut().enumerate().take(MAX_OBJECT_REFS) {
            let id = format!("ref{i}");
            e.xml = e.xml.replace(&format!("\"{}\"", r.id), &format!("\"{id}\""));
            r.id = id;
            if !r.external {
                r.target = self.part(&r.target).to_string();
            }
        }
        true
    }
    fn list(&mut self, num: &mut u32) {
        *num = self.list_look(*num);
    }
    fn note(&mut self, id: &mut u32) -> bool {
        *id = self.story(*id);
        true
    }
    fn text_box(&mut self, id: &mut Option<u32>) {
        *id = id.map(|i| self.story(i));
    }
    fn comment(&mut self, id: &mut u32, _start: bool) -> bool {
        *id = self.remark(*id);
        true
    }
    fn revision(&mut self, index: &mut Option<u32>) {
        let doc = self.doc;
        let r = index.and_then(|i| doc.revisions.get(i as usize));
        *index = r.map(|r| self.number(value(&Revision { move_name: None, ..r.clone() })));
    }
    fn section(&mut self, section: &mut SectionProps) {
        section.headers = Default::default();
        section.footers = Default::default();
        section.title_page = false;
    }
    fn shape(&mut self, id: &mut u32, _glued: bool) -> bool {
        *id = 0;
        true
    }
    fn editable_range(&mut self, id: &mut u32) {
        *id = 0;
    }
    fn shows_code(&mut self, on: &mut bool) {
        *on = false;
    }
}

/// What lists and comments are called in the document another one is compared with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names {
    lists: BTreeMap<u32, u32>,
    comments: BTreeMap<u32, u32>,
}

impl Names {
    /// What comment `id` is called there, or `id`. Not for [`Names::give`]: where the two
    /// documents differ, a mark of the one and the same mark of the other can both stay.
    pub fn comment(&self, id: u32) -> u32 {
        self.comments.get(&id).copied().unwrap_or(id)
    }

    /// Put those of the lists in `block`.
    pub fn give(&self, block: &mut Block) {
        let mut names = self;
        walk(block, &mut names);
    }
}

impl Refs for &Names {
    fn list(&mut self, num: &mut u32) {
        *num = self.lists.get(num).copied().unwrap_or(*num);
    }
}

/// The lists and the comments some blocks name, in order.
#[derive(Default)]
struct Named {
    lists: Vec<u32>,
    comments: Vec<u32>,
}

impl Named {
    fn of<'b>(blocks: impl IntoIterator<Item = &'b Block>) -> Named {
        let mut named = Named::default();
        for b in blocks {
            walk(&mut b.clone(), &mut named);
        }
        named
    }
}

impl Refs for Named {
    fn list(&mut self, num: &mut u32) {
        self.lists.push(*num);
    }
    fn comment(&mut self, id: &mut u32, _start: bool) -> bool {
        self.comments.push(*id);
        true
    }
}

fn first_of_each(ids: &[u32]) -> Vec<u32> {
    let mut seen = BTreeSet::new();
    ids.iter().copied().filter(|id| seen.insert(*id)).collect()
}

/// Nothing in the document has keys that aren't text, all that could fail here.
fn value<T: Serialize>(x: &T) -> Value {
    serde_json::to_value(x).unwrap_or_default()
}

/// `v` in words, without its measures: those are for [`close`].
fn outline(v: &Value, out: &mut String) {
    match v {
        Value::Number(n) if n.is_f64() => out.push('~'),
        Value::Array(items) => {
            out.push('[');
            for x in items {
                outline(x, out);
                out.push(',');
            }
            out.push(']');
        }
        Value::Object(fields) => {
            out.push('{');
            for (k, x) in fields {
                out.push_str(k);
                out.push(':');
                outline(x, out);
                out.push(',');
            }
            out.push('}');
        }
        v => out.push_str(&v.to_string()),
    }
}

/// Whether two values are the same but for a [`HAIR`] in their measures.
fn close(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if x.is_f64() && y.is_f64() => {
            x == y || x.as_f64().zip(y.as_f64()).is_some_and(|(x, y)| (x - y).abs() <= HAIR)
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| close(x, y)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| close(v, w))),
        (a, b) => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::numbering::ListKind;
    use crate::para::NoteKind;
    use crate::props::{CharProps, NumRef};
    use crate::{Comment, Paragraph, PartKind, para_block};

    fn holding(o: InlineObject) -> Paragraph {
        let mut p = Paragraph::with_text("x", CharProps::default());
        p.insert_object(1, o, &CharProps::default()).unwrap();
        p
    }

    fn picture(key: &str, w: f32) -> InlineObject {
        InlineObject::Image { media: key.into(), w, h: 9.0, alt: String::new(), float: Default::default(), crop: [0.0; 4], ole: None }
    }

    #[test]
    fn a_picture_is_its_bytes_and_its_size() {
        let mut d = Document::new();
        for (key, bytes) in [("a.png", b"one"), ("b.png", b"one"), ("c.png", b"two")] {
            d.media.insert(key.into(), Arc::new(bytes.to_vec()));
        }
        d.media.insert("blank.png".into(), Arc::default());
        let mut same = Same::new(&d);
        let mut n = |key: &str, w: f32| same.object(&picture(key, w));
        assert_eq!(n("a.png", 20.0), n("b.png", 20.0));
        assert_eq!(n("a.png", 20.0), n("a.png", 20.0001), "as a file rounds it");
        assert_ne!(n("a.png", 20.0), n("a.png", 21.0));
        assert_ne!(n("a.png", 20.0), n("c.png", 20.0));
        assert_eq!(n("blank.png", 20.0), n("nowhere.png", 20.0));
        assert_ne!(n("a.png", 20.0), n("blank.png", 20.0));
    }

    /// The measures of a whole block differ by a hair too, and a field shows its code on the
    /// screen alone.
    #[test]
    fn a_block_is_the_same_but_for_a_hair_and_the_view() {
        let d = Document::new();
        let block = |before: f32, code: bool| {
            let mut p =
                holding(InlineObject::Field { instr: "PAGE".into(), result: "1".into(), locked: false, dirty: false, code, form: String::new() });
            p.props.space_before = Some(before);
            Block::Para(p)
        };
        let mut same = Same::new(&d);
        assert!(same.blocks(&block(6.0, false), &block(6.0001, true)));
        assert!(!same.blocks(&block(6.0, false), &block(6.5, false)));
        let field = |b: Block| b.as_para().unwrap().objects[0].clone();
        assert_eq!(same.object(&field(block(6.0, false))), same.object(&field(block(6.0, true))));
    }

    #[test]
    fn a_note_is_its_text() {
        let mut d = Document::new();
        // Each with the mark of its own at its start, as read from a file.
        let ids = ["one", "one", "two"].map(|text| {
            let id = d.add_part(PartKind::Footnote, Vec::new());
            let mut p = Paragraph::with_text(text, CharProps::default());
            p.insert_object(0, InlineObject::NoteRef { kind: NoteKind::Footnote, id, custom: String::new() }, &CharProps::default()).unwrap();
            d.parts.get_mut(&id).unwrap().blocks = vec![para_block(p)];
            id
        });
        let block = |id: u32| Block::Para(holding(InlineObject::NoteRef { kind: NoteKind::Footnote, id, custom: String::new() }));
        let mut same = Same::new(&d);
        assert!(same.blocks(&block(ids[0]), &block(ids[1])));
        assert!(!same.blocks(&block(ids[0]), &block(ids[2])));
    }

    /// Each list of the one is one list of the other: the blocks that go together say which.
    #[test]
    fn lists_and_comments_are_told_by_what_they_are() {
        let mut d = Document::new();
        let (a1, a2, star) =
            (d.numbering.add_list(ListKind::Numbered), d.numbering.add_list(ListKind::Numbered), d.numbering.add_list(ListKind::BulletChar('★')));
        let (b1, b2, b3) =
            (d.numbering.add_list(ListKind::Numbered), d.numbering.add_list(ListKind::Numbered), d.numbering.add_list(ListKind::Numbered));
        let item = |text: &str, num: u32| {
            let mut p = Paragraph::with_text(text, CharProps::default());
            p.props.numbering = Some(NumRef { num, level: 0 });
            para_block(p)
        };
        for (id, text) in [(1, "said"), (2, "said"), (3, "other")] {
            let part = d.add_part(PartKind::Comment, vec![para_block(Paragraph::with_text(text, CharProps::default()))]);
            d.comments.insert(id, Comment { part, author: "Ann".into(), ..Default::default() });
        }
        let on = |id: u32| para_block(holding(InlineObject::CommentEnd { id }));
        let old = vec![item("star", star), item("one", a1), item("two", a2), on(1)];
        let new = vec![item("new", b3), item("two", b2), item("one", b1), on(3), on(2)];
        let mut same = Same::new(&d);
        let names = same.names(&old, &new, &[(1, 2), (2, 1)]);
        assert_eq!(names.lists, BTreeMap::from([(b1, a1), (b2, a2)]), "a third one is new");
        assert_eq!((names.comment(2), names.comment(3)), (1, 3));
        assert_eq!(names.comments, BTreeMap::from([(2, 1)]));
        let mut b = (*new[1]).clone();
        assert!(!same.blocks(&old[2], &b), "until then they are two lists");
        names.give(&mut b);
        assert!(same.blocks(&old[2], &b));
    }
}
