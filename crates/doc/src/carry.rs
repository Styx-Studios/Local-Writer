//! What a copied piece of a document takes along, so that it means the same in another one.
//!
//! A paragraph names things its document keeps elsewhere, by a key or a number that is good in
//! that document only (see [`crate::refs`]): `image1.png`, list 3, note 12. A [`Fragment`] carries
//! what its blocks name, taken when it was copied, so nothing that later happens to the document
//! it came from matters. [`Document::localize`] settles a fragment in the document it is pasted
//! in: what the document lacks goes in under a free name, and the blocks are changed to name it.
//!
//! In the document it was copied in ([`Document::is_from_here`]) a fragment goes on naming what is
//! there: the same list, the same note. Only what is gone since comes back.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::edit::Fragment;
use crate::refs::{Refs, walk};
use crate::{Block, Document};

/// Which document this is, for as long as the program runs. Clones keep it: an undo step and a
/// saved version are the same document at another time. It is not part of the content: never
/// saved, and any two are equal.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Identity(u64);

impl Default for Identity {
    fn default() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Identity(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl PartialEq for Identity {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The parts of its document a [`Fragment`] uses, under the names its blocks give them. Bytes are
/// shared with the document, not copied.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Carried {
    #[serde(skip_serializing_if = "BTreeMap::is_empty", with = "crate::byte_store")]
    media: BTreeMap<String, Arc<Vec<u8>>>,
}

impl Carried {
    pub fn is_empty(&self) -> bool {
        *self == Carried::default()
    }

    /// Bytes this keeps in memory once the document it came from is gone.
    pub fn bytes(&self) -> usize {
        self.media.values().fold(0, |n, b| n.saturating_add(b.len()))
    }

    /// Take in what `other`, copied from the same document, carries. `false`, taking nothing, when
    /// the two disagree about a name (the document used it for something else in between).
    pub(crate) fn join(&mut self, other: &Carried) -> bool {
        fn agree<K: Ord, V: PartialEq>(a: &BTreeMap<K, V>, b: &BTreeMap<K, V>) -> bool {
            b.iter().all(|(k, v)| a.get(k).is_none_or(|x| x == v))
        }
        // Every field is listed, so a new one does not build until it is joined here too.
        let Carried { media } = other;
        let fits = agree(&self.media, media);
        if !fits {
            return false;
        }
        self.media.extend(media.clone());
        true
    }
}

/// Reads what blocks name and takes it from the document.
struct Take<'a> {
    doc: &'a Document,
    got: Carried,
}

impl Take<'_> {
    fn blocks<'b>(&mut self, blocks: impl Iterator<Item = &'b Block>) {
        for b in blocks {
            // The walk changes what it visits; this one only reads, from a copy.
            walk(&mut b.clone(), self);
        }
    }

    /// What is taken names things too: go on until nothing new comes up.
    fn finish(self) -> Carried {
        self.got
    }
}

impl Refs for Take<'_> {
    fn media(&mut self, key: &mut String) -> bool {
        if let Some(b) = self.doc.media.get(key) {
            self.got.media.entry(key.clone()).or_insert_with(|| b.clone());
        }
        true
    }
}

/// Settles a fragment in `doc`: finds or adds what each name stands for, and renames.
struct Settle<'a> {
    doc: &'a mut Document,
    from: &'a Carried,
    /// The fragment was copied in this very document.
    here: bool,
    /// Pictures left out, their bytes nowhere.
    lost: usize,
    media: BTreeMap<String, String>,
}

impl Settle<'_> {
    fn blocks<'b>(&mut self, blocks: impl Iterator<Item = &'b mut Block>) {
        for b in blocks {
            walk(b, self);
            // Whoever caches by revision may know the paragraph from the source, as it was there.
            crate::edit::each_para_mut(b, 0, &mut |p| p.touch());
        }
    }

    /// What was added names things too: go on until nothing is left to settle.
    fn finish(&mut self) {}
}

