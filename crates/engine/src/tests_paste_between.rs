//! Copy in one document, paste in another: what is copied keeps meaning what it meant in the
//! document it came from, whatever the other document has under the same key, number or name.
//! Every case is tried in a document without that key and in one that uses it for something else.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::sync::Arc;

use localwriter_doc::connector::{ConnEnd, ShapeExtra};
use localwriter_doc::graphic::{Embedded, EmbeddedRef, Graphic, GraphicItem};
use localwriter_doc::numbering::ListKind;
use localwriter_doc::para::{GroupChild, NoteKind, OBJ, ShapeKind};
use localwriter_doc::props::{CharProps, NumChange, NumRef, ParaProps, PropChange};
use localwriter_doc::section::{HeaderSet, SectionProps};
use localwriter_doc::styles::{Style, StyleKind};
use localwriter_doc::{
    Block, Comment, Document, InlineObject, Paragraph, PartKind, Pos, Revision, RevisionKind, Source, StoryRef, Table, para_block,
};
use serde_json::{Value, json};

use crate::{Selection, Session};

pub(super) fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

pub(super) fn doc_of(blocks: Vec<Block>) -> Document {
    let mut d = Document::new();
    d.body = blocks.into_iter().map(Arc::new).collect();
    d
}

pub(super) fn plain(text: &str) -> Paragraph {
    Paragraph::with_text(text, CharProps::default())
}

/// A paragraph `before`, the object, `after`.
pub(super) fn with_object(before: &str, obj: InlineObject, after: &str) -> Paragraph {
    let mut p = plain(before);
    p.insert_object(p.len(), obj, &CharProps::default()).unwrap();
    let end = p.len();
    p.insert_text(end, after, &CharProps::default()).unwrap();
    p
}

pub(super) fn png(shade: u8) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([shade, 0, 0]))).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

pub(super) const KEY: &str = "media/a.png";

pub(super) fn picture(key: &str) -> InlineObject {
    InlineObject::Image { media: key.into(), w: 20.0, h: 20.0, alt: String::new(), float: Default::default(), crop: [0.0; 4], ole: None }
}

fn shape(story: Option<u32>, extra: ShapeExtra) -> InlineObject {
    InlineObject::Shape {
        kind: if extra.start.is_some() { ShapeKind::StraightConnector } else { ShapeKind::Rectangle },
        w: 40.0,
        h: 40.0,
        fill: None,
        stroke: None,
        stroke_width: 1.0,
        float: Default::default(),
        story,
        freeform: None,
        effects: Default::default(),
        extra,
    }
}

fn group(obj: InlineObject) -> InlineObject {
    InlineObject::Group {
        w: 40.0,
        h: 40.0,
        float: Default::default(),
        ch_w: 40.0,
        ch_h: 40.0,
        children: vec![GroupChild { x: 0.0, y: 0.0, obj }],
        canvas: None,
    }
}

fn select_all(s: &mut Session) {
    let start = s.doc.start_of(StoryRef::Body);
    let end = s.doc.end_of(StoryRef::Body);
    s.sel = Selection { anchor: start, focus: end };
}

fn caret_to_end(s: &mut Session) {
    s.sel = Selection::caret(s.doc.end_of(StoryRef::Body));
}

/// Copy all of `a`, close it, open `b` and paste at its end.
fn paste_into(a: Document, b: Document) -> Session {
    let mut s = Session::new(a);
    select_all(&mut s);
    run(&mut s, "edit.copy", json!({}));
    s.set_document(b);
    caret_to_end(&mut s);
    run(&mut s, "edit.paste", json!({}));
    s
}

/// The paragraphs of the body, tables' cells included.
pub(super) fn paras(doc: &Document) -> Vec<Paragraph> {
    doc.para_paths(StoryRef::Body).iter().filter_map(|p| doc.para(StoryRef::Body, p).cloned()).collect()
}

/// The pasted paragraph: the one holding `text`.
fn para_with(doc: &Document, text: &str) -> Paragraph {
    paras(doc)
        .into_iter()
        .find(|p| p.text.contains(text))
        .unwrap_or_else(|| panic!("no paragraph with {text:?} in {:?}", doc.plain_text(StoryRef::Body)))
}

/// Every object shown from `story`: group members, and what text boxes and notes hold (each
/// story once: a note's text starts with the note's own mark).
fn objects(doc: &Document, story: StoryRef) -> Vec<InlineObject> {
    fn add(doc: &Document, o: &InlineObject, seen: &mut Vec<StoryRef>, out: &mut Vec<InlineObject>) {
        out.push(o.clone());
        match o {
            InlineObject::Group { children, .. } => children.iter().for_each(|c| add(doc, &c.obj, seen, out)),
            InlineObject::Shape { story: Some(id), .. } | InlineObject::NoteRef { id, .. } => read(doc, StoryRef::Part(*id), seen, out),
            _ => {}
        }
    }
    fn read(doc: &Document, story: StoryRef, seen: &mut Vec<StoryRef>, out: &mut Vec<InlineObject>) {
        if seen.contains(&story) {
            return;
        }
        seen.push(story);
        for path in doc.para_paths(story) {
            for o in doc.para(story, &path).into_iter().flat_map(|p| &p.objects) {
                add(doc, o, seen, out);
            }
        }
    }
    let mut out = Vec::new();
    read(doc, story, &mut Vec::new(), &mut out);
    out
}

/// The shade ([`png`]) of every picture shown, in order (`None`: the picture has no bytes).
pub(super) fn shown(doc: &Document) -> Vec<Option<u8>> {
    let mut keys = Vec::new();
    for o in objects(doc, StoryRef::Body) {
        match o {
            InlineObject::Image { media, .. } => keys.push(media),
            InlineObject::Graphic { graphic, .. } => keys.extend(graphic.items.iter().filter_map(|i| match i {
                GraphicItem::Image { media, .. } => Some(media.clone()),
                _ => None,
            })),
            _ => {}
        }
    }
    let shade = |b: &Arc<Vec<u8>>| image::load_from_memory(b).unwrap().to_rgb8().get_pixel(0, 0)[0];
    keys.iter().map(|k| doc.media.get(k).map(shade)).collect()
}

fn unzip(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut b = Vec::new();
            f.read_to_end(&mut b).unwrap();
            (f.name().unwrap().to_string(), b)
        })
        .collect()
}

/// The document as it opens again from the `.docx` it saves.
pub(super) fn reopened(doc: &Document) -> Document {
    crate::io::open_bytes("x.docx", &crate::io::save_bytes("x.docx", doc).unwrap()).unwrap()
}

/// A document with a picture of `shade` under [`KEY`] at `place`.
pub(super) fn picture_doc(place: &str, shade: u8) -> Document {
    let mut d = Document::new();
    let mut story = |obj: InlineObject| d.add_part(PartKind::TextBox, vec![para_block(with_object("in", obj, "box"))]);
    let para = match place {
        "text" => with_object("x", picture(KEY), "y"),
        "group" => with_object("x", group(picture(KEY)), "y"),
        "text box" => with_object("x", shape(Some(story(picture(KEY))), Default::default()), "y"),
        "box in a group" => with_object("x", group(shape(Some(story(picture(KEY))), Default::default())), "y"),
        "drawing" => {
            let items = vec![GraphicItem::Image { rect: [0.0, 0.0, 9.0, 9.0], media: KEY.into() }];
            let graphic = Arc::new(Graphic { items, w: 9.0, h: 9.0, ..Default::default() });
            with_object("x", InlineObject::Graphic { w: 9.0, h: 9.0, alt: String::new(), float: Default::default(), graphic }, "y")
        }
        "cell" => {
            let mut t = Table::new(1, 1, 200.0);
            t.rows[0].cells[0].blocks = vec![para_block(with_object("x", picture(KEY), "y"))];
            d.body = vec![para_block(plain("a")), Arc::new(Block::Table(t)), para_block(plain("b"))];
            d.media.insert(KEY.into(), Arc::new(png(shade)));
            return d;
        }
        "note" => {
            let id = d.add_part(PartKind::Footnote, vec![para_block(with_object("in", picture(KEY), "note"))]);
            with_object("x", InlineObject::NoteRef { kind: NoteKind::Footnote, id, custom: String::new() }, "y")
        }
        other => panic!("{other}"),
    };
    d.body = vec![para_block(para)];
    d.media.insert(KEY.into(), Arc::new(png(shade)));
    d
}

pub(super) const PLACES: [&str; 6] = ["text", "group", "text box", "box in a group", "drawing", "cell"];

#[test]
fn a_picture_brings_its_own_bytes() {
    for place in PLACES {
        let s = paste_into(picture_doc(place, 10), doc_of(vec![Block::Para(plain("B"))]));
        assert_eq!(shown(&s.doc), vec![Some(10)], "{place}, nothing under that key");
        let s = paste_into(picture_doc(place, 10), picture_doc("text", 200));
        assert_eq!(shown(&s.doc), vec![Some(200), Some(10)], "{place}, another picture under that key");
        if place != "drawing" {
            assert_eq!(shown(&reopened(&s.doc)), vec![Some(200), Some(10)], "{place}, saved");
        }
    }
}

/// Every way to put a copy back takes the same road.
#[test]
fn every_paste_brings_the_picture() {
    type Step = fn(&mut Session);
    let copy: Step = |s| drop(run(s, "edit.copy", json!({})));
    let ports: [(&str, Step, Step); 11] = [
        ("Paste", copy, |s| drop(run(s, "edit.paste", json!({})))),
        ("Cut", |s| drop(run(s, "edit.cut", json!({}))), |s| drop(run(s, "edit.paste", json!({})))),
        ("Paste with the clipboard's text", copy, |s| {
            let text = s.clipboard_text.clone();
            drop(run(s, "edit.paste", json!({"text": text})))
        }),
        ("Paste Special", copy, |s| drop(run(s, "edit.pasteSpecial", json!({"as": "formatted"})))),
        ("Merge Formatting", copy, |s| drop(run(s, "edit.pasteMerge", json!({})))),
        ("Clipboard pane", copy, |s| drop(run(s, "edit.pasteClipboardItem", json!({"index": 0})))),
        ("Paste All", copy, |s| drop(run(s, "edit.pasteAllClipboard", json!({})))),
        ("Spike", |s| drop(run(s, "edit.spike", json!({}))), |s| drop(run(s, "edit.insertSpike", json!({})))),
        ("Quick Parts", |s| drop(run(s, "insert.quickParts", json!({"save": "p"}))), |s| drop(run(s, "insert.quickParts", json!({"insert": "p"})))),
        ("AutoText", |s| drop(run(s, "insert.autoText", json!({"save": "p"}))), |s| drop(run(s, "insert.autoText", json!({"insert": "p"})))),
        (
            "Column",
            |s| {
                let (a, b) = s.sel.ordered();
                run(s, "select.column", json!({"anchor": crate::cmd::pos_json(&a), "focus": crate::cmd::pos_json(&b)}));
                run(s, "edit.copy", json!({}));
            },
            |s| drop(run(s, "edit.paste", json!({}))),
        ),
    ];
    for (port, take, put) in ports {
        let mut s = Session::new(picture_doc("text", 10));
        select_all(&mut s);
        take(&mut s);
        s.set_document(picture_doc("text", 200));
        caret_to_end(&mut s);
        put(&mut s);
        assert_eq!(shown(&s.doc), vec![Some(200), Some(10)], "{port}");
    }
}

