//! Compare and Combine: what comes from the revised document keeps its own pictures, lists,
//! notes…, whatever the original has under the same names; what both have stays as it was; and
//! accepting or rejecting all of it gives the one document or the other.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use localwriter_doc::numbering::ListKind;
use localwriter_doc::para::NoteKind;
use localwriter_doc::props::CharProps;
use localwriter_doc::{Block, Document, InlineObject, StoryRef, Table, para_block};
use serde_json::{Value, json};

use crate::Session;
use crate::tests_paste_between::{
    PLACES, comment_doc, comments_shown, doc_of, embedded, embedded_doc, label, list_doc, listed, note_doc, notes, paras, picture, picture_doc,
    plain, png, reopened, rich_doc, run, shown, styled_doc, with_object,
};

/// `a` compared with `b` by `command`: `b` as a file that keeps every name it has.
fn compared_by(command: &str, a: &Document, b: &Document) -> (Session, Value) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let name = format!("localwriter-compare-{}-{}.json", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, crate::io::save_bytes("x.json", b).unwrap()).unwrap();
    let mut s = Session::new(a.clone());
    let r = run(&mut s, command, json!({"path": path.to_string_lossy(), "author": "Reviewer"}));
    std::fs::remove_file(&path).unwrap();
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

/// Paragraphs and tables that only one of the documents has leave nothing behind, at the end of
/// the text either.
#[test]
fn whole_blocks_come_and_go() {
    let table = || {
        let mut t = Table::new(1, 2, 200.0);
        t.rows[0].cells[0].blocks = vec![para_block(plain("in"))];
        Block::Table(t)
    };
    let text = |words: &[&str]| words.iter().map(|w| if *w == "table" { table() } else { Block::Para(plain(w)) }).collect::<Vec<_>>();
    let long: &[&str] = &["a", "b", "c"];
    for other in [&["a"][..], &["a", "c"], &["c"], &["a", "b", "table", "c"], &["a", "b", "c", "new", "table", "d"], &["table", "a", "b", "c"]] {
        for (x, y) in [(long, other), (other, long)] {
            let (s, _) = compared(&doc_of(text(x)), &doc_of(text(y)));
            let [accepted, rejected] = both_ways(&s.doc);
            let shape = |d: &Document| d.body.iter().map(|b| b.as_para().map_or("table".to_string(), |p| p.text.clone())).collect::<Vec<_>>();
            assert_eq!(shape(&accepted), y, "{x:?} and {y:?}, accepted");
            assert_eq!(shape(&rejected), x, "{x:?} and {y:?}, rejected");
        }
    }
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
