//! Review › Language as it is used: from the status bar's menu, the Language dialog and Settings,
//! with the mouse and the keyboard. What each change does to the text is the engine's
//! (`tests_language`); here, that the screen says where it goes and that it went there.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{By, NodeT, Queryable};
use localwriter_doc::Document;
use localwriter_engine::Session;
use serde_json::json;

use crate::{Services, WordApp};

type Window = Harness<'static, WordApp>;

fn window(text: &str, size: egui::Vec2) -> Window {
    let mut a = WordApp::new(Session::new(Document::from_text(text)), Services::default());
    a.ui.language = "en".into();
    let mut h = Harness::builder().with_size(size).build_ui_state(
        |ui, app: &mut WordApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        a,
    );
    h.run_steps(4);
    h
}

fn small(text: &str) -> Window {
    window(text, vec2(1100.0, 760.0))
}

fn run(h: &mut Window, id: &str, v: serde_json::Value) {
    h.state_mut().run(id, v).unwrap();
    h.run_steps(3);
}

/// Click what is named `label`, whatever kind of control it is.
fn press(h: &mut Window, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn button(h: &mut Window, label: &str) {
    h.get(By::new().role(Role::Button).label(label)).click();
    h.run_steps(3);
}

/// What the text is checked in, run by run.
fn langs(h: &Window) -> Vec<(String, String, bool)> {
    let d = &h.state().session.doc;
    let mut out: Vec<(String, String, bool)> = Vec::new();
    d.for_each_paragraph(&mut |p| {
        for (r, c) in p.run_ranges() {
            let rc = d.styles.resolve_char(p.props.style.as_deref(), c);
            out.push((p.text[r].to_string(), rc.lang.unwrap_or_else(|| "en-US".into()), rc.no_proof));
        }
    });
    out
}

fn said(h: &Window) -> String {
    h.state().status_msg.clone().map(|m| m.0).unwrap_or_default()
}

const FRENCH: &str = "French (France) (not checked)";

/// A language as the screen names it, with or without a dictionary on the machine that runs this.
fn named(tag: &str) -> String {
    crate::proof_language::marked_name(tag)
}

/// The words themselves, which the tests below take from the same function the screen does. The
/// dictionaries belong to the whole program, so it is run again with an empty folder of them.
#[test]
fn a_language_without_a_dictionary_says_so() {
    const NAME: &str = "proof_language_tests::a_language_without_a_dictionary_says_so";
    const FOLDER: &str = "LOCALWRITER_DICTIONARIES";
    const AGAIN: &str = "LOCALWRITER_TEST_NO_DICTIONARIES";
    if std::env::var_os(AGAIN).is_none() {
        let empty = std::env::temp_dir().join(format!("localwriter-no-dictionaries-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        let mut again = std::process::Command::new(std::env::current_exe().unwrap());
        again.args(["--exact", NAME, "--nocapture"]).env(FOLDER, &empty).env(AGAIN, "1");
        let out = again.output().unwrap();
        std::fs::remove_dir(&empty).unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}\n{}", String::from_utf8_lossy(&out.stderr));
        return;
    }
    let mut h = small("One line");
    button(&mut h, "English (United States)");
    for shown in ["Polish (no dictionary)", "Portuguese (Brazil) (no dictionary)", "Spanish (Spain) (no dictionary)", "English (Canada)"] {
        assert!(h.query_by_label(shown).is_some(), "{shown}");
    }
    press(&mut h, "Spanish (Spain) (no dictionary)");
    assert_eq!(said(&h), "The whole document: Spanish (Spain) (no dictionary)");
    button(&mut h, "Spanish (Spain) (no dictionary)");
    let folder = std::env::var(FOLDER).unwrap();
    let note = format!(
        "No spelling dictionary for Spanish (Spain) is installed, so it isn't checked. Local Writer looks for the Hunspell dictionary es_ES in the folder {folder} and in the usual system locations."
    );
    assert_eq!(crate::proof_language::checking_note("es-ES"), note);
}

#[test]
fn the_status_bar_changes_the_document_and_says_so() {
    let mut h = small("One line\nAnother line");
    button(&mut h, "English (United States)");
    assert!(h.query_by_label("Applies to: The whole document").is_some(), "the menu says where it goes");
    press(&mut h, &named("es-ES"));
    assert!(langs(&h).iter().all(|(_, l, _)| l == "es-ES"), "{:?}", langs(&h));
    let done = format!("The whole document: {}", named("es-ES"));
    assert_eq!(said(&h), done);
    assert!(h.query_by_label(&done).is_some(), "on the status bar, whole for a screen reader");
    // Moving the caret doesn't take it back, which is what was reported.
    run(&mut h, "caret.docEnd", json!({}));
    button(&mut h, &named("es-ES"));

    // Do not check, and check again, from the same menu.
    press(&mut h, "Do Not Check Spelling or Grammar");
    assert!(langs(&h).iter().all(|(_, _, off)| *off));
    assert_eq!(said(&h), "The whole document: Do not check spelling or grammar");
    button(&mut h, "Spanish (Spain) (not checked)");
    press(&mut h, "Do Not Check Spelling or Grammar");
    assert!(langs(&h).iter().all(|(_, _, off)| !*off));
    assert_eq!(said(&h), format!("The whole document: {}", crate::proof_language::checking_note("es-ES")));
}

#[test]
fn the_status_bar_changes_a_selection_alone() {
    let mut h = small("One line here");
    run(&mut h, "select.text", json!({"text": "line"}));
    button(&mut h, "English (United States)");
    assert!(h.query_by_label("Applies to: The selected text").is_some());
    press(&mut h, &named("pt-BR"));
    let tags: Vec<_> = langs(&h).into_iter().map(|(t, l, _)| (t, l)).collect();
    let want = [("One ", "en-US"), ("line", "pt-BR"), (" here", "en-US")];
    assert_eq!(tags, want.map(|(t, l)| (t.to_string(), l.to_string())));
    assert_eq!(said(&h), format!("The selected text: {}", named("pt-BR")));
}

/// A document older versions marked a word at a time: from one of those words the menu offers the
/// whole document, and choosing what is already there says so.
#[test]
fn a_document_in_pieces_is_put_in_one_language() {
    let mut h = small("Uma frase muito longa\nOutra linha");
    run(&mut h, "select.text", json!({"text": "frase"}));
    run(&mut h, "review.language", json!({"lang": "pt-BR"}));
    run(&mut h, "caret.docStart", json!({}));
    let whole = "Use Portuguese (Brazil) in the whole document";
    button(&mut h, "English (United States)");
    assert!(h.query_by_label_contains("in the whole document").is_none(), "the menu reaches it all already");
    h.key_press(Key::Escape);
    h.run_steps(3);
    run(&mut h, "caret.set", json!({"pos": serde_json::to_value(localwriter_doc::Pos::body(0, 6)).unwrap()}));
    button(&mut h, &named("pt-BR"));
    assert!(h.query_by_label("Applies to: The text in Portuguese (Brazil)").is_some());
    // The status bar has the name too: the menu's is the last one.
    h.get_all_by_label(&named("pt-BR")).last().unwrap().click();
    h.run_steps(3);
    assert_eq!(said(&h), format!("The text is already in {}.", named("pt-BR")));

    button(&mut h, &named("pt-BR"));
    press(&mut h, whole);
    assert!(langs(&h).iter().all(|(_, l, _)| l == "pt-BR"), "{:?}", langs(&h));
    assert_eq!(said(&h), format!("The whole document: {}", named("pt-BR")));
}

/// In a narrow window the message takes the place of the word count and the language for a while,
/// instead of not showing at all.
#[test]
fn a_narrow_window_confirms_the_change_too() {
    let mut h = window("One line", vec2(760.0, 480.0));
    let french = named("fr-FR");
    let scope = localwriter_engine::cmd::language::reach(&h.state().session).scope;
    assert!(crate::proof_language::change(h.state_mut(), scope, Some("fr-FR"), None));
    h.run_steps(4);
    let msg = h.ctx.read_response(crate::chrome::status_message_id()).expect("the message is drawn");
    assert!(msg.rect.width() > 200.0, "enough of it to read: {:?}", msg.rect);
    assert!(h.query(By::new().role(Role::Button).label(&french)).is_none(), "in the place of the language");
    // It gives the place back.
    if let Some((_, at)) = &mut h.state_mut().status_msg {
        *at -= 10_000.0;
    }
    h.run_steps(3);
    assert!(h.query(By::new().role(Role::Button).label(&french)).is_some());
}

/// Set As Default names a language that isn't checked as one, and the way back works in a
/// document that can't be edited: it is about the new ones.
#[test]
fn the_default_is_marked_and_forgotten_in_a_protected_document() {
    let mut h = small("One line");
    assert!(crate::proof_language::set_default(h.state_mut(), "fr-FR"));
    assert!(said(&h).contains(FRENCH), "{}", said(&h));
    run(&mut h, "review.restrict", json!({"mode": "readOnly"}));
    run(&mut h, "file.options", json!({"pane": "language"}));
    button(&mut h, "Follow the Interface Language");
    assert_eq!(h.state().session.prefs.default_language, None, "{}", said(&h));
}

/// What to do about a missing dictionary is said with a folder, not with a variable's name.
#[test]
fn a_missing_dictionary_names_the_folder() {
    let note = crate::proof_language::missing_note("Turkish", "tr_TR");
    assert!(!note.contains("LOCALWRITER_DICTIONARIES") && note.contains("dictionaries"), "{note}");
}

#[test]
fn the_dialog_chooses_between_the_selection_and_the_document() {
    let mut h = small("One line here");
    run(&mut h, "select.text", json!({"text": "line"}));
    run(&mut h, "review.language", json!({}));
    assert!(h.query(By::new().role(Role::RadioButton).label("The selected text")).is_some());
    press(&mut h, "The whole document");
    press(&mut h, FRENCH);
    assert!(h.query_by_label_contains("doesn't check spelling or grammar in this language yet").is_some(), "says it isn't checked");
    button(&mut h, "OK");
    assert!(h.state().dialog.is_none());
    assert!(langs(&h).iter().all(|(_, l, _)| l == "fr-FR"), "{:?}", langs(&h));
    assert_eq!(said(&h), "The whole document: French (France) (not checked)");

    // Escape changes nothing.
    let before = h.state().session.doc.clone();
    run(&mut h, "review.language", json!({}));
    press(&mut h, "German (Germany) (not checked)");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().dialog.is_none());
    assert_eq!(h.state().session.doc, before);
}

/// Every control of the dialog can be reached and used with the keyboard.
#[test]
fn the_dialog_works_with_the_keyboard() {
    let mut h = small("One line here");
    let before = h.state().session.doc.clone();
    run(&mut h, "review.language", json!({}));
    assert_eq!(focused(&h).as_deref(), Some("English (United States)"), "the list has the keyboard");
    h.key_press(Key::Escape);
    h.run_steps(3);

    // French with the arrows, then Enter on Cancel or on OK.
    for (stop, lang) in [("Cancel", "en-US"), ("OK", "fr-FR")] {
        run(&mut h, "review.language", json!({}));
        for _ in 0..60 {
            if focused(&h).as_deref() == Some(FRENCH) {
                break;
            }
            tap(&mut h, Modifiers::NONE, Key::ArrowDown);
        }
        assert_eq!(focused(&h).as_deref(), Some(FRENCH));
        let mut at = None;
        for _ in 0..8 {
            tap(&mut h, Modifiers::NONE, Key::Tab);
            at = focused(&h);
            if at.as_deref() == Some(stop) {
                break;
            }
        }
        assert_eq!(at.as_deref(), Some(stop));
        h.key_press(Key::Enter);
        h.run_steps(3);
        assert!(h.state().dialog.is_none(), "{stop}");
        assert!(langs(&h).iter().all(|(_, l, _)| l == lang), "{stop}: {:?}", langs(&h));
        assert_eq!(h.state().session.doc == before, stop == "Cancel");
    }

    run(&mut h, "edit.undo", json!({}));
    assert_eq!(h.state().session.doc, before, "one step");
    run(&mut h, "review.language", json!({}));
    let mut seen = Vec::new();
    for _ in 0..8 {
        tap(&mut h, Modifiers::NONE, Key::Tab);
        if let Some(l) = focused(&h) {
            if l == "Do not check spelling or grammar" {
                h.key_press(Key::Space);
                h.run_steps(2);
            }
            seen.push(l);
        }
    }
    for want in ["English (United States)", "Do not check spelling or grammar", "Set As Default for New Documents", "OK", "Cancel"] {
        assert!(seen.iter().any(|l| l == want), "{want}: {seen:?}");
    }
}

/// Settings › Language says what new documents are in, and gives the way back.
#[test]
fn settings_show_the_default_and_forget_it() {
    let mut h = small("One line");
    run(&mut h, "review.language", json!({"lang": "es-ES", "default": true, "scope": "document"}));
    run(&mut h, "file.options", json!({"pane": "language"}));
    assert!(h.query_by_label(&format!("New documents: {} (your choice)", named("es-ES"))).is_some());
    button(&mut h, "Follow the Interface Language");
    assert_eq!(h.state().session.prefs.default_language, None);
    assert!(h.query_by_label("New documents: English (United States) (follows the interface language)").is_some());
    assert_eq!(langs(&h)[0].1, "es-ES", "this document keeps its language");
    button(&mut h, "Set Proofing Language…");
    assert_eq!(h.state().dialog.as_ref().map(|d| d.name()), Some("language"));
}

fn focused(h: &Window) -> Option<String> {
    h.query(By::new().predicate(|n| n.is_focused())).and_then(|n| n.accesskit_node().label())
}

fn tap(h: &mut Window, m: Modifiers, key: Key) {
    h.key_press_modifiers(m, key);
    h.run_steps(3);
}

/// The dialog's list is one stop of Tab: the arrows, Home and End choose in it, and what is
/// chosen stays in view.
#[test]
fn the_dialogs_list_is_one_stop_and_the_arrows_choose_in_it() {
    let mut h = window("One line here", vec2(760.0, 480.0));
    run(&mut h, "review.language", json!({}));
    let names = |h: &Window| -> Vec<String> {
        let mut all: Vec<_> = crate::dialogs_layout::LANGUAGES.iter().map(|(t, _)| named(t)).collect();
        all.sort_by_key(|n| n.to_lowercase());
        assert!(focused(h).is_some_and(|f| all.contains(&f)), "{:?} isn't in the list", focused(h));
        all
    };
    let in_view = |h: &Window, name: &str| {
        let row = h.query_all_by_label(name).map(|n| n.rect()).max_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
        let (top, bottom) =
            (h.get_by_label("Applies to: The whole document").rect().max.y, h.get_by_label("Do not check spelling or grammar").rect().min.y);
        assert!(row.min.y >= top && row.max.y <= bottom, "{name} at {row:?}, the list from {top} to {bottom}");
    };
    let all = names(&h);
    let start = all.iter().position(|n| n == "English (United States)").unwrap();
    for (key, times, at) in [
        (Key::ArrowDown, 14, start + 14),
        (Key::ArrowUp, 3, start + 11),
        (Key::End, 1, all.len() - 1),
        (Key::ArrowDown, 1, all.len() - 1),
        (Key::Home, 1, 0),
        (Key::ArrowUp, 1, 0),
        (Key::ArrowDown, 1, 1),
    ] {
        for _ in 0..times {
            tap(&mut h, Modifiers::NONE, key);
        }
        h.run_steps(30);
        assert_eq!(focused(&h).as_deref(), Some(all[at].as_str()), "{key:?} × {times}");
        in_view(&h, &all[at]);
    }
    let kept = all[1].clone();
    tap(&mut h, Modifiers::NONE, Key::Tab);
    assert_eq!(focused(&h).as_deref(), Some("Do not check spelling or grammar"), "one Tab leaves the list");
    tap(&mut h, Modifiers::SHIFT, Key::Tab);
    assert_eq!(focused(&h).as_deref(), Some(kept.as_str()), "and one comes back to the choice");
    button(&mut h, "OK");
    assert_eq!(said(&h), format!("The whole document: {kept}"), "the arrows chose it");
}

/// Tab goes round inside the dialog, in both directions, and never to the window behind it.
#[test]
fn tab_goes_round_inside_the_dialog() {
    let mut h = window("One line here", vec2(760.0, 480.0));
    run(&mut h, "review.language", json!({"lang": "es-ES", "default": true, "scope": "document"}));
    run(&mut h, "review.language", json!({}));
    let list = named("es-ES");
    let mut order = vec![list.as_str(), "Do not check spelling or grammar", "Set As Default for New Documents", "Follow the Interface Language"];
    order.extend(if cfg!(target_os = "macos") { ["OK", "Cancel"] } else { ["Cancel", "OK"] });
    let mut at = 0;
    for (m, step) in [(Modifiers::NONE, 1), (Modifiers::SHIFT, order.len() - 1)] {
        for n in 0..order.len() * 2 + 1 {
            assert_eq!(focused(&h).as_deref(), Some(order[at]), "{m:?}, {n}");
            tap(&mut h, m, Key::Tab);
            at = (at + step) % order.len();
        }
    }

    // A button that goes off when it is used leaves the keyboard in the dialog.
    while focused(&h).as_deref() != Some("Follow the Interface Language") {
        tap(&mut h, Modifiers::NONE, Key::Tab);
    }
    tap(&mut h, Modifiers::NONE, Key::Space);
    assert_eq!(h.state().session.prefs.default_language, None);
    tap(&mut h, Modifiers::NONE, Key::Tab);
    assert!(focused(&h).is_some_and(|f| f == "OK" || f == "Cancel"), "{:?}", focused(&h));
}

/// The same frame holds every dialog. The page behind Find and Replace still takes keys when it
/// is clicked.
#[test]
fn tab_goes_round_inside_find_and_the_page_keeps_its_own() {
    let mut h = small("One line here");
    run(&mut h, "ui.dialog", json!({"name": "find"}));
    let window = egui::Id::unique(("dialog", "Find and Replace"));
    let first = focused(&h);
    assert!(first.is_some());
    for m in [Modifiers::NONE, Modifiers::SHIFT] {
        let mut back = 0;
        for n in 0..60 {
            tap(&mut h, m, Key::Tab);
            let dialog = h.ctx.memory(|mem| mem.area_rect(window)).unwrap();
            let node = h.query(By::new().predicate(|n| n.is_focused())).unwrap_or_else(|| panic!("nothing has the keyboard: {m:?}, {n}"));
            assert!(dialog.contains(node.rect().center()), "{m:?}, {n}: {:?} is outside", node.accesskit_node().label());
            back += usize::from(focused(&h) == first);
        }
        assert!(back >= 2, "{m:?}: went round {back} times");
    }
    h.state_mut().canvas.want_focus = true;
    h.run_steps(3);
    run(&mut h, "caret.docStart", json!({}));
    tap(&mut h, Modifiers::NONE, Key::Tab);
    assert!(h.state().dialog.is_some());
    assert_eq!(langs(&h)[0].0, "\tOne line here");
}

/// Text marked Do not check says so on the status bar, before and after the file is opened again.
#[test]
fn the_status_bar_says_when_the_text_is_not_checked() {
    let mut h = small("One line");
    run(&mut h, "review.language", json!({"noProof": true, "scope": "document"}));
    let shown = "English (United States) (not checked)";
    let label = h.get(By::new().role(Role::Button).label(shown));
    label.hover();
    h.run_steps(60);
    assert!(h.query_all_by_label_contains("Do not check spelling or grammar").next().is_some(), "the tip says why");
    let doc = h.state().session.doc.clone();
    let a = WordApp::new(Session::new(doc), Services::default());
    *h.state_mut() = a;
    h.state_mut().ui.language = "en".into();
    h.run_steps(6);
    button(&mut h, shown);
    press(&mut h, "Do Not Check Spelling or Grammar");
    assert!(h.query(By::new().role(Role::Button).label("English (United States)")).is_some(), "checked again");
}

/// Follow the Interface Language changes a blank document: the dialog shows what it is in now,
/// and OK has nothing left to change.
#[test]
fn the_dialog_shows_what_follows_the_interface() {
    let mut a = WordApp::new(Session::new(Document::new()), Services::default());
    a.ui.language = "en".into();
    a.session.prefs.default_language = Some("es-ES".into());
    let mut h = Harness::builder().with_size(vec2(1100.0, 760.0)).build_ui_state(
        |ui, app: &mut WordApp| {
            app.logic(&ui.ctx().clone());
            app.ui(ui);
        },
        a,
    );
    h.run_steps(4);
    run(&mut h, "review.language", json!({}));
    assert_eq!(focused(&h), Some(named("es-ES")));
    let form = |h: &Window| match &h.state().dialog {
        Some(crate::dialogs::Dialog::Layout(d)) => match d.as_ref() {
            crate::dialogs_layout::LayoutDialog::Language(f) => f.lang.clone(),
            d => panic!("{d:?}"),
        },
        d => panic!("{d:?}"),
    };
    // Something chosen and not confirmed doesn't outlive the button either.
    tap(&mut h, Modifiers::NONE, Key::End);
    button(&mut h, "Follow the Interface Language");
    assert_eq!(form(&h), "en-US");
    assert!(h.query_by_label("Spelling and grammar are checked in English (United States).").is_some(), "the note too");
    let before = h.state().session.doc.clone();
    button(&mut h, "OK");
    assert!(h.state().dialog.is_none());
    assert_eq!(h.state().session.doc, before);
    assert!(!h.state().session.can_undo(), "nothing was left to change");
}

/// Escape closes what is on top alone: the dialog first, then Settings.
#[test]
fn escape_closes_the_dialog_and_leaves_settings_open() {
    let mut h = small("One line");
    run(&mut h, "file.options", json!({"pane": "language"}));
    button(&mut h, "Set Proofing Language…");
    assert!(h.state().dialog.is_some());
    tap(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().dialog.is_none() && h.state().ui.backstage, "Settings is still open");
    h.get(By::new().role(Role::ComboBox).label("Interface language:")).click();
    h.run_steps(3);
    tap(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.state().ui.backstage, "a list open in Settings closes alone too");
    tap(&mut h, Modifiers::NONE, Key::Escape);
    assert!(!h.state().ui.backstage);
}

/// Command search finds the proofing language by the name the menus give it, in every language.
#[test]
fn command_search_finds_the_proofing_language() {
    let mut h = small("One line");
    let found = |h: &mut Window, query: &str| {
        h.state_mut().dialog = Some(crate::dialogs::Dialog::Commands { query: query.into(), swallow: false });
        h.run_steps(3);
        let label = format!("{}   —   {}", crate::i18n::t("Language"), crate::i18n::location("Review › Language"));
        h.query(By::new().role(Role::Button).label_contains(&label)).is_some()
    };
    assert!(found(&mut h, "proofing language"));
    if !crate::i18n::catalogs_embedded() {
        return;
    }
    for lang in crate::i18n::Lang::all() {
        for text in ["Set Proofing Language…", "Find “{text}” in the document"] {
            assert!(lang == crate::i18n::Lang::EN || crate::i18n::has(lang, text), "{}: {text}", lang.code());
        }
        h.state_mut().ui.language = lang.code().into();
        h.run_steps(3);
        let name = crate::i18n::tr(lang, "Set Proofing Language…").trim_end_matches('…').to_string();
        assert!(found(&mut h, &name), "{}: {name}", lang.code());
    }
    h.state_mut().ui.language = "pt-BR".into();
    h.run_steps(3);
    assert!(found(&mut h, "idioma de rev"));
    assert!(h.query_by_label("Localizar “idioma de rev” no documento").is_some(), "in Portuguese too");
}

fn undo_in_field(h: &mut Window) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
}