/// Pieces the Spike collected in two documents each keep their own.
#[test]
fn the_spike_keeps_what_each_document_gave() {
    let mut s = Session::new(picture_doc("text", 10));
    select_all(&mut s);
    run(&mut s, "edit.spike", json!({}));
    s.set_document(picture_doc("text", 90));
    select_all(&mut s);
    run(&mut s, "edit.spike", json!({}));
    s.set_document(picture_doc("text", 200));
    caret_to_end(&mut s);
    run(&mut s, "edit.insertSpike", json!({}));
    assert_eq!(shown(&s.doc), vec![Some(200), Some(10), Some(90)]);

    // One document that used the key for something else in between.
    let mut s = Session::new(picture_doc("text", 10));
    for shade in [10, 90] {
        s.doc.media.insert(KEY.into(), Arc::new(png(shade)));
        s.doc.body = picture_doc("text", shade).body;
        select_all(&mut s);
        run(&mut s, "edit.spike", json!({}));
    }
    run(&mut s, "edit.insertSpike", json!({}));
    assert_eq!(shown(&s.doc), vec![Some(10), Some(90)]);
}

/// Insert › Text from File is a whole document's text put in another.
#[test]
fn text_from_a_file_brings_its_pictures_and_lists() {
    let dir = std::env::temp_dir().join(format!("localwriter-text-from-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.docx");
    let mut a = picture_doc("text", 10);
    let num = a.numbering.add_list(ListKind::BulletChar('★'));
    a.body.push(para_block(listed("starred", num)));
    std::fs::write(&path, crate::io::save_bytes("a.docx", &a).unwrap()).unwrap();
    let mut b = reopened(&picture_doc("text", 200));
    b.numbering.add_list(ListKind::Numbered);
    let mut s = Session::new(b);
    caret_to_end(&mut s);
    run(&mut s, "insert.textFromFile", json!({"path": path.to_string_lossy()}));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(shown(&s.doc), vec![Some(200), Some(10)]);
    assert_eq!(label(&s.doc, "starred").as_deref(), Some("★"));
}

/// What was copied is what is pasted, though the document it came from changed since.
#[test]
fn the_copy_does_not_depend_on_its_document_any_more() {
    let mut s = Session::new(doc_of(vec![Block::Para(plain("one"))]));
    caret_to_end(&mut s);
    let data = |shade| crate::cmd::insert::base64_encode(&png(shade));
    run(&mut s, "insert.picture", json!({"data": data(10)}));
    select_all(&mut s);
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "edit.undo", json!({}));
    caret_to_end(&mut s);
    // The next picture takes the key the undone one had.
    run(&mut s, "insert.picture", json!({"data": data(90)}));
    caret_to_end(&mut s);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(shown(&s.doc), vec![Some(90), Some(10)]);
}

#[test]
fn one_undo_takes_back_everything_a_paste_brought() {
    let mut s = Session::new(rich_doc("A", 10));
    select_all(&mut s);
    run(&mut s, "edit.copy", json!({}));
    s.set_document(rich_doc("B", 200));
    caret_to_end(&mut s);
    let before = s.doc.clone();
    run(&mut s, "edit.paste", json!({}));
    let after = s.doc.clone();
    assert_ne!(before.media, after.media);
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc == before, "one Undo");
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc == after, "one Redo");
}

/// In the document it was copied in, a paste uses what is there: nothing is copied again.
#[test]
fn nothing_is_brought_into_the_same_document() {
    for reload in [false, true] {
        let mut s = Session::new(rich_doc("A", 10));
        let home = s.document_id();
        select_all(&mut s);
        run(&mut s, "edit.copy", json!({}));
        if reload {
            // Another document in between, an edit and an Undo: still the same document.
            s.add_document(Document::new());
            s.activate(home).unwrap();
            caret_to_end(&mut s);
            run(&mut s, "text.insert", json!({"text": "!"}));
            run(&mut s, "edit.undo", json!({}));
        }
        caret_to_end(&mut s);
        let before = s.doc.clone();
        run(&mut s, "edit.paste", json!({}));
        assert_eq!(s.doc.media, before.media);
        assert_eq!(s.doc.passthrough, before.passthrough);
        assert_eq!(s.doc.numbering, before.numbering);
        assert_eq!(s.doc.styles, before.styles);
        assert_eq!(s.doc.comments, before.comments);
        assert_eq!(s.doc.revisions, before.revisions);
        assert_eq!(s.doc.sources, before.sources);
        assert!(s.doc.parts == before.parts, "no story is copied");
        let (old, all) = (objects(&before, StoryRef::Body), objects(&s.doc, StoryRef::Body));
        assert_eq!(all, [old.clone(), old].concat(), "the same objects twice");
        assert_eq!(paras(&s.doc).iter().filter(|p| p.props.numbering.is_some_and(|n| n.num == 1)).count(), 2, "the same list");
    }
}

/// A document made from a clone of another one (a letter merged from it, a copy opened beside it)
/// has the same names in it, but goes its own way: it is another document.
#[test]
fn a_document_made_from_another_is_another() {
    for add in [false, true] {
        let mut s = Session::new(list_doc("starred", ListKind::BulletChar('★')));
        select_all(&mut s);
        run(&mut s, "edit.copy", json!({}));
        let theirs = list_doc("theirs", ListKind::Numbered);
        let mut other = s.doc.clone();
        (other.body, other.numbering) = (theirs.body, theirs.numbering);
        if add {
            s.add_document(other);
        } else {
            s.set_document(other);
        }
        caret_to_end(&mut s);
        run(&mut s, "edit.paste", json!({}));
        assert_eq!((label(&s.doc, "theirs").as_deref(), label(&s.doc, "starred").as_deref()), (Some("%1."), Some("★")), "added: {add}");
    }
}

/// What the document lost since the copy comes back with it; what it still has is used.
#[test]
fn only_what_is_gone_comes_back_to_the_same_document() {
    let mut s = Session::new(rich_doc("A", 10));
    select_all(&mut s);
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "review.deleteComment", json!({"id": 1}));
    s.doc.numbering = Default::default();
    s.doc.styles.remove("StyleA");
    s.doc.media.clear();
    s.doc.body = vec![para_block(plain(""))];
    let notes_before = s.doc.parts.values().filter(|p| p.kind == PartKind::Footnote).count();
    caret_to_end(&mut s);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(shown(&s.doc), vec![Some(10)]);
    assert_eq!(label(&s.doc, "A").as_deref(), Some("★"));
    assert!(s.doc.styles.get("StyleA").is_some());
    assert_eq!(s.doc.comments.values().map(|c| c.author.as_str()).collect::<Vec<_>>(), vec!["A"]);
    assert_eq!(s.doc.parts.values().filter(|p| p.kind == PartKind::Footnote).count(), notes_before, "the note was still there");
}

/// The Clipboard pane keeps the pictures of closed documents, so there is a limit to them. Only
/// what holds pictures makes room for pictures, and a picture several items show counts once.
#[test]
fn the_clipboard_pane_lets_go_of_the_oldest_pictures() {
    let copy = |s: &mut Session, text: &str, picture: Option<&Arc<Vec<u8>>>| {
        s.doc = doc_of(vec![Block::Para(plain(text))]);
        if let Some(bytes) = picture {
            s.doc.body.push(picture_doc("text", 10).body.remove(0));
            s.doc.media.insert(KEY.into(), bytes.clone());
        }
        select_all(s);
        run(s, "edit.copy", json!({}));
    };
    let kept = |s: &Session| s.clip_history.items().iter().map(|i| i.text.lines().next().unwrap().to_string()).collect::<Vec<_>>();
    let big = |mb: usize| Arc::new(vec![0u8; mb << 20]);
    let mut s = Session::new(Document::new());
    let shared = big(100);
    copy(&mut s, "a word", None);
    for text in ["one", "two", "three"] {
        copy(&mut s, text, Some(&shared));
    }
    copy(&mut s, "a line", None);
    assert_eq!(kept(&s), ["a line", "three", "two", "one", "a word"], "one picture");
    copy(&mut s, "four", Some(&big(100)));
    copy(&mut s, "five", Some(&big(100)));
    assert_eq!(kept(&s), ["five", "four", "a line", "a word"], "the first picture goes, with all that show it");
    copy(&mut s, "six", Some(&big(300)));
    assert_eq!(kept(&s), ["six", "a line", "a word"], "the newest stays, whatever its size");
}

/// A picture whose bytes are nowhere isn't pasted as an empty frame; the status line says so.
#[test]
fn a_picture_without_its_bytes_is_left_out_and_said() {
    let mut a = picture_doc("text", 10);
    a.media.clear();
    for b in [doc_of(vec![Block::Para(plain("B"))]), picture_doc("text", 200)] {
        let had = shown(&b);
        let mut s = Session::new(a.clone());
        select_all(&mut s);
        run(&mut s, "edit.copy", json!({}));
        s.set_document(b);
        caret_to_end(&mut s);
        run(&mut s, "edit.paste", json!({}));
        assert_eq!(shown(&s.doc), had);
        assert!(s.doc.plain_text(StoryRef::Body).ends_with("xy"), "the text goes in: {:?}", s.doc.plain_text(StoryRef::Body));
        assert_eq!(s.status, "A picture was not pasted: the copy does not have its image.");
    }
    // The Spike says it when it takes the text.
    let mut s = Session::new(picture_doc("text", 10));
    select_all(&mut s);
    run(&mut s, "edit.spike", json!({}));
    s.set_document(a);
    select_all(&mut s);
    run(&mut s, "edit.spike", json!({}));
    assert_eq!(s.status, "A picture was not pasted: the copy does not have its image.");
}

