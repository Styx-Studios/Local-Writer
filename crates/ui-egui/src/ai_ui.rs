//! The AI panel: the suite's chat panel and connections form, over this app's BYOK client.
//!
//! The experience - the roll, the composer, the strip, the connections form and what actually goes
//! to the model - is `craft-ai-ui`, shared with the other apps of the suite. What lives here is the
//! app's side of the contract: the system prompt, the document as context, writing an answer into
//! the document, and driving the shared `local-ai` client with what the panel hands over.

use craft_ai_ui as ui;
use localwriter_ai as ai;
use localwriter_engine::Session;

use crate::WordApp;

/// How much of the document goes as context (the head: a document is read from the top).
const CONTEXT_LIMIT: usize = 60_000;

/// The whole request budget: the system prompt (with the selected passage in it), the turns and
/// the document.
const BUDGET_CHARS: usize = 120_000;

/// How many of the last turns go with a request.
const TURNS: usize = 8;

/// Where the connections and their keys are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Store {
    /// Nowhere: what an app is made with, so that a test neither reads nor changes the person's.
    Detached,
    /// The person's connections file and keychain.
    User,
}

/// What an app with no store says. Only an app made by a test is detached, so the words stay
/// English, outside the catalogs: no user ever reads them.
const DETACHED: &str = "this window has no access to the AI connections";

/// The chat beside the document.
pub struct AiState {
    pub open: bool,
    pub settings_open: bool,
    panel: ui::ChatPanel,
    strip: ui::StatusStrip,
    connections: ui::ConnectionsPanel,
    /// The connection in use, loaded from the suite's store.
    connection: Option<ai::Connection>,
    /// Where the connection and its key are kept.
    store: Store,
    /// Whether the store was read already (once per state: the panel is drawn every frame).
    loaded: bool,
    stream: Option<ai::Stream>,
    /// A model list fetched from the provider, waiting for the form.
    models_job: Option<std::sync::mpsc::Receiver<Result<Vec<String>, String>>>,
    /// The artifact actions: a new document, or the open one rewritten into a copy beside it.
    pub artifact: crate::ai_artifact::Artifact,
    /// The last error outside the panel (the store, the keychain).
    pub error: Option<String>,
    /// The answer streamed so far, whole: the roll gets only what comes before a new document.
    raw: String,
    /// How much of `raw` the roll was given.
    shown: usize,
    /// The document the request in flight was built from, for an edit it may carry.
    basis: Option<crate::ai_edit::Basis>,
    /// The document as context, kept while the document does not change (document id, revision).
    context: Option<((u64, u64), Option<ui::ContextSource>, Option<crate::ai_edit::Blocked>)>,
    /// The system prompt, kept while the document and the selection do not change.
    system: Option<((u64, u64, localwriter_engine::Selection), String)>,
    /// The basis of the last request sent, for a retry of it.
    sent: Option<crate::ai_edit::Basis>,
}

impl Default for AiState {
    fn default() -> Self {
        let mut panel = ui::ChatPanel::default();
        panel.set_policy(policy_for(""));
        panel.set_silent_turn(SILENT_TURN);
        Self {
            open: false,
            settings_open: false,
            panel,
            strip: ui::StatusStrip::default(),
            connections: ui::ConnectionsPanel::default(),
            connection: None,
            store: Store::Detached,
            loaded: false,
            stream: None,
            models_job: None,
            artifact: crate::ai_artifact::Artifact::default(),
            error: None,
            raw: String::new(),
            shown: 0,
            basis: None,
            context: None,
            system: None,
            sent: None,
        }
    }
}

/// What has to be done to the document before the assistant changes it.
pub(crate) type First<'a> = &'a mut dyn FnMut(&mut Session);

impl AiState {
    /// The person's connections file and keychain from now on: the app's start calls it
    /// ([`crate::WordApp::use_system`]), a test never.
    pub(crate) fn use_user_store(&mut self) {
        self.store = Store::User;
    }

    #[cfg(test)]
    pub(crate) fn store(&self) -> Store {
        self.store
    }

    /// A question asked to `stream`.
    #[cfg(test)]
    pub(crate) fn ask_for_test(&mut self, stream: ai::Stream) {
        self.stream = Some(stream);
    }

    /// Whether `connection` has a key in the keychain (never, detached).
    fn has_key(&self, connection: &ai::Connection) -> bool {
        self.store == Store::User && ai::has_key(connection)
    }

    /// Loads the saved connection, if there is one (once: the panel is drawn every frame).
    pub fn load(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        if self.store == Store::Detached {
            return;
        }
        #[cfg(test)]
        tests::STORE_READS.with(|reads| reads.set(reads.get() + 1));
        match ai::load_all() {
            Ok(all) => self.connection = all.into_iter().next(),
            Err(error) => self.error = Some(error),
        }
    }

    /// The connection in use: the settings dialog saves it, and a test replaces it with a stub so
    /// no request leaves the machine. Once set, the store is not read again.
    pub fn use_connection(&mut self, connection: Option<ai::Connection>) {
        self.connection = connection;
        self.loaded = true;
    }

    /// The connection in use, or why there is none.
    pub(crate) fn ready_connection(&self) -> Result<ai::Connection, String> {
        let connection = self.connection.clone().ok_or_else(|| tl!("Configure a connection first.").to_string())?;
        if !self.has_key(&connection) {
            return Err(tl!("The connection has no API key").to_string());
        }
        if connection.model.trim().is_empty() {
            return Err(tl!("Choose a model first").to_string());
        }
        Ok(connection)
    }

    /// Whether the panel has somewhere to send a question.
    pub fn ready(&self) -> bool {
        self.connection.as_ref().is_some_and(|connection| self.has_key(connection) && !connection.model.trim().is_empty())
    }

    /// The connection in use (for the audit's list of names that are the user's own).
    #[cfg(test)]
    pub(crate) fn connection(&self) -> Option<&ai::Connection> {
        self.connection.as_ref()
    }

    pub fn model(&self) -> &str {
        self.connection.as_ref().map(|connection| connection.model.as_str()).unwrap_or_default()
    }

    /// Whether anything is in flight (the command that toggles the panel keeps it open then).
    pub fn busy(&self) -> bool {
        self.stream.is_some() || self.panel.busy()
    }

    /// Whether a dialog of the assistant holds what the person typed: a connection with its key, or
    /// what to write.
    pub(crate) fn dialog_open(&self) -> bool {
        self.settings_open || self.artifact.dialog
    }

    /// What the request in flight was built from.
    #[cfg(test)]
    pub(crate) fn based_on_for_test(&mut self, basis: crate::ai_edit::Basis) {
        self.basis = Some(basis);
    }

    /// What the requests in flight say of themselves, for a wait that ends when nothing moves: empty
    /// with none.
    pub(crate) fn progress(&self) -> String {
        let chat = self.busy().then(|| format!("answer {};", self.raw.len()));
        chat.into_iter().chain(self.artifact.progress()).collect()
    }

