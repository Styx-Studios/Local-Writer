//! The chat's edits. Only the app changes the document, and only when the answer carries an edit
//! between marker lines, in Markdown:
//! - the whole new document between [`OPEN`] and [`CLOSE`], which the app puts in place of the
//!   body;
//! - with a passage selected, only the new passage between [`SELECTION_OPEN`] and
//!   [`SELECTION_CLOSE`], which the app puts in place of the selection, leaving the rest alone.
//!
//! Either becomes real formatting (headings, bold, lists, tables) in one undo step. The roll shows
//! the assistant's remark and the app's own line saying what happened to the document (edited, or
//! not changed and why), never the edit's Markdown. An edit is applied only when it is safe:
//! - the answer is whole (a stopped, failed or cut answer applies nothing);
//! - the document is the one the request was built from (same document, no edit since), and for a
//!   passage, the selection is still the one the request carried;
//! - the assistant read the whole document (a document cut to the budget is never replaced, or its
//!   tail would be lost);
//! - nothing is lost by a Markdown rewrite (pictures, drawings, equations).

use localwriter_doc::{Block, Document, InlineObject};
use localwriter_engine::{Selection, Session};
use serde_json::json;

/// The line before the new document.
pub const OPEN: &str = "<document>";
/// The line after it.
pub const CLOSE: &str = "</document>";
/// The line before the new passage that replaces the selection.
pub const SELECTION_OPEN: &str = "<selection>";
/// The line after it.
pub const SELECTION_CLOSE: &str = "</selection>";

/// The longest selection, in characters of Markdown, the chat sends and rewrites.
pub const SELECTION_LIMIT: usize = 20_000;

/// What an edit replaces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Document,
    Selection,
}

impl Target {
    const ALL: [Target; 2] = [Target::Document, Target::Selection];

    pub fn open(self) -> &'static str {
        match self {
            Target::Document => OPEN,
            Target::Selection => SELECTION_OPEN,
        }
    }

    pub fn close(self) -> &'static str {
        match self {
            Target::Document => CLOSE,
            Target::Selection => SELECTION_CLOSE,
        }
    }
}

/// Why the chat cannot rewrite the document or the selected passage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    DocumentObjects,
    DocumentTooLong,
    SelectionObjects,
    SelectionTooLong,
    /// A column block, or pieces selected apart: not one passage the chat could put back.
    SelectionScattered,
}

impl Blocked {
    /// The reason, in the app's language.
    pub fn reason(self) -> &'static str {
        match self {
            Blocked::DocumentObjects => tl!("The document has pictures, drawings or equations that a rewrite would lose."),
            Blocked::DocumentTooLong => tl!("The document is too long: the assistant read only its beginning."),
            Blocked::SelectionObjects => tl!("The selection has pictures, drawings or equations that a rewrite would lose."),
            Blocked::SelectionTooLong => tl!("The selection is too long for the assistant to rewrite."),
            Blocked::SelectionScattered => tl!("The selection is not one passage; select one stretch of text."),
        }
    }

    /// The reason as the model reads it (model-facing, not translated).
    pub fn for_model(self) -> &'static str {
        match self {
            Blocked::DocumentObjects | Blocked::SelectionObjects => "it has pictures, drawings or equations that a rewrite would lose",
            Blocked::DocumentTooLong => "it is too long, and you were given only its beginning",
            Blocked::SelectionTooLong => "it is too long to send to you",
            Blocked::SelectionScattered => "it is not one passage of text but a column block or separate pieces",
        }
    }
}

/// The document as the assistant reads it: Markdown, so the formatting it keeps is seen.
pub fn markdown_of(doc: &Document) -> String {
    localwriter_engine::io::save_bytes("context.md", doc).ok().and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default()
}

/// Whether a Markdown rewrite of `doc` would lose pictures, drawings or equations.
fn has_objects(doc: &Document) -> bool {
    let mut lost = false;
    let mut todo: Vec<&Block> = doc.body.iter().map(|block| &**block).collect();
    while let Some(block) = todo.pop() {
        match block {
            Block::Para(para) => {
                lost |= para.objects.iter().any(|object| {
                    matches!(
                        object,
                        InlineObject::Image { .. }
                            | InlineObject::Graphic { .. }
                            | InlineObject::Shape { .. }
                            | InlineObject::Group { .. }
                            | InlineObject::Equation { .. }
                    )
                });
            }
            Block::Table(table) => todo.extend(table.rows.iter().flat_map(|row| row.cells.iter()).flat_map(|cell| cell.blocks.iter()).map(|b| &**b)),
        }
    }
    lost
}