/// What Copy or Cut (`command`) returns as HTML, which an agent reads, and the HTML for the system
/// clipboard, which other programs read.
fn copied_html(s: &mut Session, command: &str) -> (String, String) {
    let r = run(s, command, json!({}));
    (r["html"].as_str().unwrap().to_string(), s.clipboard_html.clone())
}

/// The HTML of a copy for other programs has the pictures in it; what the command returns does not.
#[test]
fn the_html_of_a_copy_has_its_pictures() {
    for place in ["text", "cell"] {
        let mut s = Session::new(picture_doc(place, 10));
        select_all(&mut s);
        let (told, html) = copied_html(&mut s, "edit.copy");
        assert!(html.contains("src=\"data:image/png;base64,"), "{place}: {html}");
        assert!(told.contains('x') && !told.contains("data:"), "{place}: {told}");
        s.set_document(doc_of(vec![Block::Para(plain("B"))]));
        caret_to_end(&mut s);
        run(&mut s, "edit.pasteSpecial", json!({"as": "html", "html": html}));
        assert_eq!(shown(&s.doc), vec![Some(10)], "{place}");
    }
    let mut s = Session::new(picture_doc("text", 10));
    select_all(&mut s);
    let (told, html) = copied_html(&mut s, "edit.cut");
    assert!(html.contains("data:") && !told.contains("data:"), "{told}");
}

/// What was cropped away stays here.
#[test]
fn the_html_of_a_copy_has_what_a_cropped_picture_shows() {
    let of = |bytes: Vec<u8>| {
        let mut o = picture(KEY);
        if let InlineObject::Image { alt, crop, .. } = &mut o {
            (*alt, *crop) = ("half".into(), [0.5, 0.0, 0.0, 0.0]);
        }
        let mut d = doc_of(vec![Block::Para(with_object("x", o, "y"))]);
        d.media.insert(KEY.into(), Arc::new(bytes));
        let mut s = Session::new(d);
        select_all(&mut s);
        copied_html(&mut s, "edit.copy").1
    };
    let mut two = std::io::Cursor::new(Vec::new());
    let halves = image::RgbImage::from_fn(2, 1, |x, _| image::Rgb([if x == 0 { 10 } else { 200 }, 0, 0]));
    image::DynamicImage::ImageRgb8(halves).write_to(&mut two, image::ImageFormat::Png).unwrap();
    let mut s = Session::new(Document::new());
    run(&mut s, "edit.pasteSpecial", json!({"as": "html", "html": of(two.into_inner())}));
    let pasted = image::load_from_memory(s.doc.media.values().next().unwrap()).unwrap().into_rgb8();
    assert_eq!((pasted.dimensions(), pasted.into_raw()), ((1, 1), vec![200, 0, 0]));
    // One that can't be read to be cut goes as its description.
    let html = of(b"not a picture".to_vec());
    assert!(!html.contains("data:") && html.contains("half"), "{html}");
}

/// Pictures too big for the clipboard leave their description there: each place one is shown
/// counts, and so does the text beside them. The rest still goes.
#[test]
fn the_html_of_a_copy_has_a_limit() {
    let described = |key: &str| {
        let mut o = picture(key);
        if let InlineObject::Image { alt, .. } = &mut o {
            *alt = format!("about {key}");
        }
        o
    };
    let mut d = doc_of(["twice", "small", "twice"].map(|key| Block::Para(with_object("x", described(key), "y"))).to_vec());
    d.media.insert("twice".into(), Arc::new(vec![1; 300]));
    d.media.insert("small".into(), Arc::new(vec![2; 300]));
    let f = d.body_fragment();
    let bare = localwriter_formats::html::export_fragment(&f.to_document());
    let html = |pictures, most| {
        let html = crate::cmd::edit::copy_html(&f, &bare, pictures, 0, most);
        (html.matches("src=\"data:").count(), html.matches("about ").count())
    };
    assert_eq!(html(900, usize::MAX), (3, 3));
    assert_eq!(html(599, usize::MAX), (1, 3), "the one shown twice does not fit, the small one does");
    assert_eq!(html(299, usize::MAX), (0, 3));
    assert_eq!(html(900, 900), (0, 3), "more than a paste takes");

    // What Copy does with photos over the limit.
    d.media.insert("twice".into(), Arc::new(vec![1; 5 << 20]));
    let mut s = Session::new(d);
    select_all(&mut s);
    let (_, html) = copied_html(&mut s, "edit.copy");
    assert!(html.len() < 2000 && html.matches("src=\"data:").count() == 1, "{} bytes", html.len());
}

