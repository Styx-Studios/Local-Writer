//! Compare and Combine: what comes from the revised document keeps its own pictures, lists,
//! notes…, whatever the original has under the same names; what both have stays as it was; and
//! accepting or rejecting all of it gives the one document or the other.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use localwriter_doc::numbering::ListKind;
use localwriter_doc::para::NoteKind;
use localwriter_doc::props::{CharProps, PropChange};
use localwriter_doc::section::SectionProps;
use localwriter_doc::{Block, Document, InlineObject, Paragraph, PartKind, Pos, Revision, RevisionKind, StoryRef, Table, para_block};
use serde_json::{Value, json};

use crate::tests_paste_between::{
    PLACES, comment_doc, comments_shown, doc_of, embedded, embedded_doc, label, list_doc, listed, note_doc, notes, paras, picture, picture_doc,
    plain, png, reopened, rich_doc, run, shown, styled_doc, with_object,
};
use crate::{CmdError, Selection, Session};

/// Runs `command` on the document of `s` and `b`, as a file that keeps every name it has.
fn compare_with(s: &mut Session, command: &str, b: &Document) -> Result<Value, CmdError> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!("localwriter-compare-{}-{}.json", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, crate::io::save_bytes("x.json", b).unwrap()).unwrap();
    let r = s.run(command, &json!({"path": path.to_string_lossy(), "author": "Reviewer"}));
    std::fs::remove_file(&path).unwrap();
    r
}

/// `a` compared with `b` by `command`.
fn compared_by(command: &str, a: &Document, b: &Document) -> (Session, Value) {
    let mut s = Session::new(a.clone());
    let r = compare_with(&mut s, command, b).unwrap_or_else(|e| panic!("{command}: {e}"));
    (s, r)
}

fn compared(a: &Document, b: &Document) -> (Session, Value) {
    compared_by("review.compare", a, b)
}

/// The document with every change accepted, and with every change rejected.
fn both_ways(d: &Document) -> [Document; 2] {
    ["review.acceptAll", "review.rejectAll"].map(|id| {
        let mut s = Session::new(d.clone());
        run(&mut s, id, json!({}));
        s.doc.clone()
    })
}

/// Comparing `a` with a document that has the same changes nothing and brings nothing.
fn assert_same(a: &Document, b: &Document, what: &str) {
    let (s, r) = compared(a, b);
    let before = Session::new(a.clone()).doc.clone();
    assert_eq!(r["changes"], 0, "{what}");
    assert!(s.doc.body == before.body, "{what}: {:?}", s.doc.body);
    assert!(s.doc.numbering == before.numbering && s.doc.styles == before.styles, "{what}");
    let sizes = |d: &Document| (d.media.len(), d.parts.len(), d.comments.len(), d.passthrough.len());
    assert_eq!(sizes(&s.doc), sizes(&before), "{what}");
}

/// The same key in the two files, and another picture: it counts as a change, wherever it is.
#[test]
fn a_picture_of_the_revised_document_is_its_own() {
    for place in PLACES.into_iter().chain(["note"]) {
        let (a, b) = (picture_doc(place, 10), picture_doc(place, 200));
        for command in ["review.compare", "review.combine"] {
            let (s, r) = compared_by(command, &a, &b);
            assert_eq!(r["changes"], 1, "{place}");
            assert_eq!(shown(&s.doc), vec![Some(10), Some(200)], "{place}");
            let [accepted, rejected] = both_ways(&s.doc);
            assert_eq!((shown(&accepted), shown(&rejected)), (vec![Some(200)], vec![Some(10)]), "{place}");
            assert_eq!(accepted.plain_text(StoryRef::Body), b.plain_text(StoryRef::Body), "{place}");
            assert_eq!(rejected.plain_text(StoryRef::Body), a.plain_text(StoryRef::Body), "{place}");
        }
        assert_same(&a, &a, place);
    }
}

/// Saved files number their pictures in order: one more at the start, and each has another name.
#[test]
fn a_picture_is_known_by_what_it_is_in_a_docx() {
    let of = |shades: &[u8]| {
        let mut d = Document::new();
        for shade in shades {
            let key = format!("media/{shade}.png");
            d.media.insert(key.clone(), Arc::new(png(*shade)));
            d.body.push(para_block(with_object("x", picture(&key), "y")));
        }
        d.body.retain(|b| b.as_para().is_some_and(|p| !p.is_empty()));
        reopened(&d)
    };
    let (s, r) = compared(&of(&[10, 20]), &of(&[70, 10, 20]));
    assert_eq!(r["changes"], 1);
    assert_eq!(shown(&s.doc), vec![Some(70), Some(10), Some(20)]);
    assert_eq!(s.doc.media.len(), 3, "the two that were there are not brought again");
    let again = reopened(&s.doc);
    assert_eq!(shown(&again), vec![Some(70), Some(10), Some(20)]);
    let [accepted, rejected] = both_ways(&again);
    assert_eq!((shown(&accepted), shown(&rejected)), (vec![Some(70), Some(10), Some(20)], vec![Some(10), Some(20)]));
}

