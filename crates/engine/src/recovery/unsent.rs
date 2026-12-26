//! Comments typed in a window and not yet sent, for the copy made at the end of the system's session.
use crate::cmd::review::{comments_locked, write_comment, write_reply};
use localwriter_doc::{Document, StoryRef};
use std::collections::BTreeMap;

/// What the comment and reply fields of one open document hold. The document does not have it: only
/// its recovery copy does ([`crate::Session::save_recovery_now`]), as the session may go on after all
/// and nobody has sent it.
#[derive(Clone, Debug, Default)]
pub struct UnsentComments {
    /// [`crate::Session::document_id`].
    pub document: u64,
    /// New texts, by comment.
    pub edits: BTreeMap<u32, String>,
    /// Replies, by the comment they were typed under.
    pub replies: BTreeMap<u32, String>,
}

/// The unsent comments of the document being copied, with who writes them.
#[derive(Clone, Copy)]
pub(crate) struct Unsent<'a> {
    pub comments: &'a UnsentComments,
    pub author: &'a str,
    pub initials: &'a str,
}

impl UnsentComments {
    /// The edits that say something else than the comment in `doc` does.
    fn edits_of<'a>(&'a self, doc: &'a Document) -> impl Iterator<Item = (u32, &'a str)> {
        self.edits.iter().filter_map(|(id, text)| {
            let comment = doc.comments.get(id)?;
            (doc.plain_text(StoryRef::Part(comment.part)) != *text).then_some((*id, text.as_str()))
        })
    }
    /// The replies with a text, by the comment that begins the thread.
    fn replies_of<'a>(&'a self, doc: &'a Document) -> impl Iterator<Item = (u32, &'a str)> {
        self.replies.iter().filter_map(|(id, text)| {
            let comment = doc.comments.get(id)?;
            let root = comment.parent.filter(|p| doc.comments.contains_key(p)).unwrap_or(*id);
            let text = text.trim_end();
            (!text.is_empty()).then_some((root, text))
        })
    }
    /// Whether a copy of `doc` without them would lose something.
    pub(super) fn matter_to(&self, doc: &Document) -> bool {
        comments_locked(doc).is_none() && (self.edits_of(doc).next().is_some() || self.replies_of(doc).next().is_some())
    }
}

impl Unsent<'_> {
    /// Writes them to `copy`, a copy of the open document `doc`.
    pub(super) fn write(&self, doc: &Document, copy: &mut Document) {
        for (id, text) in self.comments.edits_of(doc) {
            if let Err(e) = write_comment(copy, id, text) {
                log::warn!("recovery: a comment being typed is not in the copy: {e}");
            }
        }
        for (id, text) in self.comments.replies_of(doc) {
            if let Err(e) = write_reply(copy, id, text, self.author, self.initials) {
                log::warn!("recovery: a reply being typed is not in the copy: {e}");
            }
        }
    }
}
