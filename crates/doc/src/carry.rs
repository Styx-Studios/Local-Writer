//! What a copied piece of a document takes along, so that it means the same in another one.
//!
//! A paragraph names things its document keeps elsewhere, by a key or a number that is good in
//! that document only (see [`crate::refs`]): `image1.png`, list 3, note 12. A [`Fragment`] carries
//! what its blocks name, taken when it was copied, so nothing that later happens to the document
//! it came from matters. [`Document::localize`] settles a fragment in the document it is pasted
//! in: what the document lacks goes in under a free name, and the blocks are changed to name it.
//!
//! In the document it was copied in ([`Document::is_from_here`]) a fragment goes on naming what is
//! there: the same list, the same note. Only what is gone since comes back.
//!
//! Comparing two documents mixes them paragraph by paragraph, so it goes through a draft: this
//! document with all of the other brought in ([`Document::draft_with`]). Of the text made there
//! this document then takes only what it lacks ([`Document::take_draft`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::edit::Fragment;
use crate::embedded::{EMBEDDED_PARTS, EmbeddedManifest, MAX_EMBEDDED_PARTS};
use crate::graphic::Embedded;
use crate::numbering::{AbstractNum, Num, Numbering};
use crate::refs::{Refs, walk};
use crate::section::SectionProps;
use crate::styles::Style;
use crate::{Block, Blocks, Comment, Document, Part, PartKind, Revision, Source};

/// Which document this is, for as long as the program runs. Clones keep it: an undo step and a
/// saved version are the same document at another time. It is not part of the content: never
/// saved, and any two are equal.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Identity(u64);

impl Default for Identity {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Identity(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl PartialEq for Identity {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The parts of its document a [`Fragment`] uses, under the names its blocks give them. Bytes are
/// shared with the document, not copied.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Carried {
    #[serde(skip_serializing_if = "BTreeMap::is_empty", with = "crate::byte_store")]
    media: BTreeMap<String, Arc<Vec<u8>>>,
    /// The parts of charts and OLE objects, with their manifest.
    #[serde(skip_serializing_if = "BTreeMap::is_empty", with = "crate::byte_store")]
    passthrough: BTreeMap<String, Arc<Vec<u8>>>,
    numbering: Numbering,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    styles: BTreeMap<String, Style>,
    /// The stories of notes and comments, and of the text boxes in them. The text boxes of the
    /// blocks themselves are in [`Fragment::parts`]: each paste gives those new stories.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    parts: BTreeMap<u32, Part>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    comments: BTreeMap<u32, Comment>,
    /// The comments on a point of the text: in their document only the mark where a comment ends
    /// names them (`w:commentReference` without a `w:commentRangeStart`).
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    points: BTreeSet<u32>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    revisions: BTreeMap<u32, Revision>,
    /// The drawing ids of the shapes copied: the ones connectors can stay glued to.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    shapes: BTreeSet<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    sources: Vec<Source>,
}

impl Carried {
    pub fn is_empty(&self) -> bool {
        *self == Carried::default()
    }

    /// The bytes this keeps in memory once the document it came from is gone. Copies share them:
    /// the same bytes are the same `Arc`.
    pub fn blobs(&self) -> impl Iterator<Item = &Arc<Vec<u8>>> {
        self.media.values().chain(self.passthrough.values())
    }

    /// The bytes of the picture the blocks name by `key`.
    pub(crate) fn picture(&self, key: &str) -> Option<&Arc<Vec<u8>>> {
        self.media.get(key)
    }

    /// Take in what `other`, copied from the same document, carries. `false`, taking nothing, when
    /// the two disagree about a name (the document used it for something else in between).
    pub(crate) fn join(&mut self, other: &Carried) -> bool {
        fn agree<K: Ord, V: PartialEq>(a: &BTreeMap<K, V>, b: &BTreeMap<K, V>) -> bool {
            b.iter().all(|(k, v)| a.get(k).is_none_or(|x| x == v))
        }
        // Every field is listed, so a new one does not build until it is joined here too.
        let Carried { media, passthrough, numbering, styles, parts, comments, points, revisions, shapes, sources } = other;
        let manifest = |c: &Carried| c.passthrough.get(EMBEDDED_PARTS).map(|m| EmbeddedManifest::parse(m)).unwrap_or_default().parts;
        let (mut ours, theirs) = (manifest(self), manifest(other));
        let mut kept = passthrough.clone();
        kept.remove(EMBEDDED_PARTS);
        let abstracts = |n: &Numbering| n.abstracts.iter().map(|a| (a.id, a.clone())).collect::<BTreeMap<_, _>>();
        let nums = |n: &Numbering| n.nums.iter().map(|x| (x.id, x.clone())).collect::<BTreeMap<_, _>>();
        let fits = agree(&self.media, media)
            && agree(&self.passthrough, &kept)
            && agree(&ours, &theirs)
            && agree(&abstracts(&self.numbering), &abstracts(numbering))
            && agree(&nums(&self.numbering), &nums(numbering))
            && agree(&self.styles, styles)
            && agree(&self.parts, parts)
            && agree(&self.comments, comments)
            && agree(&self.revisions, revisions)
            && sources.iter().all(|s| self.sources.iter().all(|x| x.tag != s.tag || x == s));
        if !fits {
            return false;
        }
        self.media.extend(media.clone());
        if !theirs.is_empty() {
            ours.extend(theirs);
            self.passthrough.extend(kept);
            self.passthrough.insert(EMBEDDED_PARTS.into(), Arc::new(EmbeddedManifest { parts: ours }.to_bytes()));
        }
        self.numbering.abstracts =
            abstracts(&self.numbering).into_iter().chain(abstracts(numbering)).collect::<BTreeMap<_, _>>().into_values().collect();
        self.numbering.nums = nums(&self.numbering).into_iter().chain(nums(numbering)).collect::<BTreeMap<_, _>>().into_values().collect();
        self.styles.extend(styles.clone());
        self.parts.extend(parts.clone());
        self.comments.extend(comments.clone());
        self.points.extend(points);
        self.revisions.extend(revisions.clone());
        self.shapes.extend(shapes);
        let new: Vec<Source> = sources.iter().filter(|s| self.sources.iter().all(|x| x.tag != s.tag)).cloned().collect();
        self.sources.extend(new);
        true
    }
}

/// Pairs the marks where comments start and end, in the order [`walk`] shows them.
#[derive(Default)]
struct Marks {
    /// Whether each mark has its other end.
    paired: Vec<bool>,
    open: BTreeMap<u32, usize>,
}

impl Refs for Marks {
    fn comment(&mut self, id: &mut u32, start: bool) -> bool {
        let at = self.paired.len();
        let other = if start { None } else { self.open.remove(id) };
        self.paired.push(other.is_some());
        if start {
            self.open.insert(*id, at);
        } else if let Some(m) = other.and_then(|o| self.paired.get_mut(o)) {
            *m = true;
        }
        true
    }
}

/// Reads what blocks name and takes it from the document.
struct Take<'a> {
    doc: &'a Document,
    got: Carried,
    manifest: Option<EmbeddedManifest>,
    /// The document's lists by id, once one comes up: a file can have as many as paragraphs.
    lists: Option<BTreeMap<u32, &'a Num>>,
    abstracts: BTreeSet<u32>,
    styles: Vec<String>,
    seen_styles: BTreeSet<String>,
    /// The comments whose text has started and not ended yet.
    open_comments: BTreeSet<u32>,
    /// The comments whose text starts somewhere in the document, once an end comes up alone.
    started: Option<BTreeSet<u32>>,
    /// The answers to each comment.
    answers: Option<BTreeMap<u32, Vec<u32>>>,
    /// Stories taken whose blocks are still to be read.
    stories: Vec<u32>,
    /// Reading a story of [`Carried::parts`], whose text boxes are taken there too.
    in_story: bool,
}

impl<'a> Take<'a> {
    fn new(doc: &'a Document) -> Self {
        Take {
            doc,
            got: Carried::default(),
            manifest: None,
            lists: None,
            abstracts: BTreeSet::new(),
            styles: Vec::new(),
            seen_styles: BTreeSet::new(),
            open_comments: BTreeSet::new(),
            started: None,
            answers: None,
            stories: Vec::new(),
            in_story: false,
        }
    }

