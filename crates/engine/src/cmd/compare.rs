//! Compare Documents and Combine: one body out of two, with what only the original has as tracked
//! deletions and what only the revised document has as insertions. Accepting all of it leaves the
//! revised text, rejecting it the original.
//!
//! The two are put together in a draft that has what both use ([`Document::draft_with`]), where
//! [`Same`] tells what is the same in them, whatever it is called. What they have in common stays
//! the original's: its blocks, pictures, notes and lists, not a second copy of them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use localwriter_doc::para::{OBJ, Run};
use localwriter_doc::props::{CharProps, ParaProps};
use localwriter_doc::same::{Names, Same};
use localwriter_doc::section::SectionProps;
use localwriter_doc::table::{Cell, Row};
use localwriter_doc::{Block, Blocks, Document, InlineObject, Paragraph, Revision, RevisionKind, Table, para_block};

use super::fmt_revisions::{self, compare_formatting, compare_table};
use super::paste::each_para;
use super::tools::{CompareOptions, MAX_CHAR_DIFF, MAX_COMPARE_CELLS, Op, collapse_noise_matches, lcs_ops};

/// Tables nested deeper than this are compared whole (hostile documents).
const MAX_DEPTH: usize = 16;
/// Column widths this close (points) are the same: each program rounds them its way.
const SAME_WIDTH: f32 = 1.0;
/// The bookmark where Word keeps the place of the last edit: each save has it somewhere else.
const LAST_EDIT: &str = "_GoBack";

/// What the status line says when a picture of the revised document has no bytes to bring.
pub(crate) const PICTURE_LEFT_OUT: &str = "A picture of the revised document was left out: its file does not have the image.";

/// What a comparison did.
pub(super) struct Compared {
    pub changes: usize,
    /// Pictures of the revised document left out, their bytes nowhere.
    pub lost: usize,
}

/// Make the body of `doc` the comparison with `revised`, its changes by `author`. `plain`: the
/// revised document is only a text, which says nothing of the formatting and the pictures.
pub(super) fn compare(doc: &mut Document, revised: &Document, opts: &CompareOptions, author: &str, date: &str, plain: bool) -> Compared {
    let mut revision = |kind: RevisionKind| {
        doc.revisions.push(Revision { kind, author: author.to_string(), date: date.to_string(), move_name: None });
        doc.revisions.len().saturating_sub(1) as u32
    };
    let (ins, del) = (revision(RevisionKind::Insert), revision(RevisionKind::Delete));
    let (mut draft, mut new) = doc.draft_with(revised);
    let old = doc.body.clone();
    let (body, changes, revisions) = {
        let mut m = Merge {
            same: Same::new(&draft),
            names: Names::default(),
            bookmarks: shared_bookmarks(&old, &new),
            links: BTreeMap::new(),
            opts,
            author,
            date,
            plain,
            last: &doc.last_section,
            ins,
            del,
            revisions: draft.revisions.clone(),
            budget: MAX_COMPARE_CELLS,
            changes: 0,
        };
        let ops = m.ops(&old, &new);
        m.names = m.same.names(&old, &new, &pairs(&ops));
        for b in &mut new {
            m.names.give(Arc::make_mut(b));
        }
        let body = m.join(&old, &new, &ops, 0);
        (body, m.changes, m.revisions)
    };
    draft.revisions = revisions;
    let lost = doc.take_draft(&draft, body);
    Compared { changes, lost }
}

/// The names of the bookmarks that both have.
fn shared_bookmarks(old: &[Arc<Block>], new: &[Arc<Block>]) -> BTreeSet<String> {
    let (mut ours, mut theirs) = (BTreeSet::new(), BTreeSet::new());
    bookmarks(old, 0, &mut ours);
    bookmarks(new, 0, &mut theirs);
    ours.intersection(&theirs).map(|name| (*name).to_string()).collect()
}

/// The names of the bookmarks in some blocks.
fn bookmarks<'b>(blocks: &'b [Arc<Block>], depth: usize, out: &mut BTreeSet<&'b str>) {
    for b in blocks {
        match &**b {
            Block::Para(p) => out.extend(p.objects.iter().filter_map(|o| match o {
                InlineObject::BookmarkStart { name } | InlineObject::BookmarkEnd { name } => Some(name.as_str()),
                _ => None,
            })),
            Block::Table(t) if depth < MAX_DEPTH => {
                t.rows.iter().flat_map(|r| &r.cells).for_each(|c| bookmarks(&c.blocks, depth + 1, out));
            }
            Block::Table(_) => {}
        }
    }
}

