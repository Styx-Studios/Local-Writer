//! Review › Language: how far each way of setting the proofing language reaches (the selection,
//! the text in one language, the whole document, new documents), and that it stays.

use localwriter_doc::{Document, Pos, StoryRef};
use serde_json::{Value, json};

use crate::{Selection, Session};

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, &v).unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// Every piece of text of the document with the language it is checked in, neighbours joined.
fn langs(d: &Document) -> String {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut stories = vec![StoryRef::Body];
    stories.extend(d.parts.keys().map(|k| StoryRef::Part(*k)));
    for st in stories {
        for path in d.para_paths(st) {
            let p = d.para(st, &path).unwrap();
            for (r, c) in p.run_ranges() {
                let rc = d.styles.resolve_char(p.props.style.as_deref(), c);
                let t = p.text[r].trim().to_string();
                if t.is_empty() {
                    continue;
                }
                let l = format!("{}{}", rc.lang.unwrap_or_else(|| "-".into()), if rc.no_proof { "!" } else { "" });
                match out.last_mut() {
                    Some((ol, ot)) if *ol == l => ot.push_str(&format!(" {t}")),
                    _ => out.push((l, t)),
                }
            }
        }
    }
    out.iter().map(|(l, t)| format!("{l}:{t}")).collect::<Vec<_>>().join(" | ")
}

fn at_caret(s: &mut Session) -> String {
    run(s, "format.state", json!({}))["lang"].as_str().unwrap_or("null").to_string()
}

fn reopened(s: &Session, name: &str) -> Session {
    let bytes = crate::io::save_bytes(name, &s.doc).unwrap();
    Session::new(crate::io::open_bytes(name, &bytes).unwrap())
}

fn caret(s: &mut Session, block: usize, off: usize) {
    s.sel = Selection::caret(Pos::body(block, off));
    s.pending = None;
}

/// The caret somewhere else and back, with nothing left of what was chosen for the next letter.
fn away_and_back(s: &mut Session) {
    let at = s.sel.focus.clone();
    s.sel = Selection::caret(s.doc.start_of(at.story));
    s.pending = None;
    run(s, "caret.set", json!({"pos": serde_json::to_value(&at).unwrap()}));
}

fn two_lines() -> Session {
    Session::new(Document::from_text("Uma frase longa\nOutra linha"))
}

/// Text and a header, a note, a comment or a text box, with the caret at the end of that.
fn with_part(id: &str) -> Session {
    let mut s = Session::new(Document::from_text("Corpo do texto"));
    run(&mut s, id, json!({"text": "Parte extra"}));
    let part = *s.doc.parts.keys().next().unwrap();
    s.sel = Selection::caret(s.doc.end_of(StoryRef::Part(part)));
    s
}

/// A letter as Word writes it: every run names its language and the document's default is another.
fn from_word() -> Session {
    let mut s = two_lines();
    run(&mut s, "select.all", json!({}));
    run(&mut s, "review.language", json!({"lang": "pt-BR"}));
    let mut s = reopened(&s, "a.docx");
    caret(&mut s, 0, 15);
    s
}

/// Portuguese with a French quote in it.
fn with_quote() -> Session {
    let mut s = Session::new(Document::from_text("Ela me disse bonjour madame e foi embora"));
    run(&mut s, "review.language", json!({"lang": "pt-BR", "scope": "document"}));
    run(&mut s, "select.text", json!({"text": "bonjour madame"}));
    run(&mut s, "review.language", json!({"lang": "fr-FR"}));
    caret(&mut s, 0, 3);
    s
}

const QUOTE: &str = "pt-BR:Ela me disse | fr-FR:bonjour madame | pt-BR:e foi embora";

