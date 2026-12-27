//! Review › Language: the language text is checked in, and "do not check spelling or grammar".
//!
//! How far a change reaches is the command's `scope`:
//!
//! - *selection*: the selected text, whatever language it is in.
//! - *document*: the text in the document's **main language** (the one most of its letters are
//!   in), in every story, and the document's default, so what is typed next follows. Text marked
//!   in another language — the French quote in a Portuguese letter — keeps it.
//! - *sameLanguage*: the text in the caret's language only. With the caret in that quote, the
//!   quote changes and the document around it doesn't.
//! - *auto*, what the menus use: the selection; without one, the document, or the caret's
//!   language when the caret stands in text that isn't in the main one.
//!
//! Without `scope` the command formats like any character formatting (the selection, the word
//! around the caret, else what is typed next), which is what macros and agents already rely on.

use std::collections::{HashMap, HashSet};

use localwriter_doc::props::CharProps;
use localwriter_doc::styles::StyleKind;
use localwriter_doc::{Document, Paragraph, Pos, StyleSheet};
use localwriter_proof::lang::normalize_tag;
use serde_json::{Value, json};

use crate::{CmdError, CmdResult, Session, p};

/// The language of text that names none anywhere.
pub const FALLBACK: &str = "en-US";

/// What a language change applies to (the command's `scope`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Selection,
    SameLanguage,
    Document,
}

impl Scope {
    pub fn name(self) -> &'static str {
        match self {
            Scope::Selection => "selection",
            Scope::SameLanguage => "sameLanguage",
            Scope::Document => "document",
        }
    }
}

/// How far the menus' language change reaches from where the caret or the selection is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    pub scope: Scope,
    /// The language at the caret (the selection's first character).
    pub here: String,
    /// The language most of the document's text is in.
    pub main: String,
}

/// The canonical form of a stored tag, so `pt_BR` and `pt-BR` are one language.
fn canonical(tag: Option<&str>) -> String {
    match tag {
        None => FALLBACK.to_string(),
        Some(t) => normalize_tag(t).unwrap_or_else(|| t.to_string()),
    }
}

/// Languages and "not checked" as runs get them from the styles, looked up once per pair of
/// paragraph and character style (documents have many runs and few styles).
struct Inherited<'a> {
    styles: &'a StyleSheet,
    seen: HashMap<(Option<String>, Option<String>), (String, bool)>,
}

impl<'a> Inherited<'a> {
    fn new(styles: &'a StyleSheet) -> Self {
        Inherited { styles, seen: HashMap::new() }
    }

    fn get(&mut self, para: &Paragraph, c: &CharProps) -> (String, bool) {
        let key = (para.props.style.clone(), c.style.clone());
        if let Some(v) = self.seen.get(&key) {
            return v.clone();
        }
        let r = self.styles.resolve_char(key.0.as_deref(), &CharProps { style: key.1.clone(), ..Default::default() });
        let v = (canonical(r.lang.as_deref()), r.no_proof);
        self.seen.insert(key, v.clone());
        v
    }

    fn lang(&mut self, para: &Paragraph, c: &CharProps) -> String {
        match &c.lang {
            Some(l) => canonical(Some(l)),
            None => self.get(para, c).0,
        }
    }
}

fn letters(p: &Paragraph, r: std::ops::Range<usize>) -> usize {
    p.text.get(r).map_or(0, |t| t.chars().filter(|c| c.is_alphabetic()).count())
}

/// The language most of the document's letters are in; the default wins a tie (and an empty
/// document).
pub fn main_language(doc: &Document) -> String {
    let default = canonical(super::doc_lang(doc).as_deref());
    let mut inherited = Inherited::new(&doc.styles);
    let mut count: HashMap<String, usize> = HashMap::new();
    doc.for_each_paragraph(&mut |p| {
        for (r, c) in p.run_ranges() {
            let n = letters(p, r);
            if n > 0 {
                *count.entry(inherited.lang(p, c)).or_default() += n;
            }
        }
    });
    let of_default = count.remove(&default).unwrap_or(0);
    // The tag breaks a tie between two others, so the answer doesn't depend on the map's order.
    count.into_iter().filter(|(_, n)| *n > of_default).max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0))).map_or(default, |(l, _)| l)
}

