//! Local desktop recovery. Encoding and file I/O run on a worker, outside typing.
use crate::{CmdError, CmdResult, Session};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryInfo {
    pub id: String,
    pub name: String,
    pub saved_at: String,
}

/// What the end of the session left without a copy ([`Session::save_recovery_now`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionEndCopies {
    /// Changed documents with no copy on disk of what they are now: refused, or not written in time.
    pub missing: usize,
    /// Changed documents with a password, which never get a copy: it would be plain text.
    pub protected: usize,
}

mod desktop;
mod unsent;
use desktop::{Applied, Request};
pub(crate) use desktop::{DocRecovery, Recovery, Slot};
pub use unsent::UnsentComments;

impl Session {
    /// The desktop host supplies the profile folder and a thread-safe wakeup.
    /// Headless sessions never write recovery files implicitly.
    pub fn enable_recovery(&mut self, root: std::path::PathBuf, wake: std::sync::Arc<dyn Fn() + Send + Sync>) -> Result<(), String> {
        self.recovery = Some(Recovery::start(root, wake)?);
        Ok(())
    }
    /// Copies left by an earlier run (or another window's documents that have closed), newest
    /// first. The copies this session's open documents keep are not listed: they are not lost.
    pub fn recovery_documents(&self) -> Vec<RecoveryInfo> {
        if let Some(r) = &self.recovery {
            let held = |id: &str| self.recovery_slots().any(|(_, _, s)| s.id.as_deref() == Some(id)) || r.closing().any(|c| c == id);
            return r.documents.iter().filter(|d| !held(&d.id)).cloned().collect();
        }
        Vec::new()
    }
    pub fn recovery_ready(&self) -> bool {
        if let Some(r) = &self.recovery {
            return r.ready;
        }
        false
    }
    pub fn recovery_busy(&self) -> bool {
        if let Some(r) = &self.recovery {
            return r.busy;
        }
        false
    }
    pub fn recovery_error(&self) -> Option<&str> {
        if let Some(r) = &self.recovery {
            return r.error.as_deref();
        }
        None
    }
    /// Called every frame: takes in the worker's answer, opens a restored copy, and queues the
    /// next job. Every open document's copy is kept, the parked ones' too, without making them
    /// active: a frame compares each document's revision and timer, and clones a document only
    /// when its copy is due.
    pub fn recovery_tick(&mut self) {
        {
            let Some(mut r) = self.recovery.take() else { return };
            if let Some(e) = r.receive(false) {
                self.apply_recovery(&mut r, e);
            }
            self.open_held_restore(&mut r);
            let typed = std::mem::take(&mut r.typed);
            if let Err(e) = r.tick(self.recovery_docs_with(&typed), std::time::Instant::now()) {
                r.error = Some(e);
            }
            r.typed = typed;
            if let Some(e) = &r.error {
                self.status = e.clone();
            }
            self.recovery = Some(r);
        }
    }
    fn apply_recovery(&mut self, r: &mut Recovery, e: desktop::Event) {
        match r.apply(e) {
            // Opened by the next tick, never in the middle of a command.
            Applied::Loaded(snapshot, request) => r.held = Some((snapshot, request)),
            applied => {
                for d in self.recovery_docs() {
                    if let Applied::Failed { document, .. } = &applied
                        && *document != d.id
                    {
                        continue;
                    }
                    d.slot.apply(&applied);
                }
            }
        }
    }
    /// A restored copy opens as another document, or replaces the untouched blank document that
    /// asked for it once that document is active, so no work is ever replaced. The restored
    /// document keeps its copy in the record it came from.
    fn open_held_restore(&mut self, r: &mut Recovery) {
        let Some((_, request)) = &r.held else { return };
        let request = *request;
        if request.replace && self.is_open(request.document) && request.document != self.document_id() {
            return;
        }
        let Some((mut snapshot, _)) = r.held.take() else { return };
        let unsent = snapshot.unsent.take();
        let id = snapshot.info.id.clone();
        if !request.replace {
            self.add_document(snapshot.document);
        } else if request.document == self.document_id() && request.revision == self.rev() && self.password.is_none() {
            self.set_document(snapshot.document);
            self.path = None;
        } else {
            r.error = Some("Recovery cancelled: the document changed while the copy was loading.".into());
            return;
        }
        self.dirty = true;
        self.recovery_slot.adopt(id, self.rev());
        r.unsent = unsent.map(|unsent| UnsentComments { document: self.document_id(), ..unsent });
    }
    /// What the comment fields hold now that no document has, for the next copies ([`Session::recovery_tick`]). A document
    /// with nothing else to copy gets one for them while they are being typed.
    pub fn set_unsent_comments(&mut self, typed: Vec<UnsentComments>) {
        if let Some(r) = &mut self.recovery {
            r.typed = typed;
        }
    }
    /// The comments that were being typed in the document a copy just brought back, for its fields. Given once.
    pub fn take_unsent_comments(&mut self) -> Option<UnsentComments> {
        self.recovery.as_mut().and_then(|r| r.unsent.take())
    }
    pub fn recovery_wait(&self) -> Option<std::time::Duration> {
        if let Some(r) = &self.recovery {
            return r.wait(self.recovery_slots());
        }
        None
    }
    /// Waits for recovery to finish anything already under way, then deletes the copies no
    /// open document needs: closed documents', and those of documents saved or protected since
    /// their last copy. Dirty documents keep theirs. Desktop hosts call this right before the
    /// process exits, the same as they wait out pending print jobs: otherwise a save just before
    /// close can race the process exiting before a now-redundant recovery copy actually gets
    /// removed, so the next launch wrongly offers to recover a document that was in fact saved
    /// cleanly.
    pub fn finish_recovery(&mut self) {
        if let Some(mut r) = self.recovery.take() {
            if let Some(e) = r.receive(true) {
                self.apply_recovery(&mut r, e);
            }
            self.delete_unneeded(&mut r, None, &[]);
            if let Some(e) = &r.error {
                log::warn!("recovery: {e}");
            }
            self.recovery = Some(r);
        }
    }
    /// The session of the system ends, and the process with it: every changed document gets a copy
    /// of what it is now, whatever is left of its interval, and what is waited for ends at
    /// `deadline`. `meanwhile` runs once, while the first copy is being written.
    ///
    /// `unsent` goes to the copies, beside the documents and in none: the session may be cancelled, and
    /// nobody has sent those comments. A document with nothing else to copy gets one for them, deleted by
    /// [`Session::recovery_tick`] if the session is still there after a while.
    ///
    /// One attempt for each document, those whose last copy was refused included. The session may go
    /// on after all, so nothing is given up that a frame would not: with the copies written, the ones
    /// no open document needs are deleted, as [`Session::recovery_tick`] does. A copy still being
    /// written at `deadline` goes on for as long as the process lives.
    pub fn save_recovery_now(&mut self, unsent: &[UnsentComments], deadline: std::time::Instant, meanwhile: impl FnOnce()) -> SessionEndCopies {
        let mut meanwhile = Some(meanwhile);
        let mut copies = SessionEndCopies::default();
        let kept: Vec<u64> = self.recovery_docs_with(unsent).filter(|d| d.unsent.is_some() && !d.protected).map(|d| d.id).collect();
        if let Some(mut r) = self.recovery.take() {
            let mut tried = Vec::new();
            loop {
                if !r.busy {
                    match r.save_next(self.recovery_docs_with(unsent), &tried) {
                        Ok(Some(document)) => tried.push(document),
                        Ok(None) => break,
                        Err(e) => {
                            log::warn!("recovery: {e}");
                            break;
                        }
                    }
                }
                if let Some(meanwhile) = meanwhile.take() {
                    meanwhile();
                }
                let Some(e) = r.receive_by(deadline) else { break };
                self.apply_recovery(&mut r, e);
            }
            if !r.busy {
                self.delete_unneeded(&mut r, Some(deadline), &kept);
            }
            // What the worker still has is not on disk yet.
            let saving = r.saving;
            let copied = |d: &DocRecovery<'_>| d.slot.holds(d.rev, &d.unsent) && saving != Some(d.id);
            copies.missing = self.recovery_docs_with(unsent).filter(|d| d.wants_copy() && !copied(d)).count();
            for d in self.recovery_docs().filter(|d| kept.contains(&d.id)) {
                d.slot.beyond_the_document();
            }
            self.recovery = Some(r);
        } else {
            copies.missing = self.recovery_docs_with(unsent).filter(DocRecovery::wants_copy).count();
        }
        if let Some(meanwhile) = meanwhile {
            meanwhile();
        }
        copies.protected = self.recovery_docs_with(unsent).filter(|d| d.work && d.protected).count();
        copies
    }
    /// [`Session::recovery_docs`] with the comments being typed in each, which are work to copy too.
    fn recovery_docs_with<'a>(&'a mut self, unsent: &'a [UnsentComments]) -> impl Iterator<Item = DocRecovery<'a>> {
        self.recovery_docs().map(|mut d| {
            d.unsent = unsent.iter().find(|u| u.document == d.id).and_then(|u| u.that_matter_to(d.doc));
            d.work |= d.unsent.is_some();
            d
        })
    }
    /// The user discarded the active document's unsaved changes without closing it (Don't Save
    /// when quitting): its recovery copy goes too, and another is made only after a further edit.
    pub fn discard_recovery_copy(&mut self) {
        let document = self.document_id();
        if let Some(r) = &mut self.recovery
            && let Some(id) = self.recovery_slot.id.take()
        {
            r.close(id, document);
            self.recovery_slot.revision = Some(self.rev());
            // Not one for a comment the document refused either, in the frames before the end.
            self.recovery_slot.due = std::time::Instant::now() + desktop::INTERVAL;
        }
    }
    /// Deletes the copies no open document needs, one attempt each, until `deadline` if there is one,
    /// but for those of the documents in `kept`. The worker must be idle.
    fn delete_unneeded(&mut self, r: &mut Recovery, deadline: Option<std::time::Instant>, kept: &[u64]) {
        let mut discards: Vec<(String, Option<u64>)> = r.to_delete().into_iter().map(|id| (id, None)).collect();
        discards.extend(
            self.recovery_docs().filter(|d| !d.wants_copy() && !kept.contains(&d.id)).filter_map(|d| d.slot.id.clone().map(|id| (id, Some(d.id)))),
        );
        for (id, document) in discards {
            if r.busy {
                return;
            }
            match r.discard_by(&id, document, deadline) {
                Ok(Some(e)) => self.apply_recovery(r, e),
                Ok(None) => {}
                Err(e) => r.error = Some(e),
            }
        }
    }
    /// Only an explicit protect/save action waits for the worker and removes plaintext copies.
    /// A failure prevents applying the password; typing never waits.
    pub(crate) fn clear_recovery_before_password(&mut self) -> Result<(), CmdError> {
        if let Some(mut r) = self.recovery.take() {
            let result = self.purge_recovery(&mut r);
            self.recovery = Some(r);
            result.map_err(CmdError::Failed)?;
        }
        Ok(())
    }
    /// Waits out the job under way (it may be this document's copy being written), then deletes
    /// the active document's copy, and one it dropped before that is still to be deleted.
    fn purge_recovery(&mut self, r: &mut Recovery) -> Result<(), String> {
        if let Some(e) = r.receive(true) {
            self.apply_recovery(r, e);
        }
        for id in r.closed_of(self.document_id()) {
            let e = r.discard_now(&id, None)?;
            self.apply_recovery(r, e);
            if let Some(e) = &r.error {
                return Err(e.clone());
            }
        }
        let Some(id) = self.recovery_slot.id.clone() else { return Ok(()) };
        let e = r.discard_now(&id, Some(self.document_id()))?;
        self.apply_recovery(r, e);
        if self.recovery_slot.id.is_some() {
            return Err(r.error.clone().unwrap_or_else(|| "the recovery copy could not be removed".into()));
        }
        self.recovery_slot.revision = None;
        Ok(())
    }
    pub(crate) fn recover(&mut self, v: &Value) -> CmdResult {
        let restore = v.get("restore");
        let discard = v.get("discard");
        if restore.is_some() && discard.is_some() {
            return Err(CmdError::Params("choose restore or discard".into()));
        }
        if restore.is_some() || discard.is_some() || v.get("refresh").is_some() {
            let request =
                Request { document: self.document_id(), revision: self.rev(), replace: self.is_untouched_blank() && self.password.is_none() };
            // Only listed copies: never one an open document keeps.
            let listed = self.recovery_documents();
            let known = |id: Option<&str>, what: &str| -> Result<String, CmdError> {
                let id = id.ok_or_else(|| CmdError::Params(format!("{what} must be a recovery id")))?;
                if listed.iter().any(|d| d.id == id) { Ok(id.to_string()) } else { Err(CmdError::Failed("no such recovery copy".into())) }
            };
            let r = self.recovery.as_mut().ok_or_else(|| CmdError::Disabled("local recovery requires the desktop host".into()))?;
            if let Some(id) = restore {
                r.restore(&known(id.as_str(), "restore")?, request).map_err(CmdError::Failed)?;
            } else if let Some(id) = discard {
                r.discard(&known(id.as_str(), "discard")?).map_err(CmdError::Failed)?;
            } else if v.get("refresh").and_then(Value::as_bool) == Some(true) {
                r.refresh().map_err(CmdError::Failed)?;
            } else {
                return Err(CmdError::Params("refresh must be true".into()));
            }
        }
        Ok(
            json!({"enabled": self.recovery_ready(), "busy": self.recovery_busy(), "documents": self.recovery_documents(), "error": self.recovery_error()}),
        )
    }
}