/// Why the document cannot be rewritten whole from the chat, if it cannot.
pub fn blocker(doc: &Document) -> Option<Blocked> {
    has_objects(doc).then_some(Blocked::DocumentObjects)
}

/// The selected passage, as the assistant reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Passage {
    /// The passage in Markdown (empty when it is too long to send).
    pub markdown: String,
    /// Why the chat cannot replace it, if it cannot.
    pub blocked: Option<Blocked>,
}

/// The selected passage, if there is one with text in it.
pub fn passage(session: &Session) -> Option<Passage> {
    if session.sel.is_collapsed() {
        return None;
    }
    // A column block or pieces selected apart: the stream between the ends is not what is
    // highlighted, so it is neither sent nor replaced.
    if session.column_segments().is_some() || !session.also_selected.is_empty() {
        return Some(Passage { markdown: String::new(), blocked: Some(Blocked::SelectionScattered) });
    }
    let (a, b) = session.sel.ordered();
    let doc = session.doc.copy_range(&a, &b).to_document();
    let markdown = markdown_of(&doc);
    if markdown.trim().is_empty() && !has_objects(&doc) {
        return None;
    }
    let blocked = if has_objects(&doc) {
        Some(Blocked::SelectionObjects)
    } else if markdown.chars().count() > SELECTION_LIMIT {
        Some(Blocked::SelectionTooLong)
    } else {
        None
    };
    let markdown = if blocked == Some(Blocked::SelectionTooLong) { String::new() } else { markdown };
    Some(Passage { markdown, blocked })
}

/// The answer, split into what the roll shows and the edit, if it carries one.
#[derive(Debug, PartialEq)]
pub struct Reply {
    /// The assistant's words before the edit (all of them, when there is no edit).
    pub before: String,
    /// Its words after the edit.
    pub after: String,
    /// The edit: what it replaces, and the new text (`Ok` when whole, `Err` when the closing line
    /// never came).
    pub edit: Option<(Target, Result<String, ()>)>,
    /// The answer carried both kinds of edit; none is applied.
    pub mixed: bool,
}

/// Splits a whole answer.
pub fn split(answer: &str) -> Reply {
    let first = Target::ALL.into_iter().filter_map(|target| answer.find(target.open()).map(|at| (at, target))).min_by_key(|(at, _)| *at);
    let Some((start, target)) = first else {
        return Reply { before: answer.trim().to_string(), after: String::new(), edit: None, mixed: false };
    };
    let other_marker =
        |text: &str| Target::ALL.into_iter().filter(|other| *other != target).any(|other| text.lines().any(|line| line.trim() == other.open()));
    let before = without_trailing_fence(answer[..start].trim()).trim().to_string();
    let rest = &answer[start + target.open().len()..];
    let Some(end) = rest.rfind(target.close()) else {
        return Reply { before, after: String::new(), edit: Some((target, Err(()))), mixed: other_marker(&answer[..start]) };
    };
    let tail = &rest[end + target.close().len()..];
    let mixed = other_marker(&answer[..start]) || other_marker(tail);
    let after = without_leading_fence(tail.trim()).to_string();
    Reply { before, after, edit: Some((target, Ok(unfence(&rest[..end]).to_string()))), mixed }
}

/// Whether `line` opens a code fence (or is the start of one still streaming): only backticks, or
/// three of them and a language name.
fn fence_line(line: &str) -> bool {
    let line = line.trim();
    let ticks = line.len() - line.trim_start_matches('`').len();
    match ticks {
        1..=2 => ticks == line.len(),
        3 => line[3..].chars().all(|c| c.is_ascii_alphanumeric()),
        _ => false,
    }
}

/// How many lines of `text` are code fences.
fn fences(text: &str) -> usize {
    text.lines().filter(|line| line.trim_start().starts_with("```")).count()
}