/// The places (original, revised) of the blocks matched.
fn pairs(ops: &[Op]) -> Vec<(usize, usize)> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    for op in ops {
        if *op == Op::Same {
            out.push((i, j));
        }
        i += usize::from(*op != Op::Ins);
        j += usize::from(*op != Op::Del);
    }
    out
}

/// What becomes of a piece of text in the comparison.
#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    /// Stays as it is.
    Kept,
    /// In both documents, perhaps formatted differently.
    Same,
    /// In both but for case or spaces, which aren't compared: the revised text.
    Near,
    Del,
    Ins,
    /// An insertion out of a plain text: it takes the formatting it lands in.
    Typed,
}

/// The formatting of something in both documents, where changes were pending already. Accepting
/// all of the comparison gives what accepting all does in the revised document, and rejecting it
/// what rejecting all does in the original: a deletion is the revised one's, an insertion and a
/// change of formatting the original's.
fn in_both(was: &CharProps, now: &CharProps) -> CharProps {
    CharProps { ins: was.ins, del: now.del.and(was.del).or(now.del), fmt_change: was.fmt_change.clone(), ..now.clone() }
}

/// Whether the revised document has back a text that the original has as deleted. It can't say
/// so in one place: the original's stays deleted, and the revised one's is inserted.
fn restored(x: &Piece, y: &Piece) -> bool {
    let (ours, theirs) = (x.items.iter().filter(|i| i.mark.is_none()), y.items.iter().filter(|i| i.mark.is_none()));
    ours.zip(theirs).any(|(x, y)| x.props.del.is_some() && y.props.del.is_none())
}

/// One character of a paragraph, or the object in its place.
#[derive(Clone, Copy)]
struct Item<'p> {
    c: char,
    object: Option<&'p InlineObject>,
    props: &'p CharProps,
    /// A mark that isn't compared with the text (a bookmark, where a comment starts): what
    /// becomes of it.
    mark: Option<How>,
}

/// A word with the space after it, a character or an object, with the marks before and in it.
struct Piece<'p> {
    key: String,
    items: Vec<Item<'p>>,
}

impl Piece<'_> {
    /// Which characters of it are deleted already; nothing when none is.
    fn state(&self) -> String {
        let deleted = || self.items.iter().filter(|i| i.mark.is_none()).map(|i| i.props.del.is_some());
        if deleted().any(|d| d) { deleted().map(|d| if d { '1' } else { '0' }).collect() } else { String::new() }
    }
}

/// [`lcs_ops`] of some pieces by their keys, where some are deleted already (their states): what
/// is in the same state in both documents is matched first, and what is left between. A word that
/// is there twice, deleted and not, is the one that is still there.
fn live_ops(old: (&[String], &[String]), new: (&[String], &[String]), budget: &mut u64) -> Vec<Op> {
    if old.1.iter().chain(new.1).all(String::is_empty) {
        return lcs_ops(old.0, new.0, budget);
    }
    fn stated<'k>((keys, states): (&'k [String], &'k [String])) -> Vec<(&'k String, &'k String)> {
        keys.iter().zip(states).collect()
    }
    let ops = lcs_ops(&stated(old), &stated(new), budget);
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(ops.len());
    for stretch in ops.chunk_by(|a, b| (*a == Op::Same) == (*b == Op::Same)) {
        let dels = stretch.iter().filter(|op| **op != Op::Ins).count();
        let inss = stretch.iter().filter(|op| **op != Op::Del).count();
        if stretch.first() == Some(&Op::Same) {
            out.extend_from_slice(stretch);
        } else {
            let (x, y) = (old.0.get(i..i + dels).unwrap_or_default(), new.0.get(j..j + inss).unwrap_or_default());
            out.extend(lcs_ops(x, y, budget));
        }
        (i, j) = (i + dels, j + inss);
    }
    out
}

/// The paragraph being put together.
#[derive(Default)]
struct Line<'p> {
    text: String,
    objects: Vec<InlineObject>,
    /// Length, formatting in the original and in the revised document.
    runs: Vec<(usize, &'p CharProps, &'p CharProps, How)>,
}

impl<'p> Line<'p> {
    fn push(&mut self, x: &Item<'p>, was: &'p CharProps, now: &'p CharProps, how: How) {
        self.text.push(x.c);
        self.objects.extend(x.object.cloned());
        let len = x.c.len_utf8();
        match self.runs.last_mut() {
            Some((n, w, m, h)) if std::ptr::eq(*w, was) && std::ptr::eq(*m, now) && *h == how => *n += len,
            _ => self.runs.push((len, was, now, how)),
        }
    }

    /// An item as it is in its own document.
    fn add(&mut self, x: &Item<'p>, how: How) {
        self.push(x, x.props, x.props, how);
    }