/// What a button puts in a field is undone there, and what was typed before it stays.
#[test]
fn undo_takes_back_what_a_button_put_in_a_field() {
    let mut h = small("One line");
    run(&mut h, "ui.dialog", json!({"name": "find"}));
    h.event(Event::Text("ab".into()));
    h.run_steps(3);
    press(&mut h, "▸ Search Options");
    press(&mut h, "Special ▾");
    press(&mut h, "Paragraph Mark   ^p");
    let query = |h: &Window| match &h.state().dialog {
        Some(crate::dialogs::Dialog::Find { query, .. }) => query.clone(),
        d => panic!("{d:?}"),
    };
    assert_eq!(query(&h), "ab^p");
    h.get(By::new().role(Role::TextInput).label("Find what:")).focus();
    h.run_steps(3);
    undo_in_field(&mut h);
    assert_eq!(query(&h), "ab");
}

/// The same for the table formula's Paste function list.
#[test]
fn undo_takes_back_a_pasted_function() {
    let mut h = small("");
    run(&mut h, "insert.table", json!({"rows": 1, "cols": 1}));
    run(&mut h, "table.formula", json!({}));
    let formula = |h: &Window| match &h.state().dialog {
        Some(crate::dialogs::Dialog::Layout(d)) => match d.as_ref() {
            crate::dialogs_layout::LayoutDialog::Formula(f) => f.formula.clone(),
            d => panic!("{d:?}"),
        },
        d => panic!("{d:?}"),
    };
    assert_eq!(formula(&h), "=");
    h.get(By::new().role(Role::ComboBox).label("Paste function:")).click();
    h.run_steps(3);
    press(&mut h, "MAX");
    assert_eq!(formula(&h), "=MAX()");
    h.get(By::new().role(Role::TextInput).label("Formula:")).focus();
    h.run_steps(3);
    undo_in_field(&mut h);
    assert_eq!(formula(&h), "=");
}