/// `text` without a last line that opens a code fence: small models put the marker lines inside
/// a code block. A last fence that closes a code block of the remarks stays.
fn without_trailing_fence(text: &str) -> &str {
    let trimmed = text.trim_end();
    let start = trimmed.rfind('\n').map_or(0, |at| at + 1);
    if trimmed[start..].trim().is_empty() || !fence_line(&trimmed[start..]) || fences(&trimmed[..start]) % 2 == 1 {
        return text;
    }
    &text[..start]
}

/// `text` without a first line that closes the code fence opened before the marker line. A fence
/// that opens a code block of the remarks (followed by its own closing fence) stays.
fn without_leading_fence(text: &str) -> &str {
    let end = text.find('\n').unwrap_or(text.len());
    if text[..end].trim() == "```" && fences(text) % 2 == 1 { text[end..].trim_start() } else { text }
}

/// The document without a code fence the model may have put around it.
fn unfence(text: &str) -> &str {
    let text = text.trim();
    let Some(first) = text.lines().next() else { return text };
    let fence = first.trim();
    let opens = fence.starts_with("```") && fence[3..].chars().all(|c| c.is_ascii_alphanumeric());
    if !opens || !text.ends_with("```") || text.len() < first.len() + 3 {
        return text;
    }
    text[first.len()..text.len() - 3].trim()
}

/// What of the answer streamed so far the roll may show: everything before the first opening
/// line. The tail that could be the start of one, or a code fence put around it, waits for the
/// next piece.
pub fn visible(raw: &str) -> &str {
    let shown = match Target::ALL.into_iter().filter_map(|target| raw.find(target.open())).min() {
        Some(start) => &raw[..start],
        None => {
            let held = Target::ALL
                .into_iter()
                .filter_map(|target| (1..target.open().len()).rev().find(|&n| raw.ends_with(&target.open()[..n])))
                .max()
                .unwrap_or(0);
            &raw[..raw.len() - held]
        }
    };
    without_trailing_fence(shown)
}

/// The selection a request carried.
#[derive(Clone, Debug, PartialEq)]
pub struct Picked {
    pub sel: Selection,
    /// Why the passage cannot be replaced, decided when the request left.
    pub blocked: Option<Blocked>,
}

/// The document a request was built from.
#[derive(Clone, Debug, PartialEq)]
pub struct Basis {
    pub document_id: u64,
    pub rev: u64,
    /// The revision that still has the selected passage as it was.
    passage_rev: u64,
    /// Why the document cannot be rewritten whole, decided when the request left.
    pub blocked: Option<Blocked>,
    /// The selected passage the request carried, if any.
    pub selection: Option<Picked>,
}

impl Basis {
    pub fn of(session: &Session, read_whole: bool) -> Self {
        let blocked = blocker(&session.doc).or((!read_whole).then_some(Blocked::DocumentTooLong));
        let selection = passage(session).map(|passage| Picked { sel: session.sel.clone(), blocked: passage.blocked });
        Self { document_id: session.document_id(), rev: session.rev(), passage_rev: session.rev(), blocked, selection }
    }

    /// Runs `first`, which gives the document what is typed in its fields: the descriptions of its objects and tables, and the
    /// sizes of its pictures. When that is all that changed since the request left, and the selected passage has none of them,
    /// the passage can still be replaced. The whole document cannot: the Markdown the model read has no description, and the
    /// one just given would go.
    pub(crate) fn after_fields(&mut self, session: &mut Session, first: crate::ai_ui::First) {
        let before = (session.document_id(), session.rev());
        first(session);
        let Some(picked) = &self.selection else { return };
        let (a, b) = picked.sel.ordered();
        if before == (self.document_id, self.rev)
            && picked.blocked.is_none()
            && !session.doc.copy_range(&a, &b).blocks.iter().any(|block| matches!(block, Block::Table(_)))
        {
            self.passage_rev = session.rev();
        }
    }

    /// Why the chat could not make the edit this request was most likely about: with a passage
    /// selected, the passage's reason (none when it could be replaced); otherwise the document's.
    pub fn nothing_editable(&self) -> Option<Blocked> {
        match &self.selection {
            Some(picked) => picked.blocked,
            None => self.blocked,
        }
    }
}

fn not_applied(error: localwriter_engine::CmdError) -> String {
    crate::i18n::fmt(tl!("Could not edit the document: {error}"), &[("error", &error.to_string())])
}