    fn blocks<'b>(&mut self, blocks: impl Iterator<Item = &'b Block>) {
        for b in blocks {
            // The walk changes what it visits; this one only reads, from a copy.
            walk(&mut b.clone(), self);
        }
    }

    fn story(&mut self, id: u32, kinds: &[PartKind]) {
        if let Some(p) = self.doc.parts.get(&id).filter(|p| kinds.contains(&p.kind))
            && !self.got.parts.contains_key(&id)
        {
            self.got.parts.insert(id, p.clone());
            self.stories.push(id);
        }
    }

    /// What is taken names things too: go on until nothing new comes up.
    fn finish(mut self) -> Carried {
        loop {
            if let Some(st) = self.styles.pop().and_then(|id| self.doc.styles.get(&id)) {
                let mut st = st.clone();
                self.got.styles.insert(st.id.clone(), st.clone());
                for id in [&mut st.based_on, &mut st.linked] {
                    self.style(id);
                }
                crate::refs::para_props(&mut st.para, &mut self);
                continue;
            }
            if let Some(p) = self.stories.pop().and_then(|id| self.doc.parts.get(&id)) {
                self.in_story = true;
                self.blocks(p.blocks.iter().map(|b| &**b));
                continue;
            }
            break;
        }
        if let Some(m) = self.manifest.filter(|m| !m.parts.is_empty()) {
            let parts = m.parts.into_iter().filter(|(name, _)| self.got.passthrough.contains_key(name)).collect();
            self.got.passthrough.insert(EMBEDDED_PARTS.into(), Arc::new(EmbeddedManifest { parts }.to_bytes()));
        }
        self.got
    }
}

impl Refs for Take<'_> {
    fn media(&mut self, key: &mut String) -> bool {
        if let Some(b) = self.doc.media.get(key) {
            self.got.media.entry(key.clone()).or_insert_with(|| b.clone());
        }
        true
    }
    fn embedded(&mut self, source: &mut Arc<Embedded>) -> bool {
        let doc = self.doc;
        let manifest = self.manifest.get_or_insert_with(|| manifest_of(doc));
        let mut todo: Vec<String> = source.refs.iter().filter(|r| !r.external).map(|r| r.target.clone()).collect();
        while let Some(name) = todo.pop() {
            if let (Some(info), Some(bytes)) = (manifest.parts.get(&name), doc.passthrough.get(&name))
                && !self.got.passthrough.contains_key(&name)
            {
                todo.extend(info.rels.iter().filter(|r| !r.external).map(|r| r.target.clone()));
                self.got.passthrough.insert(name, bytes.clone());
            }
        }
        true
    }
    fn list(&mut self, num: &mut u32) {
        let (from, got) = (&self.doc.numbering, &mut self.got.numbering);
        let lists = self.lists.get_or_insert_with(|| by_id(&from.nums, |n| n.id));
        // Taken once: the next paragraph of the list finds nothing more to take.
        let Some(n) = lists.remove(num) else { return };
        got.nums.push(n.clone());
        if self.abstracts.insert(n.abstract_id) {
            got.abstracts.extend(from.abstracts.iter().find(|a| a.id == n.abstract_id).cloned());
        }
    }
    fn style(&mut self, id: &mut Option<String>) {
        if let Some(id) = id
            && !self.seen_styles.contains(id)
        {
            self.seen_styles.insert(id.clone());
            self.styles.push(id.clone());
        }
    }
    fn note(&mut self, id: &mut u32) -> bool {
        self.story(*id, &[PartKind::Footnote, PartKind::Endnote]);
        true
    }
    fn text_box(&mut self, id: &mut Option<u32>) {
        if let (Some(id), true) = (id, self.in_story) {
            self.story(*id, &[PartKind::TextBox]);
        }
    }
    /// A comment comes when all the text it is on does, with its thread: what it answers and what
    /// answers it. Copying a word of that text is not copying what was said about it. One on a
    /// point of the text has its end alone, and that is all of it.
    fn comment(&mut self, id: &mut u32, start: bool) -> bool {
        if start {
            self.open_comments.insert(*id);
            return true;
        }
        let doc = self.doc;
        if !self.open_comments.remove(id) {
            if self.started.get_or_insert_with(|| doc.started_comments()).contains(id) {
                return true;
            }
            self.got.points.insert(*id);
        }
        let mut todo = vec![*id];
        while let Some(id) = todo.pop() {
            if self.got.comments.contains_key(&id) {
                continue;
            }
            let Some(c) = doc.comments.get(&id) else { continue };
            self.got.comments.insert(id, c.clone());
            self.story(c.part, &[PartKind::Comment]);
            todo.extend(c.parent);
            let answers = self.answers.get_or_insert_with(|| {
                let mut to: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
                for (k, c) in &doc.comments {
                    if let Some(p) = c.parent {
                        to.entry(p).or_default().push(*k);
                    }
                }
                to
            });
            todo.extend(answers.get(&id).into_iter().flatten());
        }
        true
    }
    fn revision(&mut self, index: &mut Option<u32>) {
        if let Some(i) = *index
            && let Some(r) = self.doc.revisions.get(i as usize)
        {
            self.got.revisions.entry(i).or_insert_with(|| r.clone());
        }
    }
    fn shape(&mut self, id: &mut u32, glued: bool) -> bool {
        if *id != 0 && !glued {
            self.got.shapes.insert(*id);
        }
        true
    }
    fn field(&mut self, instr: &mut String) {
        for (from, to) in cited_tags(instr) {
            if let Some(tag) = instr.get(from..to)
                && self.got.sources.iter().all(|s| s.tag != tag)
                && let Some(s) = self.doc.sources.iter().find(|s| s.tag == tag)
            {
                self.got.sources.push(s.clone());
            }
        }
    }
}

/// `items` by id, the first of each: the one a lookup in the list finds.
pub(crate) fn by_id<T>(items: &[T], id: impl Fn(&T) -> u32) -> BTreeMap<u32, &T> {
    items.iter().rev().map(|x| (id(x), x)).collect()
}

pub(crate) fn manifest_of(doc: &Document) -> EmbeddedManifest {
    doc.passthrough.get(EMBEDDED_PARTS).map(|m| EmbeddedManifest::parse(m)).unwrap_or_default()
}

