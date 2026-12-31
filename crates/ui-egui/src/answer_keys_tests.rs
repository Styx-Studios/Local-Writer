use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;

use egui::Modifiers;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use localwriter_doc::{Document, StoryRef};
use localwriter_engine::Session;
use serde_json::{Value, json};

use super::*;
use crate::dialogs::Dialog;
use crate::{Services, WordApp};

type App = Harness<'static, WordApp>;

/// A folder of one test, gone with it.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!("localwriter-answer-keys-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir(&folder).unwrap();
        Self(folder)
    }

    fn files(&self) -> usize {
        std::fs::read_dir(&self.0).unwrap().count()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if let Err(why) = std::fs::remove_dir_all(&self.0) {
            eprintln!("left behind: {} ({why})", self.0.display());
        }
    }
}

fn harness_with(text: &str, services: Services) -> App {
    let app = WordApp::new(Session::new(Document::from_text(text)), services);
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).build_ui_state(
        |ui, app: &mut WordApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(4);
    assert!(h.state().canvas.focused, "the page starts with the keyboard");
    h
}

fn harness(text: &str) -> App {
    harness_with(text, Services::default())
}

fn run(h: &mut App, command: &str, params: Value) {
    h.state_mut().run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
}

/// The key goes down and stays down: the system repeats it.
fn hold(h: &mut App, key: Key) {
    for _ in 0..6 {
        h.key_down(key);
        h.run_steps(1);
    }
}

/// Text as the keyboard sends it, the press of its first key before it: the box of Search takes a text that comes alone for
/// the letter of the shortcut that opened it.
fn typed(h: &mut App, key: Key, text: &str) {
    h.key_down(key);
    h.event(Event::Text(text.into()));
    h.key_up(key);
}

fn let_go(h: &mut App, key: Key) {
    h.key_up(key);
    h.run_steps(2);
}

fn press(h: &mut App, key: Key) {
    h.key_press(key);
    h.run_steps(3);
}

fn body(h: &App) -> String {
    h.state().session.doc.plain_text(StoryRef::Body)
}

fn lines(h: &App) -> usize {
    body(h).trim_end_matches('\n').matches('\n').count() + 1
}

fn dialog(h: &App) -> Option<&'static str> {
    h.state().dialog.as_ref().map(Dialog::name)
}

/// A document with a file, changed since: closing it asks.
fn changed(folder: &Folder) -> (App, PathBuf, Vec<u8>) {
    let mut h = harness("As it was.");
    let path = folder.0.join("letter.docx");
    run(&mut h, "file.save", json!({"path": path.to_string_lossy()}));
    let saved = std::fs::read(&path).unwrap();
    run(&mut h, "text.insert", json!({"text": "Not to be kept. "}));
    h.run_steps(2);
    (h, path, saved)
}

// ── Questions ──────────────────────────────────────────────────────────

/// The key that was down when "Save changes?" came up, on the page or on File › Close, does not answer it.
#[test]
fn a_held_key_does_not_answer_save_changes() {
    for key in [Key::Enter, Key::Space] {
        let folder = Folder::new();
        let (mut h, path, saved) = changed(&folder);
        h.key_down(key);
        h.run_steps(1);
        run(&mut h, "file.close", json!({}));
        hold(&mut h, key);
        assert_eq!(dialog(&h), Some("saveChanges"), "{key:?} held answered the question");
        assert_eq!(std::fs::read(&path).unwrap(), saved, "{key:?} held saved over the original");
        let_go(&mut h, key);

        press(&mut h, Key::Enter);
        assert_eq!(dialog(&h), None, "a new press is an answer");
        assert_ne!(std::fs::read(&path).unwrap(), saved, "and the answer is Save");
    }
}

/// The shortcut and an Enter in one slow pass.
#[test]
fn an_enter_that_comes_with_ctrl_w_does_not_answer_its_question() {
    let folder = Folder::new();
    let (mut h, path, saved) = changed(&folder);
    let event = |key, pressed, modifiers| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    let events = [(Key::W, true, Modifiers::COMMAND), (Key::W, false, Modifiers::COMMAND)].map(|(k, p, m)| event(k, p, m));
    h.input_mut().events.extend(events);
    h.input_mut().events.extend([true, false].map(|p| event(Key::Enter, p, Modifiers::NONE)));
    h.run_steps(3);
    assert_eq!(dialog(&h), Some("saveChanges"));
    assert_eq!(std::fs::read(&path).unwrap(), saved);
}

/// Escape held closes the question and nothing under it.
#[test]
fn a_held_escape_puts_away_the_question_alone() {
    let folder = Folder::new();
    let (mut h, _path, _saved) = changed(&folder);
    run(&mut h, "view.fullScreen", json!({"value": true}));
    run(&mut h, "file.close", json!({}));
    h.run_steps(3);
    assert_eq!(dialog(&h), Some("saveChanges"));
    hold(&mut h, Key::Escape);
    assert_eq!(dialog(&h), None);
    assert!(h.state().session.view.full_screen, "the same Escape left full screen");
}

/// Alt+Q, "Save As", Enter: the app's own file list comes up with a name in it, and saves on the next Enter.
#[test]
fn the_enter_that_runs_save_as_does_not_save() {
    let folder = Folder::new();
    let no_system_dialog = Services {
        file_dialog: Some(Box::new(|_| {
            let (tx, rx) = channel();
            tx.send(Err("no portal".to_string())).unwrap();
            rx
        })),
        ..Default::default()
    };
    let mut h = harness_with("A draft.", no_system_dialog);
    h.state_mut().file_browser.last_dir = Some(folder.0.clone());
    h.key_press_modifiers(Modifiers::ALT, Key::Q);
    h.run_steps(4);
    assert_eq!(dialog(&h), Some("commands"));
    typed(&mut h, Key::S, "Save As");
    h.run_steps(2);
    hold(&mut h, Key::Enter);
    assert!(h.state().file_browser.open.is_some(), "saved with nobody having seen the name");
    assert_eq!(folder.files(), 0);
    let_go(&mut h, Key::Enter);
    assert!(h.ctx.text_edit_focused(), "the name has the keyboard");
    press(&mut h, Key::Enter);
    assert!(h.state().file_browser.open.is_none(), "a new press saves");
    assert_eq!(folder.files(), 1);
}

/// Alt+Q, "word count", Enter, as the usage script does, in both of its languages.
#[test]
fn a_command_typed_by_its_name_in_search_runs() {
    for (language, name) in [("en", "word count"), ("pt-br", "contagem de palavras")] {
        let mut h = harness("One two three.");
        run(&mut h, "ui.language", json!({"value": language}));
        h.key_press_modifiers(Modifiers::ALT, Key::Q);
        h.run_steps(4);
        assert_eq!(dialog(&h), Some("commands"));
        typed(&mut h, Key::W, name);
        h.run_steps(2);
        press(&mut h, Key::Enter);
        assert_eq!(dialog(&h), Some("wordCount"), "{language}");
    }
}

/// Enter or Space on a button of the ribbon opens its dialog and confirms nothing.
#[test]
fn a_key_on_a_focused_ribbon_button_only_opens_its_dialog() {
    for key in [Key::Enter, Key::Space] {
        let mut h = harness("One two three.");
        h.state_mut().ui.tab = "Review".into();
        h.run_steps(3);
        h.get_by_label("Word Count").focus();
        h.run_steps(2);
        hold(&mut h, key);
        assert_eq!(dialog(&h), Some("wordCount"), "{key:?}: closed with nobody having read it");
        let_go(&mut h, key);
        assert_eq!(dialog(&h), Some("wordCount"), "{key:?}");
        press(&mut h, Key::Enter);
        assert_eq!(dialog(&h), None, "{key:?}: a new press is the dialog's");
        assert_eq!(body(&h).trim_end(), "One two three.", "{key:?}: nothing of it reached the page");
    }
}

/// The Enter that confirms a dialog is not the page's, which comes back while the key is down.
#[test]
fn the_enter_that_confirmed_a_dialog_makes_no_lines() {
    let mut h = harness("One.");
    run(&mut h, "ui.dialog", json!({"name": "paragraph"}));
    h.run_steps(4);
    hold(&mut h, Key::Enter);
    assert_eq!((dialog(&h), lines(&h)), (None, 1));
    let_go(&mut h, Key::Enter);
    press(&mut h, Key::Enter);
    assert_eq!(lines(&h), 2, "the next one is the page's");
}

