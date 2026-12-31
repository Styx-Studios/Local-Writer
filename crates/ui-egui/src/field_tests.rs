//! What is typed in the fields of the panes and of the ribbon ([`crate::field_drafts`]), and the keyboard that goes back to
//! them, in windows that draw as the system's do: a frame for the press of a button and another for its release.

use egui::{Key, Modifiers, ViewportId, accesskit::Role};
use localwriter_doc::para::OBJ;
use localwriter_doc::{Document, Pos, StoryRef};
use localwriter_engine::{Selection, Session};
use serde_json::json;

use super::tests::{
    CTRL, EVENTS, WIDTH, app, backend, button, click, docx_on_disk, field, focus, frame, frames, middle, press, prompt, strike, text, type_in,
};
use crate::field_drafts::Place;
use crate::{Services, WordApp};

const WINDOW: ViewportId = ViewportId::ROOT;

/// Where the pointer goes on the page.
#[derive(Clone, Copy, Debug)]
enum To {
    /// Where there is no text.
    Blank,
    Other,
    Home,
}

/// "First", a picture, and another one two lines below, the first of them selected with its Alt Text pane and Picture
/// Format, and nothing to save.
pub(super) fn two_pictures(ctx: &egui::Context, services: Services) -> (WordApp, [Pos; 2]) {
    WIDTH.set(2560.0);
    ctx.enable_accesskit();
    let mut png = Vec::new();
    image::RgbaImage::new(100, 50).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let picture = json!({"data": localwriter_engine::cmd::insert::base64_encode(&png)});
    let mut a = WordApp::new(Session::new(Document::new()), services);
    a.run("text.insert", json!({"text": "First"})).unwrap();
    let mut pictures = Vec::new();
    for after in ["\n\n", "\nLast"] {
        a.session.run("insert.picture", &picture).unwrap();
        let mut at = a.session.sel.focus.clone();
        at.off -= OBJ.len_utf8();
        assert!(a.session.doc.para_at(&at).unwrap().object_at(at.off).is_some());
        pictures.push(at);
        a.run("caret.docEnd", json!({})).unwrap();
        a.run("text.insert", json!({"text": after})).unwrap();
    }
    let pictures: [Pos; 2] = pictures.try_into().unwrap();
    select(&mut a, &pictures[0]);
    a.run("ui.tab", json!({"tab": "Picture Format"})).unwrap();
    a.session.view.alt_text_pane = true;
    focus(WINDOW);
    frames(ctx, &mut a, 4);
    a.session.dirty = false;
    frames(ctx, &mut a, 2);
    (a, pictures)
}

pub(super) fn select(a: &mut WordApp, picture: &Pos) {
    a.session.sel = Selection { anchor: picture.clone(), focus: Pos { off: picture.off + OBJ.len_utf8(), ..picture.clone() } };
}

fn selected(a: &WordApp) -> Option<Pos> {
    localwriter_engine::cmd::objects::selected(&a.session).map(|(pos, _)| pos)
}

pub(super) fn alt(a: &WordApp, picture: &Pos) -> String {
    a.session.doc.para_at(picture).and_then(|p| p.object_at(picture.off)).expect("the picture is there").alt_text().to_string()
}

pub(super) fn size(a: &WordApp, picture: &Pos) -> (f32, f32) {
    match a.session.doc.para_at(picture).and_then(|p| p.object_at(picture.off)) {
        Some(localwriter_doc::para::InlineObject::Image { w, h, .. }) => (*w, *h),
        _ => panic!("the picture is there"),
    }
}

/// Where the alternative text is typed: the ribbon's field, or the pane's.
pub(super) fn alt_field(pane: bool) -> egui::Pos2 {
    let role = if pane { Role::MultilineTextInput } else { Role::TextInput };
    middle(WINDOW, "field", |n| n.role() == role && (pane || n.placeholder() == Some("Alt text")))
}

fn place(a: &mut WordApp, to: To, pictures: &[Pos; 2]) -> egui::Pos2 {
    match to {
        To::Blank => {
            let (page, seen) = (a.canvas.page_rects[0], a.canvas.viewport.unwrap());
            egui::pos2(page.center().x, seen.max.y.min(page.max.y) - 60.0)
        }
        To::Other => {
            let here = a.session.sel.clone();
            a.session.sel = Selection::caret(Pos { off: pictures[1].off + OBJ.len_utf8(), ..pictures[1].clone() });
            let (caret, height) = crate::canvas::caret_screen(a).unwrap();
            a.session.sel = here;
            egui::pos2(caret.x - 20.0, caret.y + height / 2.0)
        }
        To::Home => middle(WINDOW, "Home", |n| n.role() == Role::Button && n.label() == Some("Home")),
    }
}

/// The description of a picture, typed in the pane or in the ribbon, goes to that picture as the person clicks the page,
/// another picture or a tab: one step to undo, the selection where the click put it.
#[test]
fn a_description_goes_to_its_picture_wherever_the_click_lands() {
    for pane in [false, true] {
        for to in [To::Blank, To::Other, To::Home] {
            let what = format!("pane {pane}, {to:?}");
            let ctx = backend();
            let (mut a, pictures) = two_pictures(&ctx, Services::default());
            let undo = a.session.undo_depth();
            click(&ctx, &mut a, WINDOW, alt_field(pane));
            type_in(&ctx, &mut a, WINDOW, "A blue square");
            assert_eq!((selected(&a).as_ref(), alt(&a, &pictures[0]).as_str()), (Some(&pictures[0]), ""), "{what}: it is still being typed");
            let pos = place(&mut a, to, &pictures);
            click(&ctx, &mut a, WINDOW, pos);
            frames(&ctx, &mut a, 2);
            let wanted = match to {
                To::Blank => None,
                To::Other => Some(&pictures[1]),
                To::Home => Some(&pictures[0]),
            };
            assert_eq!(selected(&a).as_ref(), wanted, "{what}");
            assert_eq!([alt(&a, &pictures[0]), alt(&a, &pictures[1])], ["A blue square", ""], "{what}");
            assert_eq!(a.session.undo_depth(), undo + 1, "{what}");
            assert!(a.session.dirty && a.window_title().contains('•'), "{what}: {}", a.window_title());
            assert!(!a.close_requested(), "{what}: it closed without a word");
            assert_eq!(prompt(&a), Some("saveChanges"), "{what}");
            a.run("ui.saveChanges", json!({"answer": "cancel"})).unwrap();
            a.run("edit.undo", json!({})).unwrap();
            assert_eq!(alt(&a, &pictures[0]), "", "{what}");
        }
    }
}

/// Ctrl+V in a field of a pane is the field's, whatever the clipboard has and however it comes: the document stays as it is.
#[test]
fn a_paste_in_a_field_does_not_change_the_document() {
    for pane in [false, true] {
        let ctx = backend();
        let picture = || Some(crate::paste_picture::ClipboardPicture::Pixels { width: 2, height: 2, rgba: vec![200; 16] });
        let (mut a, _) = two_pictures(&ctx, Services { clipboard_picture: Some(Box::new(picture)), ..Default::default() });
        let was = serde_json::to_string(&a.session.doc).unwrap();
        click(&ctx, &mut a, WINDOW, alt_field(pane));
        strike(&ctx, &mut a, WINDOW, CTRL, Key::V);
        let image = std::sync::Arc::new(egui::ColorImage::filled([2, 2], egui::Color32::RED));
        EVENTS.with(|e| e.borrow_mut().entry(WINDOW).or_default().push(egui::Event::PasteImage(image)));
        frames(&ctx, &mut a, 3);
        assert_eq!(serde_json::to_string(&a.session.doc).unwrap(), was, "pane {pane}");
    }
}