#[test]
fn a_list_of_the_revised_document_is_its_own() {
    let (a, b) = (list_doc("item", ListKind::Numbered), list_doc("item", ListKind::BulletChar('★')));
    let (s, r) = compared(&a, &b);
    assert_eq!(r["changes"], 2, "the two items");
    assert_eq!(s.doc.numbering.nums.len(), a.numbering.nums.len() + 1);
    assert_eq!(label(&reopened(&s.doc), "item two").as_deref(), Some("★"));
    let [accepted, rejected] = both_ways(&s.doc);
    for (d, want) in [(&s.doc, "★"), (&accepted, "★"), (&rejected, "%1.")] {
        assert_eq!((label(d, "item").as_deref(), label(d, "item two").as_deref()), (Some(want), Some(want)));
    }
    // The same list under another number is the same list, and an item added to it joins it.
    let mut c = Document::new();
    c.numbering.add_list(ListKind::BulletChar('★'));
    let num = c.numbering.add_list(ListKind::Numbered);
    c.body = vec![para_block(listed("item", num)), para_block(listed("item two", num)), para_block(plain("end"))];
    assert_same(&a, &c, "a list");
    c.body.insert(1, para_block(listed("new", num)));
    let (s, r) = compared(&a, &c);
    assert_eq!(r["changes"], 1);
    assert_eq!(s.doc.numbering.nums.len(), a.numbering.nums.len());
    let nums: Vec<_> = paras(&s.doc).iter().map(|p| p.props.numbering.map(|n| n.num)).collect();
    assert_eq!(nums, vec![nums[0], nums[0], nums[0], None]);
}

/// A style and a table the original doesn't have: they come, and go whole when rejected.
#[test]
fn a_style_of_the_revised_document_comes_along() {
    let a = doc_of(vec![Block::Para(plain("styled")), Block::Para(plain("end"))]);
    let (s, r) = compared(&a, &styled_doc(33.0));
    assert_eq!(r["changes"], 2, "a paragraph formatted and a table");
    for id in ["Base", "Mine", "MyWord", "MyTable"] {
        assert_eq!(s.doc.styles.get(id).and_then(|s| s.chr.size), Some(33.0), "{id}");
    }
    assert_eq!(label(&s.doc, "styled").as_deref(), Some("★"), "the style's own list");
    let [accepted, rejected] = both_ways(&s.doc);
    assert!(matches!(&*accepted.body[1], Block::Table(t) if t.props.style.as_deref() == Some("MyTable")));
    assert_eq!(accepted.body.len(), 3);
    assert_eq!(rejected.body.len(), 2, "no empty table stays");
    assert!(paras(&rejected).iter().all(|p| p.props.style.is_none() && p.runs.iter().all(|r| r.props == CharProps::default())));
}

#[test]
fn a_note_with_another_text_is_a_change() {
    for kind in [NoteKind::Footnote, NoteKind::Endnote] {
        let (a, b) = (note_doc(kind, "from A"), note_doc(kind, "from B"));
        let said = |d: &Document| notes(d).into_iter().map(|n| n.1.trim().to_string()).collect::<Vec<_>>();
        let (s, r) = compared(&a, &b);
        assert_eq!(r["changes"], 1);
        assert_eq!(said(&s.doc), ["from A", "from B"]);
        assert_eq!(said(&reopened(&s.doc)), ["from A", "from B"]);
        let [accepted, rejected] = both_ways(&s.doc);
        assert_eq!((said(&accepted), said(&rejected)), (vec!["from B".to_string()], vec!["from A".to_string()]));
        assert_same(&a, &a, "a note");
    }
}

#[test]
fn a_chart_of_the_revised_document_is_its_own() {
    for ole in [false, true] {
        let (a, b) = (embedded_doc(ole, "aa"), embedded_doc(ole, "bbbb"));
        let (s, r) = compared(&a, &b);
        assert_eq!(r["changes"], 1, "ole {ole}");
        let tags = |d: &Document| -> Vec<bool> { embedded(d).into_iter().flatten().map(|b| b.contains("bbbb")).collect() };
        assert_eq!(tags(&s.doc), [false, true], "ole {ole}");
        if !ole {
            assert_eq!(tags(&reopened(&s.doc)), [false, true]);
        }
        let [accepted, rejected] = both_ways(&s.doc);
        assert_eq!((tags(&accepted), tags(&rejected)), (vec![true], vec![false]), "ole {ole}");
        assert_same(&a, &a, "an embedded object");
    }
}