    /// What arrived since the last frame. Called once per frame from the app's own loop. What the
    /// status bar has to say (the document was edited, or why not) is returned. `first` runs before the document changes.
    pub fn poll(&mut self, session: &mut Session, first: First) -> Option<String> {
        if let Some(job) = &self.models_job {
            match job.try_recv() {
                Ok(Ok(models)) => {
                    self.connections.models = models;
                    self.models_job = None;
                }
                Ok(Err(error)) => {
                    self.connections.failed(error);
                    self.models_job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.models_job = None,
            }
        }
        let stream = self.stream.as_ref()?;
        let (pieces, done) = stream.poll();
        for piece in pieces {
            self.strip.push(&piece);
            self.raw.push_str(&piece);
            let visible = crate::ai_edit::visible(&self.raw).len();
            if visible > self.shown {
                self.panel.push(&self.raw[self.shown..visible]);
                self.shown = visible;
            }
        }
        let result = done?;
        self.strip.finish();
        self.stream = None;
        let mut basis = self.basis.take();
        match result {
            Ok(whole) => {
                match &mut basis {
                    Some(basis) => basis.after_fields(session, first),
                    None => first(session),
                }
                self.finish(session, basis, whole)
            }
            Err(error) => {
                self.panel.finish(Err(error));
                None
            }
        }
    }

    /// The answer is whole: an edit it carries goes into the document, and the roll gets the
    /// assistant's words instead of the edit's Markdown, with the app's own line about the document
    /// as the panel's note under them (never sent back to the model, never inserted). Whether the
    /// document changed is said by the app, never taken from the model's words: an answer without
    /// an edit gets "The document was not changed." under it.
    fn finish(&mut self, session: &mut Session, basis: Option<crate::ai_edit::Basis>, whole: String) -> Option<String> {
        use crate::ai_edit::{Replaced, Target};
        /// What an edit that went in changed.
        enum Edited {
            Document,
            Selection(Replaced),
        }
        let raw = if self.raw.is_empty() { whole } else { std::mem::take(&mut self.raw) };
        let reply = crate::ai_edit::split(&raw);
        let Some((target, text)) = reply.edit else {
            // A plain answer is the normal case; one the app could not have applied anyway says why.
            let (note, tone) = match basis.as_ref().and_then(crate::ai_edit::Basis::nothing_editable) {
                Some(blocked) => {
                    (crate::i18n::fmt(tl!("The document was not changed: {reason}"), &[("reason", blocked.reason())]), ui::NoteTone::Warning)
                }
                None => (tl!("The document was not changed.").to_string(), ui::NoteTone::Quiet),
            };
            self.panel.push(raw.get(self.shown..).unwrap_or_default());
            self.panel.finish(Ok(raw));
            self.note(note, tone);
            return None;
        };
        let outcome = match (reply.mixed, text, basis) {
            (true, _, _) => Err(tl!("The answer carried two edits at once; nothing was applied.").to_string()),
            (false, Err(()), _) => Err(match target {
                Target::Document => tl!("The answer ended before the document did."),
                Target::Selection => tl!("The answer ended before the passage did."),
            }
            .to_string()),
            (false, Ok(_), None) => Err(tl!("The document changed while the assistant was writing; ask again.").to_string()),
            (false, Ok(markdown), Some(basis)) => match target {
                Target::Document => crate::ai_edit::apply(session, &basis, &markdown).map(|()| Edited::Document),
                Target::Selection => crate::ai_edit::apply_selection(session, &basis, &markdown).map(Edited::Selection),
            },
        };
        // An edit that went in is information; one that was refused is what the reader must not miss.
        let (note, tone) = match &outcome {
            Ok(Edited::Document) => (tl!("Edited the document. Undo brings the original back.").to_string(), ui::NoteTone::Quiet),
            Ok(Edited::Selection(Replaced::Rewritten)) => {
                (tl!("Replaced the selection. Undo brings the original back.").to_string(), ui::NoteTone::Quiet)
            }
            Ok(Edited::Selection(Replaced::Deleted)) => (tl!("Deleted the selection. Undo brings it back.").to_string(), ui::NoteTone::Quiet),
            Err(reason) => (crate::i18n::fmt(tl!("The document was not changed: {reason}"), &[("reason", reason)]), ui::NoteTone::Warning),
        };
        let mut tail = String::new();
        if self.shown == 0 && !reply.before.is_empty() {
            tail.push_str(&reply.before);
        }
        if !reply.after.is_empty() {
            if !tail.is_empty() || self.shown > 0 {
                tail.push_str("\n\n");
            }
            tail.push_str(&reply.after);
        }
        self.panel.push(&tail);
        self.panel.finish(Ok(tail));
        let status = match outcome {
            Ok(Edited::Document) => tl!("The AI edited the document.").to_string(),
            Ok(Edited::Selection(Replaced::Rewritten)) => tl!("The AI replaced the selection.").to_string(),
            Ok(Edited::Selection(Replaced::Deleted)) => tl!("The AI deleted the selection.").to_string(),
            Err(_) => note.clone(),
        };
        self.note(note, tone);
        Some(status)
    }

    /// The app's line about the document under the turn just finished (the answer, or the question
    /// when the answer was only an edit): the panel keeps it out of the conversation and the insert.
    fn note(&mut self, note: String, tone: ui::NoteTone) {
        // `false` only with an empty roll: a finished answer always has its question above it.
        let _under_a_turn = self.panel.set_note(note, tone);
    }

    /// Closes the panel, stopping whatever was running.
    pub fn close(&mut self) {
        self.stop();
        self.open = false;
    }

    fn stop(&mut self) {
        if let Some(stream) = &self.stream {
            stream.cancel();
        }
        self.stream = None;
        self.basis = None;
        self.strip.finish();
        self.panel.stopped();
    }

    /// Hands the panel's request to the shared client, noting the document it was built from. A
    /// retry sends the failed request again byte for byte, so it keeps that request's basis (the
    /// selection it carried), not the document as it is now.
    fn start(&mut self, session: &Session, retry: bool) {
        let Some(lines) = self.panel.take_request() else { return };
        if too_long(&lines) {
            // The policy never cuts the system prompt nor the question: said here, not sent.
            self.panel.finish(Err(tl!("The question is too long to send: shorten it, or select a shorter passage.").to_string()));
            return;
        }
        let read_whole = self.panel.context_info().is_none_or(|info| info.sent >= info.total);
        let basis = match (retry, &self.sent) {
            (true, Some(sent)) => sent.clone(),
            _ => crate::ai_edit::Basis::of(session, read_whole),
        };
        self.sent = Some(basis.clone());
        self.basis = Some(basis);
        self.raw.clear();
        self.shown = 0;
        let connection = match self.ready_connection() {
            Ok(connection) => connection,
            Err(error) => {
                // No connection, no key or no model: all three are fixed in the connections form.
                self.panel.finish_unconfigured(error);
                return;
            }
        };
        let messages = messages(lines);
        self.strip.begin();
        self.stream = Some(ai::Stream::start(connection, messages));
    }

    /// Writes the last answer into the document: at the caret, or over the selection (taking the
    /// look of the text it replaces, as the assistant's own edits do), and as real formatting (the
    /// engine's Markdown paste), in one undo step. Why it failed, if it did. Only
    /// the last turn counts: an answer that was only an edit left no words, and an older answer is
    /// not what the user is looking at.
    fn insert_answer(&mut self, session: &mut Session) -> Result<(), String> {
        let answer = self
            .panel
            .lines()
            .last()
            .filter(|line| line.role == ui::Role::Assistant)
            .map(|line| line.text.trim())
            .filter(|answer| !answer.is_empty())
            .ok_or_else(|| tl!("There is no answer to insert.").to_string())?;
        session
            .run("edit.pasteMarkdown", &serde_json::json!({ "text": answer, "keepLook": !session.sel.is_collapsed() }))
            .map(|_| ())
            .map_err(|error| crate::i18n::fmt(tl!("Could not insert the answer: {error}"), &[("error", &error.to_string())]))
    }

    /// The panel itself, drawn inside the app's right side panel. What it has to say to the status
    /// bar (an answer put in the document, or why it could not be) is returned.
    fn draw(&mut self, ui: &mut egui::Ui, session: &mut Session, first: First, model: &str, ready: bool) -> Option<String> {
        let (context, blocked) = self.context_for(session);
        let mut notice = None;
        let system = self.system_for(session, blocked);
        self.panel.set_policy(policy_for(&system));
        self.panel.set_system(system);
        self.panel.set_context(context);
        let labels = chat_labels(model, ready, session.sel.is_collapsed());
        if self.strip.show(ui, ui::StripLabels { stop: tl!("Stop"), dismiss: tl!("Dismiss") }) == ui::StripAction::Stop {
            self.stop();
        }
        ui.separator();
        match self.panel.show_with(ui, &labels, &chat_texts()) {
            ui::ChatAction::None => {}
            ui::ChatAction::Send => self.start(session, false),
            ui::ChatAction::Retry => self.start(session, true),
            ui::ChatAction::Stop => self.stop(),
            ui::ChatAction::Clear => self.panel.clear(),
            ui::ChatAction::Insert => {
                first(session);
                notice = Some(match self.insert_answer(session) {
                    Ok(()) => tl!("Answer inserted into the document.").to_string(),
                    Err(error) => error,
                });
            }
            ui::ChatAction::Settings => self.settings_open = true,
            ui::ChatAction::Close => self.close(),
        }
        notice
    }

    /// The document as context and why it cannot be rewritten from the chat, if it cannot; made
    /// again only when the document changed (the panel is drawn every frame).
    fn context_for(&mut self, session: &Session) -> (Option<ui::ContextSource>, Option<crate::ai_edit::Blocked>) {
        let key = (session.document_id(), session.rev());
        if let Some((cached, context, blocked)) = &self.context
            && *cached == key
        {
            return (context.clone(), *blocked);
        }
        let context = context_source(session);
        let blocked = crate::ai_edit::blocker(&session.doc).or_else(|| {
            context.as_ref().is_some_and(|source| source.text.chars().count() > CONTEXT_LIMIT).then_some(crate::ai_edit::Blocked::DocumentTooLong)
        });
        self.context = Some((key, context.clone(), blocked));
        (context, blocked)
    }

    /// The system prompt for the document and the selection as they are; made again only when
    /// either changed (the panel is drawn every frame).
    fn system_for(&mut self, session: &Session, blocked: Option<crate::ai_edit::Blocked>) -> String {
        let key = (session.document_id(), session.rev(), session.sel.clone());
        if let Some((cached, system)) = &self.system
            && *cached == key
        {
            return system.clone();
        }
        let system = system_prompt(blocked, crate::ai_edit::passage(session).as_ref());
        self.system = Some((key, system.clone()));
        system
    }

    /// The connections form: the suite's dialog, with this app's store and keychain behind it.
    pub fn settings(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            self.connections.open = false;
            return;
        }
        if !self.connections.open {
            self.connections.set_presets(presets());
            self.connections.open_with(self.connection.as_ref().map(draft_of));
        }
        let labels = form_labels();
        match self.connections.show(ctx, &labels) {
            ui::ConnectionsIntent::None => {}
            ui::ConnectionsIntent::Cancel => {
                self.connections.open = false;
                self.settings_open = false;
            }
            ui::ConnectionsIntent::Save(draft, key) => self.save(draft, key),
            ui::ConnectionsIntent::LoadModels(draft, key) => self.fetch_models(draft, key),
        }
    }