/// Something else is selected, and nothing has been drawn since: nothing that happens at that moment goes without the text,
/// and what moves the picture does not send it elsewhere.
#[test]
fn a_description_counts_before_its_field_is_seen_gone() {
    type Act = fn(&egui::Context, &mut WordApp);
    let asks: [(&str, Act); 2] = [
        ("the window's button", |_, a| assert!(!a.close_requested(), "it closed without a word")),
        ("Ctrl+W", |_, a| assert_eq!(a.run("file.close", json!({})).unwrap(), json!({"pending": "saveChanges"}))),
    ];
    let begun = |ctx: &egui::Context| {
        let (mut a, pictures) = two_pictures(ctx, Services::default());
        click(ctx, &mut a, WINDOW, alt_field(true));
        type_in(ctx, &mut a, WINDOW, "A blue square");
        a.session.run("caret.docEnd", &json!({})).unwrap();
        assert_eq!((selected(&a), alt(&a, &pictures[0]).as_str()), (None, ""));
        (a, pictures)
    };
    for (what, act) in asks {
        let ctx = backend();
        let (mut a, pictures) = begun(&ctx);
        assert!(a.has_unsaved_documents() && a.window_title().contains('•'), "{what}");
        assert!(crate::control::close_refused(&a, "file.close", &json!({})).is_some(), "{what}: an agent would close it");
        act(&ctx, &mut a);
        assert_eq!((prompt(&a), alt(&a, &pictures[0]).as_str()), (Some("saveChanges"), "A blue square"), "{what}");
    }

    let ctx = backend();
    let (mut a, pictures) = begun(&ctx);
    let path = docx_on_disk("description-saved", "x");
    a.run("file.save", json!({"path": path.to_string_lossy()})).unwrap();
    let saved = localwriter_engine::io::open_path(&path).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    assert_eq!(saved.para_at(&pictures[0]).unwrap().object_at(pictures[0].off).unwrap().alt_text(), "A blue square");
    assert!(!a.session.dirty);

    let ctx = backend();
    let (mut a, pictures) = begun(&ctx);
    let copies = a.save_for_session_end(std::time::Instant::now(), || {});
    assert_eq!((copies.missing, alt(&a, &pictures[0]).as_str()), (1, "A blue square"), "it is work to copy");

    let ctx = backend();
    let (mut a, pictures) = begun(&ctx);
    a.session.run("caret.docStart", &json!({})).unwrap();
    a.run("text.insert", json!({"text": "\n"})).unwrap();
    assert!(a.session.doc.para_at(&pictures[0]).and_then(|p| p.object_at(pictures[0].off)).is_none(), "it moved");
    let doc = &a.session.doc;
    let paragraphs = doc.para_paths(StoryRef::Body).into_iter().filter_map(|path| doc.para(StoryRef::Body, &path));
    let said: Vec<String> =
        paragraphs.flat_map(|p| p.object_offsets().into_iter().map(|off| p.object_at(off).unwrap().alt_text().to_string())).collect();
    assert_eq!(said, ["A blue square", ""]);
}

/// A size typed for a picture goes to it the same way; Esc leaves the picture as it is, and the arrow keys do not wait.
#[test]
fn a_size_goes_to_its_picture_wherever_the_click_lands() {
    let width = || field(WINDOW, Role::SpinButton, "W:");
    let k = crate::options::unit().pt_per_unit();
    for to in [To::Blank, To::Other, To::Home] {
        let ctx = backend();
        let (mut a, pictures) = two_pictures(&ctx, Services::default());
        let (undo, was) = (a.session.undo_depth(), size(&a, &pictures[0]));
        click(&ctx, &mut a, WINDOW, width());
        type_in(&ctx, &mut a, WINDOW, "2");
        assert_eq!(size(&a, &pictures[0]), was, "{to:?}: it is still being typed");
        let pos = place(&mut a, to, &pictures);
        click(&ctx, &mut a, WINDOW, pos);
        frames(&ctx, &mut a, 2);
        assert!((size(&a, &pictures[0]).0 - 2.0 * k).abs() < 0.01, "{to:?}: {:?}", size(&a, &pictures[0]));
        assert_eq!((size(&a, &pictures[1]), a.session.undo_depth()), (was, undo + 1), "{to:?}");
    }
    let ctx = backend();
    let (mut a, pictures) = two_pictures(&ctx, Services::default());
    let (undo, was) = (a.session.undo_depth(), size(&a, &pictures[0]));
    click(&ctx, &mut a, WINDOW, width());
    type_in(&ctx, &mut a, WINDOW, "2");
    press(&ctx, &mut a, WINDOW, Key::Escape);
    frames(&ctx, &mut a, 2);
    assert_eq!((size(&a, &pictures[0]), a.session.undo_depth()), (was, undo), "Esc");
    click(&ctx, &mut a, WINDOW, width());
    type_in(&ctx, &mut a, WINDOW, "2");
    strike(&ctx, &mut a, WINDOW, Modifiers::NONE, Key::ArrowUp);
    let stepped = size(&a, &pictures[0]);
    assert!(stepped.0 > 2.0 * k + 0.5, "a step of the arrow keys, at once: {stepped:?}");
    assert_eq!(a.session.undo_depth(), undo + 1, "one step to undo");
    let pos = place(&mut a, To::Blank, &pictures);
    click(&ctx, &mut a, WINDOW, pos);
    frames(&ctx, &mut a, 2);
    assert_eq!(size(&a, &pictures[0]), stepped, "what was typed before the step is over");
}

/// The title of a table, and the size of a cell, as the click takes the caret out of the table.
#[test]
fn what_is_typed_for_a_table_goes_to_it_as_the_caret_leaves() {
    for wide in [false, true] {
        let ctx = backend();
        WIDTH.set(2560.0);
        ctx.enable_accesskit();
        let mut a = app("First");
        a.run("text.insert", json!({"text": "\n"})).unwrap();
        a.run("insert.table", json!({"rows": 2, "cols": 2})).unwrap();
        a.session.view.alt_text_pane = true;
        a.run("ui.tab", json!({"tab": "Table Layout"})).unwrap();
        focus(WINDOW);
        frames(&ctx, &mut a, 4);
        let (table, _, _) = a.session.sel.focus.path.cell().unwrap();
        let k = crate::options::unit().pt_per_unit();
        let at = if wide { field(WINDOW, Role::SpinButton, "Width:") } else { field(WINDOW, Role::TextInput, "Title:") };
        click(&ctx, &mut a, WINDOW, at);
        type_in(&ctx, &mut a, WINDOW, if wide { "3" } else { "Prices" });
        let first = crate::canvas::page_to_screen(&mut a, 0, 300.0, 80.0).unwrap();
        click(&ctx, &mut a, WINDOW, first);
        frames(&ctx, &mut a, 2);
        assert!(a.session.sel.focus.path.cell().is_none(), "the caret is out of the table");
        let table = a.session.doc.table(StoryRef::Body, &table).unwrap();
        if wide {
            assert!(table.grid.iter().any(|w| (w - 3.0 * k).abs() < 0.5), "{:?}", table.grid);
        } else {
            assert_eq!(table.props.caption.as_deref(), Some("Prices"));
        }
    }
}

/// Esc in the description of a picture puts back the one it had, in the pane and in the ribbon, also when the document has
/// had part of the new one since the person paused.
#[test]
fn esc_in_a_description_puts_back_the_one_before() {
    for pane in [false, true] {
        for paused in [false, true] {
            let what = format!("pane {pane}, paused {paused}");
            let ctx = backend();
            let (mut a, pictures) = two_pictures(&ctx, Services::default());
            a.session.run("object.altText", &json!({"text": "A box"})).unwrap();
            a.session.dirty = false;
            frames(&ctx, &mut a, 2);
            let undo = a.session.undo_depth();
            click(&ctx, &mut a, WINDOW, alt_field(pane));
            strike(&ctx, &mut a, WINDOW, Modifiers::NONE, Key::End);
            type_in(&ctx, &mut a, WINDOW, " of ");
            if paused {
                a.pause_typing();
                frames(&ctx, &mut a, 2);
                assert_eq!((alt(&a, &pictures[0]).as_str(), a.session.dirty), ("A box of ", true), "{what}: a copy of the document has it");
                type_in(&ctx, &mut a, WINDOW, "tea");
                a.pause_typing();
                frames(&ctx, &mut a, 2);
                assert_eq!((alt(&a, &pictures[0]).as_str(), a.session.undo_depth()), ("A box of tea", undo + 1), "{what}: one step to undo");
            }
            press(&ctx, &mut a, WINDOW, Key::Escape);
            frames(&ctx, &mut a, 3);
            assert_eq!(alt(&a, &pictures[0]), "A box", "{what}");
            assert_eq!((a.session.undo_depth(), a.session.dirty), (undo, false), "{what}: as if nothing had been typed");
            assert_eq!(selected(&a).as_ref(), Some(&pictures[0]), "{what}");
        }
    }
    // The file has the text that Esc takes back: there is something to save.
    let ctx = backend();
    let (mut a, pictures) = two_pictures(&ctx, Services::default());
    click(&ctx, &mut a, WINDOW, alt_field(true));
    type_in(&ctx, &mut a, WINDOW, "tea");
    a.pause_typing();
    frames(&ctx, &mut a, 2);
    a.session.dirty = false;
    press(&ctx, &mut a, WINDOW, Key::Escape);
    assert_eq!((alt(&a, &pictures[0]).as_str(), a.session.dirty), ("", true));

    // Also with more typed after the save; and a document changed elsewhere meanwhile does not end the text.
    let ctx = backend();
    let (mut a, pictures) = two_pictures(&ctx, Services::default());
    click(&ctx, &mut a, WINDOW, alt_field(true));
    for typed in ["tea", " pot"] {
        type_in(&ctx, &mut a, WINDOW, typed);
        a.pause_typing();
        frames(&ctx, &mut a, 2);
        assert!(std::mem::take(&mut a.session.dirty), "{typed}");
    }
    a.session.dirty = true;
    assert_eq!(alt(&a, &pictures[0]), "tea pot");
    press(&ctx, &mut a, WINDOW, Key::Escape);
    assert_eq!((alt(&a, &pictures[0]).as_str(), a.session.dirty), ("", true));
}