/// Where the tags of a `CITATION` field code are: the first word after it, and the one after each
/// `\m` (ECMA-376 §17.16.5.8).
fn cited_tags(instr: &str) -> Vec<(usize, usize)> {
    let mut words = instr.split_whitespace().map(|w| {
        // The word is a slice of the code, so its place is the distance between the two.
        let from = w.as_ptr() as usize - instr.as_ptr() as usize;
        (w, (from, from + w.len()))
    });
    if words.next().is_none_or(|(w, _)| !w.eq_ignore_ascii_case("CITATION")) {
        return Vec::new();
    }
    let mut out: Vec<_> = words.next().map(|(_, at)| at).into_iter().collect();
    while let Some((w, _)) = words.next() {
        if w == "\\m" {
            out.extend(words.next().map(|(_, at)| at));
        }
    }
    out
}

/// Whether a comment here is still the one that was copied, edited or not. Undo frees its number,
/// and the next comment takes it.
fn same_comment(a: &Comment, b: &Comment) -> bool {
    (&a.author, &a.date) == (&b.author, &b.date)
}

/// The same of a tracked change, which may have become one end of a move since.
fn same_change(a: &Revision, b: &Revision) -> bool {
    (a.kind, &a.author, &a.date) == (b.kind, &b.author, &b.date)
}

/// The ids of one kind in this document: the ones it had before the paste, which are what the
/// names of a fragment copied here mean, and the ones given since.
struct Ids {
    had: BTreeSet<u32>,
    /// The next one after the largest, until `u32::MAX` (a file can use any id).
    next: Option<u32>,
    /// From then on, where to go on looking for a gap between those it had.
    gap: u32,
}

impl Ids {
    fn new(had: impl Iterator<Item = u32>, min: u32) -> Ids {
        let had: BTreeSet<u32> = had.collect();
        let next = had.last().map_or(Some(min), |l| l.checked_add(1)).map(|n| n.max(min));
        Ids { had, next, gap: min }
    }

    /// A free id: the ones [`crate::free_id`] finds, one after the other. That one looks at every id in
    /// use each time once the numbers have run out.
    fn fresh(&mut self) -> Option<u32> {
        if let Some(id) = self.next {
            self.next = id.checked_add(1);
            return Some(id);
        }
        // Past the largest it had, all are given.
        while self.had.last().is_some_and(|l| self.gap < *l) {
            let id = self.gap;
            self.gap = id.saturating_add(1);
            if !self.had.contains(&id) {
                return Some(id);
            }
        }
        None
    }
}

/// Settles a fragment in `doc`: finds or adds what each name stands for, and renames.
struct Settle<'a> {
    doc: &'a mut Document,
    from: &'a Carried,
    /// The text boxes that came with the blocks ([`Fragment::parts`]).
    boxes: BTreeSet<u32>,
    /// The fragment was copied in this very document.
    here: bool,
    /// To and from a draft: the text boxes come as the notes do, and a picture without bytes
    /// goes in (keeping its place) and doesn't come out.
    draft: bool,
    /// Pictures left out, their bytes nowhere.
    lost: usize,
    media: BTreeMap<String, String>,
    /// The manifest of the source, and this document's with the names in use (lower case: part
    /// names are case-insensitive, ECMA-376 Part 2 §6.2.2.3).
    from_parts: Arc<EmbeddedManifest>,
    parts: Option<(EmbeddedManifest, BTreeSet<String>)>,
    /// Part names, in the source → here.
    embedded: BTreeMap<String, String>,
    new_parts: bool,
    from_lists: BTreeMap<u32, &'a Num>,
    from_abstracts: BTreeMap<u32, &'a AbstractNum>,
    lists: BTreeMap<u32, u32>,
    abstracts: BTreeMap<u32, u32>,
    list_ids: Ids,
    abstract_ids: Ids,
    styles: BTreeMap<String, String>,
    added_styles: BTreeSet<String>,
    /// Styles added, whose own names are still to be settled.
    new_styles: Vec<String>,
    story_ids: Ids,
    stories: BTreeMap<u32, u32>,
    /// Stories added, whose blocks are still to be settled.
    new_stories: Vec<u32>,
    in_story: bool,
    comment_ids: Ids,
    comments: BTreeMap<u32, u32>,
    /// The marks of comments still to be seen in the blocks being settled: whether each has its
    /// other end there.
    marks: std::vec::IntoIter<bool>,
    /// How many revisions this document had before the paste.
    had_revisions: usize,
    revisions: BTreeMap<u32, u32>,
    shapes: BTreeMap<u32, u32>,
    next_shape: u32,
    ranges: BTreeMap<u32, u32>,
    /// Found once a range is pasted.
    range_ids: Option<Ids>,
    sources: BTreeMap<String, String>,
}

impl<'a> Settle<'a> {
    fn new(doc: &'a mut Document, from: &'a Carried, here: bool) -> Self {
        Settle {
            list_ids: Ids::new(doc.numbering.nums.iter().map(|n| n.id), 1),
            abstract_ids: Ids::new(doc.numbering.abstracts.iter().map(|a| a.id), 0),
            story_ids: Ids::new(doc.parts.keys().copied(), 1),
            comment_ids: Ids::new(doc.comments.keys().copied(), 1),
            had_revisions: doc.revisions.len(),
            doc,
            from,
            boxes: BTreeSet::new(),
            here,
            draft: false,
            lost: 0,
            media: BTreeMap::new(),
            from_parts: Arc::new(from.passthrough.get(EMBEDDED_PARTS).map(|m| EmbeddedManifest::parse(m)).unwrap_or_default()),
            parts: None,
            embedded: BTreeMap::new(),
            new_parts: false,
            from_lists: by_id(&from.numbering.nums, |n| n.id),
            from_abstracts: by_id(&from.numbering.abstracts, |a| a.id),
            lists: BTreeMap::new(),
            abstracts: BTreeMap::new(),
            styles: BTreeMap::new(),
            added_styles: BTreeSet::new(),
            new_styles: Vec::new(),
            stories: BTreeMap::new(),
            new_stories: Vec::new(),
            in_story: false,
            comments: BTreeMap::new(),
            marks: Vec::new().into_iter(),
            revisions: BTreeMap::new(),
            shapes: BTreeMap::new(),
            next_shape: 0,
            ranges: BTreeMap::new(),
            range_ids: None,
            sources: BTreeMap::new(),
        }
    }

    /// Whether story `id` of a fragment copied here is one this document still has.
    fn had_story(&self, id: u32, kinds: &[PartKind]) -> bool {
        self.here && self.story_ids.had.contains(&id) && self.doc.parts.get(&id).is_some_and(|p| kinds.contains(&p.kind))
    }

    /// The same of comment `id`.
    fn had_comment(&self, id: u32) -> bool {
        let same = |c: &Comment| self.from.comments.get(&id).is_none_or(|from| same_comment(c, from));
        self.here && self.comment_ids.had.contains(&id) && self.doc.comments.get(&id).is_some_and(same)
    }

    /// The story here for story `id` of the source.
    fn story(&mut self, id: u32, kinds: &[PartKind]) -> Option<u32> {
        if self.stories.contains_key(&id) || !self.had_story(id, kinds) {
            return self.bring_story(id, kinds);
        }
        Some(id)
    }

