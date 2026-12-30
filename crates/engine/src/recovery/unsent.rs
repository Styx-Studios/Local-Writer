//! Comments typed in a window and not yet sent, for the recovery copies.
use crate::cmd::review::comments_locked;
use localwriter_doc::{Document, StoryRef};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What the comment and reply fields of one open document hold. The document does not have it, nor does the
/// document in its recovery copy: nobody has sent it. The copy has it beside the document
/// ([`crate::Session::set_unsent_comments`], [`crate::Session::save_recovery_now`]), and gives it back to the fields ([`crate::Session::take_unsent_comments`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnsentComments {
    /// [`crate::Session::document_id`], which another run doesn't have: 0 in a copy, which says so of no document.
    #[serde(skip)]
    pub document: u64,
    /// New texts, by comment.
    pub edits: BTreeMap<u32, String>,
    /// Replies, by the comment they were typed under.
    pub replies: BTreeMap<u32, String>,
}

impl UnsentComments {
    /// Those a copy of `doc` without them would lose: a text that says something else than its comment does, and a reply
    /// with a text. `None` when there are none. They are the copy's, so they name no document: the copy is read back and
    /// compared before it counts, and an id that is not written would have it refused.
    pub(super) fn that_matter_to(&self, doc: &Document) -> Option<Self> {
        if comments_locked(doc).is_some() {
            return None;
        }
        let new = |id: &u32, text: &str| doc.comments.get(id).is_some_and(|c| doc.plain_text(StoryRef::Part(c.part)) != text);
        let edits: BTreeMap<_, _> = self.edits.iter().filter(|(id, text)| new(id, text)).map(|(id, text)| (*id, text.clone())).collect();
        let typed = |id: &u32, text: &str| doc.comments.contains_key(id) && !text.trim().is_empty();
        let replies: BTreeMap<_, _> = self.replies.iter().filter(|(id, text)| typed(id, text)).map(|(id, text)| (*id, text.clone())).collect();
        (!edits.is_empty() || !replies.is_empty()).then_some(Self { document: 0, edits, replies })
    }
}