// ── What goes on as it was ─────────────────────────────────────────────

#[test]
fn enter_held_on_the_page_makes_a_line_each_time() {
    let mut h = harness("One.");
    hold(&mut h, Key::Enter);
    assert_eq!(lines(&h), 7);
}

/// Find and Replace stays open beside the page, whose Enter is still its own.
#[test]
fn enter_on_the_page_beside_find_is_a_line_and_not_a_search() {
    let mut h = harness("One.");
    run(&mut h, "ui.dialog", json!({"name": "find"}));
    h.run_steps(4);
    h.state_mut().canvas.want_focus = true;
    h.run_steps(3);
    assert!(h.state().canvas.focused);
    hold(&mut h, Key::Enter);
    assert_eq!((dialog(&h), lines(&h)), (Some("find"), 7));
}

/// Enter in Find's box searches and leaves nothing with the keyboard: the shortcuts are the document's again, and what is
/// typed in the box or pressed on a button of the dialog is not.
#[test]
fn the_shortcuts_work_beside_find_after_a_search() {
    let folder = Folder::new();
    let (mut h, path, saved) = changed(&folder);
    run(&mut h, "document.setText", json!({"text": "one two one two one"}));
    run(&mut h, "caret.docStart", json!({}));
    run(&mut h, "ui.dialog", json!({"name": "find"}));
    h.run_steps(4);
    h.event(Event::Text("two".into()));
    h.run_steps(2);
    let undo = h.state().session.undo_depth();
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.run_steps(2);
    assert_eq!(h.state().session.undo_depth(), undo, "the box has the keyboard");

    press(&mut h, Key::Enter);
    assert_eq!(dialog(&h), Some("find"));
    let first = h.state().session.sel.clone();
    assert_eq!(h.state().session.selected_text().trim(), "two");
    press(&mut h, Key::F3);
    assert_eq!(h.state().session.selected_text().trim(), "two");
    assert_ne!(h.state().session.sel, first, "F3 did not go to the next one");
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(3);
    assert!(!h.state().session.dirty, "Mod+S did not save");
    assert_ne!(std::fs::read(&path).unwrap(), saved);
}

/// A space typed is never lost: on the page, with a dialog beside it, or in a field.
#[test]
fn a_space_is_written_on_the_page_and_in_a_field() {
    let space = |h: &mut App| {
        for _ in 0..3 {
            h.key_down(Key::Space);
            h.event(Event::Text(" ".into()));
            h.run_steps(1);
        }
        h.key_up(Key::Space);
        h.run_steps(1);
    };
    let mut h = harness("");
    space(&mut h);
    h.event(Event::Text("x".into()));
    h.run_steps(2);
    assert_eq!(body(&h).trim_end_matches('\n'), "   x", "the page");

    run(&mut h, "ui.dialog", json!({"name": "commands"}));
    h.run_steps(4);
    typed(&mut h, Key::A, "a");
    space(&mut h);
    h.event(Event::Text("b".into()));
    h.run_steps(2);
    let Some(Dialog::Commands { query, .. }) = &h.state().dialog else { panic!("no search") };
    assert_eq!(query, "a   b", "the field");
}

/// Enter and Space click the button that has the keyboard, and not the default one.
#[test]
fn a_focused_button_is_clicked_by_enter_and_by_space() {
    for key in [Key::Enter, Key::Space] {
        let folder = Folder::new();
        let (mut h, path, saved) = changed(&folder);
        run(&mut h, "file.close", json!({}));
        h.run_steps(4);
        h.get_by_label("Cancel").focus();
        h.run_steps(2);
        press(&mut h, key);
        assert_eq!(dialog(&h), None, "{key:?}");
        assert_eq!(std::fs::read(&path).unwrap(), saved, "{key:?} saved from Cancel");
        assert!(body(&h).starts_with("Not to be kept."), "{key:?}: nothing closed either");
    }
}

/// What an input method commits, and what a dead key composes, reach the page beside nothing and a field of a dialog.
#[test]
fn composed_text_arrives_whole() {
    let mut h = harness("");
    let compose = |h: &mut App| {
        h.event(Event::Ime(egui::ImeEvent::Preedit { text: "´".into(), active_range_chars: None }));
        h.run_steps(1);
        h.event(Event::Ime(egui::ImeEvent::Commit("é".into())));
        h.run_steps(1);
        typed(h, Key::A, "ã");
        h.run_steps(2);
    };
    compose(&mut h);
    assert_eq!(body(&h).trim_end(), "éã");
    run(&mut h, "ui.dialog", json!({"name": "commands"}));
    h.run_steps(4);
    compose(&mut h);
    let Some(Dialog::Commands { query, .. }) = &h.state().dialog else { panic!("no search") };
    assert_eq!(query, "éã");
}

// ── A dialog has the keyboard from the start ───────────────────────────

/// Typing while a dialog opens writes nothing on the page behind it.
#[test]
fn what_is_typed_as_a_dialog_opens_does_not_reach_the_page() {
    for name in ["font", "paragraph", "tabs", "borders", "pageSetup", "zoom", "wordCount", "about", "newStyle"] {
        let mut h = harness("One.");
        run(&mut h, "ui.dialog", json!({"name": name}));
        assert_eq!(dialog(&h), Some(name));
        for _ in 0..8 {
            h.event(Event::Text("z".into()));
            h.run_steps(1);
        }
        assert_eq!(body(&h).trim_end(), "One.", "{name}: the page took what was typed");
        assert!(!h.state().canvas.focused, "{name}: the page kept the keyboard");
        assert!(h.ctx.memory(|m| m.focused()).is_some(), "{name}: nothing has the keyboard");
        press(&mut h, Key::Escape);
        assert_eq!(dialog(&h), None, "{name}");
        h.event(Event::Text("z".into()));
        h.run_steps(2);
        assert!(body(&h).contains('z'), "{name}: the page has the keyboard back");
    }
}

/// The first control has the keyboard because the dialog opened, so Enter is still OK.
#[test]
fn enter_confirms_a_dialog_nobody_moved_in() {
    for name in ["font", "paragraph", "zoom"] {
        let mut h = harness("One.");
        run(&mut h, "ui.dialog", json!({"name": name}));
        h.run_steps(4);
        press(&mut h, Key::Enter);
        assert_eq!(dialog(&h), None, "{name}");
    }
}

// ── Behind a card, a dialog, a list ────────────────────────────────────

fn release() -> craft_update::Release {
    craft_update::Release {
        version: craft_update::version::parse("99.0.0"),
        tag: "v99.0.0".into(),
        name: "Local Writer 99.0.0".into(),
        ..Default::default()
    }
}

/// The update card is over the document and over a dialog: no key reaches what is behind it.
#[test]
fn the_keyboard_does_not_act_behind_the_update_card() {
    let mut h = harness("One two three.");
    run(&mut h, "select.all", json!({}));
    h.run_steps(2);
    let before = h.state().session.undo_depth();
    h.state_mut().updates_rt.updater.offer_without_a_pause(release());
    h.run_steps(4);
    assert!(h.ctx.memory(|m| m.top_modal_layer()).is_some(), "the card is up");
    h.event(Event::Text("typed".into()));
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.key_press_modifiers(Modifiers::COMMAND, Key::W);
    h.key_press_modifiers(Modifiers::ALT, Key::Q);
    h.key_press(Key::F7);
    h.run_steps(3);
    assert_eq!((h.state().session.undo_depth(), dialog(&h)), (before, None), "a key acted behind the card");
    assert!(h.state().has_document() && body(&h).starts_with("One two three."));

    let mut h = harness("One.");
    run(&mut h, "ui.dialog", json!({"name": "paragraph"}));
    h.run_steps(4);
    h.state_mut().updates_rt.updater.offer_without_a_pause(release());
    h.run_steps(4);
    assert!(h.ctx.memory(|m| m.top_modal_layer()).is_some(), "the card is up");
    press(&mut h, Key::Enter);
    assert_eq!(dialog(&h), Some("paragraph"), "Enter confirmed the dialog behind the card");
}