/// Another comment on the same words, under the same number.
#[test]
fn a_comment_of_the_revised_document_is_its_own() {
    let (a, b) = (comment_doc("Ann"), comment_doc("Bob"));
    let said = |d: &Document| comments_shown(d).into_iter().map(|c| c.0).collect::<Vec<_>>();
    let (s, _) = compared(&a, &b);
    assert_eq!(said(&s.doc), ["Ann 1", "Bob 1"]);
    assert_eq!(s.doc.comments.len(), 4, "each with its answer");
    let [accepted, rejected] = both_ways(&s.doc);
    assert_eq!((said(&accepted), said(&rejected)), (vec!["Bob 1".to_string()], vec!["Ann 1".to_string()]));
    assert_same(&a, &a, "a comment");
    // The same comment where the text around it changed is there once.
    let mut c = a.clone();
    if let Block::Para(p) = Arc::make_mut(&mut c.body[0]) {
        p.insert_text(p.len(), " more", &CharProps::default()).unwrap();
    }
    let (s, _) = compared(&a, &c);
    assert_eq!(said(&s.doc), ["Ann 1"]);
    assert_eq!(s.doc.comments.len(), 2);
}

/// Everything at once: accepted, it is the revised document; one Undo takes back all that came.
#[test]
fn one_undo_takes_back_a_comparison() {
    let (a, b) = (rich_doc("Ana", 10), rich_doc("Bo", 200));
    let before = Session::new(a.clone()).doc.clone();
    let (mut s, _) = compared(&a, &b);
    assert_eq!(shown(&s.doc), vec![Some(10), Some(200)]);
    let [accepted, _] = both_ways(&s.doc);
    let [saved, _] = both_ways(&reopened(&s.doc));
    for d in [&accepted, &saved] {
        assert_eq!(shown(d), vec![Some(200)]);
        assert_eq!(notes(d).into_iter().map(|n| n.1.trim().to_string()).collect::<Vec<_>>(), ["Bo"]);
        let parts: Vec<String> = embedded(d).into_iter().flatten().collect();
        assert!(!parts.is_empty() && parts.iter().all(|p| p.contains("Bo")), "{parts:?}");
        assert_eq!(label(d, "Bo").as_deref(), Some("★"));
    }
    assert_eq!(comments_shown(&accepted), vec![("Bo".to_string(), None)]);
    assert!(accepted.sources.iter().any(|x| x.title == "Bo") && accepted.sources.iter().any(|x| x.title == "Ana"));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc == before, "the pictures and the definitions too");
}

/// A picture the revised file names and doesn't have is left out and said; one that the original
/// lacks as well is no news.
#[test]
fn a_picture_the_revised_document_lacks_is_said() {
    let blank = |d: &Document| {
        let mut d = d.clone();
        d.media.clear();
        d
    };
    let b = blank(&picture_doc("text", 200));
    for (a, had) in [(doc_of(vec![Block::Para(plain("xy"))]), vec![]), (picture_doc("text", 10), vec![Some(10)])] {
        let (s, r) = compared(&a, &b);
        assert_eq!(r["picturesLeftOut"], 1);
        assert_eq!(s.status, "A picture of the revised document was left out: its file does not have the image.");
        assert_eq!(shown(&s.doc), had);
        assert!(s.doc.media.values().all(|b| !b.is_empty()), "no empty picture is kept");
        assert_eq!(both_ways(&s.doc)[0].plain_text(StoryRef::Body), "xy");
    }
    let (s, r) = compared(&blank(&picture_doc("text", 10)), &b);
    assert_eq!((&r["changes"], &r["picturesLeftOut"]), (&json!(0), &json!(0)));
    assert_eq!(s.status, "");
}

/// Each block of the body: a paragraph's text and style and whether it ends a section, or a table.
fn shape(d: &Document) -> Vec<(String, Option<String>, bool)> {
    let of = |b: &Arc<Block>| match &**b {
        Block::Para(p) => (p.text.clone(), p.props.style.clone(), p.section.is_some()),
        Block::Table(_) => ("table".into(), None, false),
    };
    d.body.iter().map(of).collect()
}

/// Accepting all of a comparison gives `b`, and rejecting all of it `a`.
fn assert_both_ways(a: &Document, b: &Document) {
    for (x, y) in [(a, b), (b, a)] {
        let (s, r) = compared(x, y);
        let [accepted, rejected] = both_ways(&s.doc);
        assert_ne!(r["changes"], 0, "{:?} and {:?}", shape(x), shape(y));
        assert_eq!(shape(&accepted), shape(y), "accepted, from {:?}", shape(x));
        assert_eq!(shape(&rejected), shape(x), "rejected, to {:?}", shape(y));
    }
}