/// With only a caret, wherever it is, the menus and "Set As Default" change the document: it
/// shows at once, stays after moving away, is what is typed next, survives the file, and one
/// Undo takes it back.
#[test]
fn a_caret_changes_the_whole_document_for_good() {
    let at = |block, off| {
        move || {
            let mut s = two_lines();
            caret(&mut s, block, off);
            s
        }
    };
    let situations: Vec<(&str, Box<dyn Fn() -> Session>, bool)> = vec![
        ("empty", Box::new(|| Session::new(Document::new())), true),
        ("mid-word", Box::new(at(0, 6)), true),
        ("end of line", Box::new(at(0, 15)), true),
        ("from Word", Box::new(from_word), true),
        // The ODT export leaves these out.
        ("header", Box::new(|| with_part("insert.header")), false),
        ("footnote", Box::new(|| with_part("references.footnote")), false),
        ("comment", Box::new(|| with_part("review.newComment")), false),
        ("text box", Box::new(|| with_part("insert.textBox")), false),
    ];
    let ways = [
        (json!({"lang": "es-ES", "noProof": false, "scope": "auto"}), "en-US"),
        (json!({"lang": "es-ES", "default": true, "scope": "document"}), "es-ES"),
    ];
    for (name, make, in_odt) in &situations {
        for (params, new_document) in &ways {
            let what = format!("{name} {params}");
            let mut s = make();
            s.set_editing_language(Some("en-US"));
            let before = s.doc.clone();
            let r = run(&mut s, "review.language", params.clone());
            assert_eq!(r["scope"], "document", "{what}");
            let spanish = |d: &Document| {
                let l = langs(d);
                assert!(!l.contains(" | ") && (l.is_empty() || l.starts_with("es-ES:")), "{what}: {l}");
            };
            spanish(&s.doc);
            assert_eq!(at_caret(&mut s), "es-ES", "{what}");
            let changed = s.doc.clone();
            away_and_back(&mut s);
            assert_eq!(at_caret(&mut s), "es-ES", "{what}: after moving away");
            run(&mut s, "text.insert", json!({"text": " nuevo"}));
            spanish(&s.doc);
            for file in ["a.docx", "a.odt"].iter().filter(|f| f.ends_with("docx") || *in_odt) {
                let mut back = reopened(&s, file);
                spanish(&back.doc);
                assert!(langs(&back.doc).contains("nuevo"), "{what} {file}");
                assert_eq!(at_caret(&mut back), "es-ES", "{what} {file}");
            }
            run(&mut s, "edit.undo", json!({}));
            assert!(s.doc.same_content(&changed), "{what}");
            run(&mut s, "edit.undo", json!({}));
            assert!(s.doc.same_content(&before), "{what}: one step");
            run(&mut s, "file.new", json!({}));
            assert_eq!(s.doc.styles.default_chr.lang.as_deref(), Some(*new_document), "{what}");
        }
    }
}

#[test]
fn a_selection_changes_alone() {
    for scope in [json!("auto"), json!("selection"), json!(null)] {
        let mut s = two_lines();
        run(&mut s, "select.text", json!({"text": "frase"}));
        let r = run(&mut s, "review.language", json!({"lang": "es-ES", "scope": scope}));
        assert_eq!(r["scope"], if scope.is_null() { json!(null) } else { json!("selection") });
        assert_eq!(langs(&s.doc), "en-US:Uma | es-ES:frase | en-US:longa Outra linha");
    }
    // The whole document, with something selected, when that is what was chosen.
    let mut s = two_lines();
    run(&mut s, "select.text", json!({"text": "frase"}));
    run(&mut s, "review.language", json!({"lang": "es-ES", "scope": "document"}));
    assert_eq!(langs(&s.doc), "es-ES:Uma frase longa Outra linha");
}

#[test]
fn a_table_column_changes_alone() {
    let mut s = Session::new(Document::new());
    run(&mut s, "insert.table", json!({"rows": 2, "cols": 2}));
    for (i, t) in ["aa", "bb", "cc", "dd"].iter().enumerate() {
        if i > 0 {
            run(&mut s, "text.tab", json!({}));
        }
        run(&mut s, "text.insert", json!({"text": t}));
    }
    run(&mut s, "table.selectColumn", json!({}));
    let r = run(&mut s, "review.language", json!({"lang": "es-ES", "scope": "auto"}));
    assert_eq!(r["scope"], "selection");
    assert_eq!(langs(&s.doc), "en-US:aa | es-ES:bb | en-US:cc | es-ES:dd");
}

/// A block across lines (Alt and drag) is a selection as any other.
#[test]
fn a_block_of_columns_changes_alone() {
    let mut s = Session::new(Document::from_text("abcdef\nghijkl"));
    let pos = |b, o| serde_json::to_value(Pos::body(b, o)).unwrap();
    run(&mut s, "select.column", json!({"anchor": pos(0, 0), "focus": pos(1, 3)}));
    run(&mut s, "review.language", json!({"lang": "es-ES"}));
    let l = langs(&s.doc);
    assert!(l.starts_with("es-ES:") && l.matches("es-ES").count() == 2 && l.matches("en-US").count() == 2, "{l}");
}