/// A dialog that is open keeps the shortcuts from the document, until the page is clicked.
#[test]
fn a_shortcut_on_a_dialogs_button_does_not_reach_the_document() {
    let mut h = harness("One two three.");
    run(&mut h, "select.all", json!({}));
    run(&mut h, "ui.dialog", json!({"name": "paragraph"}));
    h.run_steps(4);
    let before = h.state().session.undo_depth();
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.run_steps(2);
    assert_eq!(h.state().session.undo_depth(), before);
    // The page behind can still be used with the mouse, and then it hears.
    h.state_mut().canvas.want_focus = true;
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.run_steps(2);
    assert_eq!(h.state().session.undo_depth(), before + 1);
}

/// Full screen and Focus are not questions: the document hears.
#[test]
fn full_screen_and_focus_silence_nothing() {
    for command in ["view.fullScreen", "view.focus"] {
        let mut h = harness("One.");
        run(&mut h, command, json!({"value": true}));
        h.run_steps(3);
        assert!(crate::keys::document_hears(h.state(), &h.ctx), "{command}");
    }
}

/// The menu that the right button opens leaves the keyboard with the page: what is typed over it does not reach the text, and
/// a shortcut puts it away and runs.
#[test]
fn keys_over_the_menu_of_the_page_leave_the_text_alone() {
    let open = || {
        let mut h = harness("One two three.");
        run(&mut h, "select.all", json!({}));
        h.run_steps(2);
        // On the selected text, which stays selected.
        let app = h.state_mut();
        let caret = app.session.layout().caret(&localwriter_doc::Pos::body(0, 5)).unwrap();
        let at = crate::canvas::page_to_screen(app, caret.page, caret.x, caret.top + caret.height / 2.0).unwrap();
        h.event(Event::PointerMoved(at));
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
            h.run_steps(1);
        }
        h.run_steps(3);
        assert!(h.state().canvas.context_menu_open && h.state().canvas.focused, "the menu, with the keyboard still on the page");
        h
    };
    let mut h = open();
    let (before, sel) = (body(&h), h.state().session.sel.clone());
    h.event(Event::Text("x".into()));
    h.run_steps(2);
    for key in [Key::Delete, Key::Backspace, Key::Enter, Key::ArrowLeft] {
        press(&mut h, key);
        assert_eq!(body(&h), before, "{key:?}");
    }
    assert_eq!(h.state().session.sel, sel, "the caret moved behind the menu");
    press(&mut h, Key::Escape);
    assert!(!h.state().canvas.context_menu_open);
    run(&mut h, "select.all", json!({}));
    press(&mut h, Key::Delete);
    assert_eq!(body(&h).trim(), "", "with no menu the page hears again");

    let mut h = open();
    let undo = h.state().session.undo_depth();
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.run_steps(3);
    assert!(!h.state().canvas.context_menu_open, "the menu stayed over what the shortcut did");
    assert_eq!(h.state().session.undo_depth(), undo + 1);
}

/// Escape closes the open list of a dialog, and the next one the dialog.
#[test]
fn escape_closes_the_list_and_then_the_dialog() {
    let mut h = harness("One.");
    run(&mut h, "ui.dialog", json!({"name": "paragraph"}));
    h.run_steps(4);
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Alignment:").click();
    h.run_steps(3);
    assert!(egui::Popup::is_any_open(&h.ctx), "the list is open");
    press(&mut h, Key::Escape);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert_eq!(dialog(&h), Some("paragraph"), "one Escape closed the list and the dialog");
    press(&mut h, Key::Escape);
    assert_eq!(dialog(&h), None);
}

/// "Check for Updates" says how it went in a window that Escape closes, and Ctrl+W asks nothing over it.
#[test]
fn escape_closes_the_result_of_a_check_and_ctrl_w_waits() {
    let folder = Folder::new();
    let (mut h, _path, _saved) = changed(&folder);
    let app = h.state_mut();
    app.updates_rt.updater = craft_update::updater::Updater::new(&craft_update::suite::LOCALWRITER, env!("CARGO_PKG_VERSION"))
        .with_source(std::sync::Arc::new(|| Ok(None)));
    crate::updates_ui::check(app);
    for _ in 0..200 {
        h.run_steps(2);
        if h.state().updates_rt.status_message.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(h.state().updates_rt.status_message.is_some(), "the check answered");
    h.key_press_modifiers(Modifiers::COMMAND, Key::W);
    h.run_steps(3);
    assert_eq!(dialog(&h), None, "the question came up over the result");
    press(&mut h, Key::Escape);
    assert!(!h.state().updates_rt.manual_window_open);
    h.key_press_modifiers(Modifiers::COMMAND, Key::W);
    h.run_steps(3);
    assert_eq!(dialog(&h), Some("saveChanges"));
}

/// Insert › Table by the grid leaves the caret in the first cell, and the keyboard with the page.
#[test]
fn typing_after_the_table_grid_goes_to_the_first_cell() {
    let mut h = harness("");
    h.state_mut().ui.tab = "Insert".into();
    h.run_steps(3);
    h.get_by_label("Add a Table").click();
    h.run_steps(3);
    let title = h.get_by_label("Insert Table").rect();
    let square = title.left_bottom() + egui::vec2(8.0, 14.0);
    h.hover_at(square);
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: square, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
    assert!(h.state().canvas.focused, "the page does not have the keyboard");
    h.event(Event::Text("cell".into()));
    h.run_steps(2);
    assert!(body(&h).contains("cell"), "what was typed was lost");
}

/// Ctrl+O asks for a file with no document open and on the File page, wherever the keyboard was before.
#[test]
fn ctrl_o_works_with_no_document_and_on_the_file_page() {
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    for place in ["the Start screen", "an empty window", "after the last document closed", "File › Home"] {
        let (count, before) = (asked.clone(), asked.get());
        let services = Services {
            file_dialog: Some(Box::new(move |_| {
                count.set(count.get() + 1);
                let (tx, rx) = channel();
                tx.send(Ok(Vec::new())).unwrap();
                rx
            })),
            ..Default::default()
        };
        let mut h = harness_with("One.", services);
        match place {
            "the Start screen" | "an empty window" => assert!(h.state_mut().start_screen()),
            "File › Home" => run(&mut h, "ui.backstage", json!({"page": "home"})),
            _ => run(&mut h, "file.close", json!({"force": true})),
        }
        h.run_steps(3);
        if place == "an empty window" {
            press(&mut h, Key::Escape);
            assert!(!h.state().ui.backstage && !h.state().has_document());
        }
        h.key_press_modifiers(Modifiers::COMMAND, Key::O);
        h.run_steps(3);
        assert_eq!(asked.get(), before + 1, "{place}");
    }
}

/// The document under the File page does not change by a shortcut nobody sees the effect of.
#[test]
fn a_shortcut_on_the_file_page_leaves_the_document_alone() {
    let mut h = harness("One two three.");
    run(&mut h, "select.all", json!({}));
    run(&mut h, "ui.backstage", json!({"page": "home"}));
    h.run_steps(3);
    let before = h.state().session.undo_depth();
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    h.run_steps(2);
    assert_eq!(h.state().session.undo_depth(), before);
}

// ── A shortcut held down ───────────────────────────────────────────────

/// A held key as a system repeats it, with the modifiers of its shortcut.
fn hold_shortcut(h: &mut App, key: Key, modifiers: Modifiers) {
    for _ in 0..5 {
        h.input_mut().events.push(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
        h.run_steps(1);
    }
    h.input_mut().events.push(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
    h.run_steps(1);
}

#[test]
fn a_held_shortcut_runs_once_and_what_moves_or_undoes_goes_on() {
    let mut h = harness("One two three.");
    run(&mut h, "select.all", json!({}));
    let steps = |h: &App| h.state().session.undo_depth();
    let before = steps(&h);
    hold_shortcut(&mut h, Key::I, Modifiers::COMMAND);
    assert_eq!(steps(&h), before + 1, "held Mod+I ran more than once");

    // Undo repeats.
    for _ in 0..3 {
        run(&mut h, "format.bold", json!({}));
    }
    let before = steps(&h);
    hold_shortcut(&mut h, Key::Z, Modifiers::COMMAND);
    assert!(steps(&h) + 2 <= before, "held Mod+Z undid once: {before} to {}", steps(&h));
}

// ── The rules alone ────────────────────────────────────────────────────

fn enter(pressed: bool) -> Event {
    Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

/// One pass at `time`, with a system dialog that closed right before it if `dialog`: how many presses of Enter are left.
fn pass(ctx: &Context, time: f64, events: Vec<Event>, dialog: bool) -> usize {
    let mut left = 0;
    let mut one = |time, events, open| {
        ctx.run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
            begin_pass(ui.ctx(), open);
            left = ui.input(|i| i.num_presses(Key::Enter));
        })
        .textures_delta
        .clear();
    };
    if dialog {
        one(time - 0.01, vec![], true);
    }
    one(time, events, false);
    left
}

const AWAY: Event = Event::WindowFocused(false);
const BACK: Event = Event::WindowFocused(true);

/// What a pass with a button on the page, and a question over it if it `asks`, did with `events`: whether the button was
/// clicked, the presses of Enter left for what is drawn next, the turn of the question and whether Enter answered it.
fn button_and_question(ctx: &Context, events: Vec<Event>, asks: Option<bool>) -> (bool, usize, Option<Turn>, bool) {
    let question = Id::unique("a question");
    let mut did = (false, 0, None, false);
    ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| {
        begin_pass(ui.ctx(), false);
        let button = ui.button("Opens it");
        if ui.ctx().cumulative_pass_nr() == 0 {
            button.request_focus();
        }
        did.0 |= button.clicked();
        if let Some(covered) = asks {
            did.2 = Some(asking(ui.ctx(), LayerId::new(egui::Order::Middle, question), question, question, covered));
            did.3 = super::enter(ui.ctx(), question);
        }
        did.1 = ui.input(|i| i.num_presses(Key::Enter));
    })
    .drop_without_applying_deltas();
    did
}

// ── Numbers nobody touched ──────────────────────────────────────────────

/// A dialog opens with the keyboard on its first number, which shows two decimals of what the document has.
fn number_dialog(command: &str, params: Value, units: &str, prepare: impl FnOnce(&mut App)) -> App {
    let mut h = harness("One.");
    run(&mut h, "file.options", json!({"units": units}));
    prepare(&mut h);
    h.run_steps(2);
    h.state_mut().session.dirty = false;
    run(&mut h, command, params);
    h.run_steps(4);
    assert!(h.ctx.text_edit_focused(), "{command}: a number has the keyboard");
    h
}

/// The margins of the page, in twentieths of a point as the file has them: top, bottom, left, right.
fn margins(h: &App) -> [i32; 4] {
    let page = localwriter_engine::cmd::page::sect(&h.state().session);
    [page.margin_top, page.margin_bottom, page.margin_left, page.margin_right].map(|pt| (pt * 20.0).round() as i32)
}

fn click(h: &mut App, button: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, button).click();
    h.run_steps(4);
}