/// Paragraphs and tables that only one of the documents has leave nothing behind, at the end of
/// the text either, and the others keep the style they have.
#[test]
fn whole_blocks_come_and_go() {
    let table = || {
        let mut t = Table::new(1, 2, 200.0);
        t.rows[0].cells[0].blocks = vec![para_block(plain("in"))];
        Block::Table(t)
    };
    let style = |w: &str| match w {
        "a" => "Heading1",
        "b" => "Heading2",
        "c" => "Heading3",
        _ => "Quote",
    };
    let text = |words: &[&str]| {
        let block = |w: &&str| if *w == "table" { table() } else { Block::Para(plain(w).styled(style(w))) };
        doc_of(words.iter().map(block).collect())
    };
    let long: &[&str] = &["a", "b", "c"];
    for other in [&["a"][..], &["a", "c"], &["c"], &["a", "b", "table", "c"], &["a", "b", "c", "new", "table", "d"], &["table", "a", "b", "c"]] {
        assert_both_ways(&text(long), &text(other));
    }
}

/// With an empty paragraph before what came or went, it is the last one that is left: it has
/// the look of that empty one, not of the text that isn't there any more.
#[test]
fn an_empty_last_paragraph_keeps_its_style() {
    let of = |words: &[(&str, &str)]| doc_of(words.iter().map(|(w, style)| Block::Para(plain(w).styled(style))).collect());
    let short = of(&[("x", "Normal"), ("", "Quote")]);
    assert_both_ways(&short, &of(&[("x", "Normal"), ("", "Quote"), ("Title", "Heading1")]));
    assert_both_ways(&short, &of(&[("x", "Normal"), ("", "Quote"), ("Title", "Heading1"), ("more", "Heading2")]));
}

fn ending_section(mut p: Paragraph) -> Block {
    p.section = Some(Box::default());
    Block::Para(p)
}

/// A section break that only one of the documents has comes and goes with its paragraph, and the
/// one after it stays as it is.
#[test]
fn a_section_break_comes_and_goes() {
    let (one, two) = (|| Block::Para(plain("One")), || Block::Para(plain("Two").styled("Heading1")));
    let broken = || ending_section(plain("Mid").styled("Quote"));
    let a = doc_of(vec![one(), two()]);
    assert_both_ways(&a, &doc_of(vec![one(), broken(), two()]));
    assert_both_ways(&a, &doc_of(vec![ending_section(plain("One")), two()]));
    let table = || Block::Table(Table::new(1, 1, 100.0));
    assert_both_ways(&doc_of(vec![one(), table(), two()]), &doc_of(vec![one(), broken(), table(), two()]));
}

/// The same for a deletion tracked while writing, accepted at once or where the selection is:
/// the section joins the next one, which shows the header it showed.
#[test]
fn a_deleted_section_break_leaves_the_next_paragraph_alone() {
    let mut d = doc_of(vec![ending_section(plain("Gone").styled("Quote")), Block::Para(plain("Two").styled("Heading1"))]);
    let header = d.add_part(PartKind::Header, vec![para_block(plain("header"))]);
    d.revisions.push(Revision::new(RevisionKind::Delete, "Ann", ""));
    if let Block::Para(p) = Arc::make_mut(&mut d.body[0]) {
        p.runs.iter_mut().for_each(|r| r.props.del = Some(0));
        p.mark.del = Some(0);
        p.section = Some(Box::new(SectionProps {
            headers: localwriter_doc::section::HeaderSet { default: Some(header), ..Default::default() },
            ..Default::default()
        }));
    }
    for command in ["review.acceptAll", "review.accept"] {
        let mut s = Session::new(d.clone());
        s.sel = Selection { anchor: Pos::body(0, 0), focus: Pos::body(1, 0) };
        run(&mut s, command, json!({}));
        assert_eq!(shape(&s.doc), vec![("Two".to_string(), Some("Heading1".to_string()), false)], "{command}");
        assert_eq!(s.doc.last_section.headers.default, Some(header), "{command}");
    }
}