/// A document that something else changes between two letters, after the first ones went in: the rest goes in too.
#[test]
fn a_description_goes_on_after_another_change() {
    let ctx = backend();
    let (mut a, pictures) = two_pictures(&ctx, Services::default());
    click(&ctx, &mut a, WINDOW, alt_field(true));
    type_in(&ctx, &mut a, WINDOW, "tea");
    a.execute("select.range", json!({"anchor": a.session.sel.anchor.clone(), "focus": a.session.sel.focus.clone()})).unwrap();
    a.session.touch();
    frames(&ctx, &mut a, 2);
    type_in(&ctx, &mut a, WINDOW, " pot");
    press(&ctx, &mut a, WINDOW, Key::Tab);
    frames(&ctx, &mut a, 2);
    assert_eq!(alt(&a, &pictures[0]), "tea pot", "{:?}", a.status_msg);
}

/// The descriptions of the objects of the document, in order.
pub(super) fn alts(a: &WordApp) -> Vec<String> {
    let doc = &a.session.doc;
    let paragraphs = doc.para_paths(StoryRef::Body).into_iter().filter_map(|path| doc.para(StoryRef::Body, &path));
    paragraphs.flat_map(|p| p.object_offsets().into_iter().map(|off| p.object_at(off).unwrap().alt_text().to_string())).collect()
}

/// Where the objects of the document are, in order.
fn objects(a: &WordApp) -> Vec<Pos> {
    let doc = &a.session.doc;
    let paragraphs = doc.para_paths(StoryRef::Body).into_iter().filter_map(|path| Some((path.clone(), doc.para(StoryRef::Body, &path)?)));
    paragraphs.flat_map(|(path, p)| p.object_offsets().into_iter().map(move |off| Pos::new(StoryRef::Body, path.clone(), off))).collect()
}

/// Enter at the start of the document: every object is one paragraph further down.
fn a_line_before(a: &mut WordApp) {
    a.session.run("caret.docStart", &json!({})).unwrap();
    a.run("text.newParagraph", json!({})).unwrap();
}

pub(super) fn toolbar(ctx: &egui::Context, command: &str) -> egui::Pos2 {
    ctx.read_response(crate::chrome::qat_button_id(command)).expect("the button is there").rect.center()
}

/// Two pictures, each alone in its paragraph, one right after the other, the first selected with its pane.
fn pictures_in_a_row(ctx: &egui::Context) -> (WordApp, [Pos; 2]) {
    let (mut a, _) = two_pictures(ctx, Services::default());
    a.session.run("select.all", &json!({})).unwrap();
    a.session.run("text.delete", &json!({})).unwrap();
    let mut png = Vec::new();
    image::RgbaImage::new(100, 50).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let data = localwriter_engine::cmd::insert::base64_encode(&png);
    for i in 0..2 {
        if i > 0 {
            a.session.run("text.newParagraph", &json!({})).unwrap();
        }
        a.session.run("insert.picture", &json!({"data": data})).unwrap();
        a.session.run("caret.docEnd", &json!({})).unwrap();
    }
    a.session.reset_history();
    let pictures = objects(&a);
    assert_eq!(pictures, [Pos::body(0, 0), Pos::body(1, 0)]);
    (a, pictures.try_into().unwrap())
}

/// Undo clicked with a text still in its field takes that text back, and nothing else: not what was done before it, whose
/// undoing would move the pictures under it.
#[test]
fn undo_takes_back_what_is_in_the_field() {
    // Something was written after the picture was put there; and a line was put before two pictures in a row.
    for (what, at_start) in [("a paragraph", false), ("a line before", true)] {
        for number in [false, true] {
            let what = format!("{what}, number {number}");
            let ctx = backend();
            let (mut a, pictures) = pictures_in_a_row(&ctx);
            if at_start {
                a_line_before(&mut a);
            } else {
                a.run("text.insert", json!({"text": "Written"})).unwrap();
            }
            let picture = if at_start { pictures[1].clone() } else { pictures[0].clone() };
            let (there, written, was) = (objects(&a), text(&a), size(&a, &picture));
            select(&mut a, &picture);
            frames(&ctx, &mut a, 4);
            let field = if number { field(WINDOW, Role::SpinButton, "W:") } else { alt_field(true) };
            click(&ctx, &mut a, WINDOW, field);
            type_in(&ctx, &mut a, WINDOW, "2");
            click(&ctx, &mut a, WINDOW, toolbar(&ctx, "edit.undo"));
            frames(&ctx, &mut a, 3);
            assert_eq!((alts(&a), size(&a, &picture)), (vec![String::new(); 2], was), "{what}: Undo");
            assert_eq!((objects(&a), text(&a)), (there.clone(), written.clone()), "{what}: Undo took more than the text");
            click(&ctx, &mut a, WINDOW, toolbar(&ctx, "edit.redo"));
            frames(&ctx, &mut a, 3);
            let given = if number { size(&a, &picture) != was } else { alt(&a, &picture) == "2" };
            assert!(given && objects(&a) == there, "{what}: Redo, {:?} {:?}", alts(&a), size(&a, &picture));
            click(&ctx, &mut a, WINDOW, toolbar(&ctx, "edit.undo"));
            click(&ctx, &mut a, WINDOW, toolbar(&ctx, "edit.undo"));
            frames(&ctx, &mut a, 3);
            assert_eq!((alts(&a), a.session.undo_depth()), (vec![String::new(); 2], 0), "{what}: the step before");
            assert_eq!(objects(&a), pictures, "{what}: both are where they were");
            assert!(!text(&a).contains("Written"), "{what}");
        }
    }

    // The picture was the last thing done, or nothing was.
    for fresh in [true, false] {
        let ctx = backend();
        let (mut a, _) = two_pictures(&ctx, Services::default());
        if fresh {
            a.session.reset_history();
        } else {
            a.session.run("caret.docStart", &json!({})).unwrap();
            a.run("insert.shape", json!({"kind": "rectangle"})).unwrap();
        }
        let (count, undo) = (alts(&a).len(), a.session.undo_depth());
        frames(&ctx, &mut a, 4);
        click(&ctx, &mut a, WINDOW, alt_field(true));
        type_in(&ctx, &mut a, WINDOW, "A box");
        click(&ctx, &mut a, WINDOW, toolbar(&ctx, "edit.undo"));
        frames(&ctx, &mut a, 3);
        assert_eq!((alts(&a), a.session.undo_depth()), (vec![String::new(); count], undo), "fresh {fresh}");
        assert!(a.session.can_redo(), "fresh {fresh}: it can come back");
    }
}

/// Redo clicked with a text in the field: the text stays, on its picture.
#[test]
fn redo_leaves_what_is_in_the_field_on_its_picture() {
    let ctx = backend();
    let (mut a, pictures) = pictures_in_a_row(&ctx);
    a_line_before(&mut a);
    a.run("edit.undo", json!({})).unwrap();
    select(&mut a, &pictures[1]);
    frames(&ctx, &mut a, 4);
    let redo = toolbar(&ctx, "edit.redo");
    click(&ctx, &mut a, WINDOW, alt_field(true));
    type_in(&ctx, &mut a, WINDOW, "Second");
    click(&ctx, &mut a, WINDOW, redo);
    frames(&ctx, &mut a, 3);
    assert_eq!((alts(&a), objects(&a)), (vec![String::new(), "Second".into()], pictures.to_vec()));
}