/// Text marked in another language on purpose isn't part of "the document's language".
#[test]
fn a_quote_in_another_language_stays() {
    let mut s = with_quote();
    assert_eq!(langs(&s.doc), QUOTE);
    run(&mut s, "review.language", json!({"lang": "es-ES", "scope": "auto"}));
    assert_eq!(langs(&s.doc), QUOTE.replace("pt-BR", "es-ES"));

    // A word in the language of the document's default, which isn't the one it is written in: it
    // keeps it when the default goes.
    let mut s = from_word();
    run(&mut s, "text.insert", json!({"text": " "}));
    run(&mut s, "review.language", json!({"lang": "en-US"}));
    run(&mut s, "text.insert", json!({"text": "software"}));
    caret(&mut s, 0, 3);
    run(&mut s, "review.language", json!({"lang": "es-ES", "scope": "auto"}));
    assert_eq!(langs(&s.doc), "es-ES:Uma frase longa | en-US:software | es-ES:Outra linha");
    assert_eq!(langs(&reopened(&s, "a.docx").doc), langs(&s.doc));
    assert_eq!(langs(&reopened(&s, "a.odt").doc), langs(&s.doc));
}

/// With the caret in the quote, the quote is what changes; the whole document can still be asked
/// for, and then the quote is the text in another language.
#[test]
fn a_caret_in_the_quote_changes_the_quote() {
    let mut s = with_quote();
    caret(&mut s, 0, 16);
    let r = run(&mut s, "review.language", json!({"lang": "it-IT", "scope": "auto"}));
    assert_eq!(r["scope"], "sameLanguage");
    assert_eq!(langs(&s.doc), QUOTE.replace("fr-FR", "it-IT"));
    assert_eq!(s.doc.styles.default_chr.lang.as_deref(), Some("pt-BR"));

    let mut s = with_quote();
    caret(&mut s, 0, 16);
    run(&mut s, "review.language", json!({"lang": "es-ES", "scope": "document"}));
    assert_eq!(langs(&s.doc), QUOTE.replace("pt-BR", "es-ES"));
}

/// An empty paragraph, or one with only figures, that was left marked in the quote's language says
/// nothing of the quote: the document changes around it, and what is typed there follows.
#[test]
fn a_caret_in_an_empty_paragraph_leaves_the_quotes_alone() {
    let french = |c: &mut localwriter_doc::props::CharProps| c.lang = Some("fr-FR".into());
    for (block, pending) in [(1, false), (2, false), (1, true), (0, true)] {
        let mut s = Session::new(Document::from_text("Ela me disse bonjour madame e foi embora\n\n1234"));
        run(&mut s, "review.language", json!({"lang": "pt-BR", "scope": "document"}));
        run(&mut s, "select.text", json!({"text": "bonjour madame"}));
        run(&mut s, "review.language", json!({"lang": "fr-FR"}));
        if !pending {
            for b in [1, 2] {
                let at = Pos::body(b, 0);
                let p = s.doc.para_mut(StoryRef::Body, &at.path).unwrap();
                french(&mut p.mark);
                p.runs.iter_mut().for_each(|r| french(&mut r.props));
            }
        }
        let end = s.doc.para_at(&Pos::body(block, 0)).unwrap().len();
        caret(&mut s, block, end);
        if pending {
            run(&mut s, "review.language", json!({"lang": "fr-FR"}));
        }
        let what = format!("paragraph {block}, pending {pending}");
        assert_eq!(at_caret(&mut s), "fr-FR", "{what}");
        let r = run(&mut s, "review.language", json!({"lang": "es-ES", "scope": "auto"}));
        assert_eq!(r["scope"], "document", "{what}");
        assert_eq!(at_caret(&mut s), "es-ES", "{what}");
        run(&mut s, "text.insert", json!({"text": " nova"}));
        let l = langs(&s.doc);
        assert!(l.starts_with("es-ES:Ela me disse | fr-FR:bonjour madame | es-ES:e foi embora") && l.contains(" nova"), "{what}: {l}");
        assert!(!l.contains("pt-BR"), "{what}: {l}");
    }
}