    /// A piece both documents have.
    fn same(&mut self, x: &Piece<'p>, y: &Piece<'p>, plain: bool) {
        let equal = said(x, plain) == said(y, plain);
        if equal && plain {
            x.items.iter().for_each(|i| self.add(i, i.mark.unwrap_or(How::Kept)));
            return;
        }
        let mut theirs = y.items.iter().peekable();
        if equal {
            for i in &x.items {
                if let Some(how) = i.mark {
                    self.add(i, how);
                    continue;
                }
                while let Some(m) = theirs.next_if(|m| m.mark.is_some()) {
                    self.add(m, m.mark.unwrap_or(How::Kept));
                }
                let now = theirs.next().map_or(i.props, |y| y.props);
                self.push(i, i.props, now, How::Same);
            }
            theirs.for_each(|m| self.add(m, m.mark.unwrap_or(How::Kept)));
            return;
        }
        // Equal as compared, up to case or spacing: the revised text, with the original's objects.
        for i in &x.items {
            if let Some(how) = i.mark {
                self.add(i, how);
            }
        }
        let first = x.items.iter().find(|i| i.mark.is_none()).map(|i| i.props);
        let mut ours = x.items.iter().filter(|i| i.mark.is_none()).filter_map(|i| i.object);
        for y in theirs {
            let object = if y.mark.is_none() && y.object.is_some() { ours.next().or(y.object) } else { y.object };
            let was = first.unwrap_or(y.props);
            match y.mark {
                Some(how) => self.add(y, how),
                None if plain => self.push(&Item { object, ..*y }, was, was, How::Kept),
                None => self.push(&Item { object, ..*y }, was, y.props, How::Near),
            }
        }
    }

    /// Whether any of it is a change: a deletion the original has already is none, and one that
    /// only the revised document has is.
    fn edited(&self) -> bool {
        self.runs.iter().any(|(_, was, now, how)| match how {
            How::Kept => false,
            How::Same | How::Near => was.del.is_some() != now.del.is_some(),
            How::Del => was.del.is_none(),
            How::Ins | How::Typed => true,
        })
    }

    /// The runs, formatted as in the original and as in the revised document: the two differ only
    /// where the text is in both.
    fn runs(&self, ins: u32, del: u32) -> (Vec<Run>, Vec<Run>) {
        let run = |(len, was, now, how): &(usize, &CharProps, &CharProps, How)| {
            let now = match how {
                How::Kept => (*now).clone(),
                How::Same | How::Near => in_both(was, now),
                How::Del => CharProps { del: now.del.or(Some(del)), ..(*now).clone() },
                How::Ins => CharProps { ins: now.ins.or(Some(ins)), ..(*now).clone() },
                How::Typed => CharProps { ins: Some(ins), del: None, fmt_change: None, ..now.unlinked() },
            };
            let was = if *how == How::Same { (*was).clone() } else { now.clone() };
            (Run { len: *len, props: was }, Run { len: *len, props: now })
        };
        self.runs.iter().map(run).unzip()
    }
}

/// What a piece says: the characters, and in a comparison with a plain text that of its objects.
fn said(p: &Piece, plain: bool) -> String {
    let mut out = String::new();
    for i in p.items.iter().filter(|i| i.mark.is_none()) {
        match i.object.filter(|_| plain) {
            Some(o) => out.push_str(o.plain_text()),
            None => out.push(i.c),
        }
    }
    out
}

struct Merge<'a> {
    same: Same<'a>,
    /// What the revised document's lists and comments are called in the original.
    names: Names,
    /// The bookmarks in both documents, by name.
    bookmarks: BTreeSet<String>,
    /// The addresses of the links seen, numbered.
    links: BTreeMap<String, usize>,
    opts: &'a CompareOptions,
    author: &'a str,
    date: &'a str,
    plain: bool,
    /// The original's last section, which no paragraph carries.
    last: &'a SectionProps,
    ins: u32,
    del: u32,
    /// The draft's, with the formatting changes found.
    revisions: Vec<Revision>,
    budget: u64,
    changes: usize,
}