/// Page Setup: Tab goes past the top margin, another one changes, and OK leaves the first as the file has it.
#[test]
fn a_margin_nobody_touched_is_not_rounded() {
    let mut h = number_dialog("ui.dialog", json!({"name": "pageSetup"}), "centimeters", |h| run(h, "layout.margins", json!({"top": 70.9})));
    let [top, _, left, right] = margins(&h);
    assert_eq!(top, 1418);
    press(&mut h, Key::Tab);
    typed(&mut h, Key::Num3, "3");
    h.run_steps(2);
    click(&mut h, "OK");
    assert_eq!(dialog(&h), None);
    assert_eq!(margins(&h), [1418, 1701, left, right]);
}

/// Page Setup opened and not touched holds no close, though its numbers say less than the file does.
#[test]
fn a_dialog_with_a_rounded_number_does_not_hold_the_close() {
    for twips in [1418, 1134] {
        let mut h = number_dialog("ui.dialog", json!({"name": "pageSetup"}), "centimeters", |h| {
            run(h, "layout.margins", json!({"top": f64::from(twips) / 20.0}));
        });
        // At once, or as soon as the number lets the keyboard go.
        let closes = h.state_mut().close_requested();
        h.run_steps(3);
        assert!(closes || h.state().quit_requested, "{twips}: nobody changed it");
        assert!(h.query_by_label("Something is still being edited. Finish or cancel it, then close.").is_none(), "{twips}");
    }
}

/// The Size dialog of a picture of 100 pixels, 75 points, which are 1.04 inches and 2.65 centimetres on the screen.
#[test]
fn a_picture_nobody_resized_keeps_its_size() {
    let mut png = Vec::new();
    image::RgbaImage::new(100, 100).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let data = localwriter_engine::cmd::insert::base64_encode(&png);
    let size = |h: &App| localwriter_engine::cmd::objects::selected(&h.state().session).and_then(|(_, o)| o.frame().map(|(w, h, _)| (w, h)));
    for units in ["inches", "centimeters"] {
        let mut h = number_dialog("picture.size", json!({}), units, |h| run(h, "insert.picture", json!({"data": data})));
        assert_eq!(size(&h), Some((75.0, 75.0)));
        click(&mut h, "OK");
        assert_eq!((dialog(&h), size(&h)), (None, Some((75.0, 75.0))), "{units}");
    }
}

/// Cell Margins: Tab past the first number leaves it as it was. OK without Tab closes the dialog before that number is
/// written: that case passes with the rounding too, and only guards against a dialog that writes it as it closes.
#[test]
fn the_margins_of_a_cell_are_not_rounded() {
    let wanted = [5.4_f32, 5.4, 5.4, 5.4];
    for tab in [false, true] {
        let mut h = number_dialog("ui.dialog", json!({"name": "tableCellMargins"}), "centimeters", |h| {
            run(h, "insert.table", json!({"rows": 2, "cols": 2}));
            run(h, "table.cellMargins", json!({"top": 5.4, "left": 5.4, "bottom": 5.4, "right": 5.4}));
        });
        if tab {
            press(&mut h, Key::Tab);
        }
        click(&mut h, "OK");
        assert_eq!(dialog(&h), None);
        let app = h.state();
        let (table, _, _) = app.session.sel.focus.path.cell().unwrap();
        let margins = app.session.doc.table(app.session.sel.focus.story, &table).unwrap().props.cell_margins.unwrap();
        assert!(margins.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-3), "tab {tab}: {margins:?}");
        assert!(!app.session.dirty, "tab {tab}: nothing was changed");
    }
}

/// The first number of a dialog has the keyboard as it opens, with all of it selected: what is typed takes its place, and so
/// it does after a click on it, whatever the input method said meanwhile.
#[test]
fn the_first_number_of_a_dialog_is_typed_over() {
    for (clicked, quiet) in [(false, false), (true, false), (true, true)] {
        let mut h = harness("One.");
        let mut png = Vec::new();
        image::RgbaImage::new(100, 100).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        run(&mut h, "insert.picture", json!({"data": localwriter_engine::cmd::insert::base64_encode(&png)}));
        run(&mut h, "file.options", json!({"units": "millimeters"}));
        run(&mut h, "ui.dialog", json!({"name": "pictureSize"}));
        h.run_steps(4);
        if quiet {
            // Windows, as a field gets the keyboard.
            h.event(Event::Ime(egui::ImeEvent::Preedit { text: String::new(), active_range_chars: None }));
            h.run_steps(2);
        }
        if clicked {
            let focused = h.ctx.memory(|m| m.focused()).unwrap();
            let rect = h.ctx.read_response(focused).unwrap().rect;
            // On the last figures, not on the first ones.
            let at = egui::pos2(rect.center().x, rect.center().y);
            for event in [
                Event::PointerMoved(at),
                Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
                Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
            ] {
                h.event(event);
                h.run_steps(2);
            }
        }
        h.event(Event::Text("40".into()));
        h.run_steps(2);
        click(&mut h, "OK");
        assert_eq!(dialog(&h), None);
        let (_, picture) = localwriter_engine::cmd::objects::selected(&h.state().session).expect("the picture");
        let (_, height, _) = picture.frame().unwrap();
        assert!((height - 40.0 * 72.0 / 25.4).abs() < 0.01, "clicked {clicked}, input method {quiet}: {height}");
    }
}

