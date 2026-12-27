//! What the proofing language controls say and do, in one place: Review › Language, the status
//! bar's language, the Language dialog and Settings › Language. All of them name what a change
//! applies to before it is made, confirm it afterwards, and say when a language isn't checked.
//! The rules of how far a change reaches are the engine's ([`localwriter_engine::cmd::language`]).

use egui::{RichText, Ui};
use localwriter_engine::cmd::language::{Reach, Scope, reach};
use localwriter_engine::proof::{self, Checking};
use serde_json::{Value, json};

use crate::WordApp;
use crate::i18n::fmt;
use crate::ribbon::{PROOFING_LANGUAGES, language_name};

/// A language tag's name in the interface language.
pub(crate) fn shown_name(tag: &str) -> String {
    tl!(&language_name(Some(tag))).to_string()
}

/// A language's name, marked when text in it isn't checked: no dictionary installed, or a
/// language Local Writer has no proofing for.
pub(crate) fn marked_name(tag: &str) -> String {
    let name = shown_name(tag);
    match proof::checking(Some(tag)) {
        Checking::Checked => name,
        Checking::NoDictionary(_) => fmt(tl!("{language} (no dictionary)"), &[("language", &name)]),
        Checking::Unreadable(..) => fmt(tl!("{language} (dictionary unreadable)"), &[("language", &name)]),
        Checking::Unsupported => fmt(tl!("{language} (not checked)"), &[("language", &name)]),
    }
}

/// How `tag` is checked, in a sentence, for the Language dialog and Settings: with which
/// dictionary when it isn't its own (European Portuguese with Brazil's), or why it isn't.
pub(crate) fn checking_note(tag: &str) -> String {
    let name = shown_name(tag);
    match proof::checking(Some(tag)) {
        Checking::Unsupported => fmt(tl!("{language}: Local Writer doesn't check spelling or grammar in this language yet."), &[("language", &name)]),
        Checking::NoDictionary(file) => missing_note(&name, file),
        Checking::Unreadable(file, reason) => fmt(
            tl!("The spelling dictionary for {language} couldn't be read, so it isn't checked. File: {file}. Reason: {reason}"),
            &[("language", &name), ("file", &file.to_string_lossy()), ("reason", &reason)],
        ),
        Checking::Checked => match other_dictionary(tag) {
            Some(d) => fmt(tl!("{language} is checked with this dictionary: {dictionary}."), &[("language", &name), ("dictionary", &d)]),
            None => fmt(tl!("Spelling and grammar are checked in {language}."), &[("language", &name)]),
        },
    }
}

/// The language on the status bar and its tip, for text in `tag`: text marked Do not check isn't
/// checked, whatever its language has.
pub(crate) fn at_caret(tag: &str, no_proof: bool) -> (String, String) {
    if no_proof {
        let name = fmt(tl!("{language} (not checked)"), &[("language", &shown_name(tag))]);
        return (name, tl!("Do not check spelling or grammar").to_string());
    }
    (marked_name(tag), checking_note(tag))
}

/// What a language called `name` lacks to be checked: the dictionary `file`, and where it goes.
pub(crate) fn missing_note(name: &str, file: &str) -> String {
    let folder = proof::hunspell::folder().map_or_else(|| "dictionaries".into(), |f| f.to_string_lossy().into_owned());
    fmt(
        tl!(
            "No spelling dictionary for {language} is installed, so it isn't checked. Local Writer looks for the Hunspell dictionary {name} in the folder {folder} and in the usual system locations."
        ),
        &[("language", name), ("name", file), ("folder", &folder)],
    )
}

/// The name of the language whose dictionary checks `tag`, when it isn't its own.
fn other_dictionary(tag: &str) -> Option<String> {
    let file = proof::dictionary_file(Some(tag))?;
    let stem = file.file_stem()?.to_string_lossy().replace('_', "-");
    let of = shown_name(&stem);
    (of != shown_name(tag)).then_some(of)
}