impl Refs for Settle<'_> {
    fn media(&mut self, key: &mut String) -> bool {
        if let Some(new) = self.media.get(key) {
            key.clone_from(new);
            return true;
        }
        let Some(bytes) = self.from.media.get(key) else {
            // Copied without its bytes. Here that is how the picture was; anywhere else the key
            // is another picture's, or nobody's.
            self.lost += usize::from(!self.here);
            return self.here;
        };
        if !(self.here && self.doc.media.get(key) == Some(bytes)) {
            let ext = key.rsplit_once('.').map_or("png", |(_, e)| e);
            let new = self.doc.add_shared_media(bytes.clone(), ext);
            self.media.insert(std::mem::replace(key, new.clone()), new);
        }
        true
    }
}

impl Document {
    /// From now on this is another document, whatever it was cloned from: what is copied in the
    /// one doesn't name what is in the other. For a document that becomes one of its own.
    pub fn renew_identity(&mut self) {
        self.identity = Identity::default();
    }

    /// Whether `frag` was copied in this document (at any time), or settled in it.
    pub fn is_from_here(&self, frag: &Fragment) -> bool {
        frag.origin == Some(self.identity.0)
    }

    /// `blocks` of this document as a fragment, with what they use.
    pub fn fragment_of(&self, blocks: Vec<Block>) -> Fragment {
        let parts = self.text_box_parts(&blocks);
        let carried = Arc::new(self.used_by(&blocks, &parts));
        Fragment { blocks, parts, origin: Some(self.identity.0), carried }
    }

    /// What `blocks` and the text boxes that go with them use of this document.
    pub(crate) fn used_by(&self, blocks: &[Block], boxes: &BTreeMap<u32, crate::Part>) -> Carried {
        let mut take = Take { doc: self, got: Carried::default() };
        take.blocks(blocks.iter());
        take.blocks(boxes.values().flat_map(|p| &p.blocks).map(|b| &**b));
        take.finish()
    }

    /// Settle `frag` in this document: afterwards all its blocks name is here, and it can be
    /// changed with this document's own styles and lists and inserted. Also how many pictures were
    /// left out because their bytes are nowhere.
    ///
    /// A fragment with no origin and nothing carried (made here by a command, or saved by a
    /// version that carried nothing) names this document's own things.
    pub fn localize(&mut self, mut frag: Fragment) -> (Fragment, usize) {
        let here = self.is_from_here(&frag);
        let from = std::mem::take(&mut frag.carried);
        let unknown = frag.origin.is_none() && from.is_empty();
        frag.origin = Some(self.identity.0);
        if unknown {
            let lost = self.drop_blank_pictures(&mut frag);
            return (frag, lost);
        }
        if here && self.has_all(&from) {
            return (frag, 0);
        }
        let mut settle = Settle { doc: self, from: &from, here, lost: 0, media: BTreeMap::new() };
        settle.blocks(frag.blocks.iter_mut());
        settle.blocks(frag.parts.values_mut().flat_map(|p| &mut p.blocks).map(Arc::make_mut));
        settle.finish();
        let lost = settle.lost;
        (frag, lost)
    }

    /// Whether everything a fragment copied here carries is still here.
    fn has_all(&self, c: &Carried) -> bool {
        c.media.iter().all(|(k, b)| self.media.get(k) == Some(b))
    }