/// A password that is not right: the box is empty and has the keyboard, for the right one.
#[test]
fn a_wrong_password_is_typed_again_with_no_click() {
    let folder = Folder::new();
    for by_mouse in [false, true] {
        let mut h = harness("Mine.");
        let path = folder.0.join("one.docx");
        let mut s = Session::new(Document::from_text("one"));
        s.run("file.save", &json!({"path": path.to_string_lossy(), "password": "sesame"})).unwrap();
        run(&mut h, "file.open", json!({"path": path.to_string_lossy()}));
        h.run_steps(4);
        typed(&mut h, Key::W, "wrong");
        if by_mouse {
            h.run_steps(2);
            h.get_by_role_and_label(egui::accesskit::Role::Button, "OK").click();
            h.run_steps(4);
        } else {
            press(&mut h, Key::Enter);
        }
        assert!(matches!(&h.state().dialog, Some(Dialog::Password { message, .. }) if !message.is_empty()), "by mouse {by_mouse}");
        typed(&mut h, Key::S, "sesame");
        press(&mut h, Key::Enter);
        h.run_steps(2);
        assert_eq!((dialog(&h), body(&h).trim()), (None, "one"), "by mouse {by_mouse}: the box had not the keyboard");
    }
}

/// The two passwords that differ: the second is typed again with no click.
#[test]
fn a_password_that_differs_is_typed_again_with_no_click() {
    let mut h = harness("Mine.");
    run(&mut h, "ui.dialog", json!({"name": "encryptPassword"}));
    h.run_steps(4);
    typed(&mut h, Key::S, "sesame");
    press(&mut h, Key::Tab);
    typed(&mut h, Key::S, "sesamo");
    press(&mut h, Key::Enter);
    assert!(matches!(&h.state().dialog, Some(Dialog::EncryptPassword { message, .. }) if !message.is_empty()));
    typed(&mut h, Key::S, "sesame");
    press(&mut h, Key::Enter);
    assert_eq!(dialog(&h), None, "the box had not the keyboard");
    assert!(h.state().session.password.is_some());
}

/// The document of `folder` with a table and its Alt Text pane, `Prices` typed in the title and not in the document yet.
fn a_title_half_typed(folder: &Folder) -> (App, PathBuf) {
    let mut h = harness("As it was.");
    let path = folder.0.join("table.docx");
    run(&mut h, "insert.table", json!({"rows": 2, "cols": 2}));
    h.state_mut().session.view.alt_text_pane = true;
    run(&mut h, "file.save", json!({"path": path.to_string_lossy()}));
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Title:").focus();
    h.run_steps(2);
    typed(&mut h, Key::P, "Prices");
    h.run_steps(2);
    assert!(!h.state().session.dirty, "the document has it already");
    (h, path)
}

fn title(session: &Session) -> Option<String> {
    let doc = &session.doc;
    let paths = doc.para_paths(StoryRef::Body);
    paths.iter().find_map(|p| p.cell()).and_then(|(table, _, _)| doc.table(StoryRef::Body, &table)).and_then(|t| t.props.caption.clone())
}