fn changed() -> String {
    tl!("The document changed while the assistant was writing; ask again.").to_string()
}

/// Puts `markdown` in place of the document's body, as formatting, in one undo step. Why not, if
/// it was not applied (the document is then as it was).
pub fn apply(session: &mut Session, basis: &Basis, markdown: &str) -> Result<(), String> {
    if let Some(blocked) = basis.blocked {
        return Err(blocked.reason().to_string());
    }
    if session.document_id() != basis.document_id || session.rev() != basis.rev {
        return Err(changed());
    }
    if markdown.trim().is_empty() {
        return Err(tl!("The assistant sent an empty document.").to_string());
    }
    let selection = session.sel.clone();
    session.run("select.all", &json!({})).map_err(not_applied)?;
    if let Err(error) = session.run("edit.pasteMarkdown", &json!({ "text": markdown })) {
        session.sel = selection;
        return Err(not_applied(error));
    }
    let _ = session.run("caret.docStart", &json!({}));
    Ok(())
}

/// What a selection edit did to the passage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replaced {
    /// New text stands in its place.
    Rewritten,
    /// The answer's passage was empty ("delete this"): the passage is gone.
    Deleted,
}

/// Puts `markdown` in place of the selected passage the request carried, as formatting, in one
/// undo step; the rest of the document is left as it is. The new text takes the font, size and
/// color most of the passage shows, with the Markdown's emphasis on top: the Markdown the model
/// read and wrote carries only emphasis, so the look it cannot see is kept. An empty passage
/// deletes the selection. Why not, if it was not applied (the document is then as it was).
pub fn apply_selection(session: &mut Session, basis: &Basis, markdown: &str) -> Result<Replaced, String> {
    let Some(picked) = &basis.selection else {
        return Err(tl!("Nothing was selected when you asked, so no passage was replaced.").to_string());
    };
    if let Some(blocked) = picked.blocked {
        return Err(blocked.reason().to_string());
    }
    if session.document_id() != basis.document_id {
        return Err(changed());
    }
    if session.sel != picked.sel {
        return Err(tl!("The selection changed while the assistant was writing; select the passage and ask again.").to_string());
    }
    if session.rev() != basis.passage_rev {
        return Err(changed());
    }
    let selection = session.sel.clone();
    let (result, replaced) = if markdown.trim().is_empty() {
        (session.run("text.delete", &json!({})), Replaced::Deleted)
    } else {
        (session.run("edit.pasteMarkdown", &json!({ "text": markdown, "keepLook": true })), Replaced::Rewritten)
    };
    if let Err(error) = result {
        session.sel = selection;
        return Err(not_applied(error));
    }
    // A delete that found nothing it could remove (protected text, text already deleted under
    // Track Changes) left the document as it was: saying it was deleted would be false.
    if session.rev() == basis.passage_rev {
        session.sel = selection;
        return Err(tl!("Could not delete the selection.").to_string());
    }
    Ok(replaced)
}

#[cfg(test)]
mod tests {
    use super::*;
    use localwriter_doc::{SectionProps, StoryRef};

    #[test]
    fn an_answer_without_the_lines_is_only_words() {
        let reply = split("The document has three sections.");
        assert_eq!(reply, Reply { before: "The document has three sections.".into(), after: String::new(), edit: None, mixed: false });
    }

    #[test]
    fn the_document_between_the_lines_is_taken_and_the_words_around_it_stay() {
        let reply = split("I reorganized it.\n<document>\n# Title\n\nBody **bold**.\n</document>\nAnything else?");
        assert_eq!((reply.before.as_str(), reply.after.as_str()), ("I reorganized it.", "Anything else?"));
        assert_eq!(reply.edit, Some((Target::Document, Ok("# Title\n\nBody **bold**.".into()))));
    }

    #[test]
    fn a_code_fence_around_the_document_is_dropped() {
        let reply = split("<document>\n```markdown\n# Title\n```\n</document>");
        assert_eq!(reply.edit, Some((Target::Document, Ok("# Title".into()))));
    }