/// A document older versions left in pieces, a word at a time: from one of them its language goes
/// to the whole document, and a quote in a third language stays.
#[test]
fn the_carets_language_goes_to_the_whole_document() {
    let mut s = Session::new(Document::from_text("Uma frase muito longa com bonjour madame dentro dela"));
    for (word, lang) in [("frase", "pt-BR"), ("longa", "pt-BR"), ("bonjour madame", "fr-FR")] {
        run(&mut s, "select.text", json!({"text": word}));
        run(&mut s, "review.language", json!({"lang": lang}));
    }
    caret(&mut s, 0, 6);
    let before = s.doc.clone();
    let r = crate::cmd::language::reach(&s);
    assert_eq!((r.scope.name(), r.here.as_str(), r.main.as_str()), ("sameLanguage", "pt-BR", "en-US"));
    // What the menu offers otherwise changes nothing, and is no edit.
    let rev = s.rev();
    run(&mut s, "review.language", json!({"lang": "pt-BR", "scope": "auto"}));
    assert_eq!(s.rev(), rev);
    run(&mut s, "review.language", json!({"lang": "pt-BR", "scope": "document"}));
    assert_eq!(langs(&s.doc), "pt-BR:Uma frase muito longa com | fr-FR:bonjour madame | pt-BR:dentro dela");
    assert_eq!(s.doc.styles.default_chr.lang.as_deref(), Some("pt-BR"));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.same_content(&before), "one step");
}

/// A blank document nobody touched is in the language of new documents, whichever that becomes.
#[test]
fn a_blank_document_follows_when_the_default_is_forgotten() {
    let lang = |s: &Session| s.doc.styles.default_chr.lang.clone().unwrap_or_default();
    let mut s = Session::new(Document::new());
    s.prefs.default_language = Some("es-ES".into());
    s.set_editing_language(Some("pt-BR"));
    assert_eq!(lang(&s), "es-ES");
    run(&mut s, "review.language", json!({"default": "auto"}));
    assert_eq!(lang(&s), "pt-BR");
    assert!(!s.dirty && !s.can_undo(), "still untouched");

    // With a word in it, it is the user's.
    let mut s = Session::new(Document::new());
    s.prefs.default_language = Some("es-ES".into());
    s.set_editing_language(Some("pt-BR"));
    run(&mut s, "text.insert", json!({"text": "hola"}));
    run(&mut s, "review.language", json!({"default": "auto"}));
    assert_eq!(lang(&s), "es-ES");
}

/// The choice for new documents is a preference: Restrict Editing doesn't hold it.
#[test]
fn a_protected_document_doesnt_hold_the_default() {
    let mut s = two_lines();
    s.prefs.default_language = Some("es-ES".into());
    s.set_editing_language(Some("pt-BR"));
    run(&mut s, "review.restrict", json!({"mode": "readOnly"}));
    let before = s.doc.clone();
    assert!(s.run("review.language", &json!({"lang": "fr-FR", "default": true, "scope": "document"})).is_err());
    assert!(s.run("review.language", &json!({"default": "auto", "noProof": true, "scope": "document"})).is_err());
    assert_eq!(s.prefs.default_language.as_deref(), Some("es-ES"));
    run(&mut s, "review.language", json!({"default": "auto"}));
    assert_eq!(s.prefs.default_language, None);
    assert!(s.doc.same_content(&before));
}

/// A language chosen for the next letter doesn't make the document's change stop short.
#[test]
fn what_is_typed_next_follows() {
    let mut s = two_lines();
    caret(&mut s, 0, 15);
    run(&mut s, "format.bold", json!({}));
    run(&mut s, "review.language", json!({"lang": "es-ES", "scope": "auto"}));
    run(&mut s, "text.insert", json!({"text": " y"}));
    assert_eq!(langs(&s.doc), "es-ES:Uma frase longa y Outra linha");
    assert_eq!(s.doc.para_at(&Pos::body(0, 1)).unwrap().props_at(16).bold, Some(true), "the bold chosen stays");
}