/// Ctrl+S with the keyboard in a field: the file has what is in the field, which goes on having the keyboard.
#[test]
fn ctrl_s_in_a_field_saves_what_is_in_it() {
    let folder = Folder::new();
    let (mut h, path) = a_title_half_typed(&folder);
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(4);
    let mut saved = Session::new(Document::new());
    saved.run("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!(title(&saved).as_deref(), Some("Prices"), "the file does not have it");
    assert!(!h.state().session.dirty);
    typed(&mut h, Key::S, " of 2026");
    h.run_steps(2);
    press(&mut h, Key::Tab);
    assert_eq!(title(&h.state().session).as_deref(), Some("Prices of 2026"));
}

/// Ctrl+S held down saves once: a repeat of the key is not another save, with what was typed since.
#[test]
fn ctrl_s_held_in_a_field_saves_once() {
    let folder = Folder::new();
    let (mut h, _) = a_title_half_typed(&folder);
    let down = Event::Key { key: Key::S, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND };
    h.event(down.clone());
    h.run_steps(4);
    assert_eq!(title(&h.state().session).as_deref(), Some("Prices"));
    h.event(Event::Text(" of 2026".into()));
    h.run_steps(2);
    // egui says that it repeats: the key has not gone up.
    h.event(down);
    h.run_steps(4);
    assert_eq!(title(&h.state().session).as_deref(), Some("Prices"), "it saved again");
    press(&mut h, Key::Tab);
    assert_eq!(title(&h.state().session).as_deref(), Some("Prices of 2026"));
}

/// AltGr is Ctrl+Alt on Windows: what it types in a field is text, though Ctrl+Alt+I prints.
#[test]
fn altgr_in_a_field_types_and_runs_nothing() {
    let folder = Folder::new();
    let (mut h, _) = a_title_half_typed(&folder);
    let altgr = Modifiers::CTRL | Modifiers::COMMAND | Modifiers::ALT;
    h.event(Event::Key { key: Key::I, physical_key: None, pressed: true, repeat: false, modifiers: altgr });
    h.event(Event::Text("í".into()));
    h.event(Event::Key { key: Key::I, physical_key: None, pressed: false, repeat: false, modifiers: altgr });
    h.run_steps(4);
    assert!(!h.state().ui.backstage && dialog(&h).is_none(), "it went to print");
    assert_eq!(title(&h.state().session), None, "the field let go of the keyboard");
    press(&mut h, Key::Tab);
    assert_eq!(title(&h.state().session).as_deref(), Some("Pricesí"));
}

/// Ctrl+S in the box of Find and Replace saves, and the rest of what is typed goes after the first half, not to the page.
#[test]
fn ctrl_s_in_the_box_of_find_leaves_the_keyboard_there() {
    let folder = Folder::new();
    let (mut h, path, saved) = changed(&folder);
    let text = body(&h);
    run(&mut h, "ui.dialog", json!({"name": "find"}));
    h.run_steps(4);
    typed(&mut h, Key::C, "Chap");
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(4);
    assert!(!h.state().session.dirty && std::fs::read(&path).unwrap() != saved, "it did not save");
    typed(&mut h, Key::T, "ter");
    h.run_steps(2);
    assert!(matches!(&h.state().dialog, Some(Dialog::Find { query, .. }) if query == "Chapter"), "{:?}", h.state().dialog);
    assert_eq!(body(&h), text);
}

fn comments(session: &Session) -> Vec<String> {
    session.doc.comments.values().map(|c| session.doc.plain_text(StoryRef::Part(c.part))).collect()
}

fn opened(path: &std::path::Path) -> Session {
    let mut saved = Session::new(Document::new());
    saved.run("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    saved
}

/// The document of `h` with a comment, and `Half` typed in the reply to it: in the Comments pane, or in the balloon.
fn a_reply_half_typed(h: &mut App, pane: bool) -> u32 {
    run(h, "select.all", json!({}));
    run(h, "review.newComment", json!({"text": "First"}));
    let id = *h.state().session.doc.comments.keys().next().unwrap();
    h.state_mut().session.view.comments_pane = pane;
    crate::canvas::deselect_balloon(h.state_mut());
    h.run_steps(3);
    if !pane {
        crate::canvas::select_balloon(h.state_mut(), id);
        h.run_steps(3);
    }
    // The comment is the only one, so whichever button of that name comes first is for it.
    let reply = h.query_all_by_role_and_label(egui::accesskit::Role::Button, "Reply").next();
    reply.unwrap_or_else(|| panic!("pane {pane}: no button to reply")).click();
    h.run_steps(3);
    typed(h, Key::H, "Half");
    h.run_steps(2);
    assert_eq!(crate::panes::reply_draft(h.state(), id).as_deref(), Some("Half"), "pane {pane}");
    id
}

/// Ctrl+S in the middle of a reply saves the document without it: half a reply is not sent. It is still in its field, which
/// has the keyboard, and in the recovery copy, and it is sent whole when the person leaves it.
#[test]
fn ctrl_s_in_a_reply_does_not_send_it() {
    for pane in [true, false] {
        let folder = Folder::new();
        let (mut h, path, _) = changed(&folder);
        let id = a_reply_half_typed(&mut h, pane);
        // Twice: the second save finds the keyboard back in the field.
        for _ in 0..2 {
            h.key_press_modifiers(Modifiers::COMMAND, Key::S);
            h.run_steps(4);
            assert_eq!(comments(&h.state().session), ["First"], "pane {pane}: half of it was sent");
        }
        assert!(!h.state().session.dirty, "pane {pane}: it did not save");
        assert_eq!(comments(&opened(&path)), ["First"], "pane {pane}: the file has what nobody sent");
        let unsent = h.state().unsent_comments();
        assert!(unsent.iter().any(|u| u.replies.get(&id).is_some_and(|r| r == "Half")), "pane {pane}: {unsent:?}");
        assert_eq!(h.query_all_by_label("Not sent").count(), 0, "pane {pane}: it is still being typed");
        typed(&mut h, Key::O, " of it");
        h.run_steps(2);
        press(&mut h, Key::Tab);
        assert_eq!(comments(&h.state().session), ["First", "Half of it"], "pane {pane}");
    }
}

/// A document saved from the middle of a reply is not one with nothing to lose: its close asks, with the reply in it.
#[test]
fn a_reply_left_out_of_a_save_is_asked_about() {
    for quit in [false, true] {
        let folder = Folder::new();
        let (mut h, _, _) = changed(&folder);
        a_reply_half_typed(&mut h, true);
        h.key_press_modifiers(Modifiers::COMMAND, Key::S);
        h.run_steps(4);
        assert!(!h.state().session.dirty);
        if quit {
            assert!(!h.state_mut().close_requested(), "it closed without a word");
        } else {
            h.key_press_modifiers(Modifiers::COMMAND, Key::W);
        }
        h.run_steps(4);
        assert_eq!(dialog(&h), Some("saveChanges"), "quit {quit}");
        assert_eq!(comments(&h.state().session), ["First", "Half"], "quit {quit}");
    }
}

/// The first save asks where, and saves when that is answered: that one goes without the half reply too, and the rest of the
/// reply goes after it, not to the page.
#[test]
fn the_first_save_from_a_reply_does_not_send_it() {
    let folder = Folder::new();
    let path = folder.0.join("letter.docx");
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let host = asked.clone();
    let services = Services {
        file_dialog: Some(Box::new(move |_| {
            let (tx, rx) = channel();
            host.borrow_mut().push(tx);
            rx
        })),
        ..Default::default()
    };
    let mut h = harness_with("As it was.", services);
    let id = a_reply_half_typed(&mut h, true);
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(4);
    assert!(h.state().file_dialog_open(), "nothing asked where to save");
    asked.borrow_mut().pop().unwrap().send(Ok(vec![path.to_string_lossy().to_string()])).unwrap();
    h.run_steps(4);
    assert_eq!(comments(&opened(&path)), ["First"]);
    assert_eq!(crate::panes::reply_draft(h.state(), id).as_deref(), Some("Half"));
    let text = body(&h);
    typed(&mut h, Key::O, " of it");
    h.run_steps(2);
    press(&mut h, Key::Tab);
    assert_eq!(comments(&h.state().session), ["First", "Half of it"]);
    assert_eq!(body(&h), text, "it went to the page");
}

/// The same where the system has no dialog, which it says at once or later: the app's own list of files takes the keyboard
/// from the reply, for as long as it is open. Saved or given up, the reply goes on in its field, and the next save, by
/// another way than its shortcut, has it as always.
#[test]
fn a_reply_is_not_sent_while_the_apps_own_list_asks_where_to_save() {
    for (late, cancel) in [(false, false), (true, false), (false, true)] {
        let case = format!("late {late}, cancel {cancel}");
        let folder = Folder::new();
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let host = asked.clone();
        let services = Services {
            file_dialog: Some(Box::new(move |_| {
                let (tx, rx) = channel();
                host.borrow_mut().push(tx);
                rx
            })),
            ..Default::default()
        };
        let mut h = harness_with("As it was.", services);
        h.state_mut().file_browser.last_dir = Some(folder.0.clone());
        let id = a_reply_half_typed(&mut h, true);
        let no_dialog = || asked.borrow_mut().pop().map(|tx| tx.send(Err("no portal".to_string())).unwrap());
        h.key_press_modifiers(Modifiers::COMMAND, Key::S);
        for _ in 0..8 {
            if !late {
                no_dialog();
            }
            h.run_steps(1);
        }
        if late {
            assert!(h.state().file_dialog_open() && h.state().file_browser.open.is_none(), "{case}");
            assert!(no_dialog().is_some(), "{case}");
            h.run_steps(6);
        }
        assert!(h.state().file_browser.open.is_some(), "{case}: nothing asks where to save");
        assert_eq!(comments(&h.state().session), ["First"], "{case}: half of it was sent as the list opened");
        press(&mut h, if cancel { Key::Escape } else { Key::Enter });
        h.run_steps(4);
        assert!(h.state().file_browser.open.is_none(), "{case}");
        assert_eq!(folder.files(), usize::from(!cancel), "{case}");
        if !cancel {
            let path = std::fs::read_dir(&folder.0).unwrap().next().unwrap().unwrap().path();
            assert_eq!(comments(&opened(&path)), ["First"], "{case}: the file has what nobody sent");
        }
        assert_eq!(crate::panes::reply_draft(h.state(), id).as_deref(), Some("Half"), "{case}");
        let text = body(&h);
        typed(&mut h, Key::O, " of it");
        h.run_steps(2);
        assert_eq!(crate::panes::reply_draft(h.state(), id).as_deref(), Some("Half of it"), "{case}: the field has not the keyboard");
        assert_eq!(body(&h), text, "{case}: it went to the page");
        let path = folder.0.join("next.docx");
        run(&mut h, "file.save", json!({"path": path.to_string_lossy()}));
        assert_eq!(comments(&opened(&path)), ["First", "Half of it"], "{case}: left out for good");
    }
}

/// Ctrl+S in the middle of a comment: the file has it as it is, as from any field, and the rest goes on in the same comment.
#[test]
fn ctrl_s_in_a_comment_goes_on_with_it() {
    let folder = Folder::new();
    let (mut h, path, _) = changed(&folder);
    run(&mut h, "select.all", json!({}));
    run(&mut h, "review.newComment", json!({}));
    h.run_steps(4);
    typed(&mut h, Key::H, "Half");
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run_steps(4);
    assert_eq!(comments(&opened(&path)), ["Half"]);
    typed(&mut h, Key::O, " of it");
    h.run_steps(2);
    press(&mut h, Key::Tab);
    assert_eq!(comments(&h.state().session), ["Half of it"]);
}

/// Ctrl+W with the keyboard in a field closes, as anywhere else: the question comes, about a document that has the text.
#[test]
fn ctrl_w_in_a_field_asks_about_what_is_in_it() {
    let folder = Folder::new();
    let (mut h, _) = a_title_half_typed(&folder);
    h.key_press_modifiers(Modifiers::COMMAND, Key::W);
    h.run_steps(4);
    assert_eq!(dialog(&h), Some("saveChanges"));
    assert_eq!(title(&h.state().session).as_deref(), Some("Prices"));
}

/// The keys that erase in a terminal erase nothing in a field, and nothing about the text behind it: Ctrl+B is not for it.
#[test]
#[cfg(not(target_os = "macos"))]
fn a_field_keeps_its_text_through_the_shortcuts() {
    for key in [Key::W, Key::U, Key::H, Key::K, Key::B] {
        let mut h = harness("One two three.");
        let undo = h.state().session.undo_depth();
        h.state_mut().dialog = Dialog::open("bookmark", h.state_mut());
        h.run_steps(4);
        typed(&mut h, Key::C, "Chapter");
        h.run_steps(2);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, key);
        h.run_steps(3);
        assert!(matches!(&h.state().dialog, Some(Dialog::Bookmark { name, .. }) if name == "Chapter"), "{key:?}: {:?}", h.state().dialog);
        assert_eq!(h.state().session.undo_depth(), undo, "{key:?}");
    }
}

/// Ctrl+W over a dialog, whether a field of it has the keyboard or not, changed or not: it stays, and it is said why.
#[test]
fn ctrl_w_over_a_dialog_says_why_it_does_not_close() {
    for (name, typing) in [("bookmark", true), ("bookmark", false), ("paragraph", false)] {
        let mut h = harness("One two three.");
        run(&mut h, "ui.dialog", json!({"name": name}));
        h.run_steps(4);
        if typing {
            typed(&mut h, Key::C, "Chapter");
            h.run_steps(2);
        } else {
            let button = h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel");
            button.focus();
            h.run_steps(2);
        }
        assert_eq!(h.ctx.text_edit_focused(), typing);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::W);
        h.run_steps(3);
        assert_eq!(dialog(&h), Some(name), "typing {typing}");
        assert!(h.state().has_document() && !h.state().quit_requested);
        let held = "Something is still being edited. Finish or cancel it, then close.";
        assert!(h.query_all_by_label(held).count() > 0, "{name}, typing {typing}: nothing said why");
    }
    // The question about saving has its own answers.
    let folder = Folder::new();
    let (mut h, _, _) = changed(&folder);
    run(&mut h, "file.close", json!({}));
    h.run_steps(4);
    h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::W);
    h.run_steps(3);
    assert_eq!(dialog(&h), Some("saveChanges"));
    assert_eq!(h.query_all_by_label_contains("Something is still being edited").count(), 0);
}