/// A cropped picture counts by what is left of it, and is cut once for all the places that show it
/// the same way. Past the pixels that a copy decodes, pictures go as their descriptions.
#[test]
fn the_cropped_pictures_of_a_copy_have_limits() {
    // Noise, which no encoder makes small: the half shown takes about half the bytes.
    let mut seed = 1u32;
    let noise = image::RgbImage::from_fn(64, 64, |_, _| {
        image::Rgb(std::array::from_fn(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        }))
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(noise).write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let whole = bytes.into_inner();
    let shown = |crops: &[f32]| {
        let blocks = crops.iter().map(|left| {
            let mut o = picture(KEY);
            if let InlineObject::Image { alt, crop, .. } = &mut o {
                (*alt, *crop) = ("noise".into(), [*left, 0.0, 0.0, 0.0]);
            }
            Block::Para(with_object("x", o, "y"))
        });
        let mut d = doc_of(blocks.collect());
        d.media.insert(KEY.into(), Arc::new(whole.clone()));
        d.body_fragment()
    };
    let html = |crops: &[f32], pictures, pixels| {
        let html = crate::cmd::edit::copy_html(&shown(crops), "bare", pictures, pixels, usize::MAX);
        html.matches("src=\"data:").count()
    };
    let (size, pixels) = (whole.len(), 64 * 64);
    assert_eq!(html(&[0.0], size - 1, 0), 0);
    assert_eq!(html(&[0.5], size - 1, pixels), 1, "what is left of it fits");
    assert_eq!(html(&[0.5, 0.5], size / 2, pixels), 0, "twice the half does not");
    assert_eq!(html(&[0.5, 0.5, 0.5], usize::MAX, pixels), 3, "cut once");
    assert_eq!(html(&[0.5, 0.25, 0.0], usize::MAX, pixels), 2, "no pixels left for the second crop, none needed for the whole one");
    assert_eq!(html(&[0.5, 0.25, 0.0], usize::MAX, 2 * pixels), 3);
}

// ---- charts and OLE objects ----

const CHART: &str = "word/charts/chart1.xml";
const BOOK: &str = "word/embeddings/book1.xlsx";

pub(super) fn embedded_doc(ole: bool, tag: &str) -> Document {
    let mut d = Document::new();
    let ct = |s: &str| if s == CHART { "application/vnd.openxmlformats-officedocument.drawingml.chart+xml" } else { "application/octet-stream" };
    let pkg = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let manifest = format!("P\t{CHART}\t{}\nP\t{BOOK}\t{}\nR\t{CHART}\trId1\t{pkg}/package\t{BOOK}\tI\n", ct(CHART), ct(BOOK));
    d.passthrough.insert("localwriter:embedded.parts".into(), Arc::new(manifest.into_bytes()));
    d.passthrough.insert(CHART.into(), Arc::new(format!("<c:chartSpace xmlns:c=\"c\"><!--{tag}--></c:chartSpace>").into_bytes()));
    d.passthrough.insert(BOOK.into(), Arc::new(format!("book {tag}").into_bytes()));
    let r = "xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
    let (xml, kind, target) = if ole {
        (format!("<w:object xmlns:w=\"w\" {r}><o:OLEObject xmlns:o=\"o\" Type=\"Embed\" r:id=\"rId7\"/></w:object>"), "package", BOOK)
    } else {
        let a = "http://schemas.openxmlformats.org/drawingml/2006/main";
        let c = "http://schemas.openxmlformats.org/drawingml/2006/chart";
        (
            format!("<a:graphic xmlns:a=\"{a}\"><a:graphicData uri=\"{c}\"><c:chart xmlns:c=\"{c}\" {r} r:id=\"rId7\"/></a:graphicData></a:graphic>"),
            "chart",
            CHART,
        )
    };
    let refs = vec![EmbeddedRef { id: "rId7".into(), kind: format!("{pkg}/{kind}"), target: target.into(), external: false }];
    let source = Arc::new(Embedded { xml, refs });
    let obj = if ole {
        d.media.insert(KEY.into(), Arc::new(png(tag.len() as u8)));
        let mut shown = picture(KEY);
        if let InlineObject::Image { ole, .. } = &mut shown {
            *ole = Some(source);
        }
        shown
    } else {
        let graphic = Arc::new(Graphic { w: 9.0, h: 9.0, source: Some(source), ..Default::default() });
        InlineObject::Graphic { w: 90.0, h: 90.0, alt: String::new(), float: Default::default(), graphic }
    };
    d.body = vec![para_block(with_object("x", obj, "y"))];
    d
}

/// The bytes of the parts each chart and OLE object refers to, in order.
pub(super) fn embedded(doc: &Document) -> Vec<Option<String>> {
    objects(doc, StoryRef::Body)
        .into_iter()
        .filter_map(|o| match o {
            InlineObject::Image { ole, .. } => ole,
            InlineObject::Graphic { graphic, .. } => graphic.source.clone(),
            _ => None,
        })
        .flat_map(|e| e.refs.clone())
        .map(|r| doc.passthrough.get(&r.target).map(|b| String::from_utf8_lossy(b).into_owned()))
        .collect()
}

#[test]
fn a_chart_or_ole_object_brings_its_own_parts() {
    for ole in [false, true] {
        for other in [None, Some("bbbb")] {
            let b = other.map_or_else(|| doc_of(vec![Block::Para(plain("B"))]), |tag| embedded_doc(ole, tag));
            let had = embedded(&b);
            let s = paste_into(embedded_doc(ole, "aa"), b);
            let got = embedded(&s.doc);
            assert_eq!(got.len(), had.len() + 1, "ole {ole}, other {other:?}");
            assert_eq!(got[..had.len()], had[..], "the other document's own object");
            assert!(got[had.len()].as_ref().is_some_and(|b| b.contains("aa")), "ole {ole}, other {other:?}: {got:?}");
            // In the file: both workbooks, each chart naming its own.
            let files = unzip(&crate::io::save_bytes("x.docx", &s.doc).unwrap());
            let books: Vec<String> = files.values().map(|b| String::from_utf8_lossy(b).into_owned()).filter(|t| t.starts_with("book ")).collect();
            let mut want: Vec<String> = other.iter().chain(&Some("aa")).map(|t| format!("book {t}")).collect();
            want.sort();
            let mut have = books;
            have.sort();
            assert_eq!(have, want, "ole {ole}, other {other:?}");
            if !ole {
                for (name, bytes) in files.iter().filter(|(n, _)| n.starts_with("word/charts/chart")) {
                    let tag = if String::from_utf8_lossy(bytes).contains("--aa--") { "book aa" } else { "book bbbb" };
                    let rels = String::from_utf8_lossy(&files[&name.replace("charts/", "charts/_rels/").replace(".xml", ".xml.rels")]).into_owned();
                    let book = files.iter().find(|(n, b)| b.starts_with(b"book ") && rels.contains(n.rsplit('/').next().unwrap())).unwrap();
                    assert_eq!(String::from_utf8_lossy(book.1), tag, "{name}: {rels}");
                }
            }
        }
    }
}

/// An object whose picture the source didn't have shows none, rather than what is under that key
/// where it is pasted.
#[test]
fn an_object_without_its_picture_does_not_show_another() {
    let mut a = embedded_doc(true, "aa");
    a.media.clear();
    let s = paste_into(a, picture_doc("text", 200));
    assert_eq!(shown(&s.doc), vec![Some(200), None]);
    assert_eq!(embedded(&s.doc), vec![Some("book aa".to_string())], "the object itself is pasted");
    assert!(crate::io::save_bytes("x.docx", &s.doc).is_ok());
}

// ---- lists ----

pub(super) fn listed(text: &str, num: u32) -> Paragraph {
    let mut p = plain(text);
    p.props.numbering = Some(NumRef { num, level: 0 });
    p
}

/// The label pattern of the list the paragraph holding `text` is in, its style's included.
pub(super) fn label(doc: &Document, text: &str) -> Option<String> {
    let p = para_with(doc, text);
    let of_style = || p.props.style.as_deref().and_then(|s| doc.styles.get(s)).and_then(|s| s.para.numbering);
    let n = p.props.numbering.or_else(of_style)?;
    doc.numbering.level(n.num, n.level).map(|l| l.text.clone())
}

/// Two items of a list, and a line after it.
pub(super) fn list_doc(text: &str, kind: ListKind) -> Document {
    let mut d = Document::new();
    let num = d.numbering.add_list(kind);
    d.body = vec![para_block(listed(text, num)), para_block(listed(&format!("{text} two"), num)), para_block(plain("end"))];
    d
}

#[test]
fn a_list_stays_the_list_it_was() {
    for b in [doc_of(vec![Block::Para(plain("B")), Block::Para(plain(""))]), list_doc("theirs", ListKind::Numbered)] {
        let theirs = b.numbering.nums.len();
        let mut b = b;
        b.body.push(para_block(plain("")));
        let s = paste_into(list_doc("starred", ListKind::BulletChar('★')), b);
        assert_eq!(label(&s.doc, "starred two").as_deref(), Some("★"));
        assert_eq!(label(&reopened(&s.doc), "starred two").as_deref(), Some("★"));
        assert_eq!(s.doc.numbering.nums.len(), theirs + 1, "one list for the paragraphs of one list");
        if theirs > 0 {
            assert_eq!(label(&s.doc, "theirs").as_deref(), Some("%1."));
        }
    }
}

/// The Spike begun in one document and gone on with in another, inserted in the first: the lists
/// of the second are not the first's of the same number.
#[test]
fn the_spike_keeps_the_lists_of_each_document() {
    let mut s = Session::new(list_doc("theirs", ListKind::Numbered));
    s.doc.body.push(para_block(plain("a word")));
    let home = s.document_id();
    let last = s.doc.end_of(StoryRef::Body);
    s.sel = Selection { anchor: Pos { off: 0, ..last.clone() }, focus: last };
    run(&mut s, "edit.spike", json!({}));
    s.add_document(list_doc("starred", ListKind::BulletChar('★')));
    select_all(&mut s);
    run(&mut s, "edit.spike", json!({}));
    s.activate(home).unwrap();
    caret_to_end(&mut s);
    run(&mut s, "edit.insertSpike", json!({}));
    assert_eq!((label(&s.doc, "theirs").as_deref(), label(&s.doc, "starred").as_deref()), (Some("%1."), Some("★")));
}

/// Merge Formatting takes the list where the text lands, not a list of the source.
#[test]
fn merge_formatting_joins_the_list_it_lands_in() {
    let mut a = Document::new();
    let star = a.numbering.add_list(ListKind::BulletChar('★'));
    a.styles.upsert(style("OnlyA", StyleKind::Paragraph, 33.0));
    a.body = vec![para_block(listed("one", star).styled("OnlyA")), para_block(listed("two", star)), para_block(plain("end"))];
    let mut b = Document::new();
    let num = b.numbering.add_list(ListKind::Numbered);
    b.body = vec![para_block(listed("theirs", num))];
    let mut s = Session::new(a);
    select_all(&mut s);
    run(&mut s, "edit.copy", json!({}));
    s.set_document(b);
    caret_to_end(&mut s);
    let before = s.doc.clone();
    run(&mut s, "edit.pasteMerge", json!({}));
    assert!(s.doc.numbering == before.numbering && s.doc.styles == before.styles, "nothing unused comes along");
    assert!(paras(&s.doc).iter().all(|p| p.props.numbering == Some(NumRef { num, level: 0 })), "{:?}", s.doc.numbering.nums);
}

// ---- styles ----

fn style(id: &str, kind: StyleKind, size: f32) -> Style {
    Style { id: id.into(), name: id.into(), kind, chr: CharProps { size: Some(size), ..Default::default() }, ..Default::default() }
}

pub(super) fn styled_doc(size: f32) -> Document {
    let mut d = Document::new();
    let num = d.numbering.add_list(ListKind::BulletChar('★'));
    d.styles.upsert(Style { based_on: Some("Normal".into()), ..style("Base", StyleKind::Paragraph, size) });
    let para = ParaProps { numbering: Some(NumRef { num, level: 0 }), ..Default::default() };
    d.styles.upsert(Style { based_on: Some("Base".into()), next: Some("Unused".into()), para, ..style("Mine", StyleKind::Paragraph, size) });
    d.styles.upsert(style("Unused", StyleKind::Paragraph, size));
    d.styles.upsert(style("MyWord", StyleKind::Character, size));
    d.styles.upsert(style("MyTable", StyleKind::Table, size));
    let mut p = plain("styled").styled("Mine");
    p.runs.iter_mut().for_each(|r| r.props.style = Some("MyWord".into()));
    let mut t = Table::new(1, 1, 200.0);
    t.props.style = Some("MyTable".into());
    d.body = vec![para_block(p), Arc::new(Block::Table(t)), para_block(plain("end"))];
    d
}

#[test]
fn a_style_the_other_document_lacks_comes_along_and_one_it_has_stays() {
    let size = |d: &Document, id: &str| d.styles.get(id).and_then(|s| s.chr.size);
    let two = || doc_of(vec![Block::Para(plain("B")), Block::Para(plain(""))]);
    let s = paste_into(styled_doc(33.0), two());
    for id in ["Base", "Mine", "MyWord", "MyTable"] {
        assert_eq!(size(&s.doc, id), Some(33.0), "{id}");
    }
    assert!(s.doc.styles.get("Unused").is_none(), "only what the copy uses");
    assert_eq!(s.doc.styles.get("Mine").and_then(|s| s.next.clone()), None, "no name of a style that didn't come");
    assert_eq!(para_with(&s.doc, "styled").props.style.as_deref(), Some("Mine"));
    assert_eq!(label(&s.doc, "styled").as_deref(), Some("★"), "the style's own list");

    // The other document has these styles, and a list under the number theirs has here.
    let mut b = two();
    let theirs = b.numbering.add_list(ListKind::Numbered);
    let para = ParaProps { numbering: Some(NumRef { num: theirs, level: 0 }), ..Default::default() };
    b.styles.upsert(Style { para, ..style("Mine", StyleKind::Paragraph, 5.0) });
    b.styles.upsert(style("MyWord", StyleKind::Character, 5.0));
    let s = paste_into(styled_doc(33.0), b);
    assert_eq!((size(&s.doc, "Mine"), size(&s.doc, "MyWord"), size(&s.doc, "MyTable")), (Some(5.0), Some(5.0), Some(33.0)));
    assert_eq!(label(&s.doc, "styled").as_deref(), Some("%1."), "the style here says which list");
}

/// Word in another language calls Heading 1 and the default styles by other ids.
#[test]
fn a_style_of_the_same_name_is_the_same_style() {
    let mut a = Document::new();
    a.styles.styles.retain(|s| s.id != "Heading1" && s.id != "Normal");
    a.styles.upsert(Style { name: "heading 1".into(), based_on: Some("Standard".into()), ..style("berschrift1", StyleKind::Paragraph, 33.0) });
    a.styles.upsert(Style { name: "Normal".into(), default: true, ..style("Standard", StyleKind::Paragraph, 33.0) });
    a.styles.upsert(Style { default: true, ..style("Eigene", StyleKind::Paragraph, 33.0) });
    a.body = ["berschrift1", "Standard", "Eigene"].map(|s| para_block(plain(s).styled(s))).to_vec();
    a.body.push(para_block(plain("end")));
    let s = paste_into(a, doc_of(vec![Block::Para(plain("B")), Block::Para(plain(""))]));
    let of = |text: &str| para_with(&s.doc, text).props.style;
    assert_eq!(
        (of("berschrift1").as_deref(), of("Standard").as_deref(), of("Eigene").as_deref()),
        (Some("Heading1"), Some("Normal"), Some("Eigene"))
    );
    assert!(s.doc.styles.get("berschrift1").is_none() && s.doc.styles.get("Standard").is_none());
    assert!(s.doc.styles.get("Eigene").is_some_and(|s| !s.default), "the default style is this document's");
}

/// A multilevel list that numbers the headings of its document doesn't take over the headings here.
#[test]
fn a_list_linked_to_styles_leaves_the_styles_here_alone() {
    let mut a = Document::new();
    let num = a.numbering.add_list(ListKind::Legal);
    a.styles.upsert(style("Mine", StyleKind::Paragraph, 33.0));
    for (level, id) in ["Heading1", "Mine"].iter().enumerate() {
        a.numbering.abstracts[0].levels[level].style = Some(id.to_string());
    }
    a.body = vec![para_block(plain("start")), para_block(listed("item", num).styled("Mine")), para_block(plain("end"))];
    let s = paste_into(a, doc_of(vec![Block::Para(plain("B"))]));
    let n = para_with(&s.doc, "item").props.numbering.unwrap().num;
    let linked: Vec<Option<String>> = s.doc.numbering.abstract_of(n).unwrap().levels[..2].iter().map(|l| l.style.clone()).collect();
    assert_eq!(linked, vec![None, Some("Mine".to_string())]);
}

// ---- notes, comments, revisions ----

pub(super) fn note_doc(kind: NoteKind, text: &str) -> Document {
    let mut d = Document::new();
    let part = if kind == NoteKind::Footnote { PartKind::Footnote } else { PartKind::Endnote };
    let id = d.add_part(part, vec![para_block(plain(text))]);
    d.body = vec![para_block(with_object("x", InlineObject::NoteRef { kind, id, custom: String::new() }, "y"))];
    d
}

pub(super) fn notes(doc: &Document) -> Vec<(Option<PartKind>, String)> {
    paras(doc)
        .iter()
        .flat_map(|p| &p.objects)
        .filter_map(|o| match o {
            InlineObject::NoteRef { id, .. } => Some((doc.parts.get(id).map(|p| p.kind), doc.plain_text(StoryRef::Part(*id)))),
            _ => None,
        })
        .collect()
}

#[test]
fn a_note_brings_its_text() {
    for (kind, part) in [(NoteKind::Footnote, PartKind::Footnote), (NoteKind::Endnote, PartKind::Endnote)] {
        let s = paste_into(note_doc(kind, "from A"), doc_of(vec![Block::Para(plain("B"))]));
        assert_eq!(notes(&s.doc), vec![(Some(part), "from A".to_string())]);
        let s = paste_into(note_doc(kind, "from A"), note_doc(NoteKind::Footnote, "from B"));
        let want = vec![(Some(PartKind::Footnote), "from B".to_string()), (Some(part), "from A".to_string())];
        assert_eq!(notes(&s.doc), want);
        assert_eq!(notes(&reopened(&s.doc)).into_iter().map(|n| n.1.trim().to_string()).collect::<Vec<_>>(), vec!["from B", "from A"]);
    }
    let s = paste_into(picture_doc("note", 10), picture_doc("note", 200));
    assert_eq!(shown(&s.doc), vec![Some(200), Some(10)], "a picture in a note");
}

/// A chart in a note is settled after the text, and its parts are in the file saved all the same.
#[test]
fn a_chart_in_a_note_brings_its_parts() {
    let in_note = |tag: &str| {
        let mut d = embedded_doc(false, tag);
        let note = std::mem::take(&mut d.body);
        let id = d.add_part(PartKind::Footnote, note);
        d.body = vec![para_block(with_object("x", InlineObject::NoteRef { kind: NoteKind::Footnote, id, custom: String::new() }, "y"))];
        d
    };
    let s = paste_into(in_note("aa"), in_note("bbbb"));
    let got: Vec<_> = embedded(&reopened(&s.doc)).into_iter().flatten().collect();
    assert_eq!(got.len(), 2);
    assert!(got[0].contains("bbbb") && got[1].contains("aa"), "{got:?}");
    let files = unzip(&crate::io::save_bytes("x.docx", &s.doc).unwrap());
    let mut books: Vec<_> = files.values().map(|b| String::from_utf8_lossy(b)).filter(|t| t.starts_with("book ")).collect();
    books.sort();
    assert_eq!(books, ["book aa", "book bbbb"]);
}

pub(super) fn comment_doc(author: &str) -> Document {
    let mut d = Document::new();
    for (id, parent) in [(1, None), (2, Some(1))] {
        let part = d.add_part(PartKind::Comment, vec![para_block(plain(&format!("{author} {id}")))]);
        d.comments.insert(id, Comment { author: author.into(), parent, part, durable_id: Some("0A0B0C0D".into()), ..Default::default() });
    }
    let mut p = with_object("", InlineObject::CommentStart { id: 1 }, "commented");
    p.insert_object(p.len(), InlineObject::CommentEnd { id: 1 }, &CharProps::default()).unwrap();
    d.body = vec![para_block(p)];
    d
}

#[test]
fn a_comment_comes_with_its_replies() {
    let said = |d: &Document| -> Vec<Vec<String>> {
        objects(d, StoryRef::Body)
            .iter()
            .filter_map(|o| match o {
                InlineObject::CommentStart { id } => Some(*id),
                _ => None,
            })
            .map(|id| {
                let replies = d.comments.iter().filter(|(_, c)| c.parent == Some(id)).map(|(_, c)| c);
                d.comments.get(&id).into_iter().chain(replies).map(|c| d.plain_text(StoryRef::Part(c.part))).collect()
            })
            .collect()
    };
    let s = paste_into(comment_doc("Ann"), doc_of(vec![Block::Para(plain("B"))]));
    assert_eq!(said(&s.doc), vec![vec!["Ann 1", "Ann 2"]]);
    let s = paste_into(comment_doc("Ann"), comment_doc("Bob"));
    assert_eq!(said(&s.doc), vec![vec!["Bob 1", "Bob 2"], vec!["Ann 1", "Ann 2"]]);
    assert_eq!(s.doc.comments.len(), 4);
    let ends =
        objects(&s.doc, StoryRef::Body).iter().filter(|o| matches!(o, InlineObject::CommentEnd { id } if s.doc.comments.contains_key(id))).count();
    assert_eq!(ends, 2);
    assert_eq!(s.doc.comments.values().filter(|c| c.durable_id.is_some()).count(), 2, "an identity in the file belongs to one comment");
}

fn revision_doc(author: &str) -> Document {
    let mut d = Document::new();
    d.revisions =
        [RevisionKind::Insert, RevisionKind::Delete, RevisionKind::Insert].map(|k| Revision::new(k, author, "2026-01-01T00:00:00Z")).to_vec();
    let mut p = plain("");
    p.insert_text(0, "added", &CharProps { ins: Some(0), fmt_change: PropChange::boxed(2, CharProps::default()), ..Default::default() }).unwrap();
    p.insert_text(5, "removed", &CharProps { del: Some(1), ..Default::default() }).unwrap();
    p.mark.ins = Some(0);
    p.props.num_change = Some(Box::new(NumChange { rev: 2, original: "1.".into() }));
    p.props.fmt_change = PropChange::boxed(2, ParaProps::default());
    let mut t = Table::new(1, 1, 200.0);
    t.props.fmt_change = PropChange::boxed(2, Default::default());
    d.body = vec![para_block(plain("start")), para_block(p), Arc::new(Block::Table(t)), para_block(plain("end"))];
    d
}

/// Who made each tracked change of the pasted text and table (`None`: nobody, the entry is gone).
fn changes(d: &Document) -> Vec<Option<(RevisionKind, String)>> {
    let p = para_with(d, "added");
    let t = d.body.iter().filter_map(|b| b.as_table()).next_back().unwrap();
    let ins = p.runs.first().unwrap();
    let del = p.runs.last().unwrap();
    [
        ins.props.ins,
        del.props.del,
        ins.props.fmt_change.as_ref().map(|c| c.rev),
        p.mark.ins,
        p.props.num_change.as_ref().map(|c| c.rev),
        p.props.fmt_change.as_ref().map(|c| c.rev),
        t.props.fmt_change.as_ref().map(|c| c.rev),
    ]
    .iter()
    .map(|r| r.and_then(|r| d.revisions.get(r as usize)).map(|r| (r.kind, r.author.clone())))
    .collect()
}

#[test]
fn a_tracked_change_keeps_its_author() {
    use RevisionKind::{Delete, Insert};
    let want = [Insert, Delete, Insert, Insert, Insert, Insert, Insert].map(|k| Some((k, "Ann".to_string()))).to_vec();
    let mut b = doc_of(vec![Block::Para(plain("B")), Block::Para(plain(""))]);
    assert_eq!(changes(&paste_into(revision_doc("Ann"), b.clone()).doc), want);
    b.revisions = vec![Revision::new(Delete, "Bob", ""), Revision::new(Insert, "Bob", ""), Revision::new(Delete, "Bob", "")];
    let s = paste_into(revision_doc("Ann"), b);
    assert_eq!(changes(&s.doc), want);
    assert!(s.doc.revisions[..3].iter().all(|r| r.author == "Bob"));
}

/// Half a move is no move: its name may be another move's here.
#[test]
fn the_end_of_a_move_is_an_insertion_in_another_document() {
    let named = |author: &str| {
        let mut d = revision_doc(author);
        d.revisions.iter_mut().for_each(|r| r.move_name = Some("move1".into()));
        d
    };
    let s = paste_into(named("Ann"), named("Bob"));
    let moves: Vec<(&str, bool)> = s.doc.revisions.iter().map(|r| (r.author.as_str(), r.move_name.is_some())).collect();
    assert_eq!(moves, [("Bob", true), ("Bob", true), ("Bob", true), ("Ann", false), ("Ann", false), ("Ann", false)]);
}

/// Pasted with Track Changes on: this author's insertion, and what the source had deleted stays
/// deleted by who deleted it.
#[test]
fn a_tracked_paste_keeps_who_deleted_the_text() {
    let mut b = doc_of(vec![Block::Para(plain("B")), Block::Para(plain(""))]);
    b.settings.track_changes = true;
    b.revisions = vec![Revision::new(RevisionKind::Insert, "Bob", ""); 2];
    let s = paste_into(revision_doc("Ann"), b);
    let p = para_with(&s.doc, "added");
    let who = |r: Option<u32>| r.and_then(|r| s.doc.revisions.get(r as usize)).map(|r| r.author.clone());
    assert_eq!(who(p.runs.last().unwrap().props.del).as_deref(), Some("Ann"));
    assert_eq!(who(p.runs.first().unwrap().props.ins), Some(s.author.clone()));
}

// ---- what else names something of its document ----

#[test]
fn a_section_break_never_shows_a_story_that_is_not_a_header() {
    let mut a = Document::new();
    let id = a.add_part(PartKind::Header, vec![para_block(plain("header of A"))]);
    let mut p = plain("first");
    p.section =
        Some(Box::new(SectionProps { headers: HeaderSet { default: Some(id), ..Default::default() }, margin_left: 99.0, ..Default::default() }));
    a.body = vec![para_block(plain("before")), para_block(p), para_block(plain("second"))];
    let mut b = note_doc(NoteKind::Footnote, "a note of B");
    b.body.push(para_block(plain("")));
    let s = paste_into(a, b);
    let sect = paras(&s.doc).into_iter().find_map(|p| p.section).expect("the break is pasted");
    assert_eq!(sect.margin_left, 99.0);
    assert_eq!(sect.headers, HeaderSet::default(), "it follows the section before, as text from a file does");
}

#[test]
fn a_connector_stays_glued_to_the_shapes_copied_with_it() {
    let glued = |tail: &str| {
        let shape_id = |id| ShapeExtra { id, ..Default::default() };
        let end = |id| Some(ConnEnd { id, site: 0 });
        let mut p = with_object(tail, shape(None, shape_id(7)), "");
        let line = ShapeExtra { start: end(7), end: end(9), ..Default::default() };
        p.insert_object(p.len(), group(shape(None, line)), &CharProps::default()).unwrap();
        doc_of(vec![Block::Para(p)])
    };
    let s = paste_into(glued("a"), glued("b"));
    let ids: Vec<(u32, Option<u32>, Option<u32>)> = objects(&s.doc, StoryRef::Body)
        .iter()
        .filter_map(|o| match o {
            InlineObject::Shape { extra, .. } => Some((extra.id, extra.start.map(|e| e.id), extra.end.map(|e| e.id))),
            _ => None,
        })
        .collect();
    let new = ids[2].0;
    assert_ne!(new, 7, "the shape of the other document keeps its number");
    // 9 is no shape that was copied: that end is loose.
    assert_eq!(ids, vec![(7, None, None), (0, Some(7), Some(9)), (new, None, None), (0, Some(new), None)]);
}

#[test]
fn an_editable_range_does_not_join_one_of_the_other_document() {
    let ranged = |text: &str| {
        let mut p = with_object("", InlineObject::PermStart { id: 1, group: "everyone".into(), editor: String::new() }, text);
        p.insert_object(p.len(), InlineObject::PermEnd { id: 1 }, &CharProps::default()).unwrap();
        doc_of(vec![Block::Para(p)])
    };
    let s = paste_into(ranged("a"), ranged("b"));
    let ids: Vec<u32> = objects(&s.doc, StoryRef::Body)
        .iter()
        .filter_map(|o| match o {
            InlineObject::PermStart { id, .. } | InlineObject::PermEnd { id } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!((ids[0], ids[1]), (1, 1));
    assert!(ids[2] == ids[3] && ids[2] != 1, "{ids:?}");
}

#[test]
fn a_citation_brings_its_source() {
    let cited = |title: &str| {
        let field = InlineObject::Field {
            instr: "CITATION Smi20 \\p 7".into(),
            result: format!("({title})"),
            locked: false,
            dirty: false,
            code: false,
            form: String::new(),
        };
        let mut d = doc_of(vec![Block::Para(with_object("x", field, "y"))]);
        d.sources.push(Source { tag: "Smi20".into(), title: title.into(), ..Default::default() });
        d.sources.push(Source { tag: "Not20".into(), title: "not cited".into(), ..Default::default() });
        d
    };
    let titles = |d: &Document| -> Vec<Option<String>> {
        objects(d, StoryRef::Body)
            .iter()
            .filter_map(|o| match o {
                InlineObject::Field { instr, .. } => {
                    assert!(instr.ends_with(" \\p 7"), "{instr}");
                    let tag = instr.split(' ').nth(1).unwrap();
                    Some(d.sources.iter().find(|s| s.tag == tag).map(|s| s.title.clone()))
                }
                _ => None,
            })
            .collect()
    };
    let s = paste_into(cited("A"), doc_of(vec![Block::Para(plain("B"))]));
    assert_eq!(titles(&s.doc), vec![Some("A".to_string())]);
    assert_eq!(s.doc.sources.len(), 1, "only the source cited");
    let s = paste_into(cited("A"), cited("B"));
    assert_eq!(titles(&s.doc), vec![Some("B".to_string()), Some("A".to_string())]);
    let s = paste_into(cited("A"), cited("A"));
    assert_eq!(s.doc.sources.len(), 2, "the same source is one source");
}

// ---- back in the same document, after what the copy used is gone ----

/// Copy all of `d`, empty it with `gone`, paste.
fn gone_and_back(d: Document, gone: fn(&mut Document)) -> Document {
    let mut s = Session::new(d);
    select_all(&mut s);
    run(&mut s, "edit.copy", json!({}));
    gone(&mut s.doc);
    s.doc.body = vec![para_block(plain(""))];
    caret_to_end(&mut s);
    run(&mut s, "edit.paste", json!({}));
    s.doc.clone()
}

/// A comment of `author` on a word of its own, its text "`author` said".
fn commented(d: &mut Document, id: u32, parent: Option<u32>, author: &str) {
    let part = d.add_part(PartKind::Comment, vec![para_block(plain(&format!("{author} said")))]);
    let date = format!("2026-01-01T00:00:0{}Z", author.len());
    d.comments.insert(id, Comment { author: author.into(), date, parent, part, ..Default::default() });
    let mut p = with_object("", InlineObject::CommentStart { id }, author);
    p.insert_object(p.len(), InlineObject::CommentEnd { id }, &CharProps::default()).unwrap();
    d.body.push(para_block(p));
}

/// What the comment at each mark says, and whom it answers, in the order of the text.
pub(super) fn comments_shown(d: &Document) -> Vec<(String, Option<String>)> {
    objects(d, StoryRef::Body)
        .iter()
        .filter_map(|o| match o {
            InlineObject::CommentStart { id } => d.comments.get(id),
            _ => None,
        })
        .map(|c| (d.plain_text(StoryRef::Part(c.part)), c.parent.and_then(|p| d.comments.get(&p)).map(|p| p.author.clone())))
        .collect()
}

/// Two of a kind that come back stay two, whatever their numbers: the number the first one gets
/// here may be the one the second had.
#[test]
fn two_of_a_kind_come_back_as_two() {
    let clear = |d: &mut Document| {
        d.comments.clear();
        d.parts.clear();
        d.revisions.clear();
        d.numbering = Default::default();
        d.media.clear();
        d.sources.clear();
    };
    for (x, y) in [(0, 1), (1, 0), (1, 2), (2, 1)] {
        for (reply, same_hand) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut d = Document::new();
            d.body.clear();
            commented(&mut d, x, None, "Ann");
            commented(&mut d, y, reply.then_some(x), "Robert");
            if same_hand {
                d.comments.values_mut().for_each(|c| (c.author, c.date) = ("Ann".into(), "2026-01-01T00:00:00Z".into()));
            }
            d.body.push(para_block(plain("")));
            let back = gone_and_back(d.clone(), clear);
            assert_eq!(comments_shown(&back), comments_shown(&d), "comments {x}, {y}, reply: {reply}, one author: {same_hand}");
            assert_eq!(back.comments.len(), 2);
        }

        // Revisions: the first in the text is number x.
        let mut d = Document::new();
        d.revisions = vec![Revision::default(); 3];
        d.revisions[x as usize] = Revision::new(RevisionKind::Delete, "Robert", "2026-01-02T00:00:00Z");
        d.revisions[y as usize] = Revision::new(RevisionKind::Insert, "Ann", "2026-01-01T00:00:00Z");
        let mut p = plain("");
        p.insert_text(0, "removed", &CharProps { del: Some(x), ..Default::default() }).unwrap();
        p.insert_text(7, "added", &CharProps { ins: Some(y), ..Default::default() }).unwrap();
        d.body = vec![para_block(p), para_block(plain(""))];
        let back = gone_and_back(d, clear);
        let p = para_with(&back, "added");
        let who = |r: Option<u32>| r.and_then(|r| back.revisions.get(r as usize)).map(|r| (r.kind, r.author.as_str()));
        assert_eq!(who(p.runs[0].props.del), Some((RevisionKind::Delete, "Robert")), "revisions {x}, {y}");
        assert_eq!(who(p.runs[1].props.ins), Some((RevisionKind::Insert, "Ann")), "revisions {x}, {y}");

        let mut d = Document::new();
        d.revisions = vec![Revision::new(RevisionKind::Insert, "Ann", "2026-01-01T00:00:00Z"); 2];
        let mut p = plain("");
        for (text, rev) in [("one", x), ("two", y)] {
            p.insert_text(p.len(), text, &CharProps { ins: Some(rev.min(1)), bold: Some(text == "one"), ..Default::default() }).unwrap();
        }
        d.body = vec![para_block(p), para_block(plain(""))];
        assert_eq!(gone_and_back(d, clear).revisions.len(), if x + y == 1 { 2 } else { 1 }, "alike, {x}, {y}");

        // Notes and lists have no number 0.
        let (x, y) = (x + 1, y + 1);
        let mut d = Document::new();
        d.body.clear();
        for (id, text) in [(x, "one"), (y, "two")] {
            let note = note_doc(NoteKind::Footnote, text);
            d.parts.insert(id, note.parts.values().next().unwrap().clone());
            let mark = InlineObject::NoteRef { kind: NoteKind::Footnote, id, custom: String::new() };
            d.body.push(para_block(with_object("x", mark, "y")));
        }
        let back = gone_and_back(d.clone(), clear);
        assert_eq!(notes(&back), notes(&d), "notes {x}, {y}");

        let mut d = Document::new();
        for (id, kind) in [(x, ListKind::BulletChar('★')), (y, ListKind::Numbered)] {
            let one = list_doc("", kind).numbering;
            d.numbering.abstracts.push(localwriter_doc::numbering::AbstractNum { id, ..one.abstracts[0].clone() });
            d.numbering.nums.push(localwriter_doc::numbering::Num { id, abstract_id: id, ..one.nums[0].clone() });
        }
        d.body = vec![para_block(listed("starred", x)), para_block(listed("numbered", y)), para_block(plain(""))];
        let back = gone_and_back(d, clear);
        assert_eq!((label(&back, "starred").as_deref(), label(&back, "numbered").as_deref()), (Some("★"), Some("%1.")), "lists {x}, {y}");

        let mut d = Document::new();
        d.body.clear();
        for (key, shade) in [(x, 10), (y, 90)] {
            d.media.insert(format!("image{key}.png"), Arc::new(png(shade)));
            d.body.push(para_block(with_object("x", picture(&format!("image{key}.png")), "y")));
        }
        assert_eq!(shown(&gone_and_back(d, clear)), vec![Some(10), Some(90)], "pictures {x}, {y}");

        let mut d = Document::new();
        d.body.clear();
        for tag in [format!("Smi{x}"), format!("Smi{y}")] {
            let instr = format!("CITATION {tag}");
            let cite = InlineObject::Field { instr, result: String::new(), locked: false, dirty: false, code: false, form: String::new() };
            d.body.push(para_block(with_object("x", cite, "y")));
            d.sources.push(Source { title: format!("about {tag}"), tag, ..Default::default() });
        }
        assert_eq!(gone_and_back(d.clone(), clear).sources, d.sources, "sources {x}, {y}");
    }
}

/// An answer has no mark of its own in the text: deleted with what it answers, it comes back with
/// it, under whatever number is free by then.
#[test]
fn an_answer_without_a_mark_comes_back_with_its_comment() {
    for number_taken in [false, true] {
        let mut s = Session::new(comment_doc("Ann"));
        s.doc.body.push(para_block(plain("")));
        select_all(&mut s);
        run(&mut s, "edit.copy", json!({}));
        s.doc.comments.clear();
        s.doc.parts.clear();
        s.doc.body = vec![para_block(plain(""))];
        if number_taken {
            commented(&mut s.doc, 2, None, "Bob");
            s.doc.body.push(para_block(plain("")));
        }
        caret_to_end(&mut s);
        run(&mut s, "edit.paste", json!({}));
        let root = objects(&s.doc, StoryRef::Body)
            .into_iter()
            .filter_map(|o| match o {
                InlineObject::CommentStart { id } => Some(id),
                _ => None,
            })
            .next_back()
            .unwrap();
        let text = |c: &Comment| s.doc.plain_text(StoryRef::Part(c.part));
        assert_eq!(text(&s.doc.comments[&root]), "Ann 1", "number taken: {number_taken}");
        let answers: Vec<String> = s.doc.comments.values().filter(|c| c.parent == Some(root)).map(text).collect();
        assert_eq!(answers, ["Ann 2"], "number taken: {number_taken}");
        assert_eq!(s.doc.comments.len(), if number_taken { 3 } else { 2 });
    }
}

/// What was named and never there isn't found in something that came back: a picture with no
/// bytes, the mark of a note or comment without one, a header taken out.
#[test]
fn what_was_never_there_is_not_found_in_what_comes_back() {
    for blank_first in [false, true] {
        let mut d = Document::new();
        d.media.insert("old.png".into(), Arc::new(png(10)));
        let note = d.add_part(PartKind::Footnote, vec![para_block(plain("a note"))]);
        let mark = |id| InlineObject::NoteRef { kind: NoteKind::Footnote, id, custom: String::new() };
        let mut body = vec![para_block(with_object("x", picture("old.png"), "y")), para_block(with_object("x", mark(note), "y"))];
        // The names the two get when they come back.
        let mut nobody = with_object("", InlineObject::CommentStart { id: 1 }, "nobody's");
        nobody.insert_object(nobody.len(), InlineObject::CommentEnd { id: 1 }, &CharProps::default()).unwrap();
        let blank = [para_block(with_object("x", picture("image1.png"), "y")), para_block(with_object("x", mark(2), "y")), para_block(nobody)];
        commented(&mut d, 5, None, "Ann");
        body.append(&mut d.body);
        body.splice(if blank_first { 0..0 } else { body.len()..body.len() }, blank);
        d.body = body;
        let mut last = plain("end");
        last.section = Some(Box::new(SectionProps { headers: HeaderSet { default: Some(2), ..Default::default() }, ..Default::default() }));
        d.body.push(para_block(last));
        d.body.push(para_block(plain("")));
        let back = gone_and_back(d, |d| {
            d.media.clear();
            d.parts.clear();
            d.comments.clear();
            d.add_part(PartKind::Footer, Vec::new());
        });
        assert_eq!(comments_shown(&back), vec![("Ann said".to_string(), None)], "blank first: {blank_first}");
        assert_eq!(shown(&back), vec![Some(10)], "blank first: {blank_first}");
        assert_eq!(notes(&back), vec![(Some(PartKind::Footnote), "a note".to_string())], "blank first: {blank_first}");
        let headers: Vec<_> = paras(&back).iter().filter_map(|p| p.section.as_ref().and_then(|s| s.headers.default)).collect();
        assert!(headers.is_empty(), "{headers:?}");
    }
}

/// Undone after the copy, and its number used for something else: the paste brings its own. What
/// was only edited since is still the same.
#[test]
fn a_number_used_again_is_not_the_one_copied() {
    let mut d = Document::new();
    d.body.clear();
    commented(&mut d, 1, None, "Ann");
    d.revisions.push(Revision::new(RevisionKind::Insert, "Ann", "2026-01-01T00:00:00Z"));
    if let Block::Para(p) = Arc::make_mut(&mut d.body[0]) {
        p.runs.iter_mut().for_each(|r| r.props.ins = Some(0));
    }
    d.body.push(para_block(plain("")));

    // Edited: a word more in the comment, the change now one end of a move.
    let mut s = Session::new(d);
    select_all(&mut s);
    run(&mut s, "edit.copy", json!({}));
    let part = s.doc.comments[&1].part;
    s.doc.parts.get_mut(&part).unwrap().blocks = vec![para_block(plain("Ann thought again"))];
    s.doc.revisions[0].move_name = Some("move1".into());
    caret_to_end(&mut s);
    run(&mut s, "edit.paste", json!({}));
    assert_eq!((s.doc.comments.len(), s.doc.revisions.len()), (1, 1));
    assert_eq!(comments_shown(&s.doc), vec![("Ann thought again".to_string(), None); 2]);

    // The number of a comment used again, and of a change: each on its own.
    let first = s.doc.comments[&1].date.clone();
    for (author, date) in [("Bob", first.as_str()), ("Ann", "2026-01-01T00:00:09Z")] {
        let mut s = Session::new(s.doc.clone());
        s.doc.body.truncate(1);
        s.doc.body.push(para_block(plain("")));
        select_all(&mut s);
        run(&mut s, "edit.copy", json!({}));
        let c = s.doc.comments.get_mut(&1).unwrap();
        (c.author, c.date) = (author.into(), date.into());
        let part = c.part;
        s.doc.parts.get_mut(&part).unwrap().blocks = vec![para_block(plain("another"))];
        caret_to_end(&mut s);
        run(&mut s, "edit.paste", json!({}));
        let said: Vec<String> = comments_shown(&s.doc).into_iter().map(|c| c.0).collect();
        assert_eq!(said, ["another", "Ann thought again"], "{author} {date}");
    }
    for (kind, author, date) in [
        (RevisionKind::Delete, "Ann", "2026-01-01T00:00:00Z"),
        (RevisionKind::Insert, "Bob", "2026-01-01T00:00:00Z"),
        (RevisionKind::Insert, "Ann", "2026-01-01T00:00:09Z"),
    ] {
        let mut s = Session::new(s.doc.clone());
        s.doc.body.truncate(1);
        s.doc.body.push(para_block(plain("")));
        select_all(&mut s);
        run(&mut s, "edit.copy", json!({}));
        s.doc.revisions[0] = Revision::new(kind, author, date);
        caret_to_end(&mut s);
        run(&mut s, "edit.paste", json!({}));
        let pasted = paras(&s.doc).into_iter().rfind(|p| p.text.contains("Ann")).unwrap();
        let change = &s.doc.revisions[pasted.runs[0].props.ins.unwrap() as usize];
        assert_eq!((change.kind, change.author.as_str(), change.date.as_str()), (RevisionKind::Insert, "Ann", "2026-01-01T00:00:00Z"));
    }

    // A note that comes back, and the text box in it, whose number is another box's by now.
    let boxed = |text: &str| vec![para_block(plain(text))];
    let mut d = Document::new();
    let story = d.add_part(PartKind::TextBox, boxed("in the note"));
    let note = d.add_part(PartKind::Footnote, vec![para_block(with_object("x", shape(Some(story), Default::default()), "y"))]);
    d.body = vec![para_block(with_object("x", InlineObject::NoteRef { kind: NoteKind::Footnote, id: note, custom: String::new() }, "y"))];
    let back = gone_and_back(d, |d| {
        d.parts.pop_last();
        d.parts.values_mut().for_each(|p| p.blocks = vec![para_block(plain("another"))]);
    });
    let shown = objects(&back, StoryRef::Body).iter().find_map(|o| match o {
        InlineObject::Shape { story, .. } => *story,
        _ => None,
    });
    assert_eq!(back.plain_text(StoryRef::Part(shown.unwrap())), "in the note");
}

/// A source that had to take another tag is found again by the next paste.
#[test]
fn a_source_is_brought_once() {
    let cited = |tag: &str, title: &str| {
        let instr = format!("CITATION {tag}");
        let cite = InlineObject::Field { instr, result: String::new(), locked: false, dirty: false, code: false, form: String::new() };
        let mut d = doc_of(vec![Block::Para(with_object("x", cite, "y"))]);
        d.sources.push(Source { tag: tag.into(), title: title.into(), ..Default::default() });
        d
    };
    // (the tag here, its title) → the tags afterwards.
    for (theirs, title, want) in [("Smi20", "B", vec!["Smi20", "Smi201"]), ("Jon19", "A", vec!["Jon19"])] {
        let mut s = Session::new(cited("Smi20", "A"));
        select_all(&mut s);
        run(&mut s, "edit.copy", json!({}));
        s.set_document(cited(theirs, title));
        for _ in 0..3 {
            caret_to_end(&mut s);
            run(&mut s, "edit.paste", json!({}));
        }
        assert_eq!(s.doc.sources.iter().map(|s| s.tag.as_str()).collect::<Vec<_>>(), want);
        let last = format!("CITATION {}", want.last().unwrap());
        let codes: Vec<String> = objects(&s.doc, StoryRef::Body)
            .into_iter()
            .filter_map(|o| match o {
                InlineObject::Field { instr, .. } => Some(instr),
                _ => None,
            })
            .collect();
        assert_eq!(codes[1..], [last.clone(), last.clone(), last], "{theirs}");
    }
}

/// Part of the text a comment is on: in another document the comment stays behind, with what was
/// said in it. In the same one its mark goes on naming it.
#[test]
fn part_of_a_comment_does_not_take_it_along() {
    let marks = |d: &Document| {
        objects(d, StoryRef::Body).iter().filter(|o| matches!(o, InlineObject::CommentStart { .. } | InlineObject::CommentEnd { .. })).count()
    };
    let mut a = Document::new();
    a.body.clear();
    commented(&mut a, 1, None, "Ann");
    let len = OBJ.len_utf8();
    let (start, end) = (Pos::body(0, 0), a.end_of(StoryRef::Body));
    let first_half = (start.clone(), Pos::body(0, len + 1));
    let second_half = (Pos::body(0, len + 1), end.clone());
    type Step = fn(&mut Session);
    let ports: [(&str, Step, Step); 3] = [
        ("Paste", |s| drop(run(s, "edit.copy", json!({}))), |s| drop(run(s, "edit.paste", json!({})))),
        ("Clipboard pane", |s| drop(run(s, "edit.copy", json!({}))), |s| drop(run(s, "edit.pasteClipboardItem", json!({"index": 0})))),
        ("AutoText", |s| drop(run(s, "insert.autoText", json!({"save": "p"}))), |s| drop(run(s, "insert.autoText", json!({"insert": "p"})))),
    ];
    for (port, take, put) in ports {
        for (half, text) in [(&first_half, "A"), (&second_half, "nn")] {
            let mut s = Session::new(a.clone());
            s.sel = Selection { anchor: half.0.clone(), focus: half.1.clone() };
            take(&mut s);
            let kept = s.clipboard.iter().chain(s.building_blocks.values()).map(|f| serde_json::to_string(f).unwrap()).collect::<String>();
            assert!(kept.contains(text) && !kept.contains("Ann said"), "{port}: what was said isn't kept with the copy");
            caret_to_end(&mut s);
            let before = s.doc.clone();
            put(&mut s);
            assert_eq!((marks(&s.doc), &s.doc.comments), (3, &before.comments), "{port}: the same document");
            s.set_document(doc_of(vec![Block::Para(plain("B"))]));
            caret_to_end(&mut s);
            put(&mut s);
            assert_eq!(s.doc.plain_text(StoryRef::Body), format!("B{text}"), "{port}");
            assert!(marks(&s.doc) == 0 && s.doc.comments.is_empty() && s.doc.parts.is_empty(), "{port}, {text}");
        }
    }

    // The Spike with the whole and a half: the whole goes.
    let mut s = Session::new(a);
    for (from, to) in [(start, end), first_half] {
        s.undo();
        s.sel = Selection { anchor: from, focus: to };
        run(&mut s, "edit.spike", json!({}));
    }
    s.set_document(doc_of(vec![Block::Para(plain("B"))]));
    caret_to_end(&mut s);
    run(&mut s, "edit.insertSpike", json!({}));
    assert_eq!((marks(&s.doc), comments_shown(&s.doc)), (2, vec![("Ann said".to_string(), None)]));
}

/// A comment on a point of the text (`w:commentReference` alone, as other programs write it) has
/// one mark, and the copy with it has the whole comment.
#[test]
fn a_comment_on_a_point_goes_with_the_copy() {
    let point = |author: &str| {
        let mut d = comment_doc(author);
        d.body = vec![para_block(with_object("before", InlineObject::CommentEnd { id: 1 }, "after"))];
        d
    };
    let said = |d: &Document| -> Vec<String> {
        objects(d, StoryRef::Body)
            .iter()
            .filter_map(|o| match o {
                InlineObject::CommentEnd { id } => d.comments.get(id).map(|c| d.plain_text(StoryRef::Part(c.part)).trim().to_string()),
                _ => None,
            })
            .collect()
    };
    let s = paste_into(point("Ann"), doc_of(vec![Block::Para(plain("B"))]));
    assert_eq!((said(&s.doc), s.doc.comments.len()), (vec!["Ann 1".to_string()], 2), "with its reply");
    assert_eq!(said(&reopened(&s.doc)), ["Ann 1"]);
    for theirs in [point("Bob"), comment_doc("Bob")] {
        let s = paste_into(point("Ann"), theirs);
        assert_eq!((said(&s.doc), s.doc.comments.len()), (vec!["Bob 1".to_string(), "Ann 1".to_string()], 4));
    }

    // Two documents in one Spike.
    let mut s = Session::new(point("Ann"));
    select_all(&mut s);
    run(&mut s, "edit.spike", json!({}));
    s.set_document(point("Bob"));
    select_all(&mut s);
    run(&mut s, "edit.spike", json!({}));
    s.set_document(doc_of(vec![Block::Para(plain("B"))]));
    caret_to_end(&mut s);
    run(&mut s, "edit.insertSpike", json!({}));
    assert_eq!((said(&s.doc), s.doc.comments.len()), (vec!["Ann 1".to_string(), "Bob 1".to_string()], 4));
}

/// Only pictures without bytes: nothing goes in, and what was selected stays.
#[test]
fn a_paste_with_nothing_left_keeps_the_selection() {
    type Step = fn(&mut Session);
    let copy: Step = |s| drop(run(s, "edit.copy", json!({})));
    let ports: [(&str, Step, Step); 4] = [
        ("Paste", copy, |s| drop(run(s, "edit.paste", json!({})))),
        ("Merge Formatting", copy, |s| drop(run(s, "edit.pasteMerge", json!({})))),
        ("Paste Special", copy, |s| drop(run(s, "edit.pasteSpecial", json!({"as": "formatted"})))),
        ("AutoText", |s| drop(run(s, "insert.autoText", json!({"save": "p"}))), |s| drop(run(s, "insert.autoText", json!({"insert": "p"})))),
    ];
    for (port, take, put) in ports {
        for text in ["", "a word"] {
            let mut a = doc_of(vec![Block::Para(with_object(text, picture(KEY), ""))]);
            a.media.clear();
            let mut s = Session::new(a);
            select_all(&mut s);
            take(&mut s);
            s.set_document(doc_of(vec![Block::Para(plain("keep this"))]));
            select_all(&mut s);
            let (before, undo) = (s.doc.clone(), s.undo_depth());
            put(&mut s);
            assert_eq!(s.status, "A picture was not pasted: the copy does not have its image.", "{port}");
            if text.is_empty() {
                assert!(s.doc == before && s.undo_depth() == undo && !s.sel.is_collapsed(), "{port}");
            } else {
                assert_eq!(s.doc.plain_text(StoryRef::Body), text, "{port}: the rest takes the selection's place");
            }
        }
    }

    // Text from File.
    let mut a = doc_of(vec![Block::Para(with_object("", picture(KEY), ""))]);
    a.media.clear();
    let path = std::env::temp_dir().join(format!("localwriter-nothing-left-{}.json", std::process::id()));
    std::fs::write(&path, crate::io::save_bytes("x.json", &a).unwrap()).unwrap();
    let mut s = Session::new(doc_of(vec![Block::Para(plain("keep this"))]));
    select_all(&mut s);
    run(&mut s, "insert.textFromFile", json!({"path": path.to_string_lossy()}));
    std::fs::remove_file(&path).unwrap();
    assert_eq!(s.doc.plain_text(StoryRef::Body), "keep this");
}

/// The paragraph of a picture left out has a style and a list: with nothing pasted, they don't
/// come either.
#[test]
fn a_paste_with_nothing_left_brings_nothing() {
    let mut a = styled_doc(20.0);
    let num = a.numbering.nums[0].id;
    let mut p = with_object("", picture(KEY), "").styled("Mine");
    p.props.numbering = Some(NumRef { num, level: 0 });
    a.body = vec![para_block(p)];
    let path = std::env::temp_dir().join(format!("localwriter-nothing-brought-{}.json", std::process::id()));
    std::fs::write(&path, crate::io::save_bytes("x.json", &a).unwrap()).unwrap();
    let file = json!({"path": path.to_string_lossy()});
    for (id, v) in [("edit.paste", json!({})), ("edit.pasteSpecial", json!({"as": "formatted"})), ("insert.textFromFile", file)] {
        let mut s = Session::new(a.clone());
        select_all(&mut s);
        run(&mut s, "edit.copy", json!({}));
        s.set_document(doc_of(vec![Block::Para(plain("keep this"))]));
        caret_to_end(&mut s);
        let (before, undo) = (s.doc.clone(), s.undo_depth());
        run(&mut s, id, v);
        assert_eq!(s.status, "A picture was not pasted: the copy does not have its image.", "{id}");
        assert!(s.doc.styles == before.styles && s.doc.numbering == before.numbering, "{id}: a style or a list of what was left out");
        assert!(s.doc == before && s.undo_depth() == undo, "{id}");
    }
    std::fs::remove_file(&path).unwrap();
}

/// A document with one of each of the things above.
pub(super) fn rich_doc(name: &str, shade: u8) -> Document {
    let mut d = embedded_doc(false, name);
    d.media.insert(KEY.into(), Arc::new(png(shade)));
    let num = d.numbering.add_list(ListKind::BulletChar('★'));
    d.styles.upsert(style(&format!("Style{name}"), StyleKind::Paragraph, 20.0));
    let note = d.add_part(PartKind::Footnote, vec![para_block(plain(name))]);
    let part = d.add_part(PartKind::Comment, vec![para_block(plain(name))]);
    d.comments.insert(1, Comment { author: name.into(), part, ..Default::default() });
    d.revisions.push(Revision::new(RevisionKind::Insert, name, ""));
    d.sources.push(Source { tag: "Smi20".into(), title: name.into(), ..Default::default() });
    let mut p = listed(name, num).styled(&format!("Style{name}"));
    p.runs.iter_mut().for_each(|r| r.props.ins = Some(0));
    let cite =
        InlineObject::Field { instr: "CITATION Smi20".into(), result: name.into(), locked: false, dirty: false, code: false, form: String::new() };
    let note = InlineObject::NoteRef { kind: NoteKind::Footnote, id: note, custom: String::new() };
    for o in [picture(KEY), note, InlineObject::CommentStart { id: 1 }, InlineObject::CommentEnd { id: 1 }, cite] {
        p.insert_object(p.len(), o, &CharProps::default()).unwrap();
    }
    assert!(p.text.contains(OBJ));
    d.body.push(para_block(p));
    d.body.push(para_block(plain("")));
    d
}