#[test]
fn not_checking_reaches_as_far_and_comes_back() {
    let mut s = with_quote();
    let before = s.doc.clone();
    let r = run(&mut s, "review.language", json!({"noProof": true, "scope": "auto"}));
    assert_eq!(r["scope"], "document");
    let unchecked = "pt-BR!:Ela me disse | fr-FR!:bonjour madame | pt-BR!:e foi embora";
    assert_eq!(langs(&s.doc), unchecked);
    assert_eq!(run(&mut s, "format.state", json!({}))["noProof"], true);
    assert_eq!(langs(&reopened(&s, "a.docx").doc), unchecked);
    run(&mut s, "review.language", json!({"noProof": false, "scope": "auto"}));
    assert_eq!(langs(&s.doc), QUOTE);
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc.same_content(&before));

    // A name nobody wants checked stays so, until the caret is in it.
    run(&mut s, "select.text", json!({"text": "madame"}));
    run(&mut s, "review.language", json!({"noProof": true, "scope": "auto"}));
    let name = "pt-BR:Ela me disse | fr-FR:bonjour | fr-FR!:madame | pt-BR:e foi embora";
    assert_eq!(langs(&s.doc), name);
    caret(&mut s, 0, 3);
    run(&mut s, "review.language", json!({"noProof": true, "scope": "auto"}));
    run(&mut s, "review.language", json!({"noProof": false, "scope": "auto"}));
    assert_eq!(langs(&s.doc), name);
    caret(&mut s, 0, 24);
    run(&mut s, "review.language", json!({"noProof": false, "scope": "auto"}));
    assert_eq!(langs(&s.doc), QUOTE);
}

/// The default for new documents is remembered until it is told to follow the interface again.
#[test]
fn the_default_for_new_documents_can_be_forgotten() {
    let new_document = |s: &mut Session| {
        run(s, "file.new", json!({}));
        s.doc.styles.default_chr.lang.clone().unwrap_or_default()
    };
    let mut s = two_lines();
    s.set_editing_language(Some("pt-BR"));
    assert_eq!(new_document(&mut s), "pt-BR");
    run(&mut s, "review.language", json!({"lang": "es-ES", "default": true, "scope": "document"}));
    assert_eq!(s.prefs.default_language.as_deref(), Some("es-ES"));
    s.set_editing_language(Some("fr-FR"));
    assert_eq!(new_document(&mut s), "es-ES", "the interface's language doesn't change a choice");
    run(&mut s, "text.insert", json!({"text": "hola"}));
    let before = s.doc.clone();
    run(&mut s, "review.language", json!({"default": "auto"}));
    assert_eq!(s.prefs.default_language, None);
    assert!(s.doc.same_content(&before), "the open document stays as it is");
    assert_eq!(new_document(&mut s), "fr-FR");
}

/// The language isn't a change of the text to accept or reject when it is the document's.
#[test]
fn the_documents_language_is_no_tracked_change() {
    let mut s = two_lines();
    caret(&mut s, 0, 6);
    run(&mut s, "review.trackChanges", json!({"value": true}));
    run(&mut s, "review.language", json!({"lang": "es-ES", "scope": "auto"}));
    assert!(s.doc.revisions.is_empty(), "{:?}", s.doc.revisions);
    run(&mut s, "select.text", json!({"text": "frase"}));
    run(&mut s, "review.language", json!({"lang": "it-IT", "scope": "auto"}));
    assert!(!s.doc.revisions.is_empty(), "a selection's is, as before");
    run(&mut s, "review.language", json!({"lang": "pt-BR", "scope": "document"}));
    run(&mut s, "review.rejectAll", json!({}));
    assert_eq!(langs(&s.doc), "pt-BR:Uma frase longa Outra linha", "rejecting doesn't bring the old language back");
}

/// Macros and agents that name no scope get what they always did.
#[test]
fn without_a_scope_it_formats_as_before() {
    let mut s = two_lines();
    caret(&mut s, 0, 6);
    let r = run(&mut s, "review.language", json!({"lang": "es-ES"}));
    assert_eq!(r["scope"], json!(null));
    assert_eq!(langs(&s.doc), "en-US:Uma | es-ES:frase | en-US:longa Outra linha");
    run(&mut s, "review.language", json!({"detect": true}));
    assert!(s.prefs.detect_language, "an old preference is still kept");
    let mut s = from_word();
    run(&mut s, "review.language", json!({"lang": "es-ES", "default": true}));
    assert_eq!(s.doc.styles.default_chr.lang.as_deref(), Some("es-ES"));
}

#[test]
fn wrong_parameters_change_nothing() {
    let mut s = two_lines();
    let before = s.doc.clone();
    for bad in [
        json!({"lang": "es-ES", "scope": "selection"}),
        json!({"lang": "es-ES", "scope": "everything"}),
        json!({"lang": "es-ES", "scope": 1}),
        json!({"scope": "document"}),
        json!({"default": true}),
        json!({"lang": "es-ES", "default": "yes"}),
        json!({"lang": "<x>", "scope": "document"}),
    ] {
        assert!(s.run("review.language", &bad).is_err(), "{bad}");
        assert!(s.doc.same_content(&before) && s.prefs.default_language.is_none(), "{bad}");
    }
}