/// The pages before a section break that only the revised document has keep the header, the footer
/// and the different first page they had: the first break in a section takes them, the next ones are
/// linked to it. Rejected, the original's sections are as they were.
#[test]
fn a_new_section_break_keeps_the_headers() {
    use localwriter_doc::section::HeaderSet;
    let with = |d: &mut Document, name: &str| {
        let mut part = |kind| Some(d.add_part(kind, vec![para_block(plain(name))]));
        let headers = HeaderSet { default: part(PartKind::Header), first: part(PartKind::Header), ..Default::default() };
        let footers = HeaderSet { default: part(PartKind::Footer), ..Default::default() };
        SectionProps { headers, footers, title_page: true, ..Default::default() }
    };
    let ends = |text: &str, section: SectionProps| {
        let mut p = plain(text);
        p.section = Some(Box::new(section));
        Block::Para(p)
    };
    let text = |t: &str| Block::Para(plain(t));
    // What each section shows, those linked to the one before included.
    let shown = |d: &Document| -> Vec<(HeaderSet, HeaderSet, bool, bool)> {
        let own = paras(d).into_iter().filter_map(|p| p.section.map(|s| *s)).chain([d.last_section.clone()]);
        let or = |a: HeaderSet, b: HeaderSet| HeaderSet { default: a.default.or(b.default), first: a.first.or(b.first), even: a.even.or(b.even) };
        let mut before = (HeaderSet::default(), HeaderSet::default());
        own.map(|s| {
            before = (or(s.headers, before.0), or(s.footers, before.1));
            (before.0, before.1, s.title_page, s.landscape)
        })
        .collect()
    };
    let wide = || SectionProps { landscape: true, ..Default::default() };
    // One section, and a wide page in the middle of it.
    let mut a = doc_of(vec![text("One"), text("Two"), text("Three")]);
    a.last_section = with(&mut a, "ours");
    let mut b = doc_of(vec![ends("One", SectionProps::default()), ends("Two", wide()), text("Three")]);
    b.last_section = with(&mut b, "theirs");
    let (ours, feet) = (a.last_section.headers, a.last_section.footers);
    let (s, r) = compared(&a, &b);
    assert_ne!(r["changes"], 0);
    let want = vec![(ours, feet, true, false), (ours, feet, false, true), (ours, feet, true, false)];
    assert_eq!(shown(&s.doc), want);
    let [accepted, rejected] = both_ways(&s.doc);
    assert_eq!(shown(&accepted), want);
    assert_eq!((shape(&rejected), &rejected.last_section), (shape(&a), &a.last_section));
    // Two sections, each with its own: the break in the second takes the second's.
    let mut a = doc_of(vec![text("One"), text("Two"), text("Three")]);
    let first = with(&mut a, "first");
    a.body[0] = Arc::new(ends("One", first.clone()));
    a.last_section = with(&mut a, "second");
    let mut b = a.clone();
    b.body[1] = Arc::new(ends("Two", wide()));
    let (s, _) = compared(&a, &b);
    let [accepted, rejected] = both_ways(&s.doc);
    let second = (a.last_section.headers, a.last_section.footers);
    assert_eq!(
        shown(&accepted),
        vec![(first.headers, first.footers, true, false), (second.0, second.1, true, true), (second.0, second.1, true, false)]
    );
    assert_eq!((shape(&rejected), shown(&rejected)), (shape(&a), shown(&a)));
}

/// A paragraph that goes leaves the next one as it is, whatever marks a bookmark or a comment has
/// in it: those that a change took go with it, also after saving, and the others pass on.
#[test]
fn a_paragraph_with_only_marks_left_goes() {
    let mark = |start: bool| match start {
        true => InlineObject::BookmarkStart { name: "X".into() },
        false => InlineObject::BookmarkEnd { name: "X".into() },
    };
    let of = |text: &str, style: &str, marks: &[bool]| {
        let mut p = plain(text).styled(style);
        for (at, start) in marks.iter().enumerate() {
            let off = if at == 0 { 0 } else { p.len() };
            p.insert_object(off, mark(*start), &CharProps::default()).unwrap();
        }
        Block::Para(p)
    };
    let end = || of("End", "Quote", &[]);
    let (a, b) =
        (doc_of(vec![of("Intro", "Normal", &[]), of("Title", "Heading1", &[true, false]), end()]), doc_of(vec![of("Intro", "Normal", &[]), end()]));
    for (x, y) in [(&a, &b), (&b, &a)] {
        let [accepted, rejected] = both_ways(&reopened(&compared(x, y).0.doc));
        assert_eq!((shape(&accepted), shape(&rejected)), (shape(&reopened(y)), shape(&reopened(x))));
    }
    // At the end of the text, where the last paragraph stays in the place of the one that goes.
    let a = doc_of(vec![of("Title", "Heading1", &[true, false]), end()]);
    let [accepted, rejected] = both_ways(&compared(&a, &doc_of(vec![of("", "Heading2", &[])])).0.doc);
    let words = |d: &Document| paras(d).iter().map(|p| (p.plain_text(), p.props.style.clone())).collect::<Vec<_>>();
    assert_eq!(words(&accepted), vec![(String::new(), Some("Heading2".to_string()))]);
    assert_eq!(shape(&rejected), shape(&a));
    // No change says that the bookmark goes: it goes on in the next paragraph.
    let mut d = doc_of(vec![of("Title", "Heading1", &[true]), of("End", "Quote", &[])]);
    d.revisions.push(Revision::new(RevisionKind::Delete, "Ann", ""));
    if let Block::Para(p) = Arc::make_mut(&mut d.body[0]) {
        p.format(3, p.len(), &|c| c.del = Some(0)).unwrap();
        p.mark.del = Some(0);
    }
    for command in ["review.acceptAll", "review.accept"] {
        let mut s = Session::new(d.clone());
        s.sel = Selection { anchor: Pos::body(0, 0), focus: Pos::body(1, 0) };
        run(&mut s, command, json!({}));
        assert_eq!(shape(&s.doc), vec![("\u{FFFC}End".to_string(), Some("Quote".to_string()), false)], "{command}");
        assert_eq!(paras(&s.doc)[0].objects, vec![mark(true)], "{command}");
    }
}