impl Merge<'_> {
    fn ops(&mut self, old: &[Arc<Block>], new: &[Arc<Block>]) -> Vec<Op> {
        let a: Vec<String> = old.iter().map(|b| self.block_key(b, 0)).collect();
        let b: Vec<String> = new.iter().map(|b| self.block_key(b, 0)).collect();
        // Which are there as deleted only.
        let states = |blocks: &[Arc<Block>]| -> Vec<String> {
            let gone = |p: &Paragraph| p.runs.iter().all(|r| r.props.del.is_some()) && (!p.runs.is_empty() || p.mark.del.is_some());
            blocks.iter().map(|b| if b.as_para().is_some_and(gone) { "1".into() } else { String::new() }).collect()
        };
        live_ops((&a, &states(old)), (&b, &states(new)), &mut self.budget)
    }

    /// What a block says, formatting aside; of a table also its shape.
    fn block_key(&mut self, b: &Block, depth: usize) -> String {
        match b {
            Block::Para(p) => {
                let items = self.items(p);
                self.key(&items)
            }
            Block::Table(t) => {
                let mut out = String::from("\u{0}table");
                for row in t.rows.iter().filter(|_| depth < MAX_DEPTH) {
                    out.push_str("\u{0}row");
                    for c in &row.cells {
                        out.push_str(&format!("\u{0}cell {} {:?}", c.span(), c.props.vmerge));
                        for b in &c.blocks {
                            out.push('\u{0}');
                            out.push_str(&self.block_key(b, depth + 1));
                        }
                    }
                }
                out
            }
        }
    }

    /// What some text says as it is compared: an object is what it shows, and a link says where it
    /// leads (by number: an address isn't compared as text is, without case or spaces).
    fn key(&mut self, items: &[Item]) -> String {
        let mut out = String::new();
        let mut link: Option<&String> = None;
        for i in items.iter().filter(|i| i.mark.is_none()) {
            if !self.plain && i.props.link.as_ref() != link {
                link = i.props.link.as_ref();
                let next = self.links.len().saturating_add(1);
                let n = link.map_or(0, |l| *self.links.entry(l.clone()).or_insert(next));
                out.push_str(&format!("\u{1}{n}\u{1}"));
            }
            match i.object {
                None => out.push(i.c),
                Some(o) if self.plain => out.push_str(o.plain_text()),
                Some(o) => out.push_str(&format!("{OBJ}{}{OBJ}", self.same.object(o))),
            }
        }
        self.opts.key(&out)
    }

    fn items<'p>(&self, p: &'p Paragraph) -> Vec<Item<'p>> {
        let mut runs = p.run_ranges().peekable();
        let mut objects = p.objects.iter();
        let mut out = Vec::with_capacity(p.text.len());
        for (at, c) in p.text.char_indices() {
            while runs.next_if(|(r, _)| r.end <= at).is_some() {}
            let props = runs.peek().map_or(&p.mark, |(_, c)| *c);
            let object = if c == OBJ { objects.next() } else { None };
            if c == OBJ && object.is_none() {
                continue;
            }
            let mark = object.is_some_and(|o| self.is_mark(o)).then_some(How::Kept);
            out.push(Item { c, object, props, mark });
        }
        out
    }

    /// Whether `o` is no part of what the text says. A plain text can't say whether a picture is
    /// still there, so it stays.
    fn is_mark(&self, o: &InlineObject) -> bool {
        match o {
            InlineObject::BookmarkStart { .. }
            | InlineObject::BookmarkEnd { .. }
            | InlineObject::CommentStart { .. }
            | InlineObject::CommentEnd { .. }
            | InlineObject::PermStart { .. }
            | InlineObject::PermEnd { .. } => true,
            o => self.plain && o.plain_text().is_empty(),
        }
    }

    /// Cut a paragraph in pieces; the marks after the last one come apart.
    fn pieces<'p>(&mut self, items: Vec<Item<'p>>, characters: bool) -> (Vec<Piece<'p>>, Vec<Item<'p>>) {
        let mut cut: Vec<Vec<Item<'p>>> = Vec::new();
        let mut cur: Vec<Item<'p>> = Vec::new();
        // The marks after a word go with what follows it: what replaces the word comes before them.
        let mut close = |cur: &mut Vec<Item<'p>>| {
            if let Some(last) = cur.iter().rposition(|i| i.mark.is_none()) {
                let rest = cur.split_off(last + 1);
                cut.push(std::mem::replace(cur, rest));
            }
        };
        for i in items {
            let alone = i.mark.is_none() && (characters || i.object.is_some());
            if alone {
                close(&mut cur);
            }
            cur.push(i);
            if alone || (i.mark.is_none() && i.c == ' ') {
                close(&mut cur);
            }
        }
        close(&mut cur);
        let pieces = cut.into_iter().map(|items| Piece { key: self.key(&items), items }).collect();
        (pieces, cur)
    }

    /// The comparison of two lists of blocks: the body, or what a cell holds.
    fn join(&mut self, old: &[Arc<Block>], new: &[Arc<Block>], ops: &[Op], depth: usize) -> Blocks {
        // Each block, and what it is if it is all in one of the documents only.
        let mut out: Vec<(Arc<Block>, How)> = Vec::new();
        let (mut i, mut j, mut k) = (0, 0, 0);
        while let Some(op) = ops.get(k) {
            if *op == Op::Same {
                if let (Some(a), Some(b)) = (old.get(i), new.get(j)) {
                    self.pair(a, b, depth, &mut out);
                }
                (i, j, k) = (i + 1, j + 1, k + 1);
                continue;
            }
            // A run of deletions and insertions: changed paragraphs pair up and are compared word
            // by word (or by character); the rest are deleted or inserted whole.
            let run = ops.get(k..).unwrap_or_default().iter().take_while(|o| **o != Op::Same).count();
            let dels = ops.get(k..k + run).unwrap_or_default().iter().filter(|o| **o == Op::Del).count();
            let inss = run - dels;
            for x in 0..dels.max(inss) {
                let (a, b) = (if x < dels { old.get(i + x) } else { None }, if x < inss { new.get(j + x) } else { None });
                match (a, b) {
                    (Some(a), Some(b)) => self.pair(a, b, depth, &mut out),
                    (Some(a), None) => {
                        let (block, how) = self.whole(a, How::Del);
                        // One that the original has as deleted already is no news.
                        self.changes += usize::from(block != *a);
                        out.push((block, how));
                    }
                    (None, Some(b)) => {
                        out.push(self.whole(b, How::Ins));
                        self.changes += 1;
                    }
                    (None, None) => {}
                }
            }
            (i, j, k) = (i + dels, j + inss, k + run);
        }
        if depth == 0 {
            self.keep_headers(&mut out);
        }
        self.last_mark(&mut out);
        out.into_iter().map(|(b, _)| b).collect()
    }

    /// A block of each document that stand in the same place.
    fn pair(&mut self, a: &Arc<Block>, b: &Arc<Block>, depth: usize, out: &mut Vec<(Arc<Block>, How)>) {
        if !self.plain && self.same.blocks(a, b) {
            out.push((a.clone(), How::Same));
            return;
        }
        match (&**a, &**b) {
            // A section break has no tracked change: with one on one side only, they are two.
            (Block::Para(x), Block::Para(y)) if self.plain || x.section.is_some() == y.section.is_some() => {
                let p = self.para(x, y);
                out.push((p.map_or_else(|| a.clone(), para_block), How::Same));
            }
            (Block::Table(x), Block::Table(y)) if depth < MAX_DEPTH && self.alike(x, y) => {
                let t = self.table(x, y, depth);
                out.push((Arc::new(Block::Table(t)), How::Same));
            }
            _ => {
                out.push(self.whole(a, How::Del));
                out.push(self.whole(b, How::Ins));
                self.changes += 1;
            }
        }
    }

    /// All of a block as deleted or inserted.
    fn whole(&self, b: &Arc<Block>, how: How) -> (Arc<Block>, How) {
        let (ins, del) = (self.ins, self.del);
        let set = |c: &mut CharProps| match how {
            How::Del => c.del = c.del.or(Some(del)),
            _ => c.ins = c.ins.or(Some(ins)),
        };
        let mut b = b.clone();
        each_para(Arc::make_mut(&mut b), 0, &mut |p| {
            p.runs.iter_mut().for_each(|r| set(&mut r.props));
            set(&mut p.mark);
            p.normalize();
            p.touch();
        });
        (b, how)
    }

    /// A section that only the revised document has comes without its headers and footers (those
    /// aren't compared), and cuts one of the original's in two: the pages before the break keep
    /// showing that one's. The next ones that cut it are linked to the first, and one after a break
    /// that was deleted is to the section that ended there. Rejected, it has nothing to leave: the
    /// section it joins has the same ones.
    fn keep_headers(&self, out: &mut [(Arc<Block>, How)]) {
        let section = |b: &Arc<Block>| b.as_para().and_then(|p| p.section.as_deref()).map(|s| (s.headers, s.footers, s.title_page));
        let mut first = true;
        for at in 0..out.len() {
            let Some(how) = out.get(at).filter(|(b, _)| section(b).is_some()).map(|(_, how)| *how) else { continue };
            if how != How::Ins {
                first = how != How::Del;
                continue;
            }
            if !std::mem::take(&mut first) {
                continue;
            }
            let after = out.get(at + 1..).unwrap_or_default();
            let cut = after.iter().filter(|(_, how)| *how != How::Ins).find_map(|(b, _)| section(b));
            let (headers, footers, title_page) = cut.unwrap_or((self.last.headers, self.last.footers, self.last.title_page));
            if let Some((b, _)) = out.get_mut(at)
                && let Block::Para(p) = Arc::make_mut(b)
                && let Some(s) = p.section.as_deref_mut()
            {
                (s.headers, s.footers, s.title_page) = (headers, footers, title_page);
                p.touch();
            }
        }
    }

    /// The last paragraph of a list has no mark that can go. Blocks there that are all deleted (or
    /// inserted) end where the paragraph before them does, so the change is that one's mark.
    fn last_mark(&mut self, out: &mut [(Arc<Block>, How)]) {
        let Some(how) = out.last().filter(|(b, _)| b.as_para().is_some()).map(|(_, h)| *h).filter(|h| *h != How::Same) else { return };
        let n = out.iter().rev().take_while(|(_, h)| *h == how).count();
        let Some(at) = out.len().checked_sub(n + 1) else { return };
        let Some(before) = out.get(at).and_then(|(b, _)| b.as_para()).filter(|p| p.section.is_none()) else { return };
        let deleted = how == How::Del;
        let goes = |c: &CharProps| if deleted { c.del.is_some() } else { c.ins.is_some() };
        // When nothing stays in that paragraph, it goes and the last one is left in its place,
        // which then has to look like it.
        let end = before.runs.iter().all(|r| goes(&r.props)).then(|| {
            let mut end = Paragraph { props: before.props.clone(), mark: before.mark.clone(), ..Paragraph::new() };
            fmt_revisions::resolve_para(&mut end.props, deleted);
            fmt_revisions::resolve_char(&mut end.mark, deleted);
            end
        });
        if let Some((b, _)) = out.get_mut(at)
            && let Block::Para(p) = Arc::make_mut(b)
        {
            let mark = if deleted { &mut p.mark.del } else { &mut p.mark.ins };
            *mark = mark.or(Some(if deleted { self.del } else { self.ins }));
            p.touch();
        }
        let Some((b, _)) = out.last_mut() else { return };
        let Block::Para(last) = Arc::make_mut(b) else { return };
        *(if deleted { &mut last.mark.del } else { &mut last.mark.ins }) = None;
        if let Some(end) = end {
            let old = if deleted {
                let own = Paragraph { props: last.props.clone(), mark: last.mark.clone(), ..Paragraph::new() };
                last.props = end.props;
                last.mark = CharProps { ins: last.mark.ins, del: last.mark.del, ..end.mark };
                own
            } else {
                fmt_revisions::resolve_para(&mut last.props, true);
                fmt_revisions::resolve_char(&mut last.mark, true);
                end
            };
            compare_formatting(&old, last, &mut self.revisions, self.author, self.date);
        }
        last.touch();
    }

    /// Whether two tables can be compared cell by cell. Rows, columns and their widths have no
    /// tracked change here: a table where they differ is another one.
    fn alike(&self, a: &Table, b: &Table) -> bool {
        let cell = |(x, y): (&Cell, &Cell)| x.span() == y.span() && x.props.vmerge == y.props.vmerge;
        let row = |(x, y): (&Row, &Row)| x.cells.len() == y.cells.len() && x.cells.iter().zip(&y.cells).all(cell);
        a.rows.len() == b.rows.len()
            && a.rows.iter().zip(&b.rows).all(row)
            && (!self.opts.formatting || (a.grid.len() == b.grid.len() && a.grid.iter().zip(&b.grid).all(|(x, y)| (x - y).abs() <= SAME_WIDTH)))
    }

    fn table(&mut self, a: &Table, b: &Table, depth: usize) -> Table {
        let mut t = b.clone();
        t.controls = a.controls.clone();
        // As in `in_both`.
        t.props.fmt_change = a.props.fmt_change.clone();
        if self.opts.formatting {
            t.grid = a.grid.clone();
        }
        for (x, y) in a.rows.iter().zip(&mut t.rows) {
            y.controls = x.controls.clone();
            y.props.fmt_change = x.props.fmt_change.clone();
            for (x, y) in x.cells.iter().zip(&mut y.cells) {
                y.controls = x.controls.clone();
                y.props.fmt_change = x.props.fmt_change.clone();
                let ops = self.ops(&x.blocks, &y.blocks);
                y.blocks = self.join(&x.blocks, &y.blocks, &ops, depth + 1);
            }
        }
        if self.opts.formatting {
            let untouched = t.clone();
            compare_table(a, &mut t, &mut self.revisions, self.author, self.date);
            self.changes += usize::from(t != untouched);
        }
        t
    }

    /// The comparison of two paragraphs; `None` when it is the original's as it is.
    fn para(&mut self, a: &Paragraph, b: &Paragraph) -> Option<Paragraph> {
        let (mut xs, mut ys) = (self.items(a), self.items(b));
        self.settle_marks(&mut xs, &mut ys);
        let mut near = xs.first().map_or(&a.mark, |i| i.props);
        let mut line = Line::default();
        let (x, y) = (Piece { key: self.key(&xs), items: xs }, Piece { key: self.key(&ys), items: ys });
        if x.key == y.key && !restored(&x, &y) {
            line.same(&x, &y, self.plain);
        } else {
            let (xs, ys) = (x.items, y.items);
            let length = |items: &[Item]| items.iter().filter(|i| i.mark.is_none()).count();
            let characters = self.opts.characters && length(&xs).max(length(&ys)) <= MAX_CHAR_DIFF;
            let ((xs, ours), (ys, theirs)) = (self.pieces(xs, characters), self.pieces(ys, characters));
            let keys = |pieces: &[Piece]| pieces.iter().map(|p| p.key.clone()).collect::<Vec<_>>();
            let states = |pieces: &[Piece]| pieces.iter().map(Piece::state).collect::<Vec<_>>();
            let ops = live_ops((&keys(&xs), &states(&xs)), (&keys(&ys), &states(&ys)), &mut self.budget);
            // Only at character granularity: a matched whole word almost never happens by
            // coincidence, but a matched single character very often does (digits, punctuation),
            // so only there does a short interior match need folding back into its surrounding edit.
            let ops = if characters { collapse_noise_matches(&ops) } else { ops };
            let (mut i, mut j) = (0, 0);
            for op in whole_ranges(without_restored(ops, &xs, &ys), &xs, &ys) {
                let (x, y) = (xs.get(i).filter(|_| op != Op::Ins), ys.get(j).filter(|_| op != Op::Del));
                if let Some(last) = x.and_then(|x| x.items.last()) {
                    near = last.props;
                }
                match (x, y) {
                    (Some(x), Some(y)) => line.same(x, y, self.plain),
                    (Some(x), None) => x.items.iter().for_each(|i| line.add(i, i.mark.unwrap_or(How::Del))),
                    (None, Some(y)) if self.plain => y.items.iter().for_each(|i| line.push(i, near, near, How::Typed)),
                    (None, Some(y)) => y.items.iter().for_each(|i| line.add(i, How::Ins)),
                    (None, None) => {}
                }
                i += usize::from(op != Op::Ins);
                j += usize::from(op != Op::Del);
            }
            ours.iter().chain(&theirs).for_each(|m| line.add(m, m.mark.unwrap_or(How::Kept)));
        }
        let mut edited = line.edited();
        let (was, now) = line.runs(self.ins, self.del);
        let (props, mark, section) = if self.plain {
            (a.props.clone(), a.mark.clone(), a.section.clone())
        } else {
            let props = ParaProps { num_change: a.props.num_change.clone(), fmt_change: a.props.fmt_change.clone(), ..b.props.clone() };
            (props, in_both(&a.mark, &b.mark), section(a.section.as_deref(), b.section.as_deref()))
        };
        edited |= a.mark.del.is_some() != mark.del.is_some();
        let mut before = Paragraph { text: line.text.clone(), runs: was, props: a.props.clone(), mark: a.mark.clone(), ..Paragraph::new() };
        before.section.clone_from(&a.section);
        let mut after = Paragraph { text: line.text, runs: now, props, mark, objects: line.objects, section, ..Paragraph::new() };
        before.normalize();
        after.normalize();
        let untouched = after.clone();
        if self.opts.formatting && !self.plain {
            compare_formatting(&before, &mut after, &mut self.revisions, self.author, self.date);
        }
        self.changes += usize::from(edited || after != untouched);
        (after != *a).then_some(after)
    }

    /// What becomes of the marks of two paragraphs. The original's stay, and of the revised one's
    /// come those it lacks. A comment that isn't on both, and a bookmark that the other document
    /// has somewhere else, is deleted there and inserted here: two with one name, and what refers
    /// to it would show the first. Editable ranges are the original's.
    fn settle_marks<'p>(&self, xs: &mut [Item<'p>], ys: &mut Vec<Item<'p>>) {
        if self.plain {
            return;
        }
        let marks = |items: &[Item<'p>], revised: bool| -> BTreeSet<Mark<'p>> {
            items.iter().filter_map(|i| i.object).filter_map(|o| self.mark(o, revised)).collect()
        };
        let (ours, theirs) = (marks(xs, false), marks(ys, true));
        let tracked = |m: &Mark<'p>| m.0 >= 2 || (m.2 != LAST_EDIT && self.bookmarks.contains(m.2));
        for i in xs.iter_mut() {
            if i.object.and_then(|o| self.mark(o, false)).is_some_and(|m| !theirs.contains(&m) && tracked(&m)) {
                i.mark = Some(How::Del);
            }
        }
        ys.retain_mut(|i| {
            let Some(o) = i.object.filter(|_| i.mark.is_some()) else { return true };
            let Some(m) = self.mark(o, true).filter(|m| m.2 != LAST_EDIT && !ours.contains(m)) else { return false };
            if tracked(&m) {
                i.mark = Some(How::Ins);
            }
            true
        });
    }

    /// Which mark `o` is, if it is a comment's or a bookmark's, as the original calls it.
    fn mark<'p>(&self, o: &'p InlineObject, revised: bool) -> Option<Mark<'p>> {
        let comment = |id: &u32| if revised { self.names.comment(*id) } else { *id };
        match o {
            InlineObject::BookmarkStart { name } => Some((0, 0, name.as_str())),
            InlineObject::BookmarkEnd { name } => Some((1, 0, name.as_str())),
            InlineObject::CommentStart { id } => Some((2, comment(id), "")),
            InlineObject::CommentEnd { id } => Some((3, comment(id), "")),
            _ => None,
        }
    }
}

