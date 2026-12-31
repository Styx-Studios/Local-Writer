//! A text the document does not accept ([`crate::field_drafts`]), and the ways out of it: a close always comes to a question or
//! to a reason that is seen, never to nothing.

use egui::{Key, ViewportCommand, ViewportEvent, ViewportId, accesskit::Role};
use localwriter_doc::{Pos, StoryRef};
use localwriter_engine::Selection;
use serde_json::json;

use super::field_tests::{alt, alt_field, alts, select, size, toolbar, two_pictures};
use super::tests::{
    COMMANDS, CTRL, EVENTS, INFOS, NODES, WIDTH, app, backend, button, click, docx_on_disk, field, focus, frames, hidden_frame, minimize, press,
    prompt, sent, strike, text, type_in,
};
use crate::field_drafts::Place;
use crate::{Services, WordApp};

const WINDOW: ViewportId = ViewportId::ROOT;

/// Which field has the text.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Of {
    Description,
    Width,
    TableTitle,
}

const ALL: [Of; 3] = [Of::Description, Of::Width, Of::TableTitle];

/// Only the last paragraph of the document can be edited from now on. Its commands stay available and are refused after they ran.
fn protect(a: &mut WordApp) {
    a.session.run("caret.docEnd", &json!({})).unwrap();
    a.session.run("select.paragraph", &json!({})).unwrap();
    a.session.run("review.restrict", &json!({"exception": "add"})).unwrap();
    a.session.run("review.restrict", &json!({"mode": "readOnly"})).unwrap();
}

/// A document with nothing to save, saved in a file that is not a document any more: a save would write over it.
fn refused(ctx: &egui::Context, of: Of, name: &str) -> (WordApp, std::path::PathBuf) {
    let path = docx_on_disk(name, "x");
    std::fs::write(&path, b"as it was").unwrap();
    let mut a = if of == Of::TableTitle {
        WIDTH.set(2560.0);
        ctx.enable_accesskit();
        let mut a = app("First");
        a.run("text.newParagraph", json!({})).unwrap();
        a.run("insert.table", json!({"rows": 2, "cols": 2})).unwrap();
        let caret = a.session.sel.clone();
        a.run("caret.docEnd", json!({})).unwrap();
        a.run("text.insert", json!({"text": "Last"})).unwrap();
        protect(&mut a);
        a.session.sel = caret;
        a.session.view.alt_text_pane = true;
        focus(WINDOW);
        a
    } else {
        let (mut a, pictures) = two_pictures(ctx, Services::default());
        a.run("caret.docEnd", json!({})).unwrap();
        a.run("text.newParagraph", json!({})).unwrap();
        a.run("text.insert", json!({"text": "Free"})).unwrap();
        protect(&mut a);
        select(&mut a, &pictures[0]);
        a
    };
    a.session.path = Some(path.clone());
    a.session.dirty = false;
    frames(ctx, &mut a, 4);
    let (at, typed) = match of {
        Of::Description => (alt_field(true), "A box"),
        Of::Width => (field(WINDOW, Role::SpinButton, "W:"), "3"),
        Of::TableTitle => (field(WINDOW, Role::TextInput, "Title:"), "A box"),
    };
    click(ctx, &mut a, WINDOW, at);
    type_in(ctx, &mut a, WINDOW, typed);
    press(ctx, &mut a, WINDOW, if of == Of::Description { Key::Tab } else { Key::Enter });
    frames(ctx, &mut a, 3);
    assert!(!a.session.dirty && a.field_drafts.wait(a.session.document_id()), "{of:?}: it is refused");
    (a, path)
}

fn shown_text(of: Of) -> &'static str {
    if of == Of::Width { "3" } else { "A box" }
}

/// What the question says.
fn asked(a: &WordApp) -> String {
    serde_json::to_string(&a.dialog).unwrap()
}

/// Whether the window shows `text` in a label, and whether it tells it as the description of its dialog.
fn on_screen(text: &str) -> [bool; 2] {
    let nodes = NODES.with(|n| n.borrow().get(&WINDOW).cloned()).unwrap();
    let label = |n: &egui::accesskit::Node| n.role() == Role::Label && n.value().or(n.label()).is_some_and(|s| s.contains(text));
    [nodes.iter().any(|(_, n)| label(n)), nodes.iter().any(|(_, n)| n.description().is_some_and(|s| s.contains(text)))]
}