    /// Stores the connection (key in the keychain) and keeps it in use.
    fn save(&mut self, draft: ui::ConnectionDraft, key: String) {
        let connection = connection_of(&draft);
        if self.store == Store::Detached {
            self.connections.failed(DETACHED.to_string());
            return;
        }
        if let Err(error) = ai::set_key(&connection, &key) {
            self.connections.failed(error);
            return;
        }
        match ai::save_all(std::slice::from_ref(&connection)) {
            Ok(()) => {
                self.connection = Some(connection);
                self.panel.clear();
                self.connections.saved();
                self.settings_open = false;
            }
            Err(error) => self.connections.failed(error),
        }
    }

    /// Asks the provider for its model list, on a worker thread. The key in the field is used for
    /// this request only: nothing is saved before Save, so Cancel leaves the saved key as it was.
    fn fetch_models(&mut self, draft: ui::ConnectionDraft, key: String) {
        let connection = connection_of(&draft);
        if self.store == Store::Detached {
            // A blank key field would send the key of the person's keychain.
            self.connections.failed(DETACHED.to_string());
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(ai::list_models(&connection, &key));
        });
        self.models_job = Some(rx);
    }
}

/// The system prompt's head: the same for every turn of the conversation (model-facing text, not UI).
const SYSTEM_PROMPT: &str = "You are a writing assistant inside a word processor: a rich-text \
     editor, not a chat window. Answer in the language of the user's message, briefly, in whole \
     sentences. The document is given to you in Markdown. Markdown you write becomes real \
     formatting in the document (# headings, **bold**, *italic*, - bullet and 1. numbered lists, \
     | pipe | tables). Never tell the user to copy and paste anything.";

/// The one rule about changes (model-facing): the marker lines are the only way the document
/// changes, so the model never has two instructions that compete.
const CHANGES_PROMPT: &str = "How the document changes: only the app changes it, and only when \
     your answer carries the marker lines offered below; an answer without them changes nothing, \
     whatever it says. So never say that you changed, rewrote, edited or fixed the document unless \
     your answer carries those lines: the app tells the user what happened. When the user asks \
     about the document, answer in the chat. When the user asks for new text to add (a paragraph, \
     a title, a list), answer with just that text, in Markdown, without a code block around it \
     and without remarks before or after it: the user puts it into the document with the Insert \
     button.";

/// How the assistant rewrites the whole document (model-facing; the lines are
/// [`crate::ai_edit::OPEN`] and [`crate::ai_edit::CLOSE`]).
const EDIT_PROMPT: &str = "To change the document as a whole (rewrite, reorganize, reformat, \
     shorten, translate, correct or extend it, or keep only part of it): answer with one short \
     sentence saying what you changed, then a line with exactly <document>, then the whole new \
     document in Markdown, then a line with exactly </document>. Do not put those lines in a code \
     block. The app replaces the document with it as real formatting (# and ## headings become \
     Heading 1 and Heading 2, **bold**, *italic*, lists and pipe tables become real ones) and the \
     user can undo it. Write the whole document, not only the changed parts; keep what the user \
     did not ask to change; add no emojis the document did not have.";

/// How the assistant replaces the selected passage (model-facing; the lines are
/// [`crate::ai_edit::SELECTION_OPEN`] and [`crate::ai_edit::SELECTION_CLOSE`]).
const SELECTION_PROMPT: &str = "When the user asks to change the selection, the selected text, \
     or \"this\", change only that passage: answer with one short sentence saying what you \
     changed, then a line with exactly <selection>, then only the new passage in Markdown, then a \
     line with exactly </selection>. Do not put those lines in a code block. The app puts the new \
     passage in place of the selected one, as one undo step, and leaves the rest of the document \
     as it is, so do not repeat the rest of the document. To delete the passage, put nothing \
     between the two lines. The new passage keeps the font, size and color of the selected one.";

/// The system prompt: the one contract about changes, and the edits the chat can make now (the
/// whole document, the selected passage) or why it cannot.
fn system_prompt(blocked: Option<crate::ai_edit::Blocked>, passage: Option<&crate::ai_edit::Passage>) -> String {
    let mut prompt = format!("{SYSTEM_PROMPT} {CHANGES_PROMPT}");
    match blocked {
        None => {
            prompt.push(' ');
            prompt.push_str(EDIT_PROMPT);
        }
        Some(blocked) => prompt.push_str(&format!(
            " You cannot change this document as a whole from the chat: {}. When asked to change \
             the whole document, say so in one sentence and give the new text in the chat for the \
             user to insert.",
            blocked.for_model()
        )),
    }
    let Some(passage) = passage else { return prompt };
    if !passage.markdown.is_empty() {
        prompt.push_str(&format!(
            "\n\nThe user has selected this passage of the document (in Markdown, between the lines \
             of three quotes):\n\"\"\"\n{}\n\"\"\"\n",
            passage.markdown.trim_end()
        ));
    } else {
        prompt.push_str("\n\nThe user has selected a passage of the document.\n");
    }
    match passage.blocked {
        None => {
            prompt.push_str(SELECTION_PROMPT);
            if blocked.is_none() {
                prompt.push_str(" While a passage is selected, use <document> only when the user asks to change the whole document.");
            }
        }
        Some(reason) => prompt.push_str(&format!(
            "You cannot replace the selected passage from the chat: {}. When asked to change it, \
             say so in one sentence and give the new text in the chat for the user to insert.",
            reason.for_model()
        )),
    }
    prompt
}

/// The panel's policy for a request whose system prompt is `system`. The panel's budget leaves the
/// system prompt out, and here it carries the selected passage (up to
/// [`crate::ai_edit::SELECTION_LIMIT`]): the turns and the document share what it leaves, so the
/// whole request stays within [`BUDGET_CHARS`].
fn policy_for(system: &str) -> ui::WindowPolicy {
    ui::WindowPolicy { turns: ui::Turns::LastN(TURNS), total_budget_chars: BUDGET_CHARS.saturating_sub(system.chars().count()) }
}

/// Whether the parts of a request the policy never cuts, the system prompt (the first line) and
/// the question (the last), are over the budget by themselves.
fn too_long(lines: &[ui::Line]) -> bool {
    let fixed = match lines {
        [] => 0,
        [only] => only.text.chars().count(),
        [first, .., last] => first.text.chars().count() + last.text.chars().count(),
    };
    fixed > BUDGET_CHARS
}

/// The document as the panel's context: the head of the body as Markdown, within the budget.
fn context_source(session: &Session) -> Option<ui::ContextSource> {
    let text = crate::ai_edit::markdown_of(&session.doc);
    if text.trim().is_empty() {
        return None;
    }
    Some(ui::ContextSource::new(ui::ContextKind::Document, tl!("the document"), text, CONTEXT_LIMIT, ui::Side::Head))
}

/// What stands in the request for a turn of the assistant that left no words in the roll.
const SILENT_TURN: &str = "(No words in this turn: the answer was only an edit, which the app handled, \
     or the request failed. The document sent with this request is its current text.)";

/// The request as the provider gets it. A question whose answer left no words (an answer that was
/// only an edit, or a failed request) is already followed by [`SILENT_TURN`] in the panel's
/// request (`ChatPanel::set_silent_turn`): the roles alternate as chat templates want.
fn messages(lines: Vec<ui::Line>) -> Vec<ai::Msg> {
    lines
        .into_iter()
        .map(|line| match line.role {
            ui::Role::System => ai::Msg::System(line.text),
            ui::Role::User => ai::Msg::User(line.text),
            ui::Role::Assistant => ai::Msg::Assistant(line.text),
        })
        .collect()
}

/// The panel's sentences for a failed request, in the app's language.
fn chat_texts() -> ui::ChatTexts<'static> {
    ui::ChatTexts {
        key_refused: tl!("The provider refused the API key."),
        not_found: tl!("The provider did not find the model or the address."),
        rate_limited: tl!("The provider's limit was reached. Wait a moment and retry."),
        unavailable: tl!("The provider is unavailable right now. Retry in a moment."),
        timeout: tl!("The provider took too long to answer."),
        network: tl!("Could not reach the provider. Check the address and the network."),
        provider_failed: tl!("The provider answered with an error."),
        details: tl!("Details"),
    }
}