/// The bookmark of a text that both documents have, in paragraphs that don't go together: one is
/// left either way, where that document has it. What refers to it shows the first.
#[test]
fn a_bookmark_is_there_once() {
    let marked = |text: &str, name: &str| {
        let mut p = with_object("", InlineObject::BookmarkStart { name: name.into() }, text);
        p.insert_object(p.len(), InlineObject::BookmarkEnd { name: name.into() }, &CharProps::default()).unwrap();
        Block::Para(p)
    };
    let text = |t: &str| Block::Para(plain(t));
    let at = |d: &Document| -> Vec<String> {
        let has = |p: &Paragraph, end: bool| {
            p.objects.iter().any(|o| match o {
                InlineObject::BookmarkStart { .. } => !end,
                InlineObject::BookmarkEnd { .. } => end,
                _ => false,
            })
        };
        paras(d).iter().filter(|p| has(p, false) && has(p, true)).map(|p| p.plain_text()).collect()
    };
    let a = doc_of(vec![text("Intro"), marked("Results are good", "X"), text("End")]);
    let b = doc_of(vec![text("Intro"), text("Brand new paragraph"), marked("Results are very good", "X"), text("End")]);
    for (x, y) in [(&a, &b), (&b, &a)] {
        let [accepted, rejected] = both_ways(&compared(x, y).0.doc);
        assert_eq!((at(&accepted), at(&rejected)), (at(y), at(x)));
    }
    assert_same(&a, &a, "a bookmark");
    // Where the last edit was says nothing of the text.
    let a = doc_of(vec![marked("one", "_GoBack"), text("two")]);
    assert_same(&a, &doc_of(vec![text("one"), marked("two", "_GoBack")]), "the last edit");
}

/// The same words leading somewhere else are a change, and each way leads where it did.
#[test]
fn a_link_that_leads_elsewhere_is_a_change() {
    let of = |link: Option<&str>| {
        let mut p = plain("see ");
        p.insert_text(4, "here", &CharProps { link: link.map(str::to_string), ..Default::default() }).unwrap();
        p.insert_text(8, " now", &CharProps::default()).unwrap();
        doc_of(vec![Block::Para(p)])
    };
    let links = |d: &Document| {
        let p = paras(d).remove(0);
        p.run_ranges().map(|(r, c)| (p.text[r].to_string(), c.link.clone())).collect::<Vec<_>>()
    };
    let (one, other, none) = (of(Some("https://example.com/a")), of(Some("https://example.com/A")), of(None));
    for (a, b) in [(&one, &other), (&one, &none), (&none, &one)] {
        let (s, r) = compared(a, b);
        assert_eq!(r["changes"], 1);
        let [accepted, rejected] = both_ways(&s.doc);
        assert_eq!((links(&accepted), links(&rejected)), (links(b), links(a)));
    }
    assert_same(&one, &one, "a link");
    // A picture leads somewhere too.
    let of = |link: Option<&str>| {
        let mut d = picture_doc("text", 10);
        let Block::Para(p) = Arc::make_mut(&mut d.body[0]) else { panic!("a paragraph") };
        p.format(1, 4, &|c| c.link = link.map(str::to_string)).unwrap();
        d
    };
    let (one, other, none) = (of(Some("https://example.com/a")), of(Some("https://example.com/b")), of(None));
    for (a, b) in [(&one, &other), (&one, &none), (&none, &one)] {
        let (s, r) = compared(a, b);
        assert_eq!(r["changes"], 1);
        let [accepted, rejected] = both_ways(&s.doc);
        assert_eq!((links(&accepted), links(&rejected)), (links(b), links(a)));
        assert_eq!((shown(&accepted), shown(&rejected)), (vec![Some(10)], vec![Some(10)]));
    }
    assert_same(&one, &one, "the link of a picture");
}