/// The language and "not checked" of what is typed at the caret.
fn at_caret(s: &Session) -> (String, bool) {
    let (a, _) = s.sel.ordered();
    let style = s.doc.para_at(&a).and_then(|p| p.props.style.clone());
    let r = s.doc.styles.resolve_char(style.as_deref(), &s.typing_props());
    (canonical(r.lang.as_deref()), r.no_proof)
}

/// Whether there is something selected to mark: text, whole cells or a text box.
fn has_selection(s: &Session) -> bool {
    !s.sel.is_collapsed() || s.column_segments().is_some_and(|c| c.iter().any(|(a, b)| a != b)) || s.cell_range().is_some()
}

/// Where a change made from the menus goes ([`Reach`]).
pub fn reach(s: &Session) -> Reach {
    let main = main_language(&s.doc);
    let here = at_caret(s).0;
    let scope = if has_selection(s) {
        Scope::Selection
    } else if here != main && stands_in(s, &here) {
        Scope::SameLanguage
    } else {
        Scope::Document
    };
    Reach { scope, here, main }
}

/// Whether the caret's paragraph has letters in `lang`: an empty paragraph has no language of
/// its own to keep.
fn caret_paragraph_has(s: &Session, lang: &str) -> bool {
    has_letters_in(&s.doc, &s.sel.focus, &s.doc.styles, lang)
}

/// Whether the paragraph at `at` has letters in `lang`, by the style sheet `styles`.
fn has_letters_in(doc: &Document, at: &Pos, styles: &StyleSheet, lang: &str) -> bool {
    let Some(p) = doc.para_at(at) else { return false };
    let mut inherited = Inherited::new(styles);
    p.run_ranges().any(|(r, c)| letters(p, r) > 0 && inherited.lang(p, c) == lang)
}

/// Whether the caret stands in text in `lang`. A language only chosen for what is typed next says
/// nothing of the text already there, even beside a quote in that language.
fn stands_in(s: &Session, lang: &str) -> bool {
    let at = &s.sel.focus;
    let chosen = s.pending.is_some() && s.doc.para_at(at).is_some_and(|p| Inherited::new(&s.doc.styles).lang(p, p.props_at(at.off)) != lang);
    !chosen && caret_paragraph_has(s, lang)
}