/// A shape in the second of three paragraphs, and "A box" being typed for it.
fn a_box_described() -> WordApp {
    let mut a = app("First");
    a.run("text.newParagraph", json!({})).unwrap();
    a.run("insert.shape", json!({"kind": "rectangle"})).unwrap();
    let (at, _) = localwriter_engine::cmd::objects::selected(&a.session).unwrap();
    a.run("caret.docEnd", json!({})).unwrap();
    a.run("text.newParagraph", json!({})).unwrap();
    a.run("text.insert", json!({"text": "Last"})).unwrap();
    a.type_for_test(Place::Object(at), "A box");
    a.session.dirty = false;
    a
}

/// Whatever changes the document, edit or not, has what is in the fields given first, to the object it was typed for.
#[test]
fn nothing_changes_a_document_before_it_has_what_is_typed() {
    type Act = fn(&mut WordApp);
    let ways: [(&str, Act); 9] = [
        ("edit.undo", |a| drop(a.run("edit.undo", json!({})).unwrap())),
        ("edit.undoTo", |a| drop(a.run("edit.undoTo", json!({"count": 1})).unwrap())),
        ("edit.repeat", |a| {
            a.session.run("caret.docStart", &json!({})).unwrap();
            a.session.last_command = Some(("text.newParagraph".into(), json!({})));
            a.run("edit.repeat", json!({})).unwrap();
            assert_eq!(objects(a)[0].path, Pos::body(2, 0).path, "it repeats the last command");
            assert_eq!(a.session.last_command.as_ref().unwrap().0, "text.newParagraph");
        }),
        ("tools.macros", |a| {
            a.session.macros.insert("m".into(), vec![("caret.docStart".into(), json!({})), ("text.newParagraph".into(), json!({}))]);
            a.run("tools.macros", json!({"run": "m"})).unwrap();
        }),
        ("edit.replaceAll", |a| drop(a.run("edit.replaceAll", json!({"text": "First", "replace": "The first"})).unwrap())),
        ("edit.paste", |a| {
            a.session.run("caret.docStart", &json!({})).unwrap();
            a.run("edit.paste", json!({"text": "One\nTwo\n"})).unwrap();
        }),
        ("an agent's command", |a| {
            a.session.run("caret.docStart", &json!({})).unwrap();
            a.execute("text.newParagraph", json!({})).unwrap();
        }),
        ("a dialog that fails", |a| {
            crate::dialogs::one_step_for_test(a, vec![("text.insert", json!({"text": "x"})), ("no.such", json!({}))]).unwrap_err();
        }),
        ("a query", |a| drop(a.execute("review.wordCount", json!({})).unwrap())),
    ];
    for (what, act) in ways {
        let mut a = a_box_described();
        act(&mut a);
        let undone = what.starts_with("edit.undo");
        assert_eq!(alts(&a), [if undone { "" } else { "A box" }], "{what}");
        assert!(text(&a).ends_with("Last"), "{what}: {}", text(&a));
        assert!(!a.field_drafts.wait(a.session.document_id()), "{what}");
        assert!(a.status_msg.as_ref().is_none_or(|(s, _)| !s.contains("A box")), "{what}: {:?}", a.status_msg);
    }
}

/// An agent's commands for a document that is not the shown one, and the requests to close it.
#[test]
fn what_is_typed_counts_for_who_works_on_another_document() {
    let ctx = egui::Context::default();
    let ask = |a: &mut WordApp, params| {
        let (request, _) = crate::control::ControlRequest::new("engine.execute", params);
        crate::control::handle(a, &ctx, &request)
    };
    let begun = || {
        let mut a = a_box_described();
        let typed = a.session.document_id();
        a.session.run("caret.docStart", &json!({})).unwrap();
        a.session.run("file.new", &json!({})).unwrap();
        a.sync_document();
        assert_ne!(a.session.document_id(), typed);
        assert!(a.field_drafts.wait(typed));
        (a, typed)
    };
    let of = |a: &mut WordApp, doc: u64| {
        let shown = a.session.document_id();
        a.session.switch_document(doc).unwrap();
        let said = alts(a);
        a.session.switch_document(shown).unwrap();
        said
    };
    let (mut a, typed) = begun();
    a.execute("text.insert", json!({"text": "Another"})).unwrap();
    assert!(a.field_drafts.wait(typed), "nothing was done to that one");
    drop(ask(&mut a, json!({"doc": typed, "command": "text.newParagraph"})));
    assert_eq!(of(&mut a, typed), ["A box"]);

    let (mut a, typed) = begun();
    drop(ask(&mut a, json!({"doc": typed, "command": "file.close"})));
    assert!(a.session.is_open(typed), "an agent closed it with the text in the field");
    assert_eq!(of(&mut a, typed), ["A box"]);
    drop(ask(&mut a, json!({"doc": typed, "command": "file.close", "params": {"force": true}})));
    assert!(!a.session.is_open(typed));

    let (mut a, typed) = begun();
    a.windows.single();
    a.handle_request(&json!({"close": true, "document": typed}));
    assert!(a.session.is_open(typed), "a request closed it with the text in the field");

    // It refuses the text, which stays in the field.
    a.session.with_document(typed, |s| s.doc.settings.protection = Some("readOnly".into())).unwrap();
    drop(ask(&mut a, json!({"doc": typed, "command": "file.close"})));
    assert!(a.session.is_open(typed) && a.field_drafts.wait(typed), "an agent closed it with the text in the field");
    // It closes all the same, by another way: the text goes with it, also where one window shows every document.
    a.session.with_document(typed, |s| s.dirty = false).unwrap();
    a.session.close_document(typed).unwrap();
    a.give_paused(&ctx);
    assert!(!a.field_drafts.wait(typed), "it waits for good");
}

/// The assistant's answer goes in after what is typed.
#[test]
fn the_assistant_waits_for_what_is_typed() {
    let mut a = a_box_described();
    let (stream, _deltas, done) = localwriter_ai::Stream::by_hand();
    a.ai.ask_for_test(stream);
    let ctx = backend();
    let show = |a: &mut WordApp| {
        let out = ctx.run_ui(egui::RawInput::default(), |ui| crate::ai_ui::show(a, ui.ctx()));
        out.drop_without_applying_deltas();
    };
    show(&mut a);
    assert!(a.field_drafts.wait(a.session.document_id()), "nothing arrived yet");
    done.send(Ok("An answer.".into())).unwrap();
    show(&mut a);
    assert_eq!(alts(&a), ["A box"]);
}

/// The document changed in a way that nobody foresaw, with a text in the field: the text goes nowhere, least of all to the
/// object that is there now, and the status bar has it.
#[test]
fn a_text_whose_document_changed_under_it_is_not_written_elsewhere() {
    for (what, drawn) in [("its field still there", true), ("something else selected", false)] {
        let ctx = backend();
        let (mut a, pictures) = pictures_in_a_row(&ctx);
        a_line_before(&mut a);
        select(&mut a, &pictures[1]);
        frames(&ctx, &mut a, 4);
        click(&ctx, &mut a, WINDOW, alt_field(true));
        type_in(&ctx, &mut a, WINDOW, "The first");
        // Not through the app: the second picture is where the first was.
        assert!(a.session.undo());
        if drawn {
            select(&mut a, &pictures[1]);
        }
        if drawn {
            // The very next letter is of the field as it is now.
            type_in(&ctx, &mut a, WINDOW, "x");
            assert_eq!(typed(&a, In::Pane, &[pictures[1].clone(), pictures[0].clone()]), "x", "{what}");
        } else {
            frames(&ctx, &mut a, 3);
        }
        assert_eq!(alts(&a), ["", ""], "{what}");
        let said = a.status_msg.clone().map(|(s, _)| s).unwrap_or_default();
        assert!(said.contains("The first"), "{what}: {said}");
        assert_eq!(a.field_drafts.wait(a.session.document_id()), drawn, "{what}");
    }
}

/// A document that refuses the text leaves it in the field, and it is asked about.
#[test]
fn a_refused_text_stays_in_its_field() {
    let ctx = backend();
    let (mut a, pictures) = typing(&ctx, In::Pane, Services::default());
    a.session.doc.settings.protection = Some("readOnly".into());
    frames(&ctx, &mut a, 3);
    let refused = a.status_msg.clone().map(|(s, _)| s);
    assert!(refused.is_some(), "it is said");
    a.status("Something else");
    frames(&ctx, &mut a, 3);
    assert_eq!(a.status_msg.clone().map(|(s, _)| s).as_deref(), Some("Something else"), "once");
    assert_eq!((typed(&a, In::Pane, &pictures).as_str(), alt(&a, &pictures[0]).as_str()), ("ab", ""));
    a.session.sel = Selection::caret(Pos::body(0, 0));
    frames(&ctx, &mut a, 3);
    assert!(a.has_unsaved_documents(), "nobody would be asked");
    a.session.doc.settings.protection = None;
    select(&mut a, &pictures[0]);
    frames(&ctx, &mut a, 3);
    click(&ctx, &mut a, WINDOW, alt_field(true));
    press(&ctx, &mut a, WINDOW, Key::End);
    type_in(&ctx, &mut a, WINDOW, "c");
    let pos = place(&mut a, To::Blank, &pictures);
    click(&ctx, &mut a, WINDOW, pos);
    frames(&ctx, &mut a, 2);
    assert_eq!(alt(&a, &pictures[0]), "abc");
}