/// In the smallest window the menu's list scrolls, and what is below it stays in view.
#[test]
fn the_menu_fits_the_smallest_window() {
    let mut h = window("One line", vec2(760.0, 480.0));
    button(&mut h, "English (United States)");
    for label in ["Applies to: The whole document", "Do Not Check Spelling or Grammar", "Set Proofing Language…", "Language Preferences…"] {
        let r = h.get_by_label(label).rect();
        assert!(r.min.y >= 0.0 && r.max.y <= 480.0, "{label}: {r:?}");
    }
}

/// In the narrowest window Settings › Language wraps at the edge instead of running past it.
#[test]
fn settings_fit_the_narrowest_window() {
    let mut h = window("One line", vec2(760.0, 480.0));
    run(&mut h, "file.options", json!({"pane": "language"}));
    for label in [
        "Automatic follows your system's language. Menus and commands change; your documents don't.",
        "New documents: English (United States) (follows the interface language)",
        "Set Proofing Language…",
        "Follow the Interface Language",
    ] {
        let r = h.get_by_label(label).rect();
        assert!(r.max.x <= 752.0, "{label}: {r:?}");
    }
    let combo = h.get(By::new().role(Role::ComboBox).label("Interface language:")).rect();
    assert!(combo.max.x <= 752.0, "{combo:?}");
}