/// Ctrl+W over a dialog that only shows something closes the document, one of two, as the window's button does: nothing is
/// being edited. A changed one is asked about.
#[test]
fn ctrl_w_over_what_only_shows_closes_the_document() {
    for name in ["wordCount", "about", "zoom"] {
        for changed in [false, true] {
            let mut h = harness("One.");
            run(&mut h, "file.new", json!({}));
            run(&mut h, "text.insert", json!({"text": "Two."}));
            h.state_mut().session.dirty = changed;
            run(&mut h, "ui.dialog", json!({"name": name}));
            h.run_steps(4);
            assert_eq!((dialog(&h), h.state().session.documents().len()), (Some(name), 2));
            h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::W);
            h.run_steps(4);
            assert_eq!(h.query_all_by_label_contains("Something is still being edited").count(), 0, "{name}");
            let expected = if changed { (Some("saveChanges"), 2) } else { (None, 1) };
            assert_eq!((dialog(&h), h.state().session.documents().len()), expected, "{name}, changed {changed}");
            assert_eq!(body(&h).trim(), if changed { "Two." } else { "One." }, "{name}, changed {changed}");
        }
        let mut h = harness("One.");
        h.state_mut().session.dirty = false;
        run(&mut h, "ui.dialog", json!({"name": name}));
        h.run_steps(4);
        h.key_press_modifiers(Modifiers::CTRL | Modifiers::COMMAND, Key::W);
        h.run_steps(4);
        assert_eq!((dialog(&h), h.state().has_document()), (None, false), "{name}: the only document");
    }
}

/// Ctrl+W held down over Word Count closes one document, not all of them: the page that comes up hears the same key.
#[test]
fn ctrl_w_held_over_what_only_shows_closes_one_document() {
    let mut h = harness("One.");
    for text in ["Two.", "Three."] {
        run(&mut h, "file.new", json!({}));
        run(&mut h, "text.insert", json!({"text": text}));
        h.state_mut().session.dirty = false;
    }
    run(&mut h, "ui.dialog", json!({"name": "wordCount"}));
    h.run_steps(4);
    assert_eq!((dialog(&h), h.state().session.documents().len()), (Some("wordCount"), 3));
    hold_shortcut(&mut h, Key::W, Modifiers::CTRL | Modifiers::COMMAND);
    h.run_steps(4);
    assert_eq!((dialog(&h), h.state().session.documents().len()), (None, 2));
}

/// Two files with a password, opened together: each password is typed as its question comes up, with no click.
#[test]
fn two_passwords_are_typed_one_after_the_other() {
    let folder = Folder::new();
    let mut h = harness("Mine.");
    let names = ["one", "two"];
    for name in names {
        let path = folder.0.join(format!("{name}.docx"));
        let mut s = Session::new(Document::from_text(name));
        s.run("file.save", &json!({"path": path.to_string_lossy(), "password": "sesame"})).unwrap();
        run(&mut h, "file.open", json!({"path": path.to_string_lossy()}));
    }
    h.run_steps(4);
    for name in names {
        let asked = matches!(&h.state().dialog, Some(Dialog::Password { name: file, .. }) if file.starts_with(name));
        assert!(asked, "{name} is not asked about: {:?}", dialog(&h));
        typed(&mut h, Key::S, "sesame");
        press(&mut h, Key::Enter);
        h.run_steps(2);
        assert_eq!(body(&h).trim(), name, "the password did not reach its question");
    }
    assert_eq!(dialog(&h), None);
}

/// One password is given up and the next is asked for in the same place: the Escape that comes right after was pressed
/// before anybody read which file it is, and the keyboard is in the new question, whatever the mouse did.
#[test]
fn giving_up_a_password_does_not_answer_the_next() {
    let folder = Folder::new();
    for by_mouse in [false, true] {
        let mut h = harness("Mine.");
        for name in ["one", "two"] {
            let path = folder.0.join(format!("{name}.docx"));
            let mut s = Session::new(Document::from_text(name));
            s.run("file.save", &json!({"path": path.to_string_lossy(), "password": "sesame"})).unwrap();
            run(&mut h, "file.open", json!({"path": path.to_string_lossy()}));
        }
        h.run_steps(4);
        if by_mouse {
            h.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
            h.run_steps(4);
        } else {
            // Two whole presses in two passes: the second pass is the one that first shows the next question.
            for _ in 0..2 {
                h.input_mut().events.extend([plain(Key::Escape, true), plain(Key::Escape, false)].concat());
                h.step();
            }
            h.run_steps(3);
        }
        let asked = matches!(&h.state().dialog, Some(Dialog::Password { name, .. }) if name == "two.docx");
        assert!(asked, "by mouse {by_mouse}: two is not asked about: {:?}", dialog(&h));
        typed(&mut h, Key::S, "sesame");
        press(&mut h, Key::Enter);
        h.run_steps(2);
        assert_eq!(body(&h).trim(), "two", "by mouse {by_mouse}: the password did not reach its question");
    }
}

/// The Enter that opened a question is nobody's after that, and the button it was on has not the keyboard any more: the
/// next one is the question's.
#[test]
fn the_enter_on_the_button_that_asks_ends_there() {
    let ctx = Context::default();
    button_and_question(&ctx, vec![], None);
    assert_eq!(button_and_question(&ctx, vec![enter(true)], Some(false)), (true, 0, Some(Turn::New), false));
    assert_eq!(ctx.memory(|m| m.focused()), None, "the button still has the keyboard");
    button_and_question(&ctx, vec![enter(false)], Some(false));
    assert_eq!(button_and_question(&ctx, vec![enter(true)], Some(false)), (false, 1, Some(Turn::Ours), true));
}

/// Enter held on a button clicks it once.
#[test]
fn a_held_enter_clicks_a_button_once() {
    let ctx = Context::default();
    button_and_question(&ctx, vec![], None);
    let clicks: Vec<bool> = (0..4).map(|_| button_and_question(&ctx, vec![enter(true)], None).0).collect();
    assert_eq!(clicks, [true, false, false, false]);
}

/// A question with something over it answers nothing.
#[test]
fn a_covered_question_hears_nothing() {
    let ctx = Context::default();
    for _ in 0..2 {
        button_and_question(&ctx, vec![], Some(false));
    }
    ctx.memory_mut(|m| m.stop_text_input());
    let (_, _, turn, answered) = button_and_question(&ctx, vec![enter(true)], Some(true));
    assert_eq!((turn, answered), (Some(Turn::Covered), false));
    button_and_question(&ctx, vec![enter(false)], Some(false));
    assert!(button_and_question(&ctx, vec![enter(true)], Some(false)).3, "with nothing over it, it does");
}