/// Half of a number is another size: the pause does not send it.
#[test]
fn half_a_size_does_not_go_with_the_pause() {
    let ctx = backend();
    let (mut a, pictures) = two_pictures(&ctx, Services::default());
    let was = size(&a, &pictures[0]);
    click(&ctx, &mut a, WINDOW, field(WINDOW, Role::SpinButton, "W:"));
    type_in(&ctx, &mut a, WINDOW, "1");
    a.pause_typing();
    frames(&ctx, &mut a, 3);
    assert_eq!(size(&a, &pictures[0]), was);
    assert!(a.field_drafts.wait(a.session.document_id()));
    type_in(&ctx, &mut a, WINDOW, "2");
    press(&ctx, &mut a, WINDOW, Key::Enter);
    frames(&ctx, &mut a, 2);
    let k = crate::options::unit().pt_per_unit();
    assert!((size(&a, &pictures[0]).0 - 12.0 * k).abs() < 0.01, "{:?}", size(&a, &pictures[0]));
}

/// The same document in two windows, each with the pane of the same picture: what is typed in one is of that one, a step to
/// undo in all, and Esc takes all of it back.
#[test]
fn a_document_in_two_windows_has_a_field_in_each() {
    for number in [false, true] {
        for esc in [false, true] {
            let what = format!("number {number}, Esc {esc}");
            let ctx = backend();
            let (mut a, pictures) = two_pictures(&ctx, Services::default());
            let was = size(&a, &pictures[0]);
            a.run("view.newWindow", json!({})).unwrap();
            frames(&ctx, &mut a, 3);
            let second = a.active_viewport();
            assert_ne!(second, WINDOW);
            focus(second);
            select(&mut a, &pictures[0]);
            a.session.view.alt_text_pane = true;
            a.run("ui.tab", json!({"tab": "Picture Format"})).unwrap();
            frames(&ctx, &mut a, 4);
            let undo = a.session.undo_depth();
            let at = if number { field(second, Role::SpinButton, "W:") } else { middle(second, "field", |n| n.role() == Role::MultilineTextInput) };
            click(&ctx, &mut a, second, at);
            for typed in ["1", "2", "3"] {
                type_in(&ctx, &mut a, second, typed);
                frames(&ctx, &mut a, 2);
                assert_eq!((alt(&a, &pictures[0]).as_str(), size(&a, &pictures[0]), a.session.undo_depth()), ("", was, undo), "{what}: still typing");
            }
            press(&ctx, &mut a, second, if esc { Key::Escape } else { Key::Tab });
            frames(&ctx, &mut a, 3);
            let given = if number { size(&a, &pictures[0]) != was } else { alt(&a, &pictures[0]) == "123" };
            assert_eq!((given, a.session.undo_depth()), (!esc, undo + usize::from(!esc)), "{what}");
        }
    }
}

/// The second window on a document closes with a size half typed in it, the document staying open in the other: it has the size.
/// One that the document refuses goes with its field, and does not count as unsaved for good.
#[test]
fn a_window_that_closes_gives_what_is_typed_in_it() {
    for refused in [false, true] {
        let ctx = backend();
        let (mut a, pictures) = two_pictures(&ctx, Services::default());
        let was = size(&a, &pictures[0]);
        a.run("view.newWindow", json!({})).unwrap();
        frames(&ctx, &mut a, 3);
        let second = a.active_viewport();
        focus(second);
        select(&mut a, &pictures[0]);
        a.run("ui.tab", json!({"tab": "Picture Format"})).unwrap();
        frames(&ctx, &mut a, 4);
        click(&ctx, &mut a, second, field(second, Role::SpinButton, "W:"));
        type_in(&ctx, &mut a, second, "2");
        if refused {
            a.session.doc.settings.protection = Some("readOnly".into());
        }
        super::tests::INFOS.with(|i| i.borrow_mut().entry(second).or_default().events.push(egui::ViewportEvent::Close));
        frames(&ctx, &mut a, 4);
        assert_eq!(a.window_count(), 1);
        assert_eq!(size(&a, &pictures[0]) != was, !refused, "refused {refused}");
        assert!(!a.field_drafts.wait(a.session.document_id()), "refused {refused}");
    }
}

/// A text begun in each of two windows on the document: both go in, each where it is for.
#[test]
fn two_windows_on_a_document_do_not_lose_each_others_text() {
    let mut a = app("First");
    for _ in 0..2 {
        a.run("insert.shape", json!({"kind": "rectangle"})).unwrap();
        a.run("caret.docEnd", json!({})).unwrap();
        a.run("text.newParagraph", json!({})).unwrap();
    }
    for (at, text) in objects(&a).into_iter().zip(["One", "Two"]) {
        a.type_for_test(Place::Object(at), text);
    }
    a.give_typed(None);
    assert_eq!(alts(&a), ["One", "Two"], "{:?}", a.status_msg);
}

/// A macro being recorded has the description when it is given to the selected picture, before what the person did next; one
/// given with something else selected would go to that when the macro runs, so it is left out.
#[test]
fn a_macro_has_a_description_only_where_it_finds_the_picture() {
    for elsewhere in [false, true] {
        let ctx = backend();
        let (mut a, pictures) = two_pictures(&ctx, Services::default());
        a.run("tools.recordMacro", json!({"name": "m"})).unwrap();
        click(&ctx, &mut a, WINDOW, alt_field(true));
        type_in(&ctx, &mut a, WINDOW, "A blue square");
        if elsewhere {
            a.session.sel = Selection::caret(Pos::body(0, 0));
            frames(&ctx, &mut a, 2);
        }
        a.run("caret.docEnd", json!({})).unwrap();
        a.run("text.insert", json!({"text": "!"})).unwrap();
        a.run("tools.recordMacro", json!({})).unwrap();
        assert_eq!(alt(&a, &pictures[0]), "A blue square");
        let steps: Vec<&str> = a.session.macros["m"].iter().map(|(id, _)| id.as_str()).collect();
        let expected: &[&str] = if elsewhere { &["caret.docEnd", "text.insert"] } else { &["object.altText", "caret.docEnd", "text.insert"] };
        assert_eq!(steps, expected, "elsewhere {elsewhere}");
        select(&mut a, &pictures[1]);
        a.run("tools.macros", json!({"run": "m"})).unwrap();
        assert_eq!(alt(&a, &pictures[1]), if elsewhere { "" } else { "A blue square" });
    }
}

/// Esc after the pause, with a macro being recorded: the macro takes the text back too.
#[test]
fn a_macro_takes_back_what_esc_does() {
    let ctx = backend();
    let (mut a, pictures) = two_pictures(&ctx, Services::default());
    a.run("tools.recordMacro", json!({"name": "m"})).unwrap();
    click(&ctx, &mut a, WINDOW, alt_field(true));
    type_in(&ctx, &mut a, WINDOW, "tea");
    a.pause_typing();
    frames(&ctx, &mut a, 2);
    press(&ctx, &mut a, WINDOW, Key::Escape);
    frames(&ctx, &mut a, 2);
    a.run("tools.recordMacro", json!({})).unwrap();
    select(&mut a, &pictures[1]);
    a.run("tools.macros", json!({"run": "m"})).unwrap();
    assert_eq!(alts(&a), ["", ""]);
}