/// `review.language`: see the module.
pub fn language(s: &mut Session, v: &Value) -> CmdResult {
    let lang = match p::str(v, "lang") {
        Some(t) => {
            Some(normalize_tag(t).ok_or_else(|| CmdError::Params(format!("`lang` must be a language tag such as pl-PL or en-US, not {t:?}")))?)
        }
        None => None,
    };
    let no_proof = p::bool(v, "noProof");
    let detect = p::bool(v, "detect");
    // `auto` forgets the saved default: new documents follow the interface language again.
    let (default, forget) = match v.get("default") {
        None | Some(Value::Null) => (false, false),
        Some(Value::Bool(b)) => (*b, false),
        Some(Value::String(a)) if a == "auto" => (false, true),
        Some(_) => return Err(CmdError::Params("`default` must be true, false or \"auto\"".into())),
    };
    if default && lang.is_none() {
        return Err(CmdError::Params("`default` needs `lang`".into()));
    }
    let scope = match v.get("scope") {
        None | Some(Value::Null) => None,
        Some(Value::String(x)) => Some(match x.as_str() {
            "selection" if !has_selection(s) => return Err(CmdError::Params("`scope` is selection, but nothing is selected".into())),
            "selection" => Scope::Selection,
            "document" => Scope::Document,
            "sameLanguage" => Scope::SameLanguage,
            "auto" => reach(s).scope,
            _ => return Err(CmdError::Params("`scope` is one of selection, document, sameLanguage, auto".into())),
        }),
        Some(_) => return Err(CmdError::Params("`scope` must be a string".into())),
    };
    if let Some(d) = detect {
        s.prefs.detect_language = d;
    }
    if forget {
        s.set_default_language(None);
    }
    if lang.is_none() && no_proof.is_none() && (detect.is_some() || forget) {
        return Ok(json!({"detect": s.prefs.detect_language, "default": s.prefs.default_language}));
    }
    if lang.is_none() && no_proof.is_none() && scope.is_some() {
        return Err(CmdError::Params("`scope` needs `lang` or `noProof`".into()));
    }
    // Nothing at all sets US English, as it always did.
    let lang = if lang.is_none() && no_proof.is_none() { Some(FALLBACK.to_string()) } else { lang };
    let mut result = match scope {
        None => {
            if default && let Some(l) = &lang {
                set_document_default(&mut s.doc, l);
            }
            mark_selection(s, lang.as_deref(), no_proof)?
        }
        Some(Scope::Selection) => {
            // The default for new documents is this document's too, but only the selection is
            // marked: the rest of the text keeps the language it had.
            if default && let Some(l) = &lang {
                change_default_only(s, l);
            }
            mark_selection(s, lang.as_deref(), no_proof)?
        }
        Some(sc) => {
            if let Some(l) = &lang {
                change_language(s, sc, l);
            }
            if let Some(np) = no_proof {
                change_checking(s, sc, np);
            }
            super::sel_result(s)?
        }
    };
    if default {
        s.set_default_language(lang);
    }
    if let (Some(sc), Some(o)) = (scope, result.as_object_mut()) {
        o.insert("scope".into(), json!(sc.name()));
    }
    Ok(result)
}

fn mark_selection(s: &mut Session, lang: Option<&str>, no_proof: Option<bool>) -> CmdResult {
    super::format::apply(s, &|c| {
        if let Some(l) = lang {
            c.lang = Some(l.to_string());
        }
        if let Some(np) = no_proof {
            c.no_proof = Some(np);
        }
    })
}

/// The default paragraph style ("Normal", whatever the file calls it).
fn is_default_style(x: &localwriter_doc::styles::Style) -> bool {
    x.kind == StyleKind::Paragraph && (x.default || x.id == "Normal")
}

/// The document's default language, and a Normal style that names its own.
fn set_document_default(doc: &mut Document, lang: &str) {
    doc.styles.default_chr.lang = Some(lang.to_string());
    for x in doc.styles.styles.iter_mut().filter(|x| is_default_style(x) && x.chr.lang.is_some()) {
        x.chr.lang = Some(lang.to_string());
    }
}

/// Change the document's default without changing the language of any text.
fn change_default_only(s: &mut Session, lang: &str) {
    let before = s.doc.styles.clone();
    set_document_default(&mut s.doc, lang);
    relanguage(&mut s.doc, &before, &HashSet::new(), lang);
}