/// Changes that were pending in either document: accepting all gives what accepting all gives in
/// the revised one, rejecting all what rejecting all gives in the original, and the comparison says
/// there are changes when it made any.
#[test]
fn changes_that_were_there_already_are_respected() {
    let states = [(false, false), (true, false), (false, true), (true, true)];
    let of = |author: &str, mark: bool, (ins, del): (bool, bool)| {
        let mut d = doc_of(vec![Block::Para(plain("keep ")), Block::Para(plain("end"))]);
        for kind in [RevisionKind::Insert, RevisionKind::Delete] {
            d.revisions.push(Revision::new(kind, author, ""));
        }
        let state = CharProps { ins: ins.then_some(0), del: del.then_some(1), ..Default::default() };
        if let Block::Para(p) = Arc::make_mut(&mut d.body[0]) {
            if mark {
                p.mark = state;
            } else {
                p.insert_text(5, "gone", &state).unwrap();
            }
        }
        d
    };
    let text = |d: &Document| d.plain_text(StoryRef::Body);
    for mark in [false, true] {
        for (x, y) in states.into_iter().flat_map(|x| states.map(|y| (x, y))) {
            let (a, b) = (of("Ann", mark, x), of("Bob", mark, y));
            let (s, r) = compared(&a, &b);
            let what = format!("mark {mark}, {x:?} and {y:?}");
            let [accepted, rejected] = both_ways(&s.doc);
            assert_eq!(text(&accepted), text(&both_ways(&b)[0]), "{what}, accepted");
            assert_eq!(text(&rejected), text(&both_ways(&a)[1]), "{what}, rejected");
            assert_eq!(r["changes"] == 0, s.doc.body == Session::new(a).doc.body, "{what}: {}", r["changes"]);
        }
    }
    // The formatting that somebody else changed to what the original has is no change.
    let bold = CharProps { bold: Some(true), ..Default::default() };
    let a = doc_of(vec![Block::Para(Paragraph::with_text("word", bold.clone()))]);
    let mut b = doc_of(vec![Block::Para(Paragraph::with_text("word", CharProps { fmt_change: PropChange::boxed(0, CharProps::default()), ..bold }))]);
    b.revisions.push(Revision::new(RevisionKind::Format, "Bob", ""));
    assert_same(&a, &b, "a pending change of formatting");
}

/// Text that is there twice, deleted and not: the one that is still there is the revised one's.
#[test]
fn a_text_still_there_is_not_the_deleted_one() {
    let gone = CharProps { del: Some(0), ..Default::default() };
    let deleted = |mut d: Document| {
        d.revisions.push(Revision::new(RevisionKind::Delete, "Ann", ""));
        d
    };
    let mut p = plain("see foo end");
    p.insert_text(4, "foo ", &gone).unwrap();
    assert_same(&deleted(doc_of(vec![Block::Para(p)])), &doc_of(vec![Block::Para(plain("see foo end"))]), "a word");
    let mut p = Paragraph::with_text("same", gone.clone());
    p.mark.del = Some(0);
    let a = deleted(doc_of(vec![Block::Para(p), Block::Para(plain("same")), Block::Para(plain("end"))]));
    assert_same(&a, &doc_of(vec![Block::Para(plain("same")), Block::Para(plain("end"))]), "a paragraph");
}