/// The names of the languages are translated, in Portuguese for one: none is left in English.
#[test]
fn every_language_name_is_translated() {
    let Some(pt) = crate::i18n::Lang::from_code("pt-BR").filter(|_| crate::i18n::catalogs_embedded()) else { return };
    let names = crate::dialogs_layout::LANGUAGES.iter().chain(crate::ribbon::PROOFING_LANGUAGES.iter());
    let left: Vec<_> = names.filter(|(_, name)| !crate::i18n::has(pt, name)).collect();
    assert!(left.is_empty(), "{left:?}");
}

/// Pictures of every surface for the eyes: `LOCALWRITER_LANGUAGE_SHOTS=<folder>` turns it on.
#[test]
fn shots() {
    let Some(dir) = std::env::var_os("LOCALWRITER_LANGUAGE_SHOTS").map(std::path::PathBuf::from) else { return };
    let _gpu = crate::gpu_lock::gpu_lock();
    std::fs::create_dir_all(&dir).unwrap();
    // The dictionaries the app comes with, as it puts them in place.
    let dictionaries = std::env::temp_dir().join(format!("localwriter-shots-{}", std::process::id()));
    std::fs::create_dir_all(&dictionaries).unwrap();
    localwriter_engine::proof::hunspell::extract_bundled_into(&dictionaries).unwrap();
    localwriter_engine::proof::set_dictionaries_folder(Some(dictionaries.clone()));
    for (theme, theme_name) in [("light", "claro"), ("dark", "escuro")] {
        for size in [vec2(760.0, 480.0), vec2(1100.0, 760.0)] {
            let open = |what: &str| {
                let mut h = window("A primeira linha da carta.\nBonjour madame, disse ela.", size);
                run(&mut h, "ui.language", json!({"value": "pt-BR"}));
                run(&mut h, "ui.theme", json!({"value": theme}));
                run(&mut h, "review.language", json!({"lang": "pt-BR", "scope": "document"}));
                match what {
                    "menu" => {
                        h.get(By::new().role(Role::Button).label_contains("Português (Brasil)")).click();
                    }
                    "dialogo" => run(&mut h, "review.language", json!({})),
                    "dialogo-selecao" => {
                        run(&mut h, "select.text", json!({"text": "Bonjour madame"}));
                        run(&mut h, "review.language", json!({"lang": "fr-FR"}));
                        run(&mut h, "review.language", json!({}));
                    }
                    "menu-pedacos" | "ja-esta" => {
                        run(&mut h, "select.text", json!({"text": "primeira linha"}));
                        run(&mut h, "review.language", json!({"lang": "es-MX"}));
                        run(&mut h, "caret.set", json!({"pos": serde_json::to_value(localwriter_doc::Pos::body(0, 6)).unwrap()}));
                        if what == "ja-esta" {
                            crate::proof_language::change(h.state_mut(), localwriter_engine::cmd::language::Scope::SameLanguage, Some("es-MX"), None);
                        } else {
                            h.get(By::new().role(Role::Button).label_contains("Espanhol (México)")).click();
                        }
                    }
                    "mudou" => {
                        crate::proof_language::change(h.state_mut(), localwriter_engine::cmd::language::Scope::Document, Some("fr-FR"), None);
                    }
                    "nao-verificar" => run(&mut h, "review.language", json!({"noProof": true, "scope": "document"})),
                    "dialogo-fim" => {
                        run(&mut h, "review.language", json!({}));
                        tap(&mut h, Modifiers::NONE, Key::End);
                    }
                    _ => run(&mut h, "file.options", json!({"pane": "language"})),
                }
                h.run_steps(4);
                h
            };
            for what in ["menu", "menu-pedacos", "dialogo", "dialogo-selecao", "dialogo-fim", "mudou", "ja-esta", "nao-verificar", "configuracoes"] {
                let mut h = open(what);
                let image = h.render().expect("render");
                image.save(dir.join(format!("{what}-{theme_name}-{}.png", size.x as u32))).expect("save");
            }
        }
    }
    std::fs::remove_dir_all(&dictionaries).unwrap();
}
