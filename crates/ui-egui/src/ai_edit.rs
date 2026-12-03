//! The chat's edits: when the user asks the assistant to change the document itself, the answer
//! carries the whole new document between [`OPEN`] and [`CLOSE`], in Markdown, and the app puts it
//! in place of the body as real formatting (headings, bold, lists, tables) in one undo step.
//!
//! The roll shows the assistant's remark and a line saying the document was edited, never the
//! document's Markdown: the result is on the page. An edit is applied only when it is safe:
//! - the answer is whole (a stopped, failed or cut answer applies nothing);
//! - the document is the one the request was built from (same document, no edit since);
//! - the assistant read the whole document (a document cut to the budget is never replaced, or its
//!   tail would be lost);
//! - nothing in the document is lost by a Markdown rewrite (pictures, drawings, equations).

use localwriter_doc::{Block, Document, InlineObject};
use localwriter_engine::Session;
use serde_json::json;

/// The line before the new document.
pub const OPEN: &str = "<document>";
/// The line after it.
pub const CLOSE: &str = "</document>";

/// The document as the assistant reads it: Markdown, so the formatting it keeps is seen.
pub fn markdown_of(doc: &Document) -> String {
    localwriter_engine::io::save_bytes("context.md", doc).ok().and_then(|bytes| String::from_utf8(bytes).ok()).unwrap_or_default()
}

/// Why the document cannot be rewritten whole from the chat, if it cannot.
pub fn blocker(doc: &Document) -> Option<&'static str> {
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
    lost.then_some(tl!("The document has pictures, drawings or equations that a rewrite would lose."))
}

/// The answer, split into what the roll shows and the new document, if it carries one.
#[derive(Debug, PartialEq)]
pub struct Reply {
    /// The assistant's words before the document (all of them, when there is no document).
    pub before: String,
    /// Its words after the document.
    pub after: String,
    /// The new document: `Some(Ok)` when whole, `Some(Err)` when the closing line never came.
    pub document: Option<Result<String, ()>>,
}

/// Splits a whole answer.
pub fn split(answer: &str) -> Reply {
    let Some(start) = answer.find(OPEN) else {
        return Reply { before: answer.trim().to_string(), after: String::new(), document: None };
    };
    let before = answer[..start].trim();
    let rest = &answer[start + OPEN.len()..];
    let Some(end) = rest.rfind(CLOSE) else {
        return Reply { before: before.to_string(), after: String::new(), document: Some(Err(())) };
    };
    let after = rest[end + CLOSE.len()..].trim();
    Reply { before: before.to_string(), after: after.to_string(), document: Some(Ok(unfence(&rest[..end]).to_string())) }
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

/// What of the answer streamed so far the roll may show: everything before [`OPEN`]. The tail that
/// could be the start of [`OPEN`] waits for the next piece.
pub fn visible(raw: &str) -> &str {
    if let Some(start) = raw.find(OPEN) {
        return &raw[..start];
    }
    let held = (1..OPEN.len()).rev().find(|&n| raw.ends_with(&OPEN[..n])).unwrap_or(0);
    &raw[..raw.len() - held]
}

/// The document a request was built from.
#[derive(Clone, Debug, PartialEq)]
pub struct Basis {
    pub document_id: u64,
    pub rev: u64,
    /// Why the document cannot be rewritten whole, decided when the request left.
    pub blocked: Option<String>,
}

impl Basis {
    pub fn of(session: &Session, read_whole: bool) -> Self {
        let blocked = match blocker(&session.doc) {
            Some(reason) => Some(reason.to_string()),
            None if !read_whole => Some(tl!("The document is too long: the assistant read only its beginning.").to_string()),
            None => None,
        };
        Self { document_id: session.document_id(), rev: session.rev(), blocked }
    }
}

/// Puts `markdown` in place of the document's body, as formatting, in one undo step. Why not, if
/// it was not applied (the document is then as it was).
pub fn apply(session: &mut Session, basis: &Basis, markdown: &str) -> Result<(), String> {
    if let Some(reason) = &basis.blocked {
        return Err(reason.clone());
    }
    if session.document_id() != basis.document_id || session.rev() != basis.rev {
        return Err(tl!("The document changed while the assistant was writing; ask again.").to_string());
    }
    if markdown.trim().is_empty() {
        return Err(tl!("The assistant sent an empty document.").to_string());
    }
    let selection = session.sel.clone();
    let failed =
        |error: localwriter_engine::CmdError| crate::i18n::fmt(tl!("Could not edit the document: {error}"), &[("error", &error.to_string())]);
    session.run("select.all", &json!({})).map_err(failed)?;
    if let Err(error) = session.run("edit.pasteMarkdown", &json!({ "text": markdown })) {
        session.sel = selection;
        return Err(failed(error));
    }
    let _ = session.run("caret.docStart", &json!({}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use localwriter_doc::{SectionProps, StoryRef};

    #[test]
    fn an_answer_without_the_lines_is_only_words() {
        let reply = split("The document has three sections.");
        assert_eq!(reply, Reply { before: "The document has three sections.".into(), after: String::new(), document: None });
    }

    #[test]
    fn the_document_between_the_lines_is_taken_and_the_words_around_it_stay() {
        let reply = split("I reorganized it.\n<document>\n# Title\n\nBody **bold**.\n</document>\nAnything else?");
        assert_eq!((reply.before.as_str(), reply.after.as_str()), ("I reorganized it.", "Anything else?"));
        assert_eq!(reply.document, Some(Ok("# Title\n\nBody **bold**.".into())));
    }

    #[test]
    fn a_code_fence_around_the_document_is_dropped() {
        let reply = split("<document>\n```markdown\n# Title\n```\n</document>");
        assert_eq!(reply.document, Some(Ok("# Title".into())));
    }

    #[test]
    fn a_document_that_never_closes_is_not_whole() {
        assert_eq!(split("Done.\n<document>\n# Title\n\nHalf").document, Some(Err(())));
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
}