/// Half a reply in one of two windows on the document, the app's own list asking there where to save: the other window, with
/// nothing to ask, does not send it.
#[test]
fn a_reply_left_out_of_a_save_is_not_sent_by_the_other_window() {
    let ctx = backend();
    ctx.enable_accesskit();
    WIDTH.set(2560.0);
    let (services, asked) = asking();
    let mut a = WordApp::new(Session::new(Document::from_text("Text.")), services);
    a.run("select.all", json!({})).unwrap();
    a.run("review.newComment", json!({"text": "First"})).unwrap();
    let id = *a.session.doc.comments.keys().next().unwrap();
    a.run("view.newWindow", json!({})).unwrap();
    frames(&ctx, &mut a, 3);
    focus(WINDOW);
    frames(&ctx, &mut a, 3);
    assert_eq!((a.window_count(), a.active_viewport()), (2, WINDOW));
    a.session.view.comments_pane = true;
    frames(&ctx, &mut a, 3);
    click(&ctx, &mut a, WINDOW, button(WINDOW, "Reply"));
    frames(&ctx, &mut a, 3);
    type_in(&ctx, &mut a, WINDOW, "Half");
    assert_eq!(crate::panes::reply_draft(&a, id).as_deref(), Some("Half"));
    strike(&ctx, &mut a, WINDOW, CTRL, Key::S);
    frames(&ctx, &mut a, 3);
    asked.borrow_mut().pop().expect("it asks where").send(Err("none here".into())).unwrap();
    frames(&ctx, &mut a, 6);
    assert!(a.file_browser.open.is_some());
    let folder = docx_on_disk("reply-two-windows", "x");
    a.run("file.save", json!({"path": folder.to_string_lossy()})).unwrap();
    std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
    assert_eq!(a.session.doc.comments.len(), 1, "half of it was sent");
    assert_eq!(crate::panes::reply_draft(&a, id).as_deref(), Some("Half"));
}

/// Every place of the interface and of the app that reaches the session without [`WordApp::execute`], which gives what is typed
/// first. A new one that may change a document has to do that itself (`give_typed`), and then be counted here. It reads the
/// source as text, with no comments and no spaces: a call written over several lines counts too.
#[test]
fn every_way_around_execute_is_known() {
    // `ai_artifact`, `ai_edit` and `ai_ui` have it done by `First`; `field_drafts` is what does it.
    let known = [
        ("control.rs", 4),   // another document's command and its closing, and two that read
        ("dialogs.rs", 3),   // `run_as_one_step`, and two reports that only read
        ("documents.rs", 1), // the Start screen's own blank document
        ("ink.rs", 2),       // finds ink
        ("keys.rs", 2),      // the input method's edit in two halves
        ("lib.rs", 6),       // `execute` itself, a save that failed, a request to close, AutoSave
        ("printing.rs", 3),  // under `file.print`: the fields, and the page without its background while it prints
        ("windows.rs", 1),   // `file.close`, once it asked
        ("zotero.rs", 1),
        ("main.rs", 1), // the document of the command line, before there is a window
    ];
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    for folder in [crates.join("src"), crates.join("../../apps/localwriter/src")] {
        let mut files: Vec<_> = std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort();
        for file in files {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            let own = ["ai_artifact.rs", "ai_edit.rs", "ai_ui.rs", "field_drafts.rs"].contains(&name.as_str());
            if own || !name.ends_with(".rs") || name.ends_with("_tests.rs") || name.starts_with("tests_") {
                continue;
            }
            let source = std::fs::read_to_string(&file).unwrap();
            let lines: Vec<&str> = source.lines().collect();
            let tests = lines.windows(2).position(|l| l[0] == "#[cfg(test)]" && l[1].contains("mod ") && l[1].ends_with('{'));
            let count = ways_around(&lines[..tests.unwrap_or(lines.len())].join("\n"));
            if count > 0 {
                found.push((name, count));
            }
        }
    }
    assert_eq!(found.iter().map(|(name, n)| (name.as_str(), *n)).collect::<Vec<_>>(), known);
}

/// The scan sees each way there is to write one, and not what only reads.
#[test]
fn a_way_around_execute_is_seen_however_it_is_written() {
    for around in [
        "app.session.run(id, &params)",
        "app\n    .session // the document\n    .run(\n        id,\n    )",
        "let WordApp { ai, session, .. } = app;",
        "let WordApp { session: s, .. } = app;",
        "let s = &mut app.session;",
        "change(&mut self.session, 1)",
        "self.session.checkpoint(\"Typing\")",
        "self.session.push_undo(step)",
        "app.session.doc.settings.zoom = 2",
        "app.session.doc.body[at] = block",
        "app.session.doc.para_mut(&pos)",
        "app.session.doc.insert_object(&pos, object)",
        "app.session.doc = other",
    ] {
        assert_eq!(ways_around(around), 1, "{around}");
    }
    for reads in [
        "app.session.run(\"file.info\", &json!({}))",
        "// app.session.run(id)",
        "app.session.doc.settings.zoom == 2",
        "match app.session.doc.kind { a => app.session.doc.para_at(&pos) }",
        "let WordApp { session: _, ai, .. } = app;",
        "let view = &mut app.session.view;",
    ] {
        assert_eq!(ways_around(reads), 0, "{reads}");
    }
}

/// How many times `source` reaches the session to change it.
fn ways_around(source: &str) -> usize {
    const CALLS: [&str; 14] = [
        "run(",
        "run_ime(",
        "undo(",
        "redo(",
        "undo_steps(",
        "restore(",
        "set_document(",
        "with_document(",
        "close_document(",
        "edit_snapshot(",
        "touch(",
        "checkpoint(",
        "push_undo(",
        "take_back(",
    ];
    let code: String = source.lines().filter_map(|l| l.split("//").next()).flat_map(str::chars).filter(|c| !c.is_whitespace()).collect();
    let after = |what: &str| -> Vec<&str> { code.match_indices(what).map(|(at, _)| &code[at + what.len()..]).collect() };
    let reads = |call: &str| READS.iter().any(|id| call.starts_with(&format!("run(\"{id}\"")));
    let called = after("session.").into_iter().filter(|rest| CALLS.iter().any(|c| rest.starts_with(c)) && !reads(rest)).count();
    let lent = [after("&mutapp.session"), after("&mutself.session")].concat();
    let lent = lent.into_iter().filter(|rest| !rest.starts_with(|c: char| c == '.' || c == '_' || c.is_alphanumeric())).count();
    let taken = after("WordApp{").into_iter().filter(|rest| {
        let Some((fields, rest)) = rest.split_once('}') else { return false };
        rest.starts_with('=') && fields.split(',').any(|f| f == "session" || (f.starts_with("session:") && f != "session:_"))
    });
    let written = after("session.doc").into_iter().filter(|rest| {
        let end = rest.find(|c: char| !(c.is_alphanumeric() || "._[]".contains(c))).unwrap_or(rest.len());
        let (path, then) = rest.split_at(end);
        let name = path.rsplit('.').next().unwrap_or_default();
        let assigned = then.starts_with('=') && !then.starts_with("==") && !then.starts_with("=>");
        assigned || (then.starts_with('(') && (name.ends_with("_mut") || name.starts_with("insert_") || name.starts_with("remove_")))
    });
    called + lent + taken.count() + written.count()
}

/// The commands that change no document (one moves the caret, one the ribbon), asked for while the window is drawn.
const READS: [&str; 18] = [
    "caret.set",
    "developer.control",
    "document.inspect",
    "edit.find",
    "equation.get",
    "equation.structureActions",
    "file.exportPng",
    "file.info",
    "format.state",
    "layout.manualHyphenation",
    "references.noteOptions",
    "review.comments",
    "review.suggestions",
    "review.thesaurus",
    "review.wordCount",
    "select.range",
    "styles.organizer",
    "tools.customizeRibbon",
];

/// Where a shortcut about files is pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum In {
    Pane,
    Ribbon,
    Find,
    Comment,
}

/// The dialogs of the system the app asked for, still open.
type Asked = std::rc::Rc<std::cell::RefCell<Vec<std::sync::mpsc::Sender<crate::file_dialogs::FileDialogAnswer>>>>;

fn asking() -> (Services, Asked) {
    let asked = Asked::default();
    let log = asked.clone();
    let show = move |_| {
        let (tx, rx) = std::sync::mpsc::channel();
        log.borrow_mut().push(tx);
        rx
    };
    (Services { file_dialog: Some(Box::new(show)), ..Default::default() }, asked)
}

/// `of` is being typed in a field, "ab" so far.
fn typing(ctx: &egui::Context, of: In, services: Services) -> (WordApp, [Pos; 2]) {
    let (mut a, pictures) = two_pictures(ctx, services);
    match of {
        In::Pane | In::Ribbon => click(ctx, &mut a, WINDOW, alt_field(of == In::Pane)),
        In::Find => {
            // Closing asks about something.
            a.session.dirty = true;
            a.run("ui.dialog", json!({"name": "find"})).unwrap();
            frames(ctx, &mut a, 4);
        }
        In::Comment => {
            a.session.run("select.all", &json!({})).unwrap();
            a.session.view.comments_pane = true;
            a.run("review.newComment", json!({})).unwrap();
            frames(ctx, &mut a, 4);
        }
    }
    type_in(ctx, &mut a, WINDOW, "ab");
    assert_eq!(typed(&a, of, &pictures), "ab", "{of:?}");
    (a, pictures)
}