/// The language change of the document and same-language scopes.
fn change_language(s: &mut Session, scope: Scope, to: &str) {
    let Reach { here, main, .. } = reach(s);
    let before = s.doc.styles.clone();
    let mut from = HashSet::new();
    // An empty paragraph is no text in another language, whatever its mark says: what is typed
    // there next is in the new one. That says nothing of the document's text in that language.
    let mut stray = None;
    if scope == Scope::SameLanguage {
        from.insert(here);
    } else {
        if here != main && !stands_in(s, &here) {
            stray = Some(here);
        }
        from.insert(main);
        for x in &mut s.doc.styles.styles {
            if x.chr.lang.as_deref().is_some_and(|l| from.contains(&canonical(Some(l)))) {
                x.chr.lang = Some(to.to_string());
            }
        }
        set_document_default(&mut s.doc, to);
    }
    // Formatting chosen at the caret for what is typed next.
    let at = s.sel.focus.clone();
    if let Some(pending) = &s.pending
        && let Some(para) = s.doc.para_at(&at)
        && let was = Inherited::new(&before).lang(para, pending)
        && (from.contains(&was) || stray.as_ref() == Some(&was))
    {
        let inherits = Inherited::new(&s.doc.styles).get(para, pending).0;
        let own = (inherits != to).then(|| to.to_string());
        s.pending = Some(CharProps { lang: own, ..pending.clone() });
    }
    relanguage(&mut s.doc, &before, &from, to);
    if let Some(l) = stray.filter(|l| !has_letters_in(&s.doc, &at, &before, l)) {
        relanguage_empty(&mut s.doc, &at, &before, &l, to);
    }
}

/// Put what has no letters in the paragraph at `at` (its mark, its figures) in `to`, when it was in
/// `from`.
fn relanguage_empty(doc: &mut Document, at: &Pos, before: &StyleSheet, from: &str, to: &str) {
    let after = doc.styles.clone();
    let mut old = Inherited::new(before);
    let mut new = Inherited::new(&after);
    let Some(p) = doc.para_at(at) else { return };
    let mut change = |c: &CharProps| {
        (old.lang(p, c) == from && new.lang(p, c) != to).then(|| {
            let inherits = new.get(p, c).0;
            CharProps { lang: (inherits != to).then(|| to.to_string()), ..c.clone() }
        })
    };
    let runs = p.run_ranges().zip(&p.runs).map(|((r, _), run)| if letters(p, r) > 0 { None } else { change(&run.props) }).collect();
    let mark = change(&p.mark);
    if let Some(mut changed) = replaced(p, runs, mark)
        && let Ok(p) = doc.para_mut(at.story, &at.path)
    {
        changed.normalize();
        changed.touch();
        *p = changed;
    }
}

/// Put the text in the languages of `from` in `to`, and keep every other text in its own
/// language even when it had it from a default or a style that changed. `before` is the style
/// sheet as it was. Text that would inherit the right language gets no mark of its own.
fn relanguage(doc: &mut Document, before: &StyleSheet, from: &HashSet<String>, to: &str) {
    let after = doc.styles.clone();
    let mut old = Inherited::new(before);
    let mut new = Inherited::new(&after);
    // The formatting `c` should have: `near`, whether it changes along with the text around it.
    let mut change = |p: &Paragraph, c: &CharProps, has_letters: bool, near: bool| -> Option<CharProps> {
        let was = old.lang(p, c);
        let inherits = new.get(p, c).0;
        let changes = from.contains(&was) && (has_letters || near || c.lang.is_some());
        let want = if changes {
            to.to_string()
        } else if has_letters {
            was
        } else {
            return None;
        };
        if new.lang(p, c) == want {
            return None;
        }
        let mut out = c.clone();
        out.lang = (want != inherits).then_some(want);
        // A tracked formatting change keeps what the text was like before it: rejecting it must
        // not bring the old language back.
        if changes
            && let Some(f) = &mut out.fmt_change
            && f.old.lang.as_deref().is_some_and(|l| from.contains(&canonical(Some(l))))
        {
            f.old.lang.clone_from(&out.lang);
        }
        Some(out)
    };
    let mut langs = Inherited::new(before);
    doc.rewrite_paragraphs(&mut |p| {
        let texts: Vec<bool> = p.run_ranges().map(|(r, _)| letters(p, r) > 0).collect();
        let changing: Vec<bool> = p.run_ranges().zip(&texts).map(|((_, c), t)| *t && from.contains(&langs.lang(p, c))).collect();
        let near = changing.contains(&true);
        // The mark is what an emptied paragraph types in: it goes with a paragraph that changes
        // whole.
        let whole = near && texts.iter().zip(&changing).all(|(t, c)| !t || *c);
        let runs: Vec<Option<CharProps>> = p.runs.iter().zip(&texts).map(|(r, t)| change(p, &r.props, *t, near)).collect();
        let mark = change(p, &p.mark, false, whole);
        replaced(p, runs, mark)
    });
}