/// A mark by its kind, its number (a comment) and its name (a bookmark).
type Mark<'p> = (u8, u32, &'p str);

/// The section that a paragraph of both documents ends: the revised one's, with the original's
/// headers and footers (those aren't compared).
fn section(a: Option<&SectionProps>, b: Option<&SectionProps>) -> Option<Box<SectionProps>> {
    let (a, b) = a.zip(b)?;
    Some(Box::new(SectionProps { headers: a.headers, footers: a.footers, title_page: a.title_page, fmt_change: a.fmt_change.clone(), ..b.clone() }))
}

/// `ops` with the pairs that `split` picks, by their places, deleted and inserted.
fn split_where(ops: Vec<Op>, split: impl Fn(usize, usize) -> bool) -> Vec<Op> {
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        if op == Op::Same && split(i, j) {
            out.extend([Op::Del, Op::Ins]);
        } else {
            out.push(op);
        }
        i += usize::from(op != Op::Ins);
        j += usize::from(op != Op::Del);
    }
    out
}

/// Text that is [`restored`] is deleted and inserted, all of a stretch of it at once.
fn without_restored(ops: Vec<Op>, xs: &[Piece], ys: &[Piece]) -> Vec<Op> {
    let back = |i: usize, j: usize| xs.get(i).zip(ys.get(j)).is_some_and(|(x, y)| restored(x, y));
    let n = ops.len();
    let mut ops = split_where(ops, back);
    if ops.len() > n {
        for stretch in ops.chunk_by_mut(|a, b| *a != Op::Same && *b != Op::Same) {
            stretch.sort_by_key(|op| *op == Op::Ins);
        }
    }
    ops
}