/// The chat labels, in the app's language.
///
/// The insert button says what it will do: replace the selection, or insert at the cursor.
fn chat_labels<'a>(model: &'a str, ready: bool, caret_only: bool) -> ui::ChatLabels<'a> {
    ui::ChatLabels {
        title: tl!("AI assistant"),
        not_configured: if ready { "" } else { tl!("Configure a connection first.") },
        configure: tl!("AI connections"),
        settings: tl!("Settings"),
        clear: tl!("Clear"),
        close: tl!("Close"),
        send: tl!("Send"),
        stop: tl!("Stop"),
        insert: if caret_only { tl!("Insert at cursor") } else { tl!("Replace selection") },
        retry: tl!("Retry"),
        dismiss: tl!("Dismiss"),
        empty: tl!("Ask about the document, or ask to change it."),
        input_hint: tl!("Write to the assistant."),
        chip: &chip,
        model,
        suggestions: &[],
        to_end: tl!("To the end"),
    }
}

/// The context chip: what actually goes to the model.
fn chip(info: &ui::ContextInfo) -> String {
    crate::i18n::fmt(
        tl!("reading: {label} · {sent} of {total} chars · {kept} of {turns} turns"),
        &[
            ("label", &info.label),
            ("sent", &info.sent.to_string()),
            ("total", &info.total.to_string()),
            ("kept", &info.kept.to_string()),
            ("turns", &info.turns.to_string()),
        ],
    )
}

fn form_labels<'a>() -> ui::ConnectionsLabels<'a> {
    ui::ConnectionsLabels {
        title: tl!("AI connections"),
        provider: tl!("Provider"),
        base_url: tl!("Base URL"),
        model: tl!("Model"),
        api_key: tl!("API key"),
        list_models: tl!("Fetch models"),
        save: tl!("Save"),
        cancel: tl!("Cancel"),
        hint_url: tl!("Empty uses the provider's own address."),
        hint_key: tl!("The key stays in the operating system's keychain."),
        close: tl!("Close"),
        needs_key: tl!("Paste the API key first: this provider asks for one."),
        needs_url: tl!("Choose a provider or type its address first."),
        needs_model: tl!("Choose a model first (Fetch models lists them)."),
    }
}

fn presets() -> Vec<ui::Preset> {
    ai::PROVIDERS
        .iter()
        .map(|provider| ui::Preset { id: provider.id.to_owned(), label: provider.label.to_owned(), base_url: provider.base_url.to_owned() })
        .collect()
}

fn draft_of(connection: &ai::Connection) -> ui::ConnectionDraft {
    ui::ConnectionDraft { provider: connection.provider.clone(), base_url: connection.base_url.clone(), model: connection.model.clone() }
}

fn connection_of(draft: &ui::ConnectionDraft) -> ai::Connection {
    let provider = ai::provider(&draft.provider);
    let label = provider.map(|preset| preset.label).unwrap_or(draft.provider.as_str());
    ai::Connection {
        id: ai::APP.id.to_lowercase(),
        provider: draft.provider.clone(),
        label: label.to_string(),
        base_url: draft.base_url.clone(),
        model: draft.model.clone(),
    }
}

/// The AI panel beside the document. Drawn from the app's layout, before the page.
pub fn panel(app: &mut WordApp, ui: &mut egui::Ui) {
    if !app.ai.open {
        return;
    }
    app.ai.load();
    let WordApp { ai, session, field_drafts, .. } = app;
    let model = ai.model().to_string();
    let ready = ai.ready();
    let mut notice = None;
    egui::Panel::right("ai-chat").resizable(true).default_size(360.0).max_size(560.0).show(ui, |ui| {
        ai.artifact.controls(ui);
        notice = ai.draw(ui, session, &mut |s| field_drafts.give_before(s), &model, ready);
    });
    if let Some(notice) = notice {
        app.status(notice);
    }
}