/// `p` with some runs and its mark formatted anew; `None` when nothing changes.
fn replaced(p: &Paragraph, runs: Vec<Option<CharProps>>, mark: Option<CharProps>) -> Option<Paragraph> {
    if mark.is_none() && runs.iter().all(Option::is_none) {
        return None;
    }
    let mut out = p.clone();
    for (r, new) in out.runs.iter_mut().zip(runs) {
        if let Some(c) = new {
            r.props = c;
        }
    }
    if let Some(m) = mark {
        out.mark = m;
    }
    Some(out)
}

/// "Do not check spelling or grammar" of the document and same-language scopes. For the whole
/// document it is the document's setting, so text in every language follows and turning it off
/// again leaves the pieces that were marked on their own (code, names) unchecked — unless the
/// caret is in one of them, when they are what the user is asking about.
fn change_checking(s: &mut Session, scope: Scope, off: bool) {
    if scope == Scope::SameLanguage {
        let here = at_caret(s).0;
        let styles = s.doc.styles.clone();
        let mut inherited = Inherited::new(&styles);
        let mut set = |p: &Paragraph, c: &CharProps| -> Option<CharProps> {
            if inherited.lang(p, c) != here {
                return None;
            }
            let by_style = inherited.get(p, c).1;
            (c.no_proof.unwrap_or(by_style) != off).then(|| CharProps { no_proof: (by_style != off).then_some(off), ..c.clone() })
        };
        let at = s.sel.focus.clone();
        if let Some(pending) = &s.pending
            && let Some(para) = s.doc.para_at(&at)
            && let Some(c) = set(para, pending)
        {
            s.pending = Some(c);
        }
        let mut langs = Inherited::new(&styles);
        s.doc.rewrite_paragraphs(&mut |p| {
            let texts: Vec<bool> = p.run_ranges().map(|(r, _)| letters(p, r) > 0).collect();
            let mine: Vec<bool> = p.runs.iter().zip(&texts).map(|(r, t)| *t && langs.lang(p, &r.props) == here).collect();
            if !mine.contains(&true) {
                return None;
            }
            let whole = texts.iter().zip(&mine).all(|(t, m)| !t || *m);
            let runs = p.runs.iter().map(|r| set(p, &r.props)).collect();
            let mark = if whole { set(p, &p.mark) } else { None };
            replaced(p, runs, mark)
        });
        return;
    }
    if off {
        s.doc.styles.default_chr.no_proof = Some(true);
        clear_checking(s, false);
        return;
    }
    s.doc.styles.default_chr.no_proof = None;
    for x in s.doc.styles.styles.iter_mut().filter(|x| is_default_style(x)) {
        x.chr.no_proof = None;
    }
    if at_caret(s).1 {
        clear_checking(s, true);
    }
}

/// Remove every own `no_proof` of value `value`, from styles, text and the caret.
fn clear_checking(s: &mut Session, value: bool) {
    let marked = |c: &CharProps| c.no_proof == Some(value);
    let cleared = |c: &CharProps| marked(c).then(|| CharProps { no_proof: None, ..c.clone() });
    for x in s.doc.styles.styles.iter_mut().filter(|x| marked(&x.chr)) {
        x.chr.no_proof = None;
    }
    if let Some(c) = s.pending.as_ref().and_then(cleared) {
        s.pending = Some(c);
    }
    s.doc.rewrite_paragraphs(&mut |p| replaced(p, p.runs.iter().map(|r| cleared(&r.props)).collect(), cleared(&p.mark)));
}