/// A field or a content control with other contents can start the same: its two ends are matched
/// together or not at all, so that each document's start keeps its own end.
fn whole_ranges(ops: Vec<Op>, xs: &[Piece], ys: &[Piece]) -> Vec<Op> {
    let (ours, theirs) = (other_ends(xs), other_ends(ys));
    if ours.iter().chain(&theirs).all(Option::is_none) {
        return ops;
    }
    let matched: BTreeMap<usize, usize> = pairs(&ops).into_iter().collect();
    split_where(ops, |i, j| match (ours.get(i).copied().flatten(), theirs.get(j).copied().flatten()) {
        (None, None) => false,
        (Some(x), Some(y)) => matched.get(&x) != Some(&y),
        _ => true,
    })
}

/// For the start and the end of each field and control of a paragraph, the piece of the other.
fn other_ends(pieces: &[Piece]) -> Vec<Option<usize>> {
    let mut out = vec![None; pieces.len()];
    let (mut fields, mut controls) = (Vec::new(), Vec::new());
    for (at, p) in pieces.iter().enumerate() {
        let start = match p.items.iter().find(|i| i.mark.is_none()).and_then(|i| i.object) {
            Some(InlineObject::FieldStart { .. }) => {
                fields.push(at);
                continue;
            }
            Some(InlineObject::ControlStart { .. }) => {
                controls.push(at);
                continue;
            }
            Some(InlineObject::FieldEnd) => fields.pop(),
            Some(InlineObject::ControlEnd) => controls.pop(),
            _ => None,
        };
        if let Some(start) = start {
            for (x, y) in [(start, at), (at, start)] {
                if let Some(o) = out.get_mut(x) {
                    *o = Some(y);
                }
            }
        }
    }
    out
}