/// Whether the notice of a close that does not happen, over the page, has `text`.
fn notice(text: &str) -> bool {
    let nodes = NODES.with(|n| n.borrow().get(&WINDOW).cloned()).unwrap();
    nodes.iter().any(|(_, n)| n.live() == Some(egui::accesskit::Live::Assertive) && n.value().or(n.label()).is_some_and(|s| s.contains(text)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Shortcut,
    FileClose,
    /// The button of the window.
    Window,
    /// The window asks to quit.
    Quit,
}

const WAYS: [Way; 4] = [Way::Shortcut, Way::FileClose, Way::Window, Way::Quit];

fn close(ctx: &egui::Context, a: &mut WordApp, way: Way) {
    match way {
        Way::Shortcut => {
            strike(ctx, a, WINDOW, CTRL, Key::W);
            let up = egui::Event::Key { key: Key::W, physical_key: None, pressed: false, repeat: false, modifiers: CTRL };
            EVENTS.with(|e| e.borrow_mut().entry(WINDOW).or_default().push(up));
        }
        Way::FileClose => drop(a.run("file.close", json!({}))),
        Way::Window => {
            // The button of the last window asks to quit; that of one of several closes its document.
            if a.window_count() == 1 {
                a.run("file.new", json!({})).unwrap();
                frames(ctx, a, 3);
            }
            INFOS.with(|i| i.borrow_mut().entry(WINDOW).or_default().events.push(ViewportEvent::Close));
        }
        Way::Quit => drop(a.close_requested()),
    }
    frames(ctx, a, 3);
}

/// Every way to close asks, and says what the document did not accept, and why.
#[test]
fn a_close_asks_about_a_text_the_document_refused() {
    for of in ALL {
        for way in WAYS {
            let what = format!("{of:?}, {way:?}");
            let ctx = backend();
            let (mut a, path) = refused(&ctx, of, "refused-asks");
            let document = a.session.document_id();
            close(&ctx, &mut a, way);
            assert_eq!((prompt(&a), a.session.document_id()), (Some("saveChanges"), document), "{what}: nothing happened");
            let said = asked(&a);
            assert!(said.contains(shown_text(of)) && said.contains("only its editable regions can change"), "{what}: {said}");
            assert_eq!(on_screen(&format!("“{}”. The document is protected", shown_text(of))), [true, true], "{what}");
            assert!(!a.quit_requested && a.has_document(), "{what}");
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }
}

/// Save with nothing else to save closes and leaves the file alone; with something else, it is saved. Don't Save closes. Cancel
/// goes back, the text in its field.
#[test]
fn every_answer_about_a_refused_text_is_followed() {
    for of in ALL {
        for way in WAYS {
            for (answer, dirty) in [("Save", false), ("Save", true), ("Don't Save", false), ("Don't Save", true), ("Cancel", false)] {
                let what = format!("{of:?}, {way:?}, {answer}, dirty {dirty}");
                let ctx = backend();
                let (mut a, path) = refused(&ctx, of, "refused-answers");
                a.session.dirty = dirty;
                let document = a.session.document_id();
                close(&ctx, &mut a, way);
                assert_eq!(prompt(&a), Some("saveChanges"), "{what}");
                assert_eq!(on_screen("Your changes will be lost"), [dirty, dirty], "{what}: what there is to lose");
                click(&ctx, &mut a, WINDOW, button(WINDOW, answer));
                frames(&ctx, &mut a, 3);
                assert_eq!(prompt(&a), None, "{what}");
                let closed = a.quit_requested || !a.has_document() || !a.session.is_open(document);
                assert_eq!(closed, answer != "Cancel", "{what}: {:?}", a.status_msg);
                assert_eq!(std::fs::read(&path).unwrap() == b"as it was", !(dirty && answer == "Save"), "{what}: the file");
                let said = a.status_msg.clone().map(|(s, _)| s).unwrap_or_default();
                assert!(!said.contains("Not kept"), "{what}: the question told of it already");
                if answer == "Cancel" {
                    assert!(a.field_drafts.wait(a.session.document_id()), "{what}: the text is gone");
                    if of == Of::Description {
                        let (pos, _) = localwriter_engine::cmd::objects::selected(&a.session).unwrap();
                        assert_eq!((a.typed_in("pane", &Place::Object(pos.clone()), "").as_str(), alt(&a, &pos).as_str()), ("A box", ""), "{what}");
                    }
                    close(&ctx, &mut a, way);
                    assert_eq!(prompt(&a), Some("saveChanges"), "{what}: the second time");
                }
                std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
            }
        }
    }
}

/// A document that was never saved, with something to save: Save asks where, and once that is answered the document closes.
/// The question told of the text already, and does not come back.
#[test]
fn a_refused_text_is_told_of_once_when_save_asks_where() {
    for of in ALL {
        for way in WAYS {
            let what = format!("{of:?}, {way:?}");
            let ctx = backend();
            let (mut a, path) = refused(&ctx, of, "refused-save-as");
            let picked = path.with_file_name("picked.docx");
            let answer = picked.to_string_lossy().into_owned();
            a.services.file_dialog = Some(Box::new(move |_| {
                let (tx, rx) = std::sync::mpsc::channel();
                tx.send(Ok(vec![answer.clone()])).unwrap();
                rx
            }));
            (a.session.path, a.session.dirty) = (None, true);
            let document = a.session.document_id();
            close(&ctx, &mut a, way);
            assert_eq!(prompt(&a), Some("saveChanges"), "{what}");
            assert!(asked(&a).contains(shown_text(of)), "{what}");
            click(&ctx, &mut a, WINDOW, button(WINDOW, "Save"));
            frames(&ctx, &mut a, 4);
            assert!(picked.is_file(), "{what}: it is saved");
            assert_eq!(prompt(&a), None, "{what}: the same question again");
            assert!(a.quit_requested || !a.has_document() || !a.session.is_open(document), "{what}: {:?}", a.status_msg);
            std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
        }
    }
}

/// Two documents, the other one answered first: the question about this one comes, and then the app quits.
#[test]
fn quitting_asks_about_each_document_in_turn() {
    for answer in ["save", "dontSave"] {
        let ctx = backend();
        let (mut a, path) = refused(&ctx, Of::Width, "refused-two");
        let first = a.session.document_id();
        a.run("file.new", json!({})).unwrap();
        a.run("text.insert", json!({"text": "Another"})).unwrap();
        frames(&ctx, &mut a, 3);
        assert!(!a.close_requested());
        frames(&ctx, &mut a, 2);
        let mut seen = Vec::new();
        while prompt(&a) == Some("saveChanges") && seen.len() < 4 {
            seen.push(a.session.document_id());
            let answer = if a.session.document_id() == first { answer } else { "dontSave" };
            a.run("ui.saveChanges", json!({"answer": answer})).unwrap();
            frames(&ctx, &mut a, 2);
        }
        assert_eq!((seen.len(), a.quit_requested), (2, true), "{answer}: {seen:?}");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

/// Closed from the taskbar: the window comes back with the question.
#[test]
fn a_minimized_window_comes_back_to_ask_about_a_refused_text() {
    let ctx = backend();
    let (mut a, path) = refused(&ctx, Of::Width, "refused-minimized");
    minimize(&[WINDOW], true);
    COMMANDS.with(|c| c.borrow_mut().clear());
    INFOS.with(|i| i.borrow_mut().entry(WINDOW).or_default().events.push(ViewportEvent::Close));
    hidden_frame(&ctx, &mut a);
    assert_eq!(prompt(&a), Some("saveChanges"));
    assert!(sent(WINDOW, &ViewportCommand::Minimized(false)));
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// One of two windows on the document closes with the text in it: the document stays open, so nothing is asked, and the other
/// window says what was not kept. Quitting with it in either window asks.
#[test]
fn a_refused_text_in_one_of_two_windows() {
    for quit in [false, true] {
        let ctx = backend();
        let (mut a, path) = refused(&ctx, Of::Description, "refused-windows");
        a.run("view.newWindow", json!({})).unwrap();
        frames(&ctx, &mut a, 3);
        let second = a.active_viewport();
        assert_ne!(second, WINDOW);
        if quit {
            assert!(!a.close_requested());
            assert_eq!(prompt(&a), Some("saveChanges"));
            assert!(asked(&a).contains("A box"));
            a.run("ui.saveChanges", json!({"answer": "save"})).unwrap();
            assert!(a.quit_requested);
        } else {
            a.status("Before");
            // Another text of the same picture, refused for the same reason.
            let (picture, _) = localwriter_engine::cmd::objects::selected(&a.session).unwrap();
            a.type_first_window_for_test(Place::PictureWidth(picture), "3");
            INFOS.with(|i| i.borrow_mut().entry(WINDOW).or_default().events.push(ViewportEvent::Close));
            frames(&ctx, &mut a, 4);
            assert_eq!((a.window_count(), prompt(&a)), (1, None));
            let said = a.status_msg.clone().unwrap().0;
            // The bar has room for a few words alone: they say which text, and the reason comes once, after them.
            assert_eq!(said, "Not kept: “A box” (Alt text). Not kept: “3” (Width). The document is protected: only its editable regions can change.");
            assert!(!a.has_unsaved_documents());
        }
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

/// An agent is refused, and told what to do, not to save first: that would change nothing.
#[test]
fn an_agent_is_told_about_a_refused_text() {
    let ctx = backend();
    let (mut a, path) = refused(&ctx, Of::Width, "refused-agent");
    for force in [false, true] {
        let params = if force { json!({"force": true}) } else { json!({}) };
        let e = crate::control::close_refused(&a, "file.close", &params);
        assert_eq!(e.is_some(), !force);
        assert!(e.is_none_or(|e| !e.contains("save it first") && e.contains("force")), "{e:?}");
        assert_eq!(a.execute("file.close", params).is_ok(), force);
        assert_eq!(prompt(&a), None);
    }
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// What a command answers names it, for scripts and agents: the status bar says it as a person would, whoever passes it on.
#[test]
fn the_status_bar_does_not_name_the_command_that_was_refused() {
    let ctx = backend();
    let (mut a, pictures) = two_pictures(&ctx, Services::default());
    a.run("caret.docEnd", json!({})).unwrap();
    a.run("text.newParagraph", json!({})).unwrap();
    a.run("text.insert", json!({"text": "Free"})).unwrap();
    protect(&mut a);
    select(&mut a, &pictures[0]);
    let e = a.run("object.altText", json!({"text": "A box"})).unwrap_err();
    assert!(e.contains("object.altText"), "{e}");
    let said = "The document is protected: only its editable regions can change.";
    assert_eq!(a.status_msg.clone().unwrap().0, said, "the command's own word");
    a.status(e);
    assert_eq!(a.status_msg.clone().unwrap().0, said, "a dialog that passes it on");
}

/// The fields of a size whose command is not available are not either.
#[test]
fn the_sizes_of_a_document_that_only_reads_are_disabled() {
    let ctx = backend();
    let (mut a, pictures) = two_pictures(&ctx, Services::default());
    let was = size(&a, &pictures[0]);
    a.session.run("review.restrict", &json!({"mode": "readOnly"})).unwrap();
    select(&mut a, &pictures[0]);
    a.session.dirty = false;
    frames(&ctx, &mut a, 3);
    // W, H, the rotation, the four of the crop, and the decorative mark.
    assert_eq!(on_and_off(), (0, 8));
    let reset = || {
        let nodes = NODES.with(|n| n.borrow().get(&WINDOW).cloned()).unwrap();
        nodes.iter().any(|(_, n)| n.role() == Role::Button && n.label() == Some("Reset") && n.is_disabled())
    };
    assert!(reset(), "Reset, of the crop");
    for label in ["W:", "H:"] {
        click(&ctx, &mut a, WINDOW, field(WINDOW, Role::SpinButton, label));
        type_in(&ctx, &mut a, WINDOW, "3");
        press(&ctx, &mut a, WINDOW, Key::Enter);
        frames(&ctx, &mut a, 2);
        assert!(!a.has_unsaved_documents(), "{label} was typed in");
    }
    assert_eq!(size(&a, &pictures[0]), was);
    a.session.doc.settings.protection = None;
    frames(&ctx, &mut a, 2);
    assert_eq!(on_and_off(), (8, 0));

    let others = [
        ("insert.table", json!({"rows": 2, "cols": 2}), "Table Layout", 2),
        ("insert.shape", json!({"kind": "rectangle"}), "Shape Format", 3),
        ("insert.chart", json!({"type": "column"}), "Chart Design", 2),
    ];
    for (command, params, tab, count) in others {
        let ctx = backend();
        WIDTH.set(2560.0);
        ctx.enable_accesskit();
        let mut a = app("First");
        a.run(command, params).unwrap();
        a.run("ui.tab", json!({"tab": tab})).unwrap();
        a.session.run("review.restrict", &json!({"mode": "readOnly"})).unwrap();
        focus(WINDOW);
        frames(&ctx, &mut a, 4);
        assert_eq!(on_and_off(), (0, count), "{tab}");
        a.session.doc.settings.protection = None;
        frames(&ctx, &mut a, 2);
        assert_eq!(on_and_off(), (count, 0), "{tab}");
    }
}

/// The number fields and the check boxes of the window, those that work and those that do not.
fn on_and_off() -> (usize, usize) {
    let nodes = NODES.with(|n| n.borrow().get(&WINDOW).cloned()).unwrap();
    let fields = nodes.iter().filter(|(_, n)| matches!(n.role(), Role::SpinButton | Role::CheckBox));
    let (off, on): (Vec<_>, Vec<_>) = fields.partition(|(_, n)| n.is_disabled());
    (on.len(), off.len())
}

/// Back in the field of a refused text, Enter says again why it is not in the document, not the click in it; a save says it
/// too. Undo has nothing to take back.
#[test]
fn a_refused_text_is_offered_again() {
    for of in ALL {
        let ctx = backend();
        let (mut a, path) = refused(&ctx, of, "refused-again");
        let status = |a: &WordApp| a.status_msg.clone().unwrap().0;
        a.status("Before");
        a.pause_typing();
        let at = match of {
            Of::Description => alt_field(true),
            Of::Width => field(WINDOW, Role::SpinButton, "W:"),
            Of::TableTitle => field(WINDOW, Role::TextInput, "Title:"),
        };
        click(&ctx, &mut a, WINDOW, at);
        frames(&ctx, &mut a, 2);
        assert_eq!(status(&a), "Before", "{of:?}: the click");
        press(&ctx, &mut a, WINDOW, if of == Of::Description { Key::Tab } else { Key::Enter });
        frames(&ctx, &mut a, 3);
        assert!(status(&a).contains("editable regions"), "{of:?}, Enter: {}", status(&a));
        a.status("Before");
        strike(&ctx, &mut a, WINDOW, CTRL, Key::S);
        frames(&ctx, &mut a, 3);
        assert!(status(&a).contains("editable regions"), "{of:?}, Ctrl+S: {}", status(&a));
        assert!(a.field_drafts.wait(a.session.document_id()));
        a.session.reset_history();
        assert!(!crate::chrome::qat_enabled(&a, "edit.undo"), "{of:?}");
        a.status("Before");
        frames(&ctx, &mut a, 2);
        a.run("file.save", json!({})).unwrap();
        frames(&ctx, &mut a, 1);
        assert!(status(&a).contains("editable regions"), "{of:?}, a save: {}", status(&a));
        // The document takes it now, and has something to save.
        a.session.doc.settings.protection = None;
        a.run("file.close", json!({})).unwrap();
        assert!(a.session.dirty && asked(&a).contains(r#""refused":[]"#), "{of:?}: {}", asked(&a));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

/// Save lets go only of what the question told of: a text that came up since is asked about too, also when the save offered it to
/// the document first.
#[test]
fn save_does_not_drop_a_text_the_question_did_not_tell() {
    for dirty in [false, true] {
        let ctx = backend();
        let (mut a, path) = refused(&ctx, Of::Description, "refused-untold");
        a.session.dirty = dirty;
        let (first, _) = localwriter_engine::cmd::objects::selected(&a.session).unwrap();
        a.run("file.close", json!({})).unwrap();
        assert!(asked(&a).contains("A box"));
        a.type_for_test(Place::PictureHeight(first.clone()), "44");
        a.run("ui.saveChanges", json!({"answer": "save"})).unwrap();
        assert_eq!(prompt(&a), Some("saveChanges"), "dirty {dirty}");
        assert!(asked(&a).contains("44") && !asked(&a).contains("A box"), "{}", asked(&a));
        // The same field, with another text.
        a.type_for_test(Place::Object(first.clone()), "One");
        a.run("ui.saveChanges", json!({"answer": "save"})).unwrap();
        assert!(asked(&a).contains("One"), "{}", asked(&a));
        a.type_for_test(Place::Object(first), "Another");
        a.session.dirty = dirty;
        a.run("ui.saveChanges", json!({"answer": "save"})).unwrap();
        assert!(asked(&a).contains("Another"), "{}", asked(&a));
        a.run("ui.saveChanges", json!({"answer": "save"})).unwrap();
        assert!(!a.has_document() && prompt(&a).is_none());
        assert_eq!(std::fs::read(&path).unwrap() == b"as it was", !dirty);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

/// A text with no place to go any more, and nothing else to save: the first close says it, over the page, and the next closes.
#[test]
fn a_close_that_loses_a_text_says_so_first() {
    for quit in [false, true] {
        let ctx = backend();
        let (mut a, _) = two_pictures(&ctx, Services::default());
        click(&ctx, &mut a, WINDOW, alt_field(true));
        type_in(&ctx, &mut a, WINDOW, "A box");
        // Not through the app.
        a.session.touch();
        a.session.dirty = false;
        // The field that is still in use lets go of the keyboard first.
        let close = |a: &mut WordApp| {
            if quit {
                a.close_requested();
            } else {
                a.run("file.close", json!({})).unwrap();
            }
            frames(&ctx, a, 3);
            a.quit_requested || !a.has_document()
        };
        assert!(!close(&mut a), "quit {quit}");
        assert!(a.status_msg.clone().unwrap().0.contains("A box") && a.has_document(), "quit {quit}");
        assert!(notice("A box"), "quit {quit}");
        assert!(close(&mut a), "quit {quit}: {:?}", prompt(&a));
    }
}

/// Whatever keeps the command that the question held back from running is said over the page.
#[test]
fn the_reason_of_a_close_that_fails_is_seen() {
    let ctx = backend();
    ctx.enable_accesskit();
    let mut a = app("First");
    frames(&ctx, &mut a, 2);
    a.run("file.close", json!({})).unwrap();
    match &mut a.dialog {
        Some(crate::dialogs::Dialog::SaveChanges { then, .. }) => *then = "no.such".into(),
        other => panic!("{other:?}"),
    }
    frames(&ctx, &mut a, 2);
    click(&ctx, &mut a, WINDOW, button(WINDOW, "Don't Save"));
    frames(&ctx, &mut a, 2);
    assert!(a.status_msg.clone().unwrap().0.contains("no.such") && notice("no.such"));
}

/// A long text is known by its beginning.
#[test]
fn a_long_refused_text_is_cut() {
    let line = crate::refused_line("Alt text", &"é".repeat(500), "Why.");
    assert!(line.contains(&format!("{}…", "é".repeat(200))) && line.ends_with("Why.") && line.chars().count() < 230, "{line}");
    assert!(!crate::refused_line("Alt text", &"é".repeat(200), "Why.").contains('…'));
}

/// What Esc threw away after the pause had given it does not come back with Redo.
#[test]
fn redo_does_not_bring_back_what_esc_threw_away() {
    let ctx = backend();
    let (mut a, pictures) = two_pictures(&ctx, Services::default());
    click(&ctx, &mut a, WINDOW, alt_field(true));
    type_in(&ctx, &mut a, WINDOW, "tea");
    a.pause_typing();
    frames(&ctx, &mut a, 2);
    assert_eq!(alt(&a, &pictures[0]), "tea");
    press(&ctx, &mut a, WINDOW, Key::Escape);
    frames(&ctx, &mut a, 2);
    assert!(!a.session.can_redo());
    let _ = a.run("edit.redo", json!({}));
    assert_eq!(alts(&a), ["", ""]);
    // Undo and Redo of what was done before go on as they were.
    a.run("edit.undo", json!({})).unwrap();
    assert!(a.session.can_redo());
}

/// The status of the command that runs in the same frame does not cover what became of a text.
#[test]
fn a_command_does_not_cover_what_is_said_of_a_text() {
    for command in ["edit.undo", "edit.replaceAll", "file.save"] {
        let ctx = backend();
        let path = docx_on_disk("said", "x");
        let (mut a, _) = two_pictures(&ctx, Services::default());
        a.session.path = Some(path.clone());
        frames(&ctx, &mut a, 2);
        click(&ctx, &mut a, WINDOW, alt_field(true));
        type_in(&ctx, &mut a, WINDOW, "A box");
        // Not through the app.
        a.session.touch();
        if command == "edit.undo" {
            click(&ctx, &mut a, WINDOW, toolbar(&ctx, command));
        } else {
            a.run(command, if command == "file.save" { json!({}) } else { json!({"text": "First", "replace": "1st"}) }).unwrap();
            a.status("Done");
        }
        frames(&ctx, &mut a, 2);
        let said = a.status_msg.clone().map(|(s, _)| s).unwrap_or_default();
        assert!(said.contains("A box"), "{command}: {said}");
        assert_eq!(said.contains("Done"), command != "edit.undo", "{command}: {said}");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

/// The assistant rewrites the passage picked in a cell though the title typed for the table goes in just before: that is the
/// only change, and not to the passage. A passage with the table in it would lose the title.
#[test]
fn a_title_given_before_the_answer_does_not_refuse_the_edit() {
    for (what, applied) in [("cell", true), ("changed", false), ("table", false)] {
        let ctx = backend();
        let mut a = app("First");
        a.run("insert.table", json!({"rows": 1, "cols": 2})).unwrap();
        a.run("text.insert", json!({"text": "Old"})).unwrap();
        a.run("select.paragraph", json!({})).unwrap();
        let (table, _, _) = a.session.sel.focus.path.cell().unwrap();
        if what == "table" {
            a.session.sel = Selection { anchor: Pos::body(0, 0), focus: Pos::body(2, 0) };
        }
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        let (stream, _deltas, done) = localwriter_ai::Stream::by_hand();
        a.ai.ask_for_test(stream);
        a.ai.based_on_for_test(basis);
        a.type_for_test(Place::TableTitle(StoryRef::Body, table.clone()), "Prices");
        if what == "changed" {
            a.session.touch();
        }
        let open = crate::ai_edit::Target::Selection;
        done.send(Ok(format!("{}\nNew\n{}", open.open(), open.close()))).unwrap();
        ctx.run_ui(egui::RawInput::default(), |ui| crate::ai_ui::show(&mut a, ui.ctx())).drop_without_applying_deltas();
        assert_eq!(text(&a).contains("New"), applied, "{what}: {}", text(&a));
        let title = a.session.doc.table(StoryRef::Body, &table).unwrap().props.caption.clone();
        assert_eq!(title.as_deref(), (what != "changed").then_some("Prices"), "{what}");
    }
}

/// Esc in the field gives a refused text up: nothing is asked any more. Another edit moves what it was for: the text is said.
#[test]
fn a_refused_text_can_be_given_up() {
    for edited in [false, true] {
        let ctx = backend();
        let (mut a, path) = refused(&ctx, Of::Description, "refused-given-up");
        if edited {
            let picture = a.session.sel.clone();
            a.run("caret.docEnd", json!({})).unwrap();
            a.run("text.insert", json!({"text": "!"})).unwrap();
            a.session.sel = picture;
            frames(&ctx, &mut a, 3);
            let said = a.status_msg.clone().unwrap().0;
            assert!(said.contains("You had typed: A box"), "{said}");
        } else {
            click(&ctx, &mut a, WINDOW, alt_field(true));
            press(&ctx, &mut a, WINDOW, Key::Escape);
            frames(&ctx, &mut a, 2);
            assert!(!a.has_unsaved_documents(), "it is asked about still");
        }
        assert!(!a.field_drafts.wait(a.session.document_id()), "edited {edited}");
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}

/// Typed on after the pause had it refused, with the keyboard in the field all along, it is offered again as it is now.
#[test]
fn a_refused_text_typed_on_is_offered_again() {
    let ctx = backend();
    let (mut a, path) = refused(&ctx, Of::Description, "refused-typed-on");
    let (picture, _) = localwriter_engine::cmd::objects::selected(&a.session).unwrap();
    click(&ctx, &mut a, WINDOW, alt_field(true));
    a.pause_typing();
    frames(&ctx, &mut a, 2);
    assert!(!a.field_drafts.can_give(a.session.document_id()), "the pause offered it");
    a.session.doc.settings.protection = None;
    press(&ctx, &mut a, WINDOW, Key::End);
    type_in(&ctx, &mut a, WINDOW, "c");
    press(&ctx, &mut a, WINDOW, Key::Tab);
    frames(&ctx, &mut a, 2);
    assert_eq!(alt(&a, &picture), "A boxc");
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}