    /// The story of something that is brought, never one this document has: its number may be
    /// another's by now, and two comments don't share one.
    fn bring_story(&mut self, id: u32, kinds: &[PartKind]) -> Option<u32> {
        // First, so the mark of a note doesn't find the comment that came under that number.
        let part = self.from.parts.get(&id).filter(|p| kinds.contains(&p.kind))?;
        if let Some(new) = self.stories.get(&id) {
            return Some(*new);
        }
        let new = self.story_ids.fresh()?;
        // As a pasted text box: its direction and alignment, not the box it runs on in.
        let body = crate::TextBody { next: None, ..part.body };
        let mut part = Part { body, ..part.clone() };
        if part.blocks.is_empty() {
            part.blocks.push(crate::para_block(crate::Paragraph::new()));
        }
        self.doc.parts.insert(new, part);
        self.stories.insert(id, new);
        self.new_stories.push(new);
        Some(new)
    }

    /// The comment here for comment `id` of the source.
    fn comment_for(&mut self, id: u32) -> Option<u32> {
        if let Some(new) = self.comments.get(&id) {
            return Some(*new);
        }
        if self.had_comment(id) {
            return Some(id);
        }
        let c = self.from.comments.get(&id)?;
        let part = self.bring_story(c.part, &[PartKind::Comment])?;
        let new = self.comment_ids.fresh()?;
        // Its identity in the file (`w16cid:durableId`) stays with the comment it was copied from.
        self.doc.comments.insert(new, Comment { part, parent: None, durable_id: None, ..c.clone() });
        self.comments.insert(id, new);
        Some(new)
    }

    /// The rest of the threads of the comments that came: the answers have no mark of their own
    /// in the text. Then each answer is told what it answers here.
    fn threads(&mut self) {
        let mut answers: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (id, c) in &self.from.comments {
            if let Some(p) = c.parent {
                answers.entry(p).or_default().push(*id);
                answers.entry(*id).or_default().push(p);
            }
        }
        let mut todo: Vec<u32> = self.comments.keys().copied().collect();
        let mut seen: BTreeSet<u32> = todo.iter().copied().collect();
        while let Some(id) = todo.pop() {
            for next in answers.get(&id).into_iter().flatten().filter(|n| seen.insert(**n)) {
                self.comment_for(*next);
                todo.push(*next);
            }
        }
        for (old, new) in &self.comments {
            let parent = self.from.comments.get(old).and_then(|c| c.parent);
            let parent = parent.and_then(|p| self.comments.get(&p).copied().or_else(|| self.had_comment(p).then_some(p)));
            if let Some(c) = self.doc.comments.get_mut(new) {
                c.parent = parent.filter(|p| p != new);
            }
        }
    }

    /// The style here for style `id` of the source: the one of that id, else the one of that
    /// name (a localized file's `berschrift1` is `heading 1` too), else the source's, added.
    fn style_for(&mut self, id: &str) -> Option<String> {
        if let Some(new) = self.styles.get(id) {
            return Some(new.clone());
        }
        if self.doc.styles.get(id).is_some() {
            self.styles.insert(id.to_string(), id.to_string());
            return Some(id.to_string());
        }
        let st = self.from.styles.get(id)?;
        let same = |x: &&Style| x.kind == st.kind && x.name.eq_ignore_ascii_case(&st.name);
        let new = match self.doc.styles.styles.iter().find(same) {
            Some(x) => x.id.clone(),
            None => {
                // This document has its own default style of each kind.
                self.doc.styles.upsert(Style { default: false, ..st.clone() });
                self.new_styles.push(st.id.clone());
                self.added_styles.insert(st.id.clone());
                st.id.clone()
            }
        };
        self.styles.insert(id.to_string(), new.clone());
        Some(new)
    }

    /// What an added style names: styles that come too, and its list.
    fn settle_style(&mut self, id: &str) {
        let Some(mut st) = self.doc.styles.get(id).cloned() else { return };
        st.based_on = st.based_on.and_then(|b| self.style_for(&b));
        st.linked = st.linked.and_then(|l| self.style_for(&l));
        // The style of the paragraph after it is a convenience: kept if it is there anyway.
        st.next = st.next.filter(|n| self.doc.styles.get(n).is_some());
        crate::refs::para_props(&mut st.para, self);
        if let Some(x) = self.doc.styles.get_mut(id) {
            *x = st;
        }
    }

    /// The part here for part `name` of the source, with the parts it needs. A tree of parts this
    /// document already has, the same through and through, is used; any difference (two files'
    /// `chart1.xml` with a workbook each) and all of it comes under free names.
    fn part_for(&mut self, name: &str) -> Option<String> {
        if let Some(new) = self.embedded.get(name) {
            return Some(new.clone());
        }
        let from = self.from_parts.clone();
        let mut tree: Vec<&str> = Vec::new();
        let mut seen = BTreeSet::new();
        let mut todo = vec![name];
        while let Some(n) = todo.pop() {
            if let Some((key, info)) = from.parts.get_key_value(n).filter(|_| self.from.passthrough.contains_key(n))
                && seen.insert(n)
            {
                tree.push(key);
                todo.extend(info.rels.iter().filter(|r| !r.external).map(|r| r.target.as_str()));
            }
        }
        if tree.is_empty() {
            return None;
        }
        let doc = &mut *self.doc;
        let (ours, taken) = self.parts.get_or_insert_with(|| (manifest_of(doc), doc.passthrough.keys().map(|k| k.to_ascii_lowercase()).collect()));
        let same = tree.iter().all(|n| {
            self.embedded.get(*n).is_none_or(|new| new == n)
                && doc.passthrough.get(*n) == self.from.passthrough.get(*n)
                && ours.parts.get(*n) == from.parts.get(*n)
        });
        if same {
            self.embedded.extend(tree.iter().map(|n| (n.to_string(), n.to_string())));
            return Some(name.to_string());
        }
        tree.retain(|n| !self.embedded.contains_key(*n));
        if ours.parts.len().saturating_add(tree.len()) > MAX_EMBEDDED_PARTS {
            log::warn!("paste: this document has no room for the parts of an embedded object; only its picture is pasted");
            return None;
        }
        for n in &tree {
            let (stem, ext) = n.rsplit_once('.').map_or((*n, String::new()), |(s, e)| (s, format!(".{e}")));
            let new = std::iter::once(n.to_string())
                .chain((2u32..).map(|i| format!("{stem}_{i}{ext}")))
                .find(|x| !taken.contains(&x.to_ascii_lowercase()))?;
            taken.insert(new.to_ascii_lowercase());
            self.embedded.insert(n.to_string(), new);
        }
        for n in &tree {
            let (Some(new), Some(info), Some(bytes)) = (self.embedded.get(*n), from.parts.get(*n), self.from.passthrough.get(*n)) else { continue };
            let mut info = info.clone();
            for r in info.rels.iter_mut().filter(|r| !r.external) {
                if let Some(t) = self.embedded.get(&r.target) {
                    r.target.clone_from(t);
                }
            }
            ours.parts.insert(new.clone(), info);
            doc.passthrough.insert(new.clone(), bytes.clone());
        }
        self.new_parts = true;
        self.embedded.get(name).cloned()
    }