    /// Small models put the marker lines themselves inside a code block: the block's fence lines
    /// are neither the assistant's words nor part of the document.
    #[test]
    fn the_lines_inside_a_code_fence_are_taken_and_the_fence_dropped() {
        let reply = split("Here it is.\n```markdown\n<document>\n# Title\n</document>\n```");
        assert_eq!((reply.before.as_str(), reply.after.as_str()), ("Here it is.", ""));
        assert_eq!(reply.edit, Some((Target::Document, Ok("# Title".into()))));
        let reply = split("```\n<document>\n# Title\n</document>\n```\nAnything else?");
        assert_eq!((reply.before.as_str(), reply.after.as_str()), ("", "Anything else?"));
        assert_eq!(visible("Here it is.\n```markdown\n<document>\n# Ti"), "Here it is.\n");
        assert_eq!(visible("Here it is.\n```markdown\n"), "Here it is.\n");
        assert_eq!(visible("Code:\n```rust\nfn main() {}\n"), "Code:\n```rust\nfn main() {}\n", "a real code block is shown");
    }

    #[test]
    fn a_document_that_never_closes_is_not_whole() {
        assert_eq!(split("Done.\n<document>\n# Title\n\nHalf").edit, Some((Target::Document, Err(()))));
    }

    #[test]
    fn the_roll_never_shows_the_opening_line_or_what_follows() {
        assert_eq!(visible("Here it is.\n<docu"), "Here it is.\n");
        assert_eq!(visible("Here it is.\n<document>\n# Title"), "Here it is.\n");
        assert_eq!(visible("a < b"), "a < b");
        assert_eq!(visible("plain"), "plain");
    }

    fn session(text: &str) -> Session {
        Session::new(Document::from_text(text))
    }

    /// The failing case of the report: a reply with headings, bold and a table becomes styled
    /// paragraphs and a real table, not `#`, `**` or `|` typed into the text; Undo brings back the
    /// original in one step.
    #[test]
    fn a_markdown_document_becomes_formatting_and_undo_restores_the_original() {
        let mut s = session("old line one\nold line two");
        let original = s.doc.plain_text(StoryRef::Body);
        let basis = Basis::of(&s, true);
        let depth = s.undo_depth();
        apply(&mut s, &basis, "# Report\n\n## Items\n\nThe **new** list.\n\n| Item | Qty |\n|---|---|\n| Apple | 3 |\n\n- one\n- two\n")
            .expect("applied");
        let text = s.doc.plain_text(StoryRef::Body);
        assert!(!text.contains("old line"), "{text:?}");
        for literal in ["#", "**", "|"] {
            assert!(!text.contains(literal), "{literal} typed into {text:?}");
        }
        let styles: Vec<String> = s.doc.body.iter().filter_map(|b| b.as_para()).filter_map(|p| p.props.style.clone()).collect();
        assert!(styles.iter().any(|style| style == "Heading1"), "{styles:?}");
        assert!(styles.iter().any(|style| style == "Heading2"), "{styles:?}");
        assert!(s.doc.body.iter().any(|b| matches!(b.as_ref(), Block::Table(_))), "a real table");
        let bold = s.doc.body.iter().filter_map(|b| b.as_para()).any(|p| {
            let mut at = 0;
            p.runs.iter().any(|run| {
                let text = p.text.get(at..at + run.len).unwrap_or_default();
                at += run.len;
                text == "new" && run.props.bold == Some(true)
            })
        });
        assert!(bold, "a bold run");
        assert_eq!(s.undo_depth(), depth + 1, "one undo step");
        s.run("edit.undo", &json!({})).expect("undo");
        assert_eq!(s.doc.plain_text(StoryRef::Body), original);
    }

    /// The page setup lives on the body's last paragraph: replacing the body keeps it.
    #[test]
    fn the_page_setup_survives_the_edit() {
        let mut s = session(
            "one
two",
        );
        s.run("layout.orientation", &json!({"value": "landscape"})).expect("landscape");
        let before: Vec<SectionProps> = s.doc.sections().into_iter().map(|(_, props)| props.clone()).collect();
        let basis = Basis::of(&s, true);
        apply(
            &mut s,
            &basis,
            "# New

Body.",
        )
        .expect("applied");
        let after: Vec<SectionProps> = s.doc.sections().into_iter().map(|(_, props)| props.clone()).collect();
        assert_eq!(after, before);
    }