/// Escape with Find beside the page closes Find, and the page keeps what is selected on it.
#[test]
fn escape_beside_find_leaves_the_page_alone() {
    let mut h = harness("One two three.");
    run(&mut h, "edit.advancedFind", json!({}));
    h.run_steps(4);
    run(&mut h, "select.all", json!({}));
    h.state_mut().canvas.want_focus = true;
    h.run_steps(3);
    assert!(h.state().canvas.focused && dialog(&h).is_some());
    press(&mut h, Key::Escape);
    assert_eq!(dialog(&h), None);
    assert!(!h.state().session.sel.is_collapsed(), "the same Escape took the selection away");
}

/// With the app's own file list up and nothing in it with the keyboard, a shortcut does nothing to the document behind.
#[test]
fn a_shortcut_beside_the_file_list_does_not_reach_the_document() {
    let folder = Folder::new();
    let (mut h, _path, _saved) = changed(&folder);
    h.state_mut().file_browser.last_dir = Some(folder.0.clone());
    h.state_mut().browse_builtin("save");
    h.run_steps(4);
    h.ctx.memory_mut(|m| m.focused().inspect(|id| m.surrender_focus(*id)));
    h.run_steps(2);
    assert!(h.state().file_browser.open.is_some() && h.ctx.memory(|m| m.focused()).is_none());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert!(body(&h).starts_with("Not to be kept."), "Ctrl+Z undid behind the list");
}

/// The key went up before the window had the keyboard back, so nothing says it did.
#[test]
fn enter_answers_again_some_time_after_a_system_dialog() {
    let ctx = Context::default();
    let pass = |time, events, dialog| pass(&ctx, time, events, dialog);
    pass(1.0, vec![AWAY, BACK], true);
    assert_eq!(pass(1.5, vec![enter(true)], false), 0, "it may be the one that closed the dialog");
    assert_eq!(pass(1.6, vec![enter(false), enter(true)], false), 1, "it went up");
    pass(2.9, vec![enter(false)], false);
    pass(3.0, vec![], true);
    assert!(ctx.has_requested_repaint(), "the time counts from the dialog's end, not from the press");
    pass(3.05, vec![], false);
    assert_eq!(pass(4.3, vec![enter(true)], false), 1, "no key waits this long to repeat");
    // Another program had the keyboard, not a dialog of the app's.
    pass(5.0, vec![enter(false), AWAY], false);
    assert_eq!(pass(5.1, vec![BACK, enter(true)], false), 1);
}

/// The keyboard comes back in the pass that is told of the dialog or in a later one, whole or in halves.
#[test]
fn the_enter_that_closed_a_system_dialog_answers_nothing_until_it_goes_up() {
    for (told, then, at) in
        [(vec![AWAY, BACK], vec![], 1.1), (vec![AWAY], vec![BACK], 1.1), (vec![], vec![AWAY, BACK], 1.1), (vec![], vec![AWAY, BACK], 30.0)]
    {
        let ctx = Context::default();
        let case = format!("{told:?}, {then:?} at {at}");
        pass(&ctx, 1.0, told, true);
        pass(&ctx, at, then, false);
        for held in 0..5 {
            assert_eq!(pass(&ctx, at + 0.8 + f64::from(held), vec![enter(true)], false), 0, "{case}: press {held}");
        }
        pass(&ctx, at + 5.0, vec![enter(false)], false);
        assert_eq!(pass(&ctx, at + 5.1, vec![enter(true)], false), 1, "{case}: a new press");
    }
}

/// Enter was still down when the dialog opened: Windows tells the window that it went up, as it loses the keyboard.
#[test]
fn a_key_does_not_go_up_because_the_window_lost_the_keyboard_to_a_dialog() {
    let ctx = Context::default();
    pass(&ctx, 1.0, vec![enter(false), AWAY, BACK], true);
    assert_eq!(pass(&ctx, 1.5, vec![enter(true)], false), 0);
}

fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Vec<Event> {
    let text = (pressed && key == Key::Space).then(|| Event::Text(" ".into()));
    std::iter::once(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).chain(text).collect()
}

fn plain(k: Key, pressed: bool) -> Vec<Event> {
    key(k, pressed, Modifiers::NONE)
}

/// One pass of the window `window` at `time`: how many new presses and spaces are left there. `answers`: a question of
/// that window hears this key.
fn pass_in(ctx: &Context, window: &str, time: f64, events: Vec<Event>, answers: Option<Key>) -> usize {
    let window = ViewportId::from_hash_of(window);
    let mut input = egui::RawInput { viewport_id: window, time: Some(time), events, ..Default::default() };
    input.viewports = std::iter::once((window, egui::ViewportInfo::default())).collect();
    let mut left = 0;
    ctx.run_ui(input, |ui| {
        begin_pass(ui.ctx(), false);
        let new = |e: &&Event| matches!(e, Event::Key { pressed: true, repeat: false, .. } | Event::Text(_));
        left = ui.input(|i| i.events.iter().filter(new).count());
        if let Some(key) = answers {
            used(ui.ctx(), key);
        }
    })
    .textures_delta
    .clear();
    left
}

/// The key answers in window B at 1.0 and nobody lets it go; the next question is in window C.
#[test]
fn a_key_that_answered_in_one_window_is_the_same_press_in_the_next() {
    for k in KEYS {
        // B is gone with the answer, only loses the keyboard, or says as well that every key went up.
        for leaving in [vec![], vec![AWAY], [plain(k, false), vec![AWAY]].concat()] {
            let ctx = Context::default();
            let case = format!("{k:?}, {leaving:?}");
            assert!(pass_in(&ctx, "B", 1.0, plain(k, true), Some(k)) > 0, "{case}");
            pass_in(&ctx, "B", 1.1, leaving, None);
            assert_eq!(pass_in(&ctx, "C", 1.2, [vec![BACK], plain(k, true)].concat(), None), 0, "{case}: the first repeat there");
            // And on to a third one, for as long as it is held.
            assert_eq!(pass_in(&ctx, "C", 2.1, plain(k, true), None), 0, "{case}");
            assert_eq!(pass_in(&ctx, "D", 3.0, [vec![BACK], plain(k, true)].concat(), None), 0, "{case}: held through C");
            pass_in(&ctx, "D", 3.1, plain(k, false), None);
            assert!(pass_in(&ctx, "D", 3.2, plain(k, true), None) > 0, "{case}: a new press");
        }
    }
}

/// Answering can take long (a file is written), and the time of that pass is from before it.
#[test]
fn a_slow_answer_does_not_make_the_held_key_a_new_press() {
    let ctx = Context::default();
    pass_in(&ctx, "B", 1.0, plain(Key::Enter, true), Some(Key::Enter));
    assert_eq!(pass_in(&ctx, "C", 9.0, [vec![BACK], plain(Key::Enter, true)].concat(), None), 0);
}

/// Held Mod+W closes the document of window B, and window C comes forward with the key still down.
#[test]
fn a_shortcut_held_from_one_window_to_the_next_is_a_repeat_there() {
    let w = |pressed| key(Key::W, pressed, Modifiers::COMMAND);
    for leaving in [vec![], [w(false), vec![AWAY]].concat()] {
        let ctx = Context::default();
        assert_eq!(pass_in(&ctx, "B", 1.0, w(true), None), 1);
        pass_in(&ctx, "B", 1.1, leaving.clone(), None);
        assert_eq!(pass_in(&ctx, "C", 1.5, [vec![BACK], w(true)].concat(), None), 0, "{leaving:?}: it closed a second document");
        assert_eq!(pass_in(&ctx, "C", 1.6, w(true), None), 0);
        pass_in(&ctx, "C", 1.7, w(false), None);
        assert_eq!(pass_in(&ctx, "C", 1.8, w(true), None), 1, "{leaving:?}: a new press");
    }
    // Another shortcut is new at once.
    let ctx = Context::default();
    pass_in(&ctx, "B", 1.0, w(true), None);
    assert_eq!(pass_in(&ctx, "C", 1.1, key(Key::S, true, Modifiers::COMMAND), None), 1);
}