/// What is in the field, whether the document has it or not.
fn typed(a: &WordApp, of: In, pictures: &[Pos; 2]) -> String {
    match of {
        In::Pane | In::Ribbon => {
            let (field, now) = (if of == In::Pane { "pane" } else { "ribbon" }, alt(a, &pictures[0]));
            a.typed_in(field, &Place::Object(pictures[0].clone()), &now)
        }
        In::Find => match &a.dialog {
            Some(crate::dialogs::Dialog::Find { query, .. }) => query.clone(),
            _ => panic!("the box is gone"),
        },
        In::Comment => {
            let (&id, c) = a.session.doc.comments.iter().next().unwrap();
            let sent = a.session.doc.plain_text(StoryRef::Part(c.part)).trim_end().to_string();
            crate::panes::comment_draft(a, id).unwrap_or(sent)
        }
    }
}

/// What a shortcut about files brings up is given up: the next letter goes to the field, not to the page, where it would take
/// the place of the picture.
#[test]
fn the_keyboard_goes_back_to_the_field_a_shortcut_was_pressed_in() {
    for of in [In::Pane, In::Ribbon, In::Find, In::Comment] {
        for key in [Key::P, Key::W, Key::O, Key::S] {
            for list in [false, true] {
                let what = format!("{of:?}, Ctrl+{key:?}, list {list}");
                let asks = matches!(key, Key::O | Key::S);
                if list && !asks {
                    continue;
                }
                let ctx = backend();
                let (services, asked) = asking();
                let (mut a, pictures) = typing(&ctx, of, services);
                let body = text(&a);
                strike(&ctx, &mut a, WINDOW, CTRL, key);
                frames(&ctx, &mut a, 3);
                if asks {
                    let system = asked.borrow_mut().pop().unwrap_or_else(|| panic!("{what}: nothing was asked"));
                    system.send(if list { Err("none here".into()) } else { Ok(vec![]) }).unwrap();
                    frames(&ctx, &mut a, 4);
                    assert_eq!(a.file_browser.open.is_some(), list, "{what}");
                    if list {
                        press(&ctx, &mut a, WINDOW, Key::Escape);
                    }
                } else {
                    assert!(if key == Key::P { a.ui.backstage } else { prompt(&a) == Some("saveChanges") }, "{what}");
                    press(&ctx, &mut a, WINDOW, Key::Escape);
                }
                frames(&ctx, &mut a, 3);
                assert!(!a.ui.backstage && !a.file_dialog_open() && prompt(&a) != Some("saveChanges"), "{what}: it is still up");
                type_in(&ctx, &mut a, WINDOW, "c");
                assert_eq!((typed(&a, of, &pictures).as_str(), text(&a)), ("abc", body), "{what}");
            }
        }
    }
}

/// A save that asks nothing is over at once, and so is the one that asked where to save as the answer comes: the very next
/// letter goes to the field, or is lost while the field is not back. The page never has it.
#[test]
fn the_letter_right_after_a_save_is_not_for_the_page() {
    for of in [In::Pane, In::Ribbon, In::Find, In::Comment] {
        for known in [false, true] {
            let what = format!("{of:?}, saved before: {known}");
            let ctx = backend();
            let (services, asked) = asking();
            let (mut a, pictures) = typing(&ctx, of, services);
            let path = docx_on_disk("letter-after", "x");
            if known {
                a.session.run("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
            }
            a.session.dirty = true;
            let body = text(&a);
            strike(&ctx, &mut a, WINDOW, CTRL, Key::S);
            for _ in 0..4 {
                if a.session.dirty && asked.borrow().is_empty() {
                    frame(&ctx, &mut a);
                }
            }
            if !known {
                let system = asked.borrow_mut().pop().unwrap_or_else(|| panic!("{what}: nothing was asked"));
                system.send(Ok(vec![path.to_string_lossy().into_owned()])).unwrap();
            }
            type_in(&ctx, &mut a, WINDOW, "c");
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
            assert!(!a.session.dirty || of != In::Find, "{what}: it was saved");
            assert_eq!(text(&a), body, "{what}");
            if known {
                assert_eq!(typed(&a, of, &pictures), "abc", "{what}");
            }
            frames(&ctx, &mut a, 3);
            type_in(&ctx, &mut a, WINDOW, "d");
            assert_eq!((typed(&a, of, &pictures).as_str(), text(&a)), (if known { "abcd" } else { "abd" }, body), "{what}");
        }
    }
}

/// The same for the letter right after the Esc that closes the print page or the question.
#[test]
fn the_letter_right_after_a_question_is_not_for_the_page() {
    for of in [In::Pane, In::Ribbon, In::Find, In::Comment] {
        for key in [Key::P, Key::W] {
            let ctx = backend();
            let (mut a, pictures) = typing(&ctx, of, Services::default());
            let body = text(&a);
            strike(&ctx, &mut a, WINDOW, CTRL, key);
            frames(&ctx, &mut a, 4);
            assert!(a.ui.backstage || prompt(&a) == Some("saveChanges"), "{of:?}, {key:?}");
            strike(&ctx, &mut a, WINDOW, Modifiers::NONE, Key::Escape);
            type_in(&ctx, &mut a, WINDOW, "cde");
            assert_eq!(text(&a), body, "{of:?}, {key:?}");
            frames(&ctx, &mut a, 3);
            type_in(&ctx, &mut a, WINDOW, "f");
            assert!(typed(&a, of, &pictures).ends_with('f') && text(&a) == body, "{of:?}, {key:?}: {}", typed(&a, of, &pictures));
        }
    }
}

/// The person clicked another field while the system was asking: that one keeps the keyboard. And a question answered with the
/// end of the document does not bring Find and Replace back over nothing.
#[test]
fn the_keyboard_stays_where_the_person_put_it() {
    let ctx = backend();
    let (services, asked) = asking();
    let (mut a, pictures) = typing(&ctx, In::Pane, services);
    strike(&ctx, &mut a, WINDOW, CTRL, Key::O);
    frames(&ctx, &mut a, 3);
    let system = asked.borrow_mut().pop().unwrap();
    click(&ctx, &mut a, WINDOW, alt_field(false));
    system.send(Ok(vec![])).unwrap();
    frames(&ctx, &mut a, 4);
    press(&ctx, &mut a, WINDOW, Key::End);
    type_in(&ctx, &mut a, WINDOW, "c");
    assert_eq!(typed(&a, In::Ribbon, &pictures), "abc");
    assert_eq!(typed(&a, In::Pane, &pictures), "ab");

    let ctx = backend();
    let (mut a, _) = typing(&ctx, In::Find, Services::default());
    strike(&ctx, &mut a, WINDOW, CTRL, Key::W);
    frames(&ctx, &mut a, 3);
    assert_eq!(prompt(&a), Some("saveChanges"));
    click(&ctx, &mut a, WINDOW, button(WINDOW, "Don't Save"));
    frames(&ctx, &mut a, 4);
    assert_eq!((a.has_document(), prompt(&a)), (false, None));
}

/// A text in the field of another window counts too, the app wakes to give it to its document, and it goes with a document
/// that closes without it.
#[test]
fn a_description_of_another_window_counts_until_its_document_closes() {
    let ctx = backend();
    let (mut a, _) = two_pictures(&ctx, Services::default());
    let described = a.session.document_id();
    click(&ctx, &mut a, WINDOW, alt_field(true));
    type_in(&ctx, &mut a, WINDOW, "A blue square");
    // Another program opens a document: no command of this window gives the text.
    a.session.run("file.new", &json!({})).unwrap();
    a.sync_document();
    assert!(a.session.document_id() != described && !a.session.dirty);
    assert!(a.has_unsaved_documents(), "nobody would be asked");
    assert!(a.field_drafts.wait(described));
    a.session.with_document(described, |s| s.dirty = false).unwrap();
    a.session.close_document(described).unwrap();
    frames(&ctx, &mut a, 3);
    assert!(!a.session.is_open(described));
    assert!(!a.field_drafts.wait(described), "it waits for good, and the app never rests");
}

/// With the window at rest and behind another, the app wakes by itself to give a paused text to the document.
#[test]
fn a_paused_text_wakes_the_app() {
    let ctx = backend();
    let (mut a, _) = two_pictures(&ctx, Services::default());
    click(&ctx, &mut a, WINDOW, alt_field(true));
    type_in(&ctx, &mut a, WINDOW, "A blue square");
    focus(ViewportId::from_hash_of("another program"));
    frames(&ctx, &mut a, 10);
    let waits = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = waits.clone();
    ctx.set_request_repaint_callback(move |info| log.lock().unwrap().push(info.delay.as_secs_f64()));
    frame(&ctx, &mut a);
    let asked = std::mem::take(&mut *waits.lock().unwrap());
    assert!(asked.iter().any(|s| (5.0..=10.0).contains(s)), "{asked:?}");
}

/// A text that the pause does not give does not keep the app awake: half a number, or one the document refused.
#[test]
fn a_text_that_stays_lets_the_app_rest() {
    for number in [false, true] {
        let ctx = backend();
        let (mut a, _) = two_pictures(&ctx, Services::default());
        click(&ctx, &mut a, WINDOW, if number { field(WINDOW, Role::SpinButton, "W:") } else { alt_field(true) });
        type_in(&ctx, &mut a, WINDOW, "2");
        if !number {
            a.session.doc.settings.protection = Some("readOnly".into());
        }
        focus(ViewportId::from_hash_of("another program"));
        a.pause_typing();
        frames(&ctx, &mut a, 10);
        assert!(a.field_drafts.wait(a.session.document_id()), "number {number}");
        let waits = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = waits.clone();
        ctx.set_request_repaint_callback(move |info| log.lock().unwrap().push(info.delay.as_secs_f64()));
        frame(&ctx, &mut a);
        let asked = std::mem::take(&mut *waits.lock().unwrap());
        assert!(asked.iter().all(|s| *s > 0.01), "number {number}: {asked:?}");
    }
}

/// A record typed and left without Enter is not there when the tab comes back.
#[test]
fn a_record_left_without_enter_is_forgotten() {
    let ctx = backend();
    WIDTH.set(2560.0);
    ctx.enable_accesskit();
    let mut a = app("First");
    focus(WINDOW);
    a.run("mailings.recipients", json!({"csv": "Name\nAda\nAlan\nGrace"})).unwrap();
    a.run("ui.tab", json!({"tab": "Mailings"})).unwrap();
    frames(&ctx, &mut a, 4);
    let record = |value: &'static str| middle(WINDOW, value, |n| n.role() == Role::TextInput && n.value() == Some(value));
    click(&ctx, &mut a, WINDOW, record("1"));
    strike(&ctx, &mut a, WINDOW, CTRL, Key::A);
    type_in(&ctx, &mut a, WINDOW, "3");
    record("3");
    a.run("ui.tab", json!({"tab": "Home"})).unwrap();
    frames(&ctx, &mut a, 4);
    a.run("ui.tab", json!({"tab": "Mailings"})).unwrap();
    frames(&ctx, &mut a, 4);
    record("1");
}

/// Cancel chosen with the keyboard, and with the mouse.
#[test]
fn the_button_that_cancels_a_close_gives_the_keyboard_back_to_the_field() {
    for mouse in [false, true] {
        let ctx = backend();
        let (mut a, pictures) = typing(&ctx, In::Pane, Services::default());
        strike(&ctx, &mut a, WINDOW, CTRL, Key::W);
        frames(&ctx, &mut a, 4);
        assert_eq!(prompt(&a), Some("saveChanges"));
        if mouse {
            click(&ctx, &mut a, WINDOW, button(WINDOW, "Cancel"));
        } else {
            let cancel = button(WINDOW, "Cancel");
            let there = || ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).is_some_and(|r| r.rect.contains(cancel));
            for _ in 0..4 {
                if !there() {
                    press(&ctx, &mut a, WINDOW, Key::Tab);
                }
            }
            assert!(there(), "Tab goes to Cancel");
            press(&ctx, &mut a, WINDOW, Key::Enter);
        }
        frames(&ctx, &mut a, 3);
        assert_eq!(prompt(&a), None, "mouse {mouse}: Cancel");
        type_in(&ctx, &mut a, WINDOW, "c");
        assert_eq!(typed(&a, In::Pane, &pictures), "abc", "mouse {mouse}");
    }
}