    fn blocks<'b>(&mut self, blocks: impl Iterator<Item = &'b mut Block>) {
        let mut blocks: Vec<&mut Block> = blocks.collect();
        let mut marks = Marks::default();
        blocks.iter_mut().for_each(|b| walk(b, &mut marks));
        self.marks = marks.paired.into_iter();
        for b in blocks {
            walk(b, self);
            // Whoever caches by revision may know the paragraph from the source, as it was there.
            crate::edit::each_para_mut(b, 0, &mut |p| p.touch());
        }
    }

    /// What was added names things too: go on until nothing is left to settle.
    fn finish(&mut self) {
        self.in_story = true;
        let mut threaded = 0;
        loop {
            if let Some(id) = self.new_styles.pop() {
                self.settle_style(&id);
                continue;
            }
            if let Some(id) = self.new_stories.pop() {
                let mut blocks = self.doc.parts.get_mut(&id).map(|p| std::mem::take(&mut p.blocks)).unwrap_or_default();
                self.blocks(blocks.iter_mut().map(Arc::make_mut));
                if let Some(p) = self.doc.parts.get_mut(&id) {
                    p.blocks = blocks;
                }
                continue;
            }
            if self.comments.len() != threaded {
                self.threads();
                threaded = self.comments.len();
                continue;
            }
            break;
        }
        // A list level that numbers a style (Heading 1 in a multilevel list) does so for the
        // source's style only, not for this document's of that name.
        let lists: BTreeSet<u32> = self.abstracts.values().copied().collect();
        for a in self.doc.numbering.abstracts.iter_mut().filter(|a| lists.contains(&a.id)) {
            for l in &mut a.levels {
                l.style = l.style.take().filter(|s| self.here || self.added_styles.contains(s));
            }
        }
        if let Some((ours, _)) = self.parts.take().filter(|_| self.new_parts) {
            self.doc.passthrough.insert(EMBEDDED_PARTS.into(), Arc::new(ours.to_bytes()));
        }
    }
}

impl Refs for Settle<'_> {
    fn media(&mut self, key: &mut String) -> bool {
        if let Some(new) = self.media.get(key) {
            key.clone_from(new);
            return true;
        }
        let bytes = self.from.media.get(key);
        if self.here && bytes.is_some() && self.doc.media.get(key) == bytes {
            return true;
        }
        let bytes = match bytes {
            Some(b) if !(self.draft && self.here && b.is_empty()) => b.clone(),
            // Without them in this document already.
            None if self.draft && self.here => return true,
            None if self.draft => Arc::default(),
            // Copied without its bytes: the key is another picture's, or nobody's.
            _ => {
                self.lost += 1;
                return false;
            }
        };
        let ext = key.rsplit_once('.').map_or("png", |(_, e)| e);
        let new = self.doc.add_shared_media(bytes, ext);
        self.media.insert(std::mem::replace(key, new.clone()), new);
        true
    }
    fn embedded(&mut self, source: &mut Arc<Embedded>) -> bool {
        if self.here && source.refs.iter().all(|r| r.external || !self.from.passthrough.contains_key(&r.target)) {
            return true;
        }
        let mut refs = source.refs.clone();
        for r in refs.iter_mut().filter(|r| !r.external) {
            let Some(new) = self.part_for(&r.target) else { return false };
            r.target = new;
        }
        if refs != source.refs {
            Arc::make_mut(source).refs = refs;
        }
        true
    }
    fn list(&mut self, num: &mut u32) {
        if *num == 0 || (self.here && self.list_ids.had.contains(num)) {
            return;
        }
        if let Some(new) = self.lists.get(num) {
            *num = *new;
            return;
        }
        let ours = &mut self.doc.numbering;
        let (nums, defs) = (&mut self.list_ids, &mut self.abstract_ids);
        let new = self.from_lists.get(num).and_then(|n| {
            let a = self.from_abstracts.get(&n.abstract_id)?;
            let id = nums.fresh()?;
            let abstract_id = match self.abstracts.get(&a.id) {
                Some(new) => *new,
                None => {
                    let new = defs.fresh()?;
                    ours.abstracts.push(AbstractNum { id: new, ..(*a).clone() });
                    self.abstracts.insert(a.id, new);
                    new
                }
            };
            ours.nums.push(Num { id, abstract_id, ..(*n).clone() });
            Some(id)
        });
        // A list the source didn't have either is no list, rather than one of this document's.
        let new = new.unwrap_or(0);
        self.lists.insert(*num, new);
        *num = new;
    }
    fn style(&mut self, id: &mut Option<String>) {
        if let Some(new) = id.as_deref().and_then(|i| self.style_for(i)) {
            *id = Some(new);
        }
    }
    fn note(&mut self, id: &mut u32) -> bool {
        match self.story(*id, &[PartKind::Footnote, PartKind::Endnote]) {
            Some(new) => *id = new,
            // A mark whose note was nowhere.
            None => return false,
        }
        true
    }
    fn text_box(&mut self, id: &mut Option<u32>) {
        if self.in_story {
            *id = id.and_then(|i| self.bring_story(i, &[PartKind::TextBox]));
        } else if self.draft {
            *id = id.and_then(|i| self.story(i, &[PartKind::TextBox]));
        } else {
            // The paste gives the box a new story from the fragment's: never one that came with
            // it, nor one of this document for a box of another.
            *id = id.filter(|i| self.boxes.contains(i) || self.had_story(*i, &[PartKind::TextBox]));
        }
    }
    fn comment(&mut self, id: &mut u32, start: bool) -> bool {
        // From another document only a whole comment comes: not a mark without its other end, nor
        // one the Spike took with part of a text it also has whole.
        let whole = self.marks.next().unwrap_or(false) || (!start && self.from.points.contains(id));
        if !whole && !self.here {
            return false;
        }
        match self.comment_for(*id) {
            Some(new) => *id = new,
            None => return false,
        }
        true
    }
    fn revision(&mut self, index: &mut Option<u32>) {
        let Some(i) = *index else { return };
        let same = |r: &Revision| self.from.revisions.get(&i).is_some_and(|from| same_change(r, from));
        if self.here && (i as usize) < self.had_revisions && self.doc.revisions.get(i as usize).is_some_and(same) {
            return;
        }
        if let Some(new) = self.revisions.get(&i) {
            *index = Some(*new);
            return;
        }
        let new = self.from.revisions.get(&i).and_then(|r| {
            let new = u32::try_from(self.doc.revisions.len()).ok()?;
            // One end of a move: the other end is in the source, and the name may be another
            // move's here.
            self.doc.revisions.push(Revision { move_name: None, ..r.clone() });
            self.revisions.insert(i, new);
            Some(new)
        });
        *index = new;
    }
    /// The headers and footers stay behind, and the different first page that went with them:
    /// the section shows those of the section before it, like one from a file.
    fn section(&mut self, section: &mut SectionProps) {
        if !self.here {
            section.headers = Default::default();
            section.footers = Default::default();
            section.title_page = false;
            return;
        }
        for set in [&mut section.headers, &mut section.footers] {
            for id in [&mut set.default, &mut set.first, &mut set.even] {
                *id = id.filter(|i| self.had_story(*i, &[PartKind::Header, PartKind::Footer]));
            }
        }
    }
    fn shape(&mut self, id: &mut u32, glued: bool) -> bool {
        if self.here || *id == 0 {
            return true;
        }
        if glued && !self.from.shapes.contains(id) {
            return false;
        }
        if self.next_shape == 0 {
            self.next_shape = self.doc.next_shape_id();
        }
        *id = *self.shapes.entry(*id).or_insert_with(|| {
            let new = self.next_shape;
            self.next_shape = new.saturating_add(1);
            new
        });
        true
    }
    fn editable_range(&mut self, id: &mut u32) {
        if self.here {
            return;
        }
        let doc = &*self.doc;
        let ids = self.range_ids.get_or_insert_with(|| Ids::new(doc.range_ids().into_iter(), 0));
        *id = *self.ranges.entry(*id).or_insert_with(|| ids.fresh().unwrap_or(*id));
    }
    fn field(&mut self, instr: &mut String) {
        // Last first, so the places before a changed tag stay.
        for (from, to) in cited_tags(instr).into_iter().rev() {
            let Some(tag) = instr.get(from..to).map(str::to_string) else { continue };
            if let Some(new) = self.source_for(&tag) {
                instr.replace_range(from..to, &new);
            }
        }
    }
}