/// What a change made now applies to, as the menu, the dialog and the message call it.
pub(crate) fn scope_name(r: &Reach, scope: Scope) -> String {
    match scope {
        Scope::Selection => tl!("The selected text").to_string(),
        Scope::Document => tl!("The whole document").to_string(),
        Scope::SameLanguage => fmt(tl!("The text in {language}"), &[("language", &shown_name(&r.here))]),
    }
}

/// [`reach`], worked out again only when the document or the selection changes: it reads the
/// whole text, and an open menu is drawn on every frame.
pub(crate) fn reach_now(ui: &Ui, app: &WordApp) -> Reach {
    type Kept = std::sync::Arc<(String, Reach)>;
    let s = &app.session;
    let at = format!("{} {} {:?} {:?} {:?}", s.document_id(), s.rev(), s.sel, s.pending, s.cell_range().is_some());
    let id = egui::Id::unique("proof_language_reach");
    if let Some(kept) = ui.data(|d| d.get_temp::<Kept>(id)).filter(|k| k.0 == at) {
        return kept.1.clone();
    }
    let r = reach(s);
    ui.data_mut(|d| d.insert_temp::<Kept>(id, std::sync::Arc::new((at, r.clone()))));
    r
}

/// Run `review.language` for `scope` and confirm on the status bar what changed and where. A
/// language that isn't checked says so, or its missing marks would read as correct text; and so
/// does a choice that changed nothing, or it would look like one that didn't work.
pub(crate) fn change(app: &mut WordApp, scope: Scope, lang: Option<&str>, no_proof: Option<bool>) -> bool {
    let before = reach(&app.session);
    let place = scope_name(&before, scope);
    let mut params = json!({"scope": scope.name()});
    if let Some(o) = params.as_object_mut() {
        if let Some(l) = lang {
            o.insert("lang".into(), json!(l));
        }
        if let Some(np) = no_proof {
            o.insert("noProof".into(), json!(np));
        }
    }
    let rev = app.session.rev();
    if let Err(e) = app.run("review.language", params) {
        app.status(e);
        return false;
    }
    if let (Some(l), None, true) = (lang, no_proof, app.session.rev() == rev) {
        app.status(fmt(tl!("The text is already in {language}."), &[("language", &marked_name(l))]));
        app.canvas.want_focus = true;
        return true;
    }
    // The status bar cuts a long message off at the end, so where it went comes first.
    let done = match (lang, no_proof) {
        (_, Some(true)) => tl!("Do not check spelling or grammar").to_string(),
        (Some(l), _) => marked_name(l),
        (None, _) => checking_note(if scope == Scope::Document { &before.main } else { &before.here }),
    };
    let said = fmt(tl!("{scope}: {change}"), &[("scope", &place), ("change", &done)]);
    app.status(said);
    app.canvas.want_focus = true;
    true
}

/// What the language menu draws outside its list, with the status bar under it, in points.
const MENU_OUTSIDE: f32 = 230.0;

/// What the choice for the whole document adds to it.
const MENU_WHOLE: f32 = 30.0;