    #[test]
    fn an_edit_after_the_request_or_another_document_applies_nothing() {
        let mut s = session("before");
        let basis = Basis::of(&s, true);
        s.run("text.insert", &json!({"text": "typed "})).expect("type");
        let text = s.doc.plain_text(StoryRef::Body);
        assert!(apply(&mut s, &basis, "# New").is_err());
        assert_eq!(s.doc.plain_text(StoryRef::Body), text);
    }

    #[test]
    fn a_document_read_in_part_is_not_replaced() {
        let mut s = session("long");
        let basis = Basis::of(&s, false);
        assert!(apply(&mut s, &basis, "# New").is_err());
        assert_eq!(s.doc.plain_text(StoryRef::Body), "long");
    }

    #[test]
    fn the_context_is_markdown_with_the_formatting() {
        let mut s = session("x");
        let basis = Basis::of(&s, true);
        apply(&mut s, &basis, "# Title\n\nSome **bold** text.").expect("applied");
        let md = markdown_of(&s.doc);
        assert!(md.contains("# Title") && md.contains("**bold**"), "{md:?}");
        assert!(blocker(&s.doc).is_none());
    }

    #[test]
    fn a_passage_between_the_selection_lines_is_taken() {
        let reply = split("Shorter now.\n<selection>\nA **short** line.\n</selection>");
        assert_eq!(reply.before, "Shorter now.");
        assert_eq!(reply.edit, Some((Target::Selection, Ok("A **short** line.".into()))));
        assert!(!reply.mixed);
        assert_eq!(split("<selection>\nhalf").edit, Some((Target::Selection, Err(()))));
        assert_eq!(visible("Shorter now.\n<sel"), "Shorter now.\n");
        assert_eq!(visible("Shorter now.\n<selection>\nA"), "Shorter now.\n");
    }

    #[test]
    fn an_answer_with_both_kinds_of_edit_is_mixed() {
        let reply = split("<selection>\nA\n</selection>\n<document>\n# B\n</document>");
        assert_eq!(reply.edit.map(|(target, _)| target), Some(Target::Selection));
        assert!(reply.mixed);
    }

    /// The other marker counts only on its own line outside the edit: a document that mentions
    /// `<selection>` in its text is still one edit.
    #[test]
    fn a_marker_named_inside_the_edit_is_text() {
        let reply = split("Done.\n<document>\nUse the <selection> tag here.\n<selection>\n</document>");
        assert!(!reply.mixed);
        assert_eq!(reply.edit, Some((Target::Document, Ok("Use the <selection> tag here.\n<selection>".into()))));
    }

    /// A code block of the remarks keeps its fences; only the fence around the marker goes.
    #[test]
    fn a_code_block_in_the_remarks_keeps_its_fences() {
        let reply = split("Example:\n```\nfoo\n```\n<document>\n# T\n</document>\n```\nbar\n```");
        assert_eq!(reply.before, "Example:\n```\nfoo\n```");
        assert_eq!(reply.after, "```\nbar\n```");
        assert_eq!(visible("Example:\n```\nfoo\n```\n<document>"), "Example:\n```\nfoo\n```\n");
    }

    /// The reason said under an answer without an edit is the selection's when a passage was
    /// selected (the request was most likely about it), else the document's.
    #[test]
    fn the_reason_without_an_edit_follows_the_selection() {
        let long = "word ".repeat(SELECTION_LIMIT / 4);
        let mut s = session(&long);
        s.run("select.all", &json!({})).expect("select all");
        assert_eq!(Basis::of(&s, true).nothing_editable(), Some(Blocked::SelectionTooLong));
        s.run("select.text", &json!({"text": "word"})).expect("select one word");
        assert_eq!(Basis::of(&s, false).nothing_editable(), None, "the passage can still be replaced");
        s.run("caret.docStart", &json!({})).expect("caret");
        assert_eq!(Basis::of(&s, false).nothing_editable(), Some(Blocked::DocumentTooLong));
    }