impl Settle<'_> {
    /// The tag here for a source the text cites: the same, unless it is another source's. A source
    /// that is here under another tag (an earlier paste gave it one) is that one.
    fn source_for(&mut self, tag: &str) -> Option<String> {
        if let Some(new) = self.sources.get(tag) {
            return Some(new.clone());
        }
        let s = self.from.sources.iter().find(|s| s.tag == tag)?;
        let ours = &mut self.doc.sources;
        let same = |x: &&Source| Source { tag: s.tag.clone(), ..(*x).clone() } == *s;
        let new = match ours.iter().find(|x| x.tag == tag) {
            Some(x) if self.here || x == s => tag.to_string(),
            taken => match ours.iter().find(same) {
                Some(x) => x.tag.clone(),
                None if taken.is_none() => tag.to_string(),
                // As Manage Sources makes a tag that is taken: Smi20, Smi201…
                None => (1u32..).map(|n| format!("{tag}{n}")).find(|t| ours.iter().all(|x| x.tag != *t))?,
            },
        };
        if ours.iter().all(|x| x.tag != new) {
            ours.push(Source { tag: new.clone(), ..s.clone() });
        }
        self.sources.insert(tag.to_string(), new.clone());
        Some(new)
    }
}

impl Document {
    /// From now on this is another document, whatever it was cloned from: what is copied in the
    /// one doesn't name what is in the other. For a document that becomes one of its own.
    pub fn renew_identity(&mut self) {
        self.identity = Identity::default();
    }

    /// Whether `frag` was copied in this document (at any time), or settled in it.
    pub fn is_from_here(&self, frag: &Fragment) -> bool {
        frag.origin == Some(self.identity.0)
    }

    /// `blocks` of this document as a fragment, with what they use.
    pub fn fragment_of(&self, blocks: Vec<Block>) -> Fragment {
        let parts = self.text_box_parts(&blocks);
        let carried = Arc::new(self.used_by(&blocks, &parts));
        Fragment { blocks, parts, origin: Some(self.identity.0), carried }
    }

    /// What `blocks` and the text boxes that go with them use of this document.
    pub(crate) fn used_by(&self, blocks: &[Block], boxes: &BTreeMap<u32, crate::Part>) -> Carried {
        let mut take = Take::new(self);
        take.blocks(blocks.iter());
        take.blocks(boxes.values().flat_map(|p| &p.blocks).map(|b| &**b));
        take.finish()
    }

    /// Settle `frag` in this document: afterwards all its blocks name is here, and it can be
    /// changed with this document's own styles and lists and inserted. Also how many pictures were
    /// left out because their bytes are nowhere.
    ///
    /// A fragment with no origin and nothing carried (made here by a command, or saved by a
    /// version that carried nothing) names this document's own things.
    pub fn localize(&mut self, mut frag: Fragment) -> (Fragment, usize) {
        let here = self.is_from_here(&frag);
        let from = std::mem::take(&mut frag.carried);
        let unknown = frag.origin.is_none() && from.is_empty();
        frag.origin = Some(self.identity.0);
        if unknown {
            let lost = self.drop_blank_pictures(&mut frag);
            return (frag, lost);
        }
        if here && self.has_all(&from) {
            return (frag, 0);
        }
        let boxes = frag.parts.keys().copied().collect();
        let mut settle = Settle { boxes, ..Settle::new(self, &from, here) };
        settle.blocks(frag.blocks.iter_mut());
        settle.blocks(frag.parts.values_mut().flat_map(|p| &mut p.blocks).map(Arc::make_mut));
        settle.finish();
        let lost = settle.lost;
        (frag, lost)
    }

    /// This document with all that the body of `other` uses brought in, and that body in its
    /// names: one text can be made there out of both. [`Document::take_draft`] brings it here.
    pub fn draft_with(&self, other: &Document) -> (Document, Blocks) {
        let mut draft = self.clone();
        let mut blocks = other.body.clone();
        let mut take = Take { in_story: true, ..Take::new(other) };
        take.blocks(blocks.iter().map(|b| &**b));
        let from = take.finish();
        let mut settle = Settle { draft: true, ..Settle::new(&mut draft, &from, false) };
        settle.blocks(blocks.iter_mut().map(Arc::make_mut));
        settle.finish();
        (draft, blocks)
    }

    /// Take `body`, made in `draft` (see [`Document::draft_with`]), as this document's: what it
    /// uses and this document lacks is brought, and the rest of the draft stays behind. Returns
    /// how many pictures of the other document were left out because they have no bytes.
    pub fn take_draft(&mut self, draft: &Document, mut body: Blocks) -> usize {
        // The blocks that are this document's own name what is here already.
        let ours: BTreeSet<*const Block> = self.body.iter().map(Arc::as_ptr).collect();
        let new: Vec<&mut Arc<Block>> = body.iter_mut().filter(|b| !ours.contains(&Arc::as_ptr(b))).collect();
        let mut take = Take { in_story: true, ..Take::new(draft) };
        take.blocks(new.iter().map(|b| &***b));
        let from = take.finish();
        let mut settle = Settle { draft: true, ..Settle::new(self, &from, true) };
        settle.blocks(new.into_iter().map(Arc::make_mut));
        settle.finish();
        let lost = settle.lost;
        self.body = body;
        lost
    }

    /// Whether everything a fragment copied here carries is still here.
    fn has_all(&self, c: &Carried) -> bool {
        let lists: BTreeSet<u32> = self.numbering.nums.iter().map(|n| n.id).collect();
        c.media.iter().all(|(k, b)| self.media.get(k) == Some(b))
            && c.passthrough.iter().all(|(k, b)| k == EMBEDDED_PARTS || self.passthrough.get(k) == Some(b))
            && c.numbering.nums.iter().all(|n| lists.contains(&n.id))
            && c.styles.keys().all(|id| self.styles.get(id).is_some())
            && c.parts.iter().all(|(id, p)| self.parts.get(id).is_some_and(|x| x.kind == p.kind))
            && c.comments.iter().all(|(id, c)| self.comments.get(id).is_some_and(|x| same_comment(x, c)))
            && c.revisions.iter().all(|(i, r)| self.revisions.get(*i as usize).is_some_and(|x| same_change(x, r)))
            && c.sources.iter().all(|s| self.sources.iter().any(|x| x.tag == s.tag))
    }

