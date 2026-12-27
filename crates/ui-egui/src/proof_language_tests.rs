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

#[test]
fn the_status_bar_changes_the_document_and_says_so() {
    let mut h = small("One line\nAnother line");
    button(&mut h, "English (United States)");
    assert!(h.query_by_label("Applies to: The whole document").is_some(), "the menu says where it goes");
    press(&mut h, "Spanish (Spain) (no dictionary)");
    assert!(langs(&h).iter().all(|(_, l, _)| l == "es-ES"), "{:?}", langs(&h));
    assert_eq!(said(&h), "The whole document: Spanish (Spain) (no dictionary)");
    assert!(h.query_by_label("The whole document: Spanish (Spain) (no dictionary)").is_some(), "on the status bar, whole for a screen reader");
    // Moving the caret doesn't take it back, which is what was reported.
    run(&mut h, "caret.docEnd", json!({}));
    button(&mut h, "Spanish (Spain) (no dictionary)");

    // Do not check, and check again, from the same menu.
    press(&mut h, "Do Not Check Spelling or Grammar");
    assert!(langs(&h).iter().all(|(_, _, off)| *off));
    assert_eq!(said(&h), "The whole document: Do not check spelling or grammar");
    button(&mut h, "Spanish (Spain) (no dictionary)");
    press(&mut h, "Do Not Check Spelling or Grammar");
    assert!(langs(&h).iter().all(|(_, _, off)| !*off));
    assert!(said(&h).starts_with("The whole document: No spelling dictionary for Spanish (Spain)"), "{}", said(&h));
}

#[test]
fn the_status_bar_changes_a_selection_alone() {
    let mut h = small("One line here");
    run(&mut h, "select.text", json!({"text": "line"}));
    button(&mut h, "English (United States)");
    assert!(h.query_by_label("Applies to: The selected text").is_some());
    press(&mut h, "Portuguese (Brazil) (no dictionary)");
    let tags: Vec<_> = langs(&h).into_iter().map(|(t, l, _)| (t, l)).collect();
    let want = [("One ", "en-US"), ("line", "pt-BR"), (" here", "en-US")];
    assert_eq!(tags, want.map(|(t, l)| (t.to_string(), l.to_string())));
    assert_eq!(said(&h), "The selected text: Portuguese (Brazil) (no dictionary)");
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
    let focused = |h: &Window| h.query(By::new().predicate(|n| n.is_focused())).and_then(|n| n.accesskit_node().label());
    let mut h = small("One line here");
    let before = h.state().session.doc.clone();
    run(&mut h, "review.language", json!({}));
    assert_eq!(focused(&h).as_deref(), Some("English (United States)"), "the list has the keyboard");
    h.key_press(Key::Escape);
    h.run_steps(3);

    // French with the space bar, then Enter on Cancel or on OK.
    for (stop, lang) in [("Cancel", "en-US"), ("OK", "fr-FR")] {
        run(&mut h, "review.language", json!({}));
        let mut at = None;
        for _ in 0..60 {
            h.key_press(Key::Tab);
            h.run_steps(2);
            at = focused(&h);
            if at.as_deref() == Some(FRENCH) {
                h.key_press(Key::Space);
                h.run_steps(2);
            }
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
    for _ in 0..60 {
        h.key_press(Key::Tab);
        h.run_steps(2);
        if let Some(l) = focused(&h) {
            if l == "Do not check spelling or grammar" {
                h.key_press(Key::Space);
                h.run_steps(2);
            }
            seen.push(l);
        }
    }
    for want in [FRENCH, "Do not check spelling or grammar", "Set As Default for New Documents", "OK", "Cancel"] {
        assert!(seen.iter().any(|l| l == want), "{want}: {seen:?}");
    }
}

/// Settings › Language says what new documents are in, and gives the way back.
#[test]
fn settings_show_the_default_and_forget_it() {
    let mut h = small("One line");
    run(&mut h, "review.language", json!({"lang": "es-ES", "default": true, "scope": "document"}));
    run(&mut h, "file.options", json!({"pane": "language"}));
    assert!(h.query_by_label("New documents: Spanish (Spain) (no dictionary) (your choice)").is_some());
    button(&mut h, "Follow the Interface Language");
    assert_eq!(h.state().session.prefs.default_language, None);
    assert!(h.query_by_label("New documents: English (United States) (follows the interface language)").is_some());
    assert_eq!(langs(&h)[0].1, "es-ES", "this document keeps its language");
    button(&mut h, "Set Proofing Language…");
    assert_eq!(h.state().dialog.as_ref().map(|d| d.name()), Some("language"));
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
                    "mudou" => {
                        crate::proof_language::change(h.state_mut(), localwriter_engine::cmd::language::Scope::Document, Some("fr-FR"), None);
                    }
                    _ => run(&mut h, "file.options", json!({"pane": "language"})),
                }
                h.run_steps(4);
                h
            };
            for what in ["menu", "dialogo", "dialogo-selecao", "mudou", "configuracoes"] {
                let mut h = open(what);
                let image = h.render().expect("render");
                image.save(dir.join(format!("{what}-{theme_name}-{}.png", size.x as u32))).expect("save");
            }
        }
    }
}