    /// The new passage takes the font, size and color the selected text had, with the Markdown's
    /// emphasis on top; the text around keeps its own, and one undo step brings the old back.
    #[test]
    fn a_replaced_passage_keeps_the_old_font_size_and_color() {
        let mut s = session("Keep this OLD text here.");
        s.run("select.text", &json!({"text": "OLD"})).expect("select");
        s.run("format.font", &json!({"name": "Courier New"})).expect("font");
        s.run("format.size", &json!({"size": 18})).expect("size");
        s.run("format.color", &json!({"color": "C00000"})).expect("color");
        let old = s.doc.body[0].as_para().expect("a paragraph").props_of_char(10).clone();
        let basis = Basis::of(&s, true);
        let depth = s.undo_depth();
        assert_eq!(apply_selection(&mut s, &basis, "NEW **bold**"), Ok(Replaced::Rewritten));
        assert_eq!(s.doc.plain_text(StoryRef::Body), "Keep this NEW bold text here.");
        let para = s.doc.body[0].as_para().expect("a paragraph");
        for at in [10, 14] {
            let props = para.props_of_char(at);
            assert_eq!((props.font.as_deref(), props.size, props.color), (Some("Courier New"), old.size, old.color), "at {at}");
        }
        assert_eq!(para.props_of_char(14).bold, Some(true), "the Markdown's emphasis is kept");
        assert_eq!(para.props_of_char(0).font, None, "the text around keeps its own");
        assert_eq!(s.undo_depth(), depth + 1, "one undo step");
        s.run("edit.undo", &json!({})).expect("undo");
        assert_eq!(s.doc.plain_text(StoryRef::Body), "Keep this OLD text here.");
        assert_eq!(s.doc.body[0].as_para().expect("a paragraph").props_of_char(10), &old);
    }

    /// "Delete this": an empty passage between the lines is an answer, not a mistake. The
    /// selection goes, in one undo step that brings it back.
    #[test]
    fn an_empty_passage_deletes_the_selection_in_one_undo_step() {
        assert_eq!(split("Deleted.\n<selection>\n</selection>").edit, Some((Target::Selection, Ok(String::new()))));
        assert_eq!(split("<selection></selection>").edit, Some((Target::Selection, Ok(String::new()))));
        let mut s = session("Keep this OLD text here.");
        s.run("select.text", &json!({"text": "OLD "})).expect("select");
        let basis = Basis::of(&s, true);
        let depth = s.undo_depth();
        assert_eq!(apply_selection(&mut s, &basis, "\n"), Ok(Replaced::Deleted));
        assert_eq!(s.doc.plain_text(StoryRef::Body), "Keep this text here.");
        assert_eq!(s.undo_depth(), depth + 1, "one undo step");
        s.run("edit.undo", &json!({})).expect("undo");
        assert_eq!(s.doc.plain_text(StoryRef::Body), "Keep this OLD text here.");
        // The whole document is never deleted that way: an empty document is still refused.
        let basis = Basis::of(&s, true);
        assert!(apply(&mut s, &basis, "").is_err());
        assert_eq!(s.doc.plain_text(StoryRef::Body), "Keep this OLD text here.");
    }

    /// A column block is not one passage: it is neither sent nor replaced.
    #[test]
    fn a_column_block_is_not_a_passage() {
        let mut s = session("abcdef\nabcdef\nabcdef");
        let corner = |para, off| serde_json::to_value(localwriter_doc::Pos::body(para, off)).expect("a position");
        s.run("select.column", &json!({"anchor": corner(0, 2), "focus": corner(2, 4)})).expect("a column block");
        assert!(s.column_segments().is_some());
        assert_eq!(passage(&s).map(|p| p.blocked), Some(Some(Blocked::SelectionScattered)));
    }

    #[test]
    fn the_selected_passage_is_read_as_markdown_and_a_caret_is_no_passage() {
        let mut s = session("one two three");
        assert_eq!(passage(&s), None, "a caret selects nothing");
        s.run("select.text", &json!({"text": "two"})).expect("select");
        let picked = passage(&s).expect("a passage");
        assert_eq!((picked.markdown.trim(), picked.blocked), ("two", None));
        let long = "word ".repeat(SELECTION_LIMIT / 4);
        let mut s = session(&long);
        s.run("select.all", &json!({})).expect("select all");
        let picked = passage(&s).expect("a passage");
        assert_eq!(picked.blocked, Some(Blocked::SelectionTooLong));
        assert!(picked.markdown.is_empty(), "a passage too long is not sent");
    }
}