    /// Take the pictures without bytes out of a fragment that carries nothing; how many.
    fn drop_blank_pictures(&self, frag: &mut Fragment) -> usize {
        struct Blank<'a>(&'a Document, usize);
        impl Refs for Blank<'_> {
            fn media(&mut self, key: &mut String) -> bool {
                let has = self.0.media.contains_key(key);
                self.1 += usize::from(!has);
                has
            }
        }
        // Only the blocks with a drawing: the walk copies what the clipboard shares.
        let draws = |b: &Block| {
            let mut found = false;
            crate::edit::each_para(b, 0, &mut |p| found |= p.objects.iter().any(crate::InlineObject::is_drawing));
            found
        };
        let mut blank = Blank(self, 0);
        frag.blocks.iter_mut().filter(|b| draws(b)).for_each(|b| walk(b, &mut blank));
        frag.parts.values_mut().flat_map(|p| &mut p.blocks).filter(|b| draws(b)).for_each(|b| walk(Arc::make_mut(b), &mut blank));
        blank.1
    }

    /// The comments with a mark where their text starts, in any story.
    fn started_comments(&self) -> BTreeSet<u32> {
        let mut out = BTreeSet::new();
        for b in self.body.iter().chain(self.parts.values().flat_map(|p| &p.blocks)) {
            crate::edit::each_para(b, 0, &mut |p| {
                out.extend(p.objects.iter().filter_map(|o| match o {
                    crate::InlineObject::CommentStart { id } => Some(*id),
                    _ => None,
                }));
            });
        }
        out
    }

    /// The ids the editable ranges use, in every story.
    fn range_ids(&self) -> BTreeSet<u32> {
        let mut out = BTreeSet::new();
        for b in self.body.iter().chain(self.parts.values().flat_map(|p| &p.blocks)) {
            crate::edit::each_para(b, 0, &mut |p| {
                out.extend(p.objects.iter().filter_map(|o| match o {
                    crate::InlineObject::PermStart { id, .. } | crate::InlineObject::PermEnd { id } => Some(*id),
                    _ => None,
                }));
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::para::{GroupChild, InlineObject, ShapeKind};
    use crate::props::CharProps;
    use crate::{Paragraph, Pos, para_block};

    fn holding(objects: Vec<InlineObject>) -> Paragraph {
        let mut p = Paragraph::with_text("x", CharProps::default());
        for o in objects {
            p.insert_object(p.len(), o, &CharProps::default()).unwrap();
        }
        p
    }

    fn picture(key: &str) -> InlineObject {
        InlineObject::Image { media: key.into(), w: 9.0, h: 9.0, alt: String::new(), float: Default::default(), crop: [0.0; 4], ole: None }
    }

    fn text_box(story: u32) -> InlineObject {
        InlineObject::Shape {
            kind: ShapeKind::Rectangle,
            w: 9.0,
            h: 9.0,
            fill: None,
            stroke: None,
            stroke_width: 1.0,
            float: Default::default(),
            story: Some(story),
            freeform: None,
            effects: Default::default(),
            extra: Default::default(),
        }
    }

    fn with_picture(bytes: &[u8]) -> Document {
        let mut d = Document::new();
        d.body = vec![para_block(holding(vec![picture("a.png")]))];
        d.media.insert("a.png".into(), Arc::new(bytes.to_vec()));
        d
    }

    fn picture_bytes(d: &Document) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        crate::edit::each_para(&d.body[0], 0, &mut |p| {
            for o in &p.objects {
                if let InlineObject::Image { media, .. } = o {
                    out.push(d.media[media].to_vec());
                }
            }
        });
        out
    }

    /// A fragment written before it carried anything still reads, and names this document's own
    /// things; one written now brings its own, wherever it is read.
    #[test]
    fn a_saved_fragment_opens_with_and_without_what_it_carries() {
        let a = with_picture(b"from a");
        let old = Fragment { blocks: a.body_fragment().blocks, ..Default::default() };
        let old = serde_json::to_string(&old).unwrap();
        assert!(!old.contains("carried") && !old.contains("origin"), "{old}");
        let mut b = with_picture(b"from b");
        b.insert_fragment(&Pos::body(0, 0), &serde_json::from_str(&old).unwrap()).unwrap();
        assert_eq!(picture_bytes(&b), [b"from b", b"from b"]);

        let new = serde_json::to_string(&a.body_fragment()).unwrap();
        let mut b = with_picture(b"from b");
        b.insert_fragment(&Pos::body(0, 0), &serde_json::from_str(&new).unwrap()).unwrap();
        assert_eq!(picture_bytes(&b), [b"from a", b"from b"]);
    }

    /// What a file or an older version left out of a fragment is not made up from what this
    /// document has under the name: a picture nobody has, the story of a text box.
    #[test]
    fn what_a_fragment_lacks_is_left_out() {
        let bare = Fragment { blocks: with_picture(b"from a").body_fragment().blocks, ..Default::default() };
        let mut b = Document::new();
        assert_eq!(b.localize(bare.clone()).1, 1);
        b.insert_fragment(&Pos::body(0, 0), &bare).unwrap();
        assert_eq!((picture_bytes(&b).len(), b.plain_text(crate::StoryRef::Body).trim()), (0, "x"));

        let mut a = with_picture(b"from a");
        let story = a.add_part(PartKind::TextBox, vec![para_block(Paragraph::new())]);
        a.body.push(para_block(holding(vec![text_box(story)])));
        let mut b = Document::new();
        assert_eq!(b.add_part(PartKind::TextBox, vec![para_block(holding(Vec::new()))]), story);
        b.insert_fragment(&Pos::body(0, 0), &Fragment { parts: BTreeMap::new(), ..a.body_fragment() }).unwrap();
        assert_eq!(b.parts.len(), 1, "no copy of this document's own text box");
    }

    /// Groups in groups end where the other walks over them do.
    #[test]
    fn groups_in_groups_end() {
        let mut nested = picture("a.png");
        for _ in 0..20 {
            let children = vec![GroupChild { x: 0.0, y: 0.0, obj: nested }];
            nested = InlineObject::Group { w: 9.0, h: 9.0, float: Default::default(), ch_w: 9.0, ch_h: 9.0, children, canvas: None };
        }
        let mut a = with_picture(b"from a");
        a.body = vec![para_block(holding(vec![nested]))];
        let mut b = Document::new();
        b.insert_fragment(&Pos::body(0, 0), &a.body_fragment()).unwrap();
        assert!(b.media.is_empty());
    }

    fn embedded_object(d: &mut Document, target: &str, media: &str) -> InlineObject {
        let refs = vec![crate::graphic::EmbeddedRef { id: "rId1".into(), kind: "package".into(), target: target.into(), external: false }];
        d.passthrough.insert(target.into(), Arc::new(b"book".to_vec()));
        let mut m = manifest_of(d);
        m.parts.insert(target.into(), crate::embedded::EmbeddedPart { content_type: "application/octet-stream".into(), rels: Vec::new() });
        d.passthrough.insert(EMBEDDED_PARTS.into(), Arc::new(m.to_bytes()));
        let ole = Some(Arc::new(Embedded { xml: "<w:object/>".into(), refs }));
        InlineObject::Image { media: media.into(), w: 9.0, h: 9.0, alt: String::new(), float: Default::default(), crop: [0.0; 4], ole }
    }

    /// An object without its picture still opens in its program: it isn't left out. One that
    /// this document has no room for is, down to its picture.
    #[test]
    fn an_embedded_object_without_its_picture_or_without_room() {
        let mut a = Document::new();
        let o = embedded_object(&mut a, "word/embeddings/a.xlsx", "gone.png");
        a.body = vec![para_block(holding(vec![o]))];
        let objects = |d: &Document| {
            let mut out = Vec::new();
            crate::edit::each_para(&d.body[0], 0, &mut |p| out.extend(p.objects.iter().cloned()));
            out
        };
        let mut b = Document::new();
        b.insert_fragment(&Pos::body(0, 0), &a.body_fragment()).unwrap();
        assert!(matches!(objects(&b)[..], [InlineObject::Image { ole: Some(_), .. }]));

        let mut b = Document::new();
        let part = crate::embedded::EmbeddedPart { content_type: "x".into(), rels: Vec::new() };
        let full = EmbeddedManifest { parts: (0..MAX_EMBEDDED_PARTS).map(|i| (format!("word/embeddings/{i}.bin"), part.clone())).collect() };
        b.passthrough.insert(EMBEDDED_PARTS.into(), Arc::new(full.to_bytes()));
        b.insert_fragment(&Pos::body(0, 0), &a.body_fragment()).unwrap();
        assert!(objects(&b).is_empty() && b.passthrough.len() == 1);
    }

    /// Bytes are shared between the source, the copy and the paste.
    #[test]
    fn a_paste_shares_the_bytes() {
        let a = with_picture(b"from a");
        let mut b = Document::new();
        b.insert_fragment(&Pos::body(0, 0), &a.body_fragment()).unwrap();
        assert!(Arc::ptr_eq(&a.media["a.png"], b.media.values().next().unwrap()));
    }

    /// The ids a paste gives are the ones asking for each would, and none is given twice.
    #[test]
    fn ids_go_on_where_the_numbers_run_out() {
        const MAX: u32 = u32::MAX;
        for min in [0, 1] {
            for had in [vec![], vec![0], vec![3, 7], vec![MAX], vec![0, 1, 3, MAX], vec![2, MAX - 2], vec![2, 4, MAX - 1]] {
                let mut ids = Ids::new(had.iter().copied(), min);
                let mut used = had.clone();
                for _ in 0..6 {
                    let want = crate::free_id(used.iter().copied().max(), used.iter().copied(), min);
                    assert_eq!(ids.fresh(), want, "{had:?} and {used:?}, from {min}");
                    used.extend(want);
                }
            }
        }
        let mut full = Ids::new([1, 2, MAX].into_iter(), 1);
        full.gap = MAX;
        assert_eq!(full.fresh(), None);
    }

    /// A clone is the same document until it becomes one of its own.
    #[test]
    fn a_clone_that_becomes_another_document_is_another() {
        let a = with_picture(b"from a");
        let f = a.body_fragment();
        let mut b = a.clone();
        assert!(b.is_from_here(&f));
        b.renew_identity();
        assert!(!b.is_from_here(&f) && a == b);
    }

    /// The story of a note is this document's own from then on: layout keeps lines by the
    /// revision of a paragraph, and a text box in it runs on in no box of this document.
    #[test]
    fn the_stories_brought_are_new() {
        let mut a = with_picture(b"from a");
        let boxed = a.add_part(PartKind::TextBox, vec![para_block(Paragraph::new())]);
        a.parts.get_mut(&boxed).unwrap().body.next = Some(1);
        let note = a.add_part(PartKind::Footnote, vec![para_block(holding(vec![picture("a.png"), text_box(boxed)]))]);
        let mark = InlineObject::NoteRef { kind: crate::para::NoteKind::Footnote, id: note, custom: String::new() };
        a.body = vec![para_block(holding(vec![mark]))];
        let mut b = with_picture(b"from b");
        b.insert_fragment(&Pos::body(0, 0), &a.body_fragment()).unwrap();
        let revs = |d: &Document| {
            let mut out = BTreeSet::new();
            for b in d.body.iter().chain(d.parts.values().flat_map(|p| &p.blocks)) {
                crate::edit::each_para(b, 0, &mut |p| {
                    out.insert(p.rev);
                });
            }
            out
        };
        assert!(revs(&a).is_disjoint(&revs(&b)));
        let next: Vec<_> = b.parts.values().filter(|p| p.kind == PartKind::TextBox).map(|p| p.body.next).collect();
        assert_eq!(next, [None]);
    }

    /// Files that name things in circles: a note that holds its own mark (as every one read
    /// from a `.docx` does), styles based on each other, comments that answer each other.
    #[test]
    fn circles_end() {
        let mut a = Document::new();
        let note = a.add_part(PartKind::Footnote, Vec::new());
        let mark = || InlineObject::NoteRef { kind: crate::para::NoteKind::Footnote, id: note, custom: String::new() };
        a.parts.get_mut(&note).unwrap().blocks =
            vec![para_block(holding(vec![mark(), InlineObject::CommentStart { id: 1 }, InlineObject::CommentEnd { id: 1 }]))];
        for (id, parent) in [(1, 2), (2, 1)] {
            let part = a.add_part(PartKind::Comment, vec![para_block(Paragraph::new())]);
            a.comments.insert(id, Comment { parent: Some(parent), part, ..Default::default() });
        }
        for (id, base) in [("One", "Two"), ("Two", "One")] {
            a.styles.upsert(Style { id: id.into(), name: id.into(), based_on: Some(base.into()), linked: Some(base.into()), ..Default::default() });
        }
        a.body = vec![para_block(holding(vec![mark()]).styled("One"))];
        let mut b = Document::new();
        b.add_part(PartKind::Header, Vec::new());
        b.insert_fragment(&Pos::body(0, 0), &a.body_fragment()).unwrap();
        let kinds = |d: &Document| d.parts.values().map(|p| p.kind).collect::<Vec<_>>();
        assert_eq!(kinds(&b), [PartKind::Header, PartKind::Footnote, PartKind::Comment, PartKind::Comment]);
        // The note's own mark names the note here.
        let mut own = Vec::new();
        crate::edit::each_para(&b.parts[&2].blocks[0], 0, &mut |p| own.extend(p.objects.iter().cloned()));
        assert!(
            matches!(own[..], [InlineObject::NoteRef { id: 2, .. }, InlineObject::CommentStart { id: 1 }, InlineObject::CommentEnd { id: 1 }]),
            "{own:?}"
        );
        assert_eq!(b.comments.values().map(|c| c.parent).collect::<Vec<_>>(), [Some(2), Some(1)]);
    }

    #[test]
    fn the_tags_of_a_citation() {
        let tags = |s: &str| cited_tags(s).into_iter().map(|(a, b)| s[a..b].to_string()).collect::<Vec<_>>();
        assert_eq!(tags(" CITATION  Smi20 \\p 7 \\m Jon19 \\l 1033"), ["Smi20", "Jon19"]);
        assert!(tags("PAGE Smi20").is_empty() && tags("CITATION").is_empty() && tags("").is_empty());
    }
}