/// The connections dialog (a modal over the window), the artifact dialog and the requests in
/// flight: drawn where the other dialogs are.
pub fn show(app: &mut WordApp, ctx: &egui::Context) {
    let notices = {
        let WordApp { ai, session, field_drafts, .. } = app;
        let first: First = &mut |s| field_drafts.give_before(s);
        [ai.poll(session, first), ai.artifact.poll(session, first)]
    };
    for notice in notices.into_iter().flatten() {
        app.status(notice);
    }
    let WordApp { ai, session, .. } = app;
    let connection = ai.ready_connection();
    ai.artifact.dialog(session, connection, ctx);
    ai.settings(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    fn app() -> WordApp {
        WordApp::new(localwriter_engine::Session::new(localwriter_engine::sample::sample_document()), crate::Services::default())
    }

    thread_local! {
        /// How many times this thread read the user's connections store (the kittest harness
        /// draws on the test's own thread).
        pub(super) static STORE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// `cargo test` never reads the user's AI connections: the whole shell with the panel open,
    /// opened as the ribbon does (no stub) and as the visual QA does (a stub), draws without
    /// touching the store, so a screenshot can't show the user's provider or model.
    #[test]
    fn the_tests_never_read_the_users_connections() {
        STORE_READS.with(|reads| reads.set(0));
        let mut plain = app();
        plain.run("ui.ai", json!({"value": true})).expect("open the panel");
        let mut seeded = app();
        seeded.ai.open = true;
        seeded.ai.seed_for_visual_qa();
        for a in [plain, seeded] {
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1100.0, 760.0)).build_ui_state(
                |ui, app: &mut WordApp| {
                    let ctx = ui.ctx().clone();
                    app.logic(&ctx);
                    app.ui(ui);
                },
                a,
            );
            h.run_steps(4);
        }
        assert_eq!(STORE_READS.with(std::cell::Cell::get), 0, "a test read the user's AI connections");
    }

    /// The user's store is read in one place only (`AiState::load`, which the test above counts):
    /// a second direct read outside the tests would slip past the counter.
    #[test]
    fn the_store_is_read_in_one_place() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        assert_eq!(production_count(&src, "load_all("), 1, "the store is read only by AiState::load");
    }

    /// How many times `needle` appears in the crate's sources outside the tests: test files
    /// (`tests.rs`, `*_tests.rs`, `tests/`) are skipped and each file is cut at its `mod tests`.
    fn production_count(dir: &std::path::Path, needle: &str) -> usize {
        let mut count = 0;
        for entry in std::fs::read_dir(dir).expect("the source folder").flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string();
            if path.is_dir() {
                if name != "tests" {
                    count += production_count(&path, needle);
                }
            } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
                let text = std::fs::read_to_string(&path).expect("a source file").replace("\r\n", "\n");
                let production = text.find("#[cfg(test)]\nmod tests").map_or(text.as_str(), |at| &text[..at]);
                count += production.matches(needle).count();
            }
        }
        count
    }

    /// Home ? AI is a UI command: no value toggles the panel, `value` opens or closes it, and a
    /// value of another type is refused.
    #[test]
    fn the_panel_is_a_ui_command() {
        let mut a = app();
        assert!(!a.ai.open, "the panel starts closed");
        assert_eq!(a.run("ui.ai", json!({})).unwrap(), json!({"open": true}), "no value opens it");
        assert!(a.ai.open);
        assert_eq!(a.run("ui.ai", json!({})).unwrap(), json!({"open": false}), "and toggles it shut");
        assert_eq!(a.run("ui.ai", json!({"value": true})).unwrap(), json!({"open": true}));
        assert_eq!(a.run("ui.ai", json!({"value": false})).unwrap(), json!({"open": false}));
        for junk in [json!({"value": "yes"}), json!({"value": 1}), json!({"value": null}), json!({"value": [true]})] {
            assert!(a.run("ui.ai", junk).is_err());
        }
        assert!(!a.ai.open, "a rejected value leaves the panel as it was");
    }

    /// The document travels as the panel's context, with a budget and the head as the side.
    #[test]
    fn the_document_is_the_panels_context() {
        let a = app();
        let context = context_source(&a.session).expect("the sample document");
        assert!(!context.text.trim().is_empty());
        assert_eq!(context.budget_chars, CONTEXT_LIMIT);
        assert_eq!(context.side, ui::Side::Head);
    }

    /// The policy the panel asks for: the last 8 turns and one budget for everything that leaves.
    #[test]
    fn the_panel_keeps_the_last_turns_within_the_budget() {
        let a = app();
        let policy = a.ai.panel.policy();
        assert_eq!(policy.turns, ui::Turns::LastN(8));
        assert_eq!(policy.total_budget_chars, BUDGET_CHARS);
    }

    /// The selected passage travels in the system prompt, which the panel's budget leaves out: the
    /// turns and the document get only what it leaves, so the whole request (system prompt,
    /// selection, turns, document, question) stays within the budget.
    #[test]
    fn the_selected_passage_counts_in_the_request_budget() {
        let mut a = writer(&"word ".repeat(3_800));
        a.run("select.all", json!({})).expect("select all");
        let passage = crate::ai_edit::passage(&a.session).expect("a passage");
        assert!(passage.blocked.is_none() && passage.markdown.chars().count() > 15_000, "a long passage the chat still sends");
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1100.0, 760.0))
            .build_ui_state(|ui, app: &mut WordApp| crate::ai_ui::panel(app, ui), a);
        h.run_steps(2);
        let ai = &mut h.state_mut().ai;
        for n in 0..4 {
            assert!(ai.panel.ask(format!("Question {n}")));
            let _request = ai.panel.take_request();
            ai.panel.finish(Ok(format!("Answer {n} {}", "long answer ".repeat(2_400))));
        }
        assert!(ai.panel.ask("And now?"));
        let lines = ai.panel.take_request().expect("a request");
        let system = lines.first().map(|line| line.text.clone()).unwrap_or_default();
        assert!(system.contains("word word"), "the passage is in the system prompt");
        let sent: usize = lines.iter().map(|line| line.text.chars().count()).sum();
        // The document's line starts with its label ("the document") and a blank line.
        assert!(sent <= BUDGET_CHARS + 16, "{sent} characters sent, budget {BUDGET_CHARS}");
        let info = ai.panel.context_info().expect("the chip's numbers");
        assert!(info.truncated(), "the document is what shrinks: {info:?}");
    }

    /// A question that is over the budget by itself (with the system prompt, which carries the
    /// selection) is not sent: the panel says why, in a sentence of the app's.
    #[test]
    fn a_question_over_the_budget_is_refused_with_a_clear_message() {
        let mut a = writer(&"word ".repeat(3_800));
        a.ai.use_connection(None);
        a.run("select.all", json!({})).expect("select all");
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1100.0, 760.0))
            .build_ui_state(|ui, app: &mut WordApp| crate::ai_ui::panel(app, ui), a);
        h.run_steps(2);
        {
            let WordApp { ai, session, .. } = h.state_mut();
            // Under the budget alone; over it with the system prompt, which carries the passage.
            assert!(ai.panel.ask("q ".repeat((BUDGET_CHARS - 10_000) / 2)));
            ai.start(session, false);
            assert!(ai.stream.is_none(), "nothing left the machine");
        }
        h.run_steps(3);
        h.get_by_label_contains("The question is too long to send");
        assert!(h.query_by_label_contains("Configure a connection first.").is_none(), "refused before the connection is even looked at");
    }

    /// A reply as long as the panel is tall must not push the composer out of the window: the roll
    /// scrolls, sticks to the newest message, and the composer and its buttons stay below it.
    #[test]
    fn a_long_reply_scrolls_above_the_composer() {
        let long: String =
            (1..=120).map(|n| format!("Paragraph {n} of a long answer that wraps over more than one line of the panel.\n\n")).collect();
        for height in [900.0, 640.0] {
            let mut a = app();
            a.ai.open = true;
            a.ai.seed_for_visual_qa();
            // A real exchange, so the chip above the composer is there too.
            a.ai.panel.set_context(context_source(&a.session));
            assert!(a.ai.panel.ask("Write a long answer"));
            let _request = a.ai.panel.take_request();
            a.ai.panel.finish(Ok(format!("{long}THE-LAST-LINE")));
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1100.0, height)).build_ui_state(
                |ui, app: &mut WordApp| {
                    let ctx = ui.ctx().clone();
                    app.logic(&ctx);
                    app.ui(ui);
                },
                a,
            );
            h.run_steps(8);
            assert!(h.query_by_label_contains("To the end").is_none(), "{height}: at the end of the roll the way down is not offered");
            // A question of four lines grows the composer to its tallest.
            h.get_by_role(egui::accesskit::Role::MultilineTextInput).click();
            h.run_steps(2);
            for line in ["one", "two", "three", "four"] {
                h.get_by_role(egui::accesskit::Role::MultilineTextInput).type_text(line);
                h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Enter);
                h.run_steps(2);
            }
            h.run_steps(4);
            // The reader scrolls up: the way down appears under the roll and the composer stays put.
            let roll = h.get_by_label_contains("THE-LAST-LINE").rect();
            h.event(egui::Event::PointerMoved(egui::pos2(roll.center().x, roll.max.y - 40.0)));
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 300.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: egui::Modifiers::NONE,
            });
            h.run_steps(6);
            h.get_by_label_contains("To the end");
            let window = h.ctx.content_rect();
            let composer = h.get_by_role(egui::accesskit::Role::MultilineTextInput).rect();
            let send = h.get_by_label("Send").rect();
            assert!(
                composer.max.y <= window.max.y && send.max.y <= window.max.y,
                "{height}: the composer {composer:?} and Send {send:?} stay in the window"
            );
            // The way down brings the newest line back above the composer.
            h.get_by_label_contains("To the end").click();
            h.run_steps(6);
            assert!(h.query_by_label_contains("To the end").is_none(), "{height}: back at the end, the way down goes away");
            let composer = h.get_by_role(egui::accesskit::Role::MultilineTextInput).rect();
            let last = h.get_by_label_contains("THE-LAST-LINE").rect();
            assert!(
                last.max.y <= composer.min.y + 0.5,
                "{height}: the newest line ({last:?}) is seen above the composer ({composer:?}), not behind it"
            );
        }
    }

    /// The system prompt tells the model the output goes into a rich-text editor and that Markdown
    /// there becomes formatting; it gives the edit contract only when the document can take it.
    #[test]
    fn the_system_prompt_says_the_output_goes_into_a_rich_text_editor() {
        assert!(SYSTEM_PROMPT.contains("rich-text"));
        assert!(SYSTEM_PROMPT.contains("Markdown"));
        let open = system_prompt(None, None);
        assert!(open.contains(crate::ai_edit::OPEN) && open.contains(crate::ai_edit::CLOSE), "{open}");
        let blocked = system_prompt(Some(crate::ai_edit::Blocked::DocumentObjects), None);
        assert!(!blocked.contains(crate::ai_edit::OPEN) && blocked.contains("never say") && blocked.contains("pictures"), "{blocked}");
        let passage = crate::ai_edit::Passage { markdown: String::new(), blocked: Some(crate::ai_edit::Blocked::SelectionTooLong) };
        let too_long = system_prompt(None, Some(&passage));
        assert!(!too_long.contains(crate::ai_edit::SELECTION_OPEN) && too_long.contains("cannot replace the selected passage"), "{too_long}");
    }

    /// The report's case, through the panel: asked to reformat, the model answers with a sentence
    /// and the new document between the lines. The document gets real headings, bold and a table
    /// (no `#`, `**` or `|` typed in), the roll shows the sentence and a line about the edit (not
    /// the Markdown), the status bar says so, and Undo restores the original in one step.
    #[test]
    fn an_edit_in_the_answer_becomes_the_document_and_undo_restores_it() {
        let mut a = WordApp::new(
            localwriter_engine::Session::new(localwriter_doc::Document::from_text(
                "old notes
new item one
new item two",
            )),
            crate::Services::default(),
        );
        a.ai.open = true;
        a.ai.seed_for_visual_qa();
        let original = a.session.doc.plain_text(localwriter_doc::StoryRef::Body);
        let (context, blocked) = a.ai.context_for(&a.session);
        assert!(blocked.is_none(), "a plain document can be edited from the chat");
        a.ai.panel.set_context(context);
        assert!(a.ai.panel.ask("Keep only the new items, organized and formatted, with headings and bold"));
        let _request = a.ai.panel.take_request();
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        let depth = a.session.undo_depth();
        let answer = "I kept only the new items and organized them.
<document>
# New items

## List

- **One**: the first
- **Two**: the second

| Item | State |
|---|---|
| One | new |
</document>";
        let WordApp { ai, session, .. } = &mut a;
        let notice = ai.finish(session, Some(basis), answer.to_string());
        assert_eq!(notice.as_deref(), Some("The AI edited the document."));
        let text = a.session.doc.plain_text(localwriter_doc::StoryRef::Body);
        assert!(!text.contains("old notes"), "{text:?}");
        for literal in ["#", "**", "|", "<document>"] {
            assert!(!text.contains(literal), "{literal} typed into {text:?}");
        }
        let styles: Vec<String> = a.session.doc.body.iter().filter_map(|b| b.as_para()).filter_map(|p| p.props.style.clone()).collect();
        assert!(styles.iter().any(|s| s == "Heading1") && styles.iter().any(|s| s == "Heading2"), "{styles:?}");
        assert!(a.session.doc.body.iter().any(|b| matches!(b.as_ref(), localwriter_doc::Block::Table(_))), "a real table");
        let roll = a.ai.panel.last_answer().unwrap_or_default().to_string();
        assert!(roll.starts_with("I kept only the new items") && !roll.contains("Edited the document"), "{roll:?}");
        assert!(!roll.contains("<document>") && !roll.contains("# New items"), "{roll:?}");
        assert_eq!(a.ai.panel.note(), Some(("Edited the document. Undo brings the original back.", ui::NoteTone::Quiet)));
        assert_eq!(a.session.undo_depth(), depth + 1, "one undo step");
        a.run("edit.undo", json!({})).expect("undo");
        assert_eq!(a.session.doc.plain_text(localwriter_doc::StoryRef::Body), original);
    }

    /// An answer cut before the closing line, or built from a document that changed since, leaves
    /// the document alone and says why in the roll.
    #[test]
    fn a_cut_or_stale_edit_leaves_the_document_alone() {
        let mut a = WordApp::new(localwriter_engine::Session::new(localwriter_doc::Document::from_text("keep me")), crate::Services::default());
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        let WordApp { ai, session, .. } = &mut a;
        let notice = ai.finish(
            session,
            Some(basis.clone()),
            "Done.
<document>
# Half"
                .to_string(),
        );
        assert!(notice.is_some_and(|n| n.contains("not changed")));
        assert_eq!(a.session.doc.plain_text(localwriter_doc::StoryRef::Body), "keep me");
        a.run("text.insert", json!({"text": "x"})).expect("type");
        let text = a.session.doc.plain_text(localwriter_doc::StoryRef::Body);
        let WordApp { ai, session, .. } = &mut a;
        ai.finish(
            session,
            Some(basis),
            "Done.
<document>
# New
</document>"
                .to_string(),
        );
        assert_eq!(a.session.doc.plain_text(localwriter_doc::StoryRef::Body), text);
        assert!(a.ai.panel.note().is_some_and(|(note, tone)| note.contains("not changed") && tone == ui::NoteTone::Warning));
    }

    /// The insert button puts the last answer into the document as formatting (a real table, bold
    /// runs), over the selection when there is one, and Undo takes it back in one step.
    #[test]
    fn the_insert_button_puts_the_answer_in_as_formatting_in_one_undo_step() {
        let mut a =
            WordApp::new(localwriter_engine::Session::new(localwriter_doc::Document::from_text("Hello OLD world")), crate::Services::default());
        a.ai.open = true;
        a.ai.seed_for_visual_qa();
        a.ai.panel.push_answer("## Stock\n\n| Item | Qty |\n|---|---|\n| Apple | **3** |\n");
        a.run("select.text", json!({"text": "OLD"})).expect("select");
        let before = a.session.undo_depth();
        let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1100.0, 760.0)).build_ui_state(
            |ui, app: &mut WordApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            a,
        );
        h.run_steps(4);
        h.get_by_label("Replace selection").click();
        h.run_steps(4);
        let session = &h.state().session;
        let text = session.doc.plain_text(localwriter_doc::StoryRef::Body);
        assert!(!text.contains("OLD") && !text.contains('|') && !text.contains("**") && !text.contains("##"), "{text:?}");
        assert!(session.doc.body.iter().any(|b| matches!(b.as_ref(), localwriter_doc::Block::Table(_))), "a real table");
        assert_eq!(session.undo_depth(), before + 1, "one undo step");
    }

    /// The answer put in with a description still in its field: the picture has it, though the answer moves the picture.
    #[test]
    fn an_answer_put_in_waits_for_what_is_typed() {
        let mut a = writer("Hello");
        let at = localwriter_doc::Pos::body(0, 5);
        let shape = localwriter_doc::para::InlineObject::Image {
            media: String::new(),
            w: 80.0,
            h: 40.0,
            alt: String::new(),
            float: Default::default(),
            crop: [0.0; 4],
            ole: None,
        };
        a.session.doc.insert_object(&at, shape, &Default::default()).unwrap();
        a.session.touch();
        a.ai.panel.push_answer("One more\n\n");
        a.run("caret.docStart", json!({})).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1100.0, 760.0))
            .build_ui_state(|ui, app: &mut WordApp| crate::ai_ui::panel(app, ui), a);
        h.run_steps(2);
        h.state_mut().type_for_test(crate::field_drafts::Place::Object(at), "A box");
        h.get_by_label("Insert at cursor").click();
        h.run_steps(2);
        let app = h.state();
        assert!(body(app).contains("One more"), "{}", body(app));
        assert!(serde_json::to_string(&app.session.doc).unwrap().contains("A box"), "{:?}", app.status_msg);
    }

    fn writer(text: &str) -> WordApp {
        let mut a = WordApp::new(localwriter_engine::Session::new(localwriter_doc::Document::from_text(text)), crate::Services::default());
        a.ai.open = true;
        a.ai.seed_for_visual_qa();
        a
    }

    fn body(a: &WordApp) -> String {
        a.session.doc.plain_text(localwriter_doc::StoryRef::Body)
    }

    /// Asks `question` through the panel after a frame of it, and returns what the request's
    /// system lines tell the model (no request leaves: the test takes it).
    fn system_sent(a: WordApp, question: &str) -> String {
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1100.0, 760.0))
            .build_ui_state(|ui, app: &mut WordApp| crate::ai_ui::panel(app, ui), a);
        h.run_steps(2);
        let ai = &mut h.state_mut().ai;
        assert!(ai.panel.ask(question));
        let lines = ai.panel.take_request().expect("a request");
        lines.into_iter().filter(|line| line.role == ui::Role::System).map(|line| line.text).collect::<Vec<_>>().join("\n")
    }

    /// The report's first case: the model says it rewrote the document but sends no edit. The
    /// document stays as it was and the app itself says so under the answer.
    #[test]
    fn an_answer_without_an_edit_says_the_document_was_not_changed() {
        let mut a = writer("keep me");
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        assert!(a.ai.panel.ask("Rewrite the document"));
        let _request = a.ai.panel.take_request();
        let WordApp { ai, session, .. } = &mut a;
        let notice = ai.finish(session, Some(basis), "I rewrote the document for you.".to_string());
        assert_eq!(notice, None, "nothing for the status bar: nothing happened");
        assert_eq!(body(&a), "keep me");
        let roll = a.ai.panel.last_answer().unwrap_or_default().to_string();
        assert_eq!(roll, "I rewrote the document for you.", "the answer is the model's words alone");
        assert_eq!(a.ai.panel.note(), Some(("The document was not changed.", ui::NoteTone::Quiet)));
        // Insert puts the assistant's words in, never the app's own line.
        a.run("caret.docEnd", json!({})).expect("caret");
        let WordApp { ai, session, .. } = &mut a;
        ai.insert_answer(session).expect("inserted");
        let text = body(&a);
        assert!(text.contains("I rewrote the document for you.") && !text.contains("was not changed"), "{text:?}");
    }

    /// When the chat could not edit the document, the line under the answer says why.
    #[test]
    fn an_answer_when_editing_was_blocked_says_why() {
        let mut a = writer("long");
        let basis = crate::ai_edit::Basis::of(&a.session, false);
        assert!(a.ai.panel.ask("Shorten it"));
        let _request = a.ai.panel.take_request();
        let WordApp { ai, session, .. } = &mut a;
        ai.finish(session, Some(basis), "Here is a shorter version: long.".to_string());
        assert_eq!(
            a.ai.panel.note(),
            Some(("The document was not changed: The document is too long: the assistant read only its beginning.", ui::NoteTone::Warning))
        );
    }

    /// With no connection, the failure offers the connections form under its reason, by the name of
    /// what it opens (the header's Settings is another button and keeps its name), and opens it.
    #[test]
    fn without_a_connection_the_failure_opens_the_connections_form() {
        use egui_kittest::kittest::Queryable;
        let mut a = WordApp::new(localwriter_engine::Session::new(localwriter_doc::Document::from_text("keep me")), crate::Services::default());
        a.ai.open = true;
        a.ai.use_connection(None);
        assert!(a.ai.panel.ask("Summarize"));
        let WordApp { ai, session, .. } = &mut a;
        ai.start(session, false);
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1100.0, 760.0))
            .build_ui_state(|ui, app: &mut WordApp| crate::ai_ui::panel(app, ui), a);
        h.run_steps(3);
        assert!(!h.state().ai.settings_open);
        let reason = h.get_by_label("Configure a connection first.").rect();
        let below: Vec<_> = h.get_all_by_label("AI connections").filter(|button| button.rect().min.y >= reason.max.y).collect();
        assert_eq!(below.len(), 1, "one AI connections button in the failure, under its reason");
        below[0].click();
        h.run_steps(3);
        assert!(h.state().ai.settings_open, "the failure's button opens the connections form");
    }

    /// The app's line about the document is drawn under the answer, and the next question sends the
    /// earlier answer as the model wrote it: the line never goes back to the model.
    #[test]
    fn the_apps_line_is_drawn_under_the_answer_and_never_sent_to_the_model() {
        let mut a = WordApp::new(localwriter_engine::Session::new(localwriter_doc::Document::from_text("keep me")), crate::Services::default());
        a.ai.open = true;
        // No connection: nothing is sent, and neither the store nor the keychain is read.
        a.ai.use_connection(None);
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        assert!(a.ai.panel.ask("Rewrite the document"));
        let _request = a.ai.panel.take_request();
        let WordApp { ai, session, .. } = &mut a;
        ai.finish(session, Some(basis), "I rewrote the document for you.".to_string());
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1100.0, 760.0))
            .build_ui_state(|ui, app: &mut WordApp| crate::ai_ui::panel(app, ui), a);
        h.run_steps(3);
        let answer = h.get_by_label("I rewrote the document for you.").rect();
        let note = h.get_by_label("The document was not changed.").rect();
        assert!(note.min.y >= answer.max.y, "the line is under the answer: {note:?} vs {answer:?}");

        let ai = &mut h.state_mut().ai;
        assert!(ai.panel.ask("Then shorten it"));
        let lines = ai.panel.take_request().expect("a request");
        let answers: Vec<&str> = lines.iter().filter(|line| line.role == ui::Role::Assistant).map(|line| line.text.as_str()).collect();
        assert_eq!(answers, ["I rewrote the document for you."], "the earlier answer as the model wrote it");
        assert!(!lines.iter().any(|line| line.text.contains("The document was not changed")), "the app's line never reaches the model");
    }

    /// An answer that was only an edit leaves no words in the roll; the next request still goes out
    /// with the roles alternating, the gap filled by the app's stand-in and never by its note.
    #[test]
    fn a_question_after_an_edit_only_answer_keeps_the_roles_alternating() {
        let mut a = writer(PARAGRAPHS);
        a.run("select.text", json!({"text": "OLD words"})).expect("select");
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        assert!(a.ai.panel.ask("Rewrite the selected passage"));
        let _request = a.ai.panel.take_request();
        let WordApp { ai, session, .. } = &mut a;
        ai.finish(session, Some(basis), "<selection>\nNEW words\n</selection>".to_string());
        assert_eq!(body(&a), "First paragraph stays.\nSecond paragraph has NEW words in it.\nThird paragraph stays.");
        assert!(a.ai.panel.ask("Now shorten it"));
        let sent = super::messages(a.ai.panel.take_request().expect("a request"));
        let turns: Vec<&ai::Msg> = sent.iter().filter(|message| !matches!(message, ai::Msg::System(_))).collect();
        assert!(
            matches!(turns.as_slice(), [.., ai::Msg::User(first), ai::Msg::Assistant(gap), ai::Msg::User(second)]
                if first == "Rewrite the selected passage" && gap == super::SILENT_TURN && second == "Now shorten it"),
            "{turns:?}"
        );
        assert!(!sent.iter().any(|message| matches!(message, ai::Msg::System(text) | ai::Msg::User(text) | ai::Msg::Assistant(text) if text.contains("Replaced the selection"))));
    }

    const PARAGRAPHS: &str = "First paragraph stays.\nSecond paragraph has OLD words in it.\nThird paragraph stays.";

    /// The report's second case: with a passage selected, the answer carries only the new passage
    /// and the app puts it in place of the selection, in one undo step, leaving the rest alone.
    #[test]
    fn a_selection_edit_replaces_only_the_selection_in_one_undo_step() {
        let mut a = writer(PARAGRAPHS);
        a.run("select.text", json!({"text": "OLD words"})).expect("select");
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        assert!(a.ai.panel.ask("Rewrite the selected passage"));
        let _request = a.ai.panel.take_request();
        let depth = a.session.undo_depth();
        let WordApp { ai, session, .. } = &mut a;
        let notice = ai.finish(session, Some(basis), "I rewrote the passage.\n<selection>\nNEW **bold** words\n</selection>".to_string());
        assert_eq!(notice.as_deref(), Some("The AI replaced the selection."));
        assert_eq!(body(&a), "First paragraph stays.\nSecond paragraph has NEW bold words in it.\nThird paragraph stays.");
        let bold = a.session.doc.body.iter().filter_map(|b| b.as_para()).any(|p| {
            let mut at = 0;
            p.runs.iter().any(|run| {
                let text = p.text.get(at..at + run.len).unwrap_or_default();
                at += run.len;
                text == "bold" && run.props.bold == Some(true)
            })
        });
        assert!(bold, "a bold run");
        let roll = a.ai.panel.last_answer().unwrap_or_default().to_string();
        assert!(roll.starts_with("I rewrote the passage.") && !roll.contains("Replaced the selection"), "{roll:?}");
        assert_eq!(a.ai.panel.note(), Some(("Replaced the selection. Undo brings the original back.", ui::NoteTone::Quiet)));
        assert!(!roll.contains("<selection>") && !roll.contains("NEW **bold**"), "{roll:?}");
        assert_eq!(a.session.undo_depth(), depth + 1, "one undo step");
        a.run("edit.undo", json!({})).expect("undo");
        assert_eq!(body(&a), PARAGRAPHS);
    }

    /// "Delete this": the answer's passage is empty, so the selection goes, the app says so under
    /// the answer and in the status bar, and Undo brings it back in one step. An answer without the
    /// closing line is still refused.
    #[test]
    fn an_empty_selection_edit_deletes_the_passage() {
        let mut a = writer(PARAGRAPHS);
        a.run("select.text", json!({"text": "OLD "})).expect("select");
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        assert!(a.ai.panel.ask("Delete this"));
        let _request = a.ai.panel.take_request();
        let depth = a.session.undo_depth();
        let WordApp { ai, session, .. } = &mut a;
        let notice = ai.finish(session, Some(basis.clone()), "Deleted.\n<selection>\n</selection>".to_string());
        assert_eq!(notice.as_deref(), Some("The AI deleted the selection."));
        assert_eq!(body(&a), "First paragraph stays.\nSecond paragraph has words in it.\nThird paragraph stays.");
        assert_eq!(a.ai.panel.note(), Some(("Deleted the selection. Undo brings it back.", ui::NoteTone::Quiet)));
        assert_eq!(a.session.undo_depth(), depth + 1, "one undo step");
        a.run("edit.undo", json!({})).expect("undo");
        assert_eq!(body(&a), PARAGRAPHS);

        a.run("select.text", json!({"text": "OLD "})).expect("select again");
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        let WordApp { ai, session, .. } = &mut a;
        let notice = ai.finish(session, Some(basis), "Deleted.\n<selection>\n".to_string());
        assert!(notice.is_some_and(|n| n.contains("not changed")), "a cut answer is still refused");
        assert_eq!(body(&a), PARAGRAPHS);
    }

    /// A selection moved or dropped while the assistant was writing: nothing is replaced and the
    /// roll says why.
    #[test]
    fn a_selection_edit_after_the_selection_changed_applies_nothing() {
        let mut a = writer(PARAGRAPHS);
        a.run("select.text", json!({"text": "OLD words"})).expect("select");
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        a.run("select.text", json!({"text": "Third"})).expect("another selection");
        let WordApp { ai, session, .. } = &mut a;
        let notice = ai.finish(session, Some(basis), "Done.\n<selection>\nNEW\n</selection>".to_string());
        assert_eq!(body(&a), PARAGRAPHS);
        assert!(notice.is_some_and(|n| n.contains("selection changed")));
        let (note, tone) = a.ai.panel.note().unwrap_or_default();
        assert!(note.contains("not changed") && note.contains("selection changed") && tone == ui::NoteTone::Warning, "{note:?}");
    }

    /// An answer for a selection when nothing was selected replaces nothing.
    #[test]
    fn a_selection_edit_without_a_selection_applies_nothing() {
        let mut a = writer(PARAGRAPHS);
        let basis = crate::ai_edit::Basis::of(&a.session, true);
        assert!(a.ai.panel.ask("Rewrite the selected passage"));
        let _request = a.ai.panel.take_request();
        let WordApp { ai, session, .. } = &mut a;
        ai.finish(session, Some(basis), "<selection>\nNEW\n</selection>".to_string());
        assert_eq!(body(&a), PARAGRAPHS);
        // An answer that was only the edit leaves no words: the app's line goes under the question,
        // and Insert does not reach back to an older answer of the transcript.
        assert_eq!(a.ai.panel.lines().last().map(|line| line.role), Some(ui::Role::User));
        let (note, _) = a.ai.panel.note().unwrap_or_default();
        assert!(note.contains("not changed") && note.contains("Nothing was selected"), "{note:?}");
        let WordApp { ai, session, .. } = &mut a;
        assert_eq!(ai.insert_answer(session), Err("There is no answer to insert.".to_string()));
        assert_eq!(body(&a), PARAGRAPHS);
    }

    /// One contract: the document changes only through the marker lines, an answer without them
    /// changes nothing, and the assistant never claims a change; "just the text" is for new text.
    #[test]
    fn the_system_prompt_has_one_contract_for_changes() {
        let system = system_sent(writer(PARAGRAPHS), "Rewrite it");
        assert!(system.contains(crate::ai_edit::OPEN) && system.contains(crate::ai_edit::CLOSE), "{system}");
        assert!(system.contains("changes nothing"), "{system}");
        assert!(system.contains("never say that you changed"), "{system}");
        assert!(system.contains("When the user asks for new text"), "{system}");
        assert!(!system.contains("<selection>"), "no selection, no selection contract: {system}");
    }

    /// With the edit blocked, the prompt says the assistant cannot edit and the actual reason.
    #[test]
    fn the_system_prompt_says_why_the_document_cannot_be_edited() {
        let long: String = (0..2000).map(|n| format!("Line {n} of a long document that goes on.\n")).collect();
        let system = system_sent(writer(&long), "Shorten it");
        assert!(!system.contains(crate::ai_edit::OPEN), "{system}");
        assert!(system.contains("You cannot change this document") && system.contains("too long"), "{system}");
        assert!(!system.contains("pictures"), "the reason that holds, not every reason: {system}");
    }

    /// With a passage selected, the request carries it marked as the selection and asks for only
    /// the new passage back.
    #[test]
    fn the_system_prompt_carries_the_selected_passage() {
        let mut a = writer(PARAGRAPHS);
        a.run("select.text", json!({"text": "OLD words"})).expect("select");
        let system = system_sent(a, "Rewrite the selected passage");
        assert!(system.contains("selected this passage") && system.contains("OLD words"), "{system}");
        assert!(system.contains("<selection>") && system.contains("</selection>"), "{system}");
    }

    impl AiState {
        /// Visual QA: a saved connection and a transcript with markdown, without a request.
        #[cfg(test)]
        pub(crate) fn seed_for_visual_qa(&mut self) {
            self.use_connection(Some(ai::Connection {
                id: "qa".into(),
                provider: "custom".into(),
                label: "Local QA".into(),
                base_url: String::new(),
                model: "qa-model".into(),
            }));
            self.panel.push_answer(
                "The **Open Studio Handbook** in *plain* words:\n\n- **Objective:** a shared atelier.\n- `Rule`: clean as you go.\n\n### Notes\nAnyone can join.",
            );
        }
    }

    /// Visual QA for the request 031 (ignored in CI): the panel with a long reply, and the document
    /// after the reply with a table is inserted, in both themes. PNGs go to `LOCALWRITER_QA_DIR`
    /// (the temp folder when unset).
    #[test]
    #[ignore = "visual QA: renders the long reply and the inserted table to PNGs"]
    fn renders_the_long_reply_and_the_inserted_table_for_visual_qa() {
        let _gpu = crate::gpu_lock::gpu_lock();
        let dir = std::env::var_os("LOCALWRITER_QA_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&dir).expect("the QA folder");
        let reply = "Here is the stock list for the document:\n\n| Item | Qty | Notes |\n|---|---|---|\n| **Apples** | 3 | *fresh* |\n| Pears | 5 | ripe |\n\n## Next steps\n\n1. Count again on Friday.\n2. Order more **pears**.\n\n- Keep the receipts\n- Ask for a discount\n";
        let filler: String =
            (1..=12).map(|n| format!("Point {n}: a long answer keeps going over several lines so that the panel has to scroll.\n\n")).collect();
        for (name, theme) in [("light", egui::Theme::Light), ("dark", egui::Theme::Dark)] {
            let shell = |ui: &mut egui::Ui, app: &mut WordApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            };
            let mut a = app();
            a.ai.open = true;
            a.ai.seed_for_visual_qa();
            a.ai.panel.set_context(context_source(&a.session));
            assert!(a.ai.panel.ask("Write a long answer with a table"));
            let _request = a.ai.panel.take_request();
            a.ai.panel.finish(Ok(format!("{filler}{reply}")));
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 800.0)).build_ui_state(shell, a);
            h.ctx.set_theme(theme);
            h.run_steps(8);
            let image = h.render().expect("render");
            image.save(dir.join(format!("chat-resposta-longa-{name}.png"))).expect("save");

            let mut b =
                WordApp::new(localwriter_engine::Session::new(localwriter_doc::Document::from_text("Inventory\n\nTODO")), crate::Services::default());
            b.ai.open = true;
            b.ai.seed_for_visual_qa();
            b.ai.panel.push_answer(reply);
            b.run("select.text", json!({"text": "TODO"})).expect("select");
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 800.0)).build_ui_state(shell, b);
            h.ctx.set_theme(theme);
            h.run_steps(4);
            h.get_by_label("Replace selection").click();
            h.run_steps(8);
            let image = h.render().expect("render");
            image.save(dir.join(format!("inserir-com-tabela-{name}.png"))).expect("save");
        }
    }

    /// Visual QA (ignored in CI): the report's case after the edit, the page with real headings,
    /// bold and a table and the roll with the assistant's sentence, in both themes. PNGs go to
    /// `LOCALWRITER_QA_DIR` (the temp folder when unset).
    #[test]
    #[ignore = "visual QA: renders the document the chat edited to PNGs"]
    fn renders_the_chat_edit_for_visual_qa() {
        let _gpu = crate::gpu_lock::gpu_lock();
        let dir = std::env::var_os("LOCALWRITER_QA_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&dir).expect("the QA folder");
        let answer = "I kept only the new items, with headings, bold and a table.
<document>
# New features

The **December** release brings three changes.

## Editing

- **Chat edits**: the assistant rewrites the document itself.
- **Undo**: one step brings the original back.

## Summary

| Feature | State |
|---|---|
| Chat edits | **done** |
| Undo | *one step* |
</document>";
        for (name, theme) in [("light", egui::Theme::Light), ("dark", egui::Theme::Dark)] {
            let mut a = WordApp::new(
                localwriter_engine::Session::new(localwriter_doc::Document::from_text(
                    "old: printing
old: export
new: chat edits
new: undo",
                )),
                crate::Services::default(),
            );
            a.ai.open = true;
            a.ai.seed_for_visual_qa();
            assert!(a.ai.panel.ask("Edit the file to keep only the new ones, organized and formatted for docx, with headings, bold etc."));
            let _request = a.ai.panel.take_request();
            let basis = crate::ai_edit::Basis::of(&a.session, true);
            let WordApp { ai, session, .. } = &mut a;
            assert!(ai.finish(session, Some(basis), answer.to_string()).is_some());
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 860.0)).build_ui_state(
                |ui, app: &mut WordApp| {
                    let ctx = ui.ctx().clone();
                    app.logic(&ctx);
                    app.ui(ui);
                },
                a,
            );
            h.ctx.set_theme(theme);
            h.run_steps(8);
            let image = h.render().expect("render");
            image.save(dir.join(format!("chat-edita-documento-{name}.png"))).expect("save");
        }
    }

    /// Visual QA (ignored in CI) for the request 033: the ribbon's Help tab (Check for Updates… and
    /// About Local Writer) and the Start-up option that turns the check at start off.
    #[test]
    #[ignore = "visual QA: renders the Help tab and the start-up option to PNGs"]
    fn renders_the_help_tab_for_visual_qa() {
        let _gpu = crate::gpu_lock::gpu_lock();
        let dir = std::env::var_os("LOCALWRITER_QA_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&dir).expect("the QA folder");
        let shell = |ui: &mut egui::Ui, app: &mut WordApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        };
        for (name, theme) in [("light", egui::Theme::Light), ("dark", egui::Theme::Dark)] {
            let mut a = app();
            a.run("ui.tab", json!({"tab": "Help"})).expect("the Help tab");
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 500.0)).build_ui_state(shell, a);
            h.ctx.set_theme(theme);
            h.run_steps(6);
            let image = h.render().expect("render");
            image.save(dir.join(format!("help-aba-{name}.png"))).expect("save");

            let mut b = app();
            b.run("file.options", json!({"pane": "general"})).expect("options");
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(shell, b);
            h.ctx.set_theme(theme);
            h.run_steps(6);
            let image = h.render().expect("render");
            image.save(dir.join(format!("help-opcao-inicio-{name}.png"))).expect("save");
        }
    }

    /// Visual QA (ignored in CI): renders the panel and the artifact dialog in both themes to PNGs
    /// for the vision pass. Run with
    /// `cargo test -p localwriter-ui-egui --lib ai_ui::tests::renders_the_ai_surfaces_for_visual_qa -- --ignored --nocapture`.
    #[test]
    #[ignore = "visual QA: renders the AI surfaces to PNGs for review"]
    fn renders_the_ai_surfaces_for_visual_qa() {
        let _gpu = crate::gpu_lock::gpu_lock();
        fn save(h: &mut egui_kittest::Harness<'_, WordApp>, name: &str) {
            h.run_steps(3);
            let image = h.render().expect("render");
            let path = std::env::temp_dir().join(format!("localwriter-{name}.png"));
            image.save(&path).expect("save");
            println!("{}", path.display());
        }
        for (name, theme) in [("light", egui::Theme::Light), ("dark", egui::Theme::Dark)] {
            let mut a = app();
            a.ai.open = true;
            a.ai.seed_for_visual_qa();
            let mut h = egui_kittest::Harness::builder()
                .with_size(egui::vec2(1100.0, 760.0))
                .build_ui_state(|ui, app: &mut WordApp| crate::ai_ui::panel(app, ui), a);
            h.ctx.set_theme(theme);
            save(&mut h, &format!("ai-panel-{name}"));

            let mut b = app();
            b.ai.artifact.dialog = true;
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(900.0, 700.0)).build_ui_state(
                |ui, app: &mut WordApp| {
                    let ctx = ui.ctx().clone();
                    crate::ai_ui::show(app, &ctx);
                },
                b,
            );
            h.ctx.set_theme(theme);
            save(&mut h, &format!("ai-dialog-{name}"));

            // The whole shell, with the panel beside the page.
            let mut c = app();
            c.ai.open = true;
            c.ai.seed_for_visual_qa();
            let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1400.0, 900.0)).build_ui_state(
                |ui, app: &mut WordApp| {
                    let ctx = ui.ctx().clone();
                    app.logic(&ctx);
                    app.ui(ui);
                },
                c,
            );
            h.ctx.set_theme(theme);
            save(&mut h, &format!("ai-shell-{name}"));
        }
    }
}