/// Formatting that somebody changed in the original, and the revised document changed again: the
/// comparison shows one change, and rejecting it gives what rejecting the first one gives.
#[test]
fn a_pending_change_of_formatting_keeps_what_was_before_it() {
    // `step` 0: as it was; 1: changed once, pending; 2: changed again, by the revised document.
    let of = |step: u8| {
        let chr = |on: u8| CharProps { bold: Some(on > 0), italic: Some(on > 1), ..Default::default() };
        let (size, pending) = (f32::from(step), step == 1);
        let mut p = Paragraph::with_text("word", CharProps { fmt_change: pending.then(|| PropChange::boxed(0, chr(0))).flatten(), ..chr(step) });
        p.mark = p.runs[0].props.clone();
        p.props.space_after = Some(size);
        let mut section = SectionProps { margin_left: 50.0 + size, ..Default::default() };
        let mut t = Table::new(1, 1, 100.0);
        t.props.indent = Some(size);
        t.rows[0].props.height = Some(10.0 + size);
        t.rows[0].cells[0].props.margins = Some([size; 4]);
        if pending {
            let old = localwriter_doc::props::ParaProps { space_after: Some(0.0), ..p.props.clone() };
            p.props.fmt_change = PropChange::boxed(0, old);
            section.fmt_change = PropChange::boxed(0, SectionProps { margin_left: 50.0, ..section.clone() });
            t.props.fmt_change = PropChange::boxed(0, localwriter_doc::props::TableProps { indent: Some(0.0), ..t.props.clone() });
            let row = &mut t.rows[0];
            row.props.fmt_change = PropChange::boxed(0, localwriter_doc::props::RowProps { height: Some(10.0), ..row.props.clone() });
            let cell = &mut row.cells[0].props;
            cell.fmt_change = PropChange::boxed(0, localwriter_doc::props::CellProps { margins: Some([0.0; 4]), ..cell.clone() });
        }
        p.section = Some(Box::new(section));
        let mut d = doc_of(vec![Block::Para(p), Block::Table(t), Block::Para(plain("end"))]);
        d.revisions.extend(pending.then(|| Revision::new(RevisionKind::Format, "Ann", "")));
        d
    };
    let look = |d: &Document| {
        let Block::Para(p) = &*d.body[0] else { panic!("a paragraph") };
        let Block::Table(t) = &*d.body[1] else { panic!("a table") };
        let chr = |c: &CharProps| (c.bold, c.italic, c.fmt_change.is_some());
        let margin = p.section.as_ref().map(|s| s.margin_left);
        let row = &t.rows[0];
        (chr(&p.runs[0].props), chr(&p.mark), p.props.space_after, margin, t.props.indent, row.props.height, row.cells[0].props.margins)
    };
    for (revised, changes) in [(2, 2), (0, 2)] {
        let (s, r) = compared(&of(1), &of(revised));
        assert_eq!(r["changes"], changes, "{revised}: the paragraph and the table");
        let [accepted, rejected] = both_ways(&s.doc);
        assert_eq!(look(&accepted), look(&of(revised)), "{revised}");
        assert_eq!(look(&rejected), look(&of(0)), "{revised}");
    }
}

/// A protected document refuses the comparison and keeps nothing of it. A guard: it was so before
/// these comparisons worked in a draft, and has to stay so.
#[test]
fn a_protected_document_is_not_compared() {
    let mut s = Session::new(rich_doc("Ana", 10));
    s.doc.settings.protection = Some("readOnly".into());
    let before = s.doc.clone();
    for command in ["review.compare", "review.combine"] {
        assert!(compare_with(&mut s, command, &rich_doc("Bo", 200)).is_err(), "{command}");
        assert!(s.doc == before, "{command}: no picture, list or style came either");
    }
}

/// Saved and opened again, a document is the same one.
#[test]
fn a_document_is_the_same_after_a_save() {
    let a = reopened(&rich_doc("Ana", 10));
    assert_same(&a, &reopened(&a), "saved and opened");
}

/// A text says nothing of pictures and formatting: they stay.
#[test]
fn a_plain_text_leaves_the_pictures_alone() {
    let a = picture_doc("text", 10);
    for (text, changes) in [("xy", 0), ("xz", 1)] {
        let mut s = Session::new(a.clone());
        let r = run(&mut s, "review.compare", json!({"text": text}));
        assert_eq!(r["changes"], changes);
        let [accepted, rejected] = both_ways(&s.doc);
        assert_eq!((shown(&accepted), accepted.plain_text(StoryRef::Body)), (vec![Some(10)], text.to_string()));
        assert_eq!((shown(&rejected), rejected.plain_text(StoryRef::Body)), (vec![Some(10)], "xy".to_string()));
    }
}

/// Two fields that end the same: each start keeps its own end.
#[test]
fn a_field_keeps_both_its_ends() {
    let field = |instr: &str| {
        let start = InlineObject::FieldStart { instr: instr.into(), locked: false, dirty: false };
        let mut p = with_object("see ", start, "3");
        p.insert_object(p.len(), InlineObject::FieldEnd, &CharProps::default()).unwrap();
        doc_of(vec![Block::Para(p)])
    };
    let codes = |d: &Document| -> Vec<String> {
        let code = |o: &InlineObject| match o {
            InlineObject::FieldStart { instr, .. } => instr.clone(),
            _ => "end".into(),
        };
        paras(d).iter().flat_map(|p| &p.objects).map(code).collect()
    };
    let (s, r) = compared(&field("REF a"), &field("REF b"));
    assert_eq!(r["changes"], 1);
    assert_eq!(codes(&s.doc).iter().filter(|c| *c == "end").count(), 2);
    let [accepted, rejected] = both_ways(&s.doc);
    assert_eq!((codes(&accepted), codes(&rejected)), (vec!["REF b".to_string(), "end".into()], vec!["REF a".to_string(), "end".into()]));
}