/// Review › Language and the status bar's language: what a choice applies to, the short list with
/// the current language checked (one outside the list shows above it), Do Not Check, and the ways
/// to every language (the dialog) and to Settings (#860: the short list alone left no way to pick
/// French).
pub(crate) fn language_menu(ui: &mut Ui, app: &mut WordApp) {
    let reach = reach_now(ui, app);
    let st = app.session.run("format.state", &json!({})).unwrap_or_default();
    // A selection in several languages has no current one; without a selection it is the caret's.
    let current = match st.get("lang") {
        Some(Value::String(t)) if reach.scope == Scope::Selection => t.clone(),
        _ if reach.scope == Scope::Selection => String::new(),
        _ => reach.here.clone(),
    };
    let no_proof = match reach.scope {
        Scope::Selection => st.get("noProof").and_then(Value::as_bool).unwrap_or(false),
        _ => crate::ribbon::caret_no_proof(app),
    };
    // Documents of older versions are in pieces, marked a word at a time: from one of them the
    // choices below reach the pieces only, and the piece's language may be the right one.
    if reach.scope == Scope::SameLanguage {
        let all = fmt(tl!("Use {language} in the whole document"), &[("language", &shown_name(&reach.here))]);
        if crate::ribbon::check_item(ui, app, &all, false, "review.language") {
            change(app, Scope::Document, Some(&reach.here), None);
        }
        ui.separator();
    }
    ui.label(RichText::new(fmt(tl!("Applies to: {scope}"), &[("scope", &scope_name(&reach, reach.scope))])).small().weak());
    ui.separator();
    let checks = crate::ribbon::menu_checks(&current);
    if checks.extra.is_some() && crate::ribbon::check_item(ui, app, &marked_name(&current), true, "review.language") {
        change(app, reach.scope, Some(&current), None);
    }
    // The rows below the list stay in view in a short window: the list scrolls instead.
    let above = if reach.scope == Scope::SameLanguage { MENU_WHOLE } else { 0.0 };
    let room = (ui.ctx().content_rect().height() - MENU_OUTSIDE - above).max(100.0);
    egui::ScrollArea::vertical().max_height(room).show(ui, |ui| {
        for ((tag, _), on) in PROOFING_LANGUAGES.iter().zip(checks.listed) {
            if crate::ribbon::check_item(ui, app, &marked_name(tag), on, "review.language") {
                change(app, reach.scope, Some(tag), None);
            }
        }
    });
    ui.separator();
    if crate::ribbon::check_item(ui, app, tl!("Do Not Check Spelling or Grammar"), no_proof, "review.language") {
        change(app, reach.scope, None, Some(!no_proof));
    }
    ui.separator();
    crate::ribbon::mi_check(ui, app, "Set Proofing Language…", false, "review.language", json!({}));
    crate::ribbon::mi_check(ui, app, "Language Preferences…", false, "file.options", json!({"pane": "language"}));
}

/// The language new documents are written in, and whether the user chose it.
pub(crate) fn new_documents(app: &WordApp) -> (String, bool) {
    let s = &app.session;
    match &s.prefs.default_language {
        Some(l) => (l.clone(), true),
        None => (s.editing_lang.clone().unwrap_or_else(|| localwriter_engine::cmd::language::FALLBACK.into()), false),
    }
}

/// The line that says what new documents are written in, and why.
pub(crate) fn new_documents_line(app: &WordApp) -> String {
    let (lang, chosen) = new_documents(app);
    let text =
        if chosen { tl!("New documents: {language} (your choice)") } else { tl!("New documents: {language} (follows the interface language)") };
    fmt(text, &[("language", &marked_name(&lang))])
}

/// Set As Default: `lang` for new documents, and for the text of this one.
pub(crate) fn set_default(app: &mut WordApp, lang: &str) -> bool {
    let rev = app.session.rev();
    match app.run("review.language", json!({"lang": lang, "default": true, "scope": "document"})) {
        Ok(_) => {
            let said = if app.session.rev() == rev {
                new_documents_line(app)
            } else {
                fmt(tl!("New documents: {language}. This document changed too."), &[("language", &marked_name(lang))])
            };
            app.status(said);
            true
        }
        Err(e) => {
            app.status(e);
            false
        }
    }
}

/// Forget the saved default, so new documents follow the interface language again.
pub(crate) fn follow_interface(app: &mut WordApp) {
    match app.run("review.language", json!({"default": "auto"})) {
        Ok(_) => {
            let said = new_documents_line(app);
            app.status(said);
        }
        Err(e) => app.status(e),
    }
}

/// The button of [`follow_interface`], off while nothing was chosen. It works in a protected
/// document too: the choice is about new ones. True when it was used.
pub(crate) fn follow_interface_button(ui: &mut Ui, app: &mut WordApp) -> bool {
    let on = new_documents(app).1 && app.has_document();
    let used = ui.add_enabled(on, egui::Button::new(tl!("Follow the Interface Language"))).clicked();
    if used {
        follow_interface(app);
    }
    used
}