    /// Take the pictures without bytes out of a fragment that carries nothing; how many.
    fn drop_blank_pictures(&self, frag: &mut Fragment) -> usize {
        struct Blank<'a>(&'a Document, usize);
        impl Refs for Blank<'_> {
            fn media(&mut self, key: &mut String) -> bool {
                let has = self.0.media.contains_key(key);
                self.1 += usize::from(!has);
                has
            }
        }
        // Only the blocks with a drawing: the walk copies what the clipboard shares.
        let draws = |b: &Block| {
            let mut found = false;
            crate::edit::each_para(b, 0, &mut |p| found |= p.objects.iter().any(crate::InlineObject::is_drawing));
            found
        };
        let mut blank = Blank(self, 0);
        frag.blocks.iter_mut().filter(|b| draws(b)).for_each(|b| walk(b, &mut blank));
        frag.parts.values_mut().flat_map(|p| &mut p.blocks).filter(|b| draws(b)).for_each(|b| walk(Arc::make_mut(b), &mut blank));
        blank.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::para::{GroupChild, InlineObject};
    use crate::props::CharProps;
    use crate::{Paragraph, Pos, para_block};

    fn holding(objects: Vec<InlineObject>) -> Paragraph {
        let mut p = Paragraph::with_text("x", CharProps::default());
        for o in objects {
            p.insert_object(p.len(), o, &CharProps::default()).unwrap();
        }
        p
    }

    fn picture(key: &str) -> InlineObject {
        InlineObject::Image { media: key.into(), w: 9.0, h: 9.0, alt: String::new(), float: Default::default(), crop: [0.0; 4], ole: None }
    }

    fn with_picture(bytes: &[u8]) -> Document {
        let mut d = Document::new();
        d.body = vec![para_block(holding(vec![picture("a.png")]))];
        d.media.insert("a.png".into(), Arc::new(bytes.to_vec()));
        d
    }

    fn picture_bytes(d: &Document) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        crate::edit::each_para(&d.body[0], 0, &mut |p| {
            for o in &p.objects {
                if let InlineObject::Image { media, .. } = o {
                    out.push(d.media[media].to_vec());
                }
            }
        });
        out
    }

    /// A fragment written before it carried anything still reads, and names this document's own
    /// things; one written now brings its own, wherever it is read.
    #[test]
    fn a_saved_fragment_opens_with_and_without_what_it_carries() {
        let a = with_picture(b"from a");
        let old = Fragment { blocks: a.body_fragment().blocks, ..Default::default() };
        let old = serde_json::to_string(&old).unwrap();
        assert!(!old.contains("carried") && !old.contains("origin"), "{old}");
        let mut b = with_picture(b"from b");
        b.insert_fragment(&Pos::body(0, 0), &serde_json::from_str(&old).unwrap()).unwrap();
        assert_eq!(picture_bytes(&b), [b"from b", b"from b"]);

        let new = serde_json::to_string(&a.body_fragment()).unwrap();
        let mut b = with_picture(b"from b");
        b.insert_fragment(&Pos::body(0, 0), &serde_json::from_str(&new).unwrap()).unwrap();
        assert_eq!(picture_bytes(&b), [b"from a", b"from b"]);
    }

    /// What a file or an older version left out of a fragment is not made up from what this
    /// document has under the name: a picture nobody has, the story of a text box.
    #[test]
    fn what_a_fragment_lacks_is_left_out() {
        let bare = Fragment { blocks: with_picture(b"from a").body_fragment().blocks, ..Default::default() };
        let mut b = Document::new();
        assert_eq!(b.localize(bare.clone()).1, 1);
        b.insert_fragment(&Pos::body(0, 0), &bare).unwrap();
        assert_eq!((picture_bytes(&b).len(), b.plain_text(crate::StoryRef::Body).trim()), (0, "x"));
    }

    /// Groups in groups end where the other walks over them do.
    #[test]
    fn groups_in_groups_end() {
        let mut nested = picture("a.png");
        for _ in 0..20 {
            let children = vec![GroupChild { x: 0.0, y: 0.0, obj: nested }];
            nested = InlineObject::Group { w: 9.0, h: 9.0, float: Default::default(), ch_w: 9.0, ch_h: 9.0, children, canvas: None };
        }
        let mut a = with_picture(b"from a");
        a.body = vec![para_block(holding(vec![nested]))];
        let mut b = Document::new();
        b.insert_fragment(&Pos::body(0, 0), &a.body_fragment()).unwrap();
        assert!(b.media.is_empty());
    }

    /// Bytes are shared between the source, the copy and the paste.
    #[test]
    fn a_paste_shares_the_bytes() {
        let a = with_picture(b"from a");
        let mut b = Document::new();
        b.insert_fragment(&Pos::body(0, 0), &a.body_fragment()).unwrap();
        assert!(Arc::ptr_eq(&a.media["a.png"], b.media.values().next().unwrap()));
    }

    /// A clone is the same document until it becomes one of its own.
    #[test]
    fn a_clone_that_becomes_another_document_is_another() {
        let a = with_picture(b"from a");
        let f = a.body_fragment();
        let mut b = a.clone();
        assert!(b.is_from_here(&f));
        b.renew_identity();
        assert!(!b.is_from_here(&f) && a == b);
    }
}
