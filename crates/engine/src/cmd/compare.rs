//! Compare Documents and Combine: one body out of two, with what only the original has as tracked
//! deletions and what only the revised document has as insertions. Accepting all of it leaves the
//! revised text, rejecting it the original.
//!
//! The two are put together in a draft that has what both use ([`Document::draft_with`]), where
//! [`Same`] tells what is the same in them, whatever it is called. What they have in common stays
//! the original's: its blocks, pictures, notes and lists, not a second copy of them.

use std::sync::Arc;

use localwriter_doc::para::{OBJ, Run};
use localwriter_doc::props::CharProps;
use localwriter_doc::same::{Names, Same};
use localwriter_doc::section::SectionProps;
use localwriter_doc::table::{Cell, Row};
use localwriter_doc::{Block, Blocks, Document, InlineObject, Paragraph, Revision, RevisionKind, Table, para_block};

use super::fmt_revisions::{compare_formatting, compare_table};
use super::paste::each_para;
use super::tools::{CompareOptions, MAX_CHAR_DIFF, MAX_COMPARE_CELLS, Op, collapse_noise_matches, lcs_ops};

/// Tables nested deeper than this are compared whole (hostile documents).
const MAX_DEPTH: usize = 16;
/// Column widths this close (points) are the same: each program rounds them its way.
const SAME_WIDTH: f32 = 1.0;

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
            opts,
            author,
            date,
            plain,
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
    Del,
    Ins,
    /// An insertion out of a plain text: it takes the formatting it lands in.
    Typed,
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
            let props = first.filter(|_| plain).unwrap_or(y.props);
            self.add(&Item { object, props, ..*y }, y.mark.unwrap_or(How::Kept));
        }
    }

    /// Whether any of it is a change.
    fn edited(&self) -> bool {
        self.runs.iter().any(|(.., how)| matches!(how, How::Del | How::Ins | How::Typed))
    }

    /// The runs, formatted as in the original and as in the revised document: the two differ only
    /// where the text is in both.
    fn runs(&self, ins: u32, del: u32) -> (Vec<Run>, Vec<Run>) {
        let run = |(len, was, now, how): &(usize, &CharProps, &CharProps, How)| {
            let now = match how {
                How::Kept => (*now).clone(),
                How::Same => CharProps { ins: was.ins, del: was.del.or(now.del), ..(*now).clone() },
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
    opts: &'a CompareOptions,
    author: &'a str,
    date: &'a str,
    plain: bool,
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
        lcs_ops(&a, &b, &mut self.budget)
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

    /// What some text says as it is compared: an object is what it shows.
    fn key(&mut self, items: &[Item]) -> String {
        let mut out = String::new();
        for i in items.iter().filter(|i| i.mark.is_none()) {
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
                    (a, b) => {
                        out.extend(a.map(|a| self.whole(a, How::Del)));
                        out.extend(b.map(|b| self.whole(b, How::Ins)));
                        self.changes += 1;
                    }
                }
            }
            (i, j, k) = (i + dels, j + inss, k + run);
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
            (Block::Para(x), Block::Para(y)) => {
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

    /// The last paragraph of a list has no mark that can go. Blocks there that are all deleted (or
    /// inserted) end where the paragraph before them does, so the change is that one's mark.
    fn last_mark(&self, out: &mut [(Arc<Block>, How)]) {
        let Some(how) = out.last().map(|(_, h)| *h).filter(|h| *h != How::Same) else { return };
        if out.last().is_none_or(|(b, _)| b.as_para().is_none()) {
            return;
        }
        let n = out.iter().rev().take_while(|(_, h)| *h == how).count();
        let Some(at) = out.len().checked_sub(n + 1) else { return };
        let Some((before, How::Same)) = out.get_mut(at) else { return };
        if before.as_para().is_none_or(|p| p.section.is_some() || p.mark.ins.is_some() || p.mark.del.is_some()) {
            return;
        }
        if let Block::Para(p) = Arc::make_mut(before) {
            match how {
                How::Del => p.mark.del = Some(self.del),
                _ => p.mark.ins = Some(self.ins),
            }
            p.touch();
        }
        if let Some((last, _)) = out.last_mut()
            && let Block::Para(p) = Arc::make_mut(last)
        {
            match how {
                How::Del => p.mark.del = None,
                _ => p.mark.ins = None,
            }
            p.touch();
        }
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
        if self.opts.formatting {
            t.grid = a.grid.clone();
        }
        for (x, y) in a.rows.iter().zip(&mut t.rows) {
            y.controls = x.controls.clone();
            for (x, y) in x.cells.iter().zip(&mut y.cells) {
                y.controls = x.controls.clone();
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
        self.settle_marks(a, b, &mut xs, &mut ys);
        let (key, other) = (self.key(&xs), self.key(&ys));
        let mut near = xs.first().map_or(&a.mark, |i| i.props);
        let mut line = Line::default();
        if key == other {
            line.same(&Piece { key, items: xs }, &Piece { key: other, items: ys }, self.plain);
        } else {
            let length = |items: &[Item]| items.iter().filter(|i| i.mark.is_none()).count();
            let characters = self.opts.characters && length(&xs).max(length(&ys)) <= MAX_CHAR_DIFF;
            let ((xs, ours), (ys, theirs)) = (self.pieces(xs, characters), self.pieces(ys, characters));
            let keys = |pieces: &[Piece]| pieces.iter().map(|p| p.key.clone()).collect::<Vec<_>>();
            let ops = lcs_ops(&keys(&xs), &keys(&ys), &mut self.budget);
            // Only at character granularity: a matched whole word almost never happens by
            // coincidence, but a matched single character very often does (digits, punctuation),
            // so only there does a short interior match need folding back into its surrounding edit.
            let ops = if characters { collapse_noise_matches(&ops) } else { ops };
            let (mut i, mut j) = (0, 0);
            for op in whole_ranges(ops, &xs, &ys) {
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
        let edited = line.edited();
        let (was, now) = line.runs(self.ins, self.del);
        let (props, mark, section) = if self.plain {
            (a.props.clone(), a.mark.clone(), a.section.clone())
        } else {
            let mark = CharProps { ins: a.mark.ins, del: a.mark.del.or(b.mark.del), ..b.mark.clone() };
            (b.props.clone(), mark, section(a.section.as_deref(), b.section.as_deref()))
        };
        // A section break has no tracked insertion.
        let broken = a.section.is_none() && section.is_some();
        let mut before = Paragraph { text: line.text.clone(), runs: was, props: a.props.clone(), mark: a.mark.clone(), ..Paragraph::new() };
        before.section.clone_from(&a.section);
        let mut after = Paragraph { text: line.text, runs: now, props, mark, objects: line.objects, section, ..Paragraph::new() };
        before.normalize();
        after.normalize();
        let untouched = after.clone();
        if self.opts.formatting && !self.plain {
            compare_formatting(&before, &mut after, &mut self.revisions, self.author, self.date);
        }
        self.changes += usize::from(edited || broken || after != untouched);
        (after != *a).then_some(after)
    }

    /// What becomes of the marks of two paragraphs. The original's stay, but for a comment that
    /// the revised one lacks; of the revised one's come those the original lacks. Editable ranges
    /// are the original's.
    fn settle_marks<'p>(&self, a: &'p Paragraph, b: &'p Paragraph, xs: &mut [Item<'p>], ys: &mut Vec<Item<'p>>) {
        if self.plain {
            return;
        }
        let there = |o: &InlineObject| match o {
            InlineObject::CommentStart { id } => InlineObject::CommentStart { id: self.names.comment(*id) },
            InlineObject::CommentEnd { id } => InlineObject::CommentEnd { id: self.names.comment(*id) },
            o => o.clone(),
        };
        let is_comment = |o: &InlineObject| matches!(o, InlineObject::CommentStart { .. } | InlineObject::CommentEnd { .. });
        let marks = |p: &Paragraph| p.objects.iter().filter(|o| self.is_mark(o)).map(there).collect::<Vec<_>>();
        let (ours, theirs) = (a.objects.iter().filter(|o| self.is_mark(o)).cloned().collect::<Vec<_>>(), marks(b));
        for i in xs.iter_mut() {
            if i.object.is_some_and(|o| is_comment(o) && !theirs.contains(o)) {
                i.mark = Some(How::Del);
            }
        }
        ys.retain_mut(|i| {
            let Some(o) = i.object.filter(|_| i.mark.is_some()) else { return true };
            if is_comment(o) {
                i.mark = Some(How::Ins);
            }
            !matches!(o, InlineObject::PermStart { .. } | InlineObject::PermEnd { .. }) && !ours.contains(&there(o))
        });
    }
}

/// The section a paragraph of both documents ends: the revised one's, with the original's headers
/// and footers (those aren't compared). A break only one of them has stays.
fn section(a: Option<&SectionProps>, b: Option<&SectionProps>) -> Option<Box<SectionProps>> {
    let s = match (a, b) {
        (Some(a), Some(b)) => SectionProps { headers: a.headers.clone(), footers: a.footers.clone(), title_page: a.title_page, ..b.clone() },
        (a, b) => a.or(b)?.clone(),
    };
    Some(Box::new(s))
}

/// A field or a content control with other contents can start the same: its two ends are matched
/// together or not at all, so that each document's start keeps its own end.
fn whole_ranges(ops: Vec<Op>, xs: &[Piece], ys: &[Piece]) -> Vec<Op> {
    let (ours, theirs) = (other_ends(xs), other_ends(ys));
    if ours.iter().chain(&theirs).all(Option::is_none) {
        return ops;
    }
    let matched: std::collections::BTreeMap<usize, usize> = pairs(&ops).into_iter().collect();
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        let ends = (ours.get(i).copied().flatten(), theirs.get(j).copied().flatten());
        let split = match ends {
            (None, None) => false,
            (Some(x), Some(y)) => matched.get(&x) != Some(&y),
            _ => true,
        };
        if op == Op::Same && split {
            out.extend([Op::Del, Op::Ins]);
        } else {
            out.push(op);
        }
        i += usize::from(op != Op::Ins);
        j += usize::from(op != Op::Del);
    }
    out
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