/// The field is not there any more as the print page closes: the page has the keyboard.
#[test]
fn a_field_that_is_gone_leaves_the_keyboard_to_the_page() {
    let ctx = backend();
    let (mut a, _) = typing(&ctx, In::Pane, Services::default());
    strike(&ctx, &mut a, WINDOW, CTRL, Key::P);
    frames(&ctx, &mut a, 3);
    assert!(a.ui.backstage);
    a.session.view.alt_text_pane = false;
    a.session.run("caret.docEnd", &json!({})).unwrap();
    press(&ctx, &mut a, WINDOW, Key::Escape);
    frames(&ctx, &mut a, 5);
    assert!(!a.ui.backstage);
    type_in(&ctx, &mut a, WINDOW, "c");
    assert!(text(&a).ends_with("Lastc"), "{}", text(&a));
}

/// Enter in a number of the ribbon applies it, and the next letter goes to the text; with a picture selected it goes nowhere,
/// for it would take the place of the picture.
#[test]
fn enter_in_a_number_of_the_ribbon_goes_back_to_the_text() {
    for picture in [false, true] {
        let ctx = backend();
        let (mut a, pictures) = two_pictures(&ctx, Services::default());
        if !picture {
            a.run("caret.docEnd", json!({})).unwrap();
            a.run("ui.tab", json!({"tab": "Layout"})).unwrap();
            frames(&ctx, &mut a, 4);
        }
        let body = text(&a);
        let number = if picture { field(WINDOW, Role::SpinButton, "W:") } else { field(WINDOW, Role::SpinButton, "Left:") };
        click(&ctx, &mut a, WINDOW, number);
        type_in(&ctx, &mut a, WINDOW, "1");
        press(&ctx, &mut a, WINDOW, Key::Enter);
        type_in(&ctx, &mut a, WINDOW, "c");
        let k = crate::options::unit().pt_per_unit();
        if picture {
            assert_eq!((text(&a), size(&a, &pictures[0]).0.round()), (body, k.round()));
        } else {
            assert_eq!(text(&a), body + "c");
            let left = a.session.doc.para_at(&a.session.sel.focus).unwrap().props.indent_left;
            assert_eq!(left.map(f32::round), Some(k.round()));
        }
    }
}

/// A click on the font selects all of it, and so does the Bookmark dialog that opens with a name: what is typed goes in its
/// place. A second click puts the caret where it is.
#[test]
fn what_is_typed_takes_the_place_of_the_font_and_of_the_bookmark() {
    let ctx = backend();
    WIDTH.set(2560.0);
    ctx.enable_accesskit();
    let mut a = app("First");
    focus(WINDOW);
    a.run("select.all", json!({})).unwrap();
    frames(&ctx, &mut a, 4);
    let font = middle(WINDOW, "Font", |n| n.role() == Role::TextInput && n.label() == Some("Font"));
    click(&ctx, &mut a, WINDOW, font);
    type_in(&ctx, &mut a, WINDOW, "Courier Nova");
    press(&ctx, &mut a, WINDOW, Key::Enter);
    let shown = |a: &mut WordApp| a.session.run("format.state", &json!({})).unwrap()["font"].as_str().unwrap().to_string();
    assert_eq!(shown(&mut a), "Courier Nova");
    click(&ctx, &mut a, WINDOW, font);
    press(&ctx, &mut a, WINDOW, Key::End);
    click(&ctx, &mut a, WINDOW, font - egui::vec2(20.0, 0.0));
    type_in(&ctx, &mut a, WINDOW, "Z");
    press(&ctx, &mut a, WINDOW, Key::Enter);
    assert_eq!((shown(&mut a).len(), shown(&mut a).replace('Z', "")), (13, "Courier Nova".to_string()));

    a.run("insert.bookmark", json!({"name": "Yankee"})).unwrap();
    a.run("ui.dialog", json!({"name": "bookmark"})).unwrap();
    frames(&ctx, &mut a, 5);
    type_in(&ctx, &mut a, WINDOW, "Zulu");
    assert!(matches!(&a.dialog, Some(crate::dialogs::Dialog::Bookmark { name, .. }) if name == "Zulu"), "{:?}", a.dialog);
    click(&ctx, &mut a, WINDOW, field(WINDOW, Role::TextInput, "Bookmark name:"));
    press(&ctx, &mut a, WINDOW, Key::End);
    type_in(&ctx, &mut a, WINDOW, "s");
    assert!(matches!(&a.dialog, Some(crate::dialogs::Dialog::Bookmark { name, .. }) if name == "Zulus"), "{:?}", a.dialog);
}
