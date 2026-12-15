//! The chat beside the document: the roll, the composer, and what actually goes to the model.
//!
//! The panel owns the conversation and the composer; it does not own the network. When the user
//! sends, [`ChatPanel::submit`] hands the app the exact lines to send (the app's system prompt, the
//! document cut to the budget, the last turns, the question), the app starts its own streaming
//! client, and feeds the answer back with [`ChatPanel::push`] / [`ChatPanel::finish`]. That keeps
//! domain (prompts, context, apply) and network in the app, and the experience - identical in every
//! app of the suite - here.
//!
//! The roll sticks to the bottom only while the reader is at the bottom: scrolling up during a
//! stream never pulls the view back, and a button offers the way down. `Enter` sends,
//! `Shift+Enter` breaks the line, and an `Enter` that belongs to an IME composition sends nothing.
//!
//! The assistant's turns are drawn as Markdown (`crate::markdown`); the text kept is the one the
//! model wrote. A failure is read into a sentence ([`crate::problem::Problem`]), and the app may put a
//! note of its own under a turn ([`ChatPanel::set_note`]) that never joins the conversation.

use crate::policy::{ContextInfo, ContextSource, WindowPolicy, window};
use crate::problem::{Problem, ProblemKind};

pub use crate::policy::{Line, Role};

/// What stands in a request for an answer that left no words in the roll (the request failed or was
/// stopped before any word, or the answer was only something the app acted on). Model-facing, not
/// UI: some models' chat templates refuse two questions in a row, so the gap gets a turn of its
/// own. An app that knows better words sets them with [`ChatPanel::set_silent_turn`].
pub const SILENT_TURN: &str = "(No words in this turn: the request failed or was stopped, or the app acted on the answer without words.)";

/// What the panel asks the app to do after a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatAction {
    None,
    /// A request is ready: the app must call [`ChatPanel::take_request`] and start the stream.
    Send,
    /// The user pressed Stop: cancel the request and call [`ChatPanel::stopped`].
    Stop,
    /// The failed request goes again, unchanged.
    Retry,
    Clear,
    /// Write the last answer into the document.
    Insert,
    /// Open the connections form.
    Settings,
    Close,
}

/// The words and callbacks the panel needs, in the app's language.
pub struct ChatLabels<'a> {
    pub title: &'a str,
    pub not_configured: &'a str,
    pub configure: &'a str,
    pub settings: &'a str,
    pub clear: &'a str,
    pub close: &'a str,
    pub send: &'a str,
    pub stop: &'a str,
    pub insert: &'a str,
    pub retry: &'a str,
    pub dismiss: &'a str,
    pub empty: &'a str,
    pub input_hint: &'a str,
    /// The chip above the composer, built from what will actually be sent.
    pub chip: &'a dyn Fn(&ContextInfo) -> String,
    /// `model` is the app's line about the connection ("llama3.2 · localhost").
    pub model: &'a str,
    pub suggestions: &'a [String],
    pub to_end: &'a str,
}

/// The panel's words that came after [`ChatLabels`], in the app's language. [`ChatPanel::show`]
/// uses [`ChatTexts::ENGLISH`]; an app that translates them calls [`ChatPanel::show_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatTexts<'a> {
    /// A 401 or 403: the provider refused the key.
    pub key_refused: &'a str,
    /// A 404: the model or the address is not there.
    pub not_found: &'a str,
    /// A 429: a rate limit or a quota.
    pub rate_limited: &'a str,
    /// A 5xx: the provider is down.
    pub unavailable: &'a str,
    /// The provider took too long.
    pub timeout: &'a str,
    /// The provider could not be reached.
    pub network: &'a str,
    /// Any other error the provider answered with.
    pub provider_failed: &'a str,
    /// The fold under a failure with the whole text the client gave.
    pub details: &'a str,
}

impl ChatTexts<'static> {
    pub const ENGLISH: Self = Self {
        key_refused: "The provider refused the API key.",
        not_found: "The provider did not find the model or the address.",
        rate_limited: "The provider's limit was reached. Wait a moment and retry.",
        unavailable: "The provider is unavailable right now. Retry in a moment.",
        timeout: "The provider took too long to answer.",
        network: "Could not reach the provider. Check the address and the network.",
        provider_failed: "The provider answered with an error.",
        details: "Details",
    };
}

impl Default for ChatTexts<'static> {
    fn default() -> Self {
        Self::ENGLISH
    }
}

impl ChatTexts<'_> {
    /// The sentence for a kind of failure; `None` for the app's own sentences, shown as they are.
    fn sentence(&self, kind: ProblemKind) -> Option<&str> {
        match kind {
            ProblemKind::KeyRefused => Some(self.key_refused),
            ProblemKind::NotFound => Some(self.not_found),
            ProblemKind::RateLimited => Some(self.rate_limited),
            ProblemKind::Unavailable => Some(self.unavailable),
            ProblemKind::Timeout => Some(self.timeout),
            ProblemKind::Network => Some(self.network),
            ProblemKind::Provider => Some(self.provider_failed),
            ProblemKind::Other => None,
        }
    }
}

/// How the app's note under a turn looks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NoteTone {
    /// A side remark ("The document was not changed.").
    #[default]
    Quiet,
    /// Something the reader should not miss (an edit that could not be applied).
    Warning,
}

/// The app's own line under a turn: never part of what the model, a copy or an insert gets.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Note {
    /// The line of the roll it goes under.
    after: usize,
    text: String,
    tone: NoteTone,
}

/// A request that failed: the text as the app gave it, read, and the lines to send again.
struct Failure {
    /// The text the app gave, compared with `ChatLabels::not_configured`.
    raw: String,
    /// The app said there is no connection to send to ([`ChatPanel::finish_unconfigured`]).
    unconfigured: bool,
    problem: Problem,
    request: Vec<Line>,
    /// What streamed before the failure is the roll's last line: a retry replaces it with the
    /// answer that comes (only once words come), so the roll never holds two answers in a row.
    partial: bool,
}

/// The conversation beside the document.
pub struct ChatPanel {
    pub open: bool,
    lines: Vec<Line>,
    /// The app's notes, each under a line of `lines`; kept apart so they never reach the model.
    notes: Vec<Note>,
    /// Each line of `lines` read as Markdown, with the length of the text it was read from: a line
    /// is read again only when its text changed.
    parsed: Vec<(usize, crate::markdown::Parsed)>,
    /// The streaming answer read as Markdown, with the length it had: read again only when it grew.
    parsed_answer: (usize, crate::markdown::Parsed),
    input: String,
    /// The answer being streamed.
    answer: String,
    busy: bool,
    /// An IME is composing: the next Enter belongs to it, not to the panel.
    composing: bool,
    /// The failed request, kept so "retry" resends the same thing.
    error: Option<Failure>,
    /// What the app must send, once the frame that produced it ends.
    request: Option<Vec<Line>>,
    /// The last request sent, kept so a failure can send the same thing again.
    last_request: Option<Vec<Line>>,
    /// The line a retry will replace (the partial answer of the failed try): it leaves the roll only
    /// when the new try brings words, so a retry that fails again keeps it.
    replacing: Option<usize>,
    stick: bool,
    /// Set to scroll the roll to the end on the next frame (the "down" button, a send, a retry).
    scroll_end: bool,
    /// Not at the bottom: the "down" button is offered.
    away: bool,
    system: String,
    /// What stands in a request for an answer without words ([`SILENT_TURN`] unless the app says).
    silent: String,
    context: Option<ContextSource>,
    policy: WindowPolicy,
    last_context: Option<ContextInfo>,
}

impl Default for ChatPanel {
    fn default() -> Self {
        Self {
            open: false,
            lines: Vec::new(),
            notes: Vec::new(),
            parsed: Vec::new(),
            parsed_answer: (0, crate::markdown::Parsed::default()),
            input: String::new(),
            answer: String::new(),
            busy: false,
            composing: false,
            error: None,
            request: None,
            last_request: None,
            replacing: None,
            stick: true,
            scroll_end: false,
            away: false,
            system: String::new(),
            silent: SILENT_TURN.to_string(),
            context: None,
            policy: WindowPolicy::default(),
            last_context: None,
        }
    }
}

impl ChatPanel {
    /// The app's system prompt (its vocabulary, its language).
    pub fn set_system(&mut self, system: impl Into<String>) {
        self.system = system.into();
    }

    /// What stands in a request for an answer that left no words ([`SILENT_TURN`] by default): the
    /// app's own account of why, say ("the answer was only an edit, which the app made").
    pub fn set_silent_turn(&mut self, text: impl Into<String>) {
        self.silent = text.into();
    }

    /// The document side of the next request.
    pub fn set_context(&mut self, context: Option<ContextSource>) {
        self.context = context;
    }

    pub fn set_policy(&mut self, policy: WindowPolicy) {
        self.policy = policy;
    }

    pub fn policy(&self) -> &WindowPolicy {
        &self.policy
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// What the last request will send, for the chip.
    pub fn context_info(&self) -> Option<&ContextInfo> {
        self.last_context.as_ref()
    }

    /// The answer to the last question, for "insert into the note": `None` when that question got no
    /// words (it failed, was stopped, or was answered only by what the app did), never an older answer.
    pub fn last_answer(&self) -> Option<&str> {
        self.lines.last().filter(|line| line.role == Role::Assistant).map(|line| line.text.as_str())
    }

    /// The app's own line under the last turn of the roll (the answer just finished, or the question
    /// when the answer had no words): what happened to the document, say. It is drawn with the turn
    /// and never goes to the model, nor into [`Self::last_answer`] (copy, insert). A second note on
    /// the same turn replaces the first. `false` when the roll is empty and there is nothing to put
    /// it under. Call it after [`Self::finish`].
    pub fn set_note(&mut self, text: impl Into<String>, tone: NoteTone) -> bool {
        let Some(after) = self.lines.len().checked_sub(1) else { return false };
        self.notes.retain(|note| note.after != after);
        self.notes.push(Note { after, text: text.into(), tone });
        true
    }

    /// The note under the last turn, if it has one.
    pub fn note(&self) -> Option<(&str, NoteTone)> {
        let last = self.lines.len().checked_sub(1)?;
        self.notes.iter().find(|note| note.after == last).map(|note| (note.text.as_str(), note.tone))
    }

    /// The request built by the last send/retry; the app takes it and starts the stream.
    pub fn take_request(&mut self) -> Option<Vec<Line>> {
        self.request.take()
    }

    /// Sends what is in the composer. Returns whether a request is waiting for the app.
    pub fn submit(&mut self) -> bool {
        if self.busy {
            return false;
        }
        let question = self.input.trim().to_string();
        if question.is_empty() {
            return false;
        }
        let request = self.build(&question);
        self.last_request = Some(request.clone());
        self.lines.push(Line { role: Role::User, text: question });
        self.input.clear();
        self.answer.clear();
        self.error = None;
        self.busy = true;
        self.stick = true;
        self.scroll_end = true;
        self.request = Some(request);
        true
    }

    /// Asks a question the panel did not type: a tool entry's action ("Summarize the document"),
    /// sent through the same path as the composer. Returns whether a request is waiting.
    pub fn ask(&mut self, question: impl Into<String>) -> bool {
        if self.busy {
            return false;
        }
        self.input = question.into();
        self.submit()
    }

    /// Builds the request for `question`, applying the window policy. A question that got no words
    /// is followed by the silent turn, so the roles alternate as the model expects; the roll keeps
    /// no such turn.
    fn build(&mut self, question: &str) -> Vec<Line> {
        let mut history: Vec<(Role, String)> = Vec::with_capacity(self.lines.len() + 1);
        for line in &self.lines {
            match (line.role, history.last_mut()) {
                (Role::User, Some((Role::User, _))) => history.push((Role::Assistant, self.silent.clone())),
                // Two answers in a row (a replayed transcript, `push_answer`): one turn, so the
                // roles still alternate.
                (Role::Assistant, Some((Role::Assistant, before))) => {
                    before.push_str("\n\n");
                    before.push_str(&line.text);
                    continue;
                }
                _ => {}
            }
            history.push((line.role, line.text.clone()));
        }
        if history.last().is_some_and(|(role, _)| *role == Role::User) {
            history.push((Role::Assistant, self.silent.clone()));
        }
        let (lines, mut info) = window(&self.system, self.context.as_ref(), &history, question, &self.policy);
        // The chip counts the turns of the roll: the stand-ins are not the reader's.
        if let Some(info) = info.as_mut() {
            let sent_silent = lines.iter().filter(|line| line.role == Role::Assistant && line.text == self.silent).count();
            info.turns = info.turns.saturating_sub(sent_silent);
            info.kept = self.lines.len();
        }
        self.last_context = info;
        lines
    }

    /// Starts the failed request again (the same lines, not a re-interpretation).
    pub fn retry(&mut self) -> bool {
        let Some(Failure { request, partial, .. }) = self.error.take() else { return false };
        self.replacing = (partial && self.lines.last().is_some_and(|line| line.role == Role::Assistant)).then(|| self.lines.len() - 1);
        self.last_request = Some(request.clone());
        self.busy = true;
        self.stick = true;
        self.scroll_end = true;
        self.request = Some(request);
        true
    }

    /// A piece of the answer arrived.
    pub fn push(&mut self, delta: &str) {
        self.answer.push_str(delta);
        if has_words(&self.answer) {
            self.drop_replaced();
        }
        if self.stick {
            self.scroll_end = true;
        }
    }

    /// The answer ended. A provider may send nothing while streaming and the whole text at the end.
    pub fn finish(&mut self, result: Result<String, String>) {
        self.busy = false;
        match result {
            Ok(whole) => {
                // Blanks streamed and the whole text at the end: the whole text is the answer.
                let streamed = std::mem::take(&mut self.answer);
                let text = if has_words(&streamed) { streamed } else { whole };
                self.settle(text);
            }
            Err(error) => {
                let text = std::mem::take(&mut self.answer);
                // What streamed, or the earlier try's words a retry kept: the roll's last line.
                let kept = self.replacing.is_some();
                let partial = self.settle(text) || kept;
                // The request that failed is the one to resend, byte for byte.
                let request = self.last_request.clone().unwrap_or_default();
                self.error = Some(Failure { problem: Problem::read(&error), raw: error, unconfigured: false, request, partial });
            }
        }
        if self.stick {
            self.scroll_end = true;
        }
    }

    /// The request could not start because there is no connection (or it lacks a key or a model):
    /// like `finish(Err(message))`, and the failure offers the connections form
    /// ([`ChatAction::Settings`]) beside retry. A plain `finish(Err(..))` whose text is the app's
    /// `ChatLabels::not_configured` is taken the same way.
    pub fn finish_unconfigured(&mut self, message: impl Into<String>) {
        self.finish(Err(message.into()));
        if let Some(failure) = self.error.as_mut() {
            failure.unconfigured = true;
        }
    }

    /// The user stopped: what arrived stays as a normal turn and nothing is retried.
    pub fn stopped(&mut self) {
        self.busy = false;
        self.error = None;
        let text = std::mem::take(&mut self.answer);
        self.settle(text);
        if self.stick {
            self.scroll_end = true;
        }
    }

    /// An answer ended (finished, failed or stopped) with `text`: words become a turn, in place of
    /// the line a retry replaces; no words (none, or only spaces) leave the roll as it was, the
    /// earlier try's words included. Whether `text` became a turn.
    fn settle(&mut self, text: String) -> bool {
        if !has_words(&text) {
            self.replacing = None;
            return false;
        }
        self.drop_replaced();
        self.lines.push(Line { role: Role::Assistant, text });
        true
    }

    /// The line a retry replaces leaves the roll: the new try brought words.
    fn drop_replaced(&mut self) {
        let Some(index) = self.replacing.take() else { return };
        if index + 1 == self.lines.len() {
            self.lines.pop();
            self.parsed.truncate(index);
            self.notes.retain(|note| note.after != index);
        }
    }

    /// Forgets the conversation (the app keeps whatever it wants of it).
    pub fn clear(&mut self) {
        self.replacing = None;
        self.lines.clear();
        self.notes.clear();
        self.parsed.clear();
        self.answer.clear();
        self.error = None;
        self.last_context = None;
    }

    /// Adds an assistant turn without a request (a replayed transcript, and the app's tests).
    pub fn push_answer(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !text.trim().is_empty() {
            self.lines.push(Line { role: Role::Assistant, text });
            self.stick = true;
            self.scroll_end = true;
        }
    }

    /// Draws the panel with the English [`ChatTexts`]. The app owns the side panel; this is its
    /// content.
    pub fn show(&mut self, ui: &mut egui::Ui, labels: &ChatLabels<'_>) -> ChatAction {
        self.show_with(ui, labels, &ChatTexts::ENGLISH)
    }

    /// Brings the Markdown of the roll up to date: new lines are read, changed ones read again, the
    /// rest kept as they were.
    fn refresh_parsed(&mut self) {
        self.parsed.truncate(self.lines.len());
        for (index, line) in self.lines.iter().enumerate() {
            let fresh = self.parsed.get(index).is_some_and(|(len, _)| *len == line.text.len());
            if fresh {
                continue;
            }
            let parsed = if line.role == Role::Assistant { crate::markdown::parse(&line.text) } else { crate::markdown::Parsed::default() };
            match self.parsed.get_mut(index) {
                Some(slot) => *slot = (line.text.len(), parsed),
                None => self.parsed.push((line.text.len(), parsed)),
            }
        }
        if self.answer.is_empty() {
            self.parsed_answer = (0, crate::markdown::Parsed::default());
        } else if self.parsed_answer.0 != self.answer.len() {
            self.parsed_answer = (self.answer.len(), crate::markdown::parse(&self.answer));
        }
    }

    /// Draws the panel, with the app's words for everything.
    pub fn show_with(&mut self, ui: &mut egui::Ui, labels: &ChatLabels<'_>, texts: &ChatTexts<'_>) -> ChatAction {
        let mut action = ChatAction::None;
        self.refresh_parsed();

        // Header: what is answering, and the three things one can do about it.
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(labels.title).strong());
            ui.label(egui::RichText::new(labels.model).small().color(quiet(ui)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if crate::close_button(ui, labels.close).clicked() {
                    action = ChatAction::Close;
                }
                if ui.small_button(labels.settings).clicked() {
                    action = ChatAction::Settings;
                }
                if ui.add_enabled(!self.lines.is_empty(), egui::Button::new(egui::RichText::new(labels.clear).small())).clicked() {
                    action = ChatAction::Clear;
                }
            });
        });
        ui.separator();

        // The footer is laid out from the bottom up, first, so that whatever its height (the chip,
        // a composer of four rows, the way down) the composer is always inside the panel, and the
        // roll takes only what is left above it. A fixed share for the footer let a long reply
        // push the composer out of the panel.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            // The composer's buttons, the lowest line.
            ui.horizontal(|ui| {
                let can_send = !self.input.trim().is_empty() && !self.busy;
                if ui.add_enabled(can_send, egui::Button::new(labels.send)).clicked() && self.submit() {
                    action = ChatAction::Send;
                }
                if self.busy && ui.button(labels.stop).clicked() {
                    action = ChatAction::Stop;
                }
                if !self.busy && ui.add_enabled(self.last_answer().is_some(), egui::Button::new(labels.insert)).clicked() {
                    action = ChatAction::Insert;
                }
            });

            // The composer: one line that grows to four, Enter sends, Shift+Enter breaks.
            let rows = self.input.lines().count().clamp(1, 4);
            let response = ui.add(
                egui::TextEdit::multiline(&mut self.input)
                    .id_salt("ai-chat-input")
                    .hint_text(labels.input_hint)
                    .desired_rows(rows)
                    .desired_width(f32::INFINITY),
            );
            // An Enter that belongs to an IME composition is the IME's, not ours.
            for event in ui.input(|input| input.events.clone()) {
                if let egui::Event::Ime(ime) = event {
                    match ime {
                        egui::ImeEvent::Preedit { text, .. } => self.composing = !text.is_empty(),
                        egui::ImeEvent::Commit(_) => self.composing = false,
                        _ => {}
                    }
                }
            }
            let pressed_enter = response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let shift = ui.input(|input| input.modifiers.shift);
            if pressed_enter && !shift && !self.composing && !self.busy && self.submit() {
                action = ChatAction::Send;
            }

            // The chip: what the last request really sent.
            if let Some(info) = &self.last_context {
                ui.label(egui::RichText::new((labels.chip)(info)).small().color(quiet(ui)));
            }

            if self.away {
                // The way down: the reader scrolled up and stays there until they say otherwise.
                ui.horizontal(|ui| {
                    if ui.button(egui::RichText::new(format!("↓ {}", labels.to_end))).clicked() {
                        self.stick = true;
                        self.scroll_end = true;
                    }
                });
            }

            // The roll, in what is left above. `stick_to_bottom` follows the stream only while the
            // reader is at the end.
            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                let area = egui::ScrollArea::vertical().id_salt("ai-chat-roll").auto_shrink([false, false]).stick_to_bottom(true);
                // The way down is a scroll to the end of the content: `vertical_scroll_offset` ignores an
                // infinite offset (it has to be a real position), so it cannot say "the end".
                let to_end = std::mem::take(&mut self.scroll_end);
                let away = self.away;
                let output = area.show(ui, |ui| {
                    if self.lines.is_empty() && self.answer.is_empty() && self.error.is_none() {
                        ui.add_space(6.0);
                        ui.label(egui::RichText::new(labels.empty).color(quiet(ui)));
                        for suggestion in labels.suggestions {
                            if ui.button(suggestion).clicked() {
                                self.input = suggestion.clone();
                            }
                        }
                    }
                    for (index, line) in self.lines.iter().enumerate() {
                        turn(ui, line.role, &line.text, self.parsed.get(index).map(|(_, parsed)| parsed));
                        if let Some(note) = self.notes.iter().find(|note| note.after == index) {
                            note_line(ui, note);
                        }
                    }
                    if !self.answer.is_empty() {
                        turn(ui, Role::Assistant, &self.answer, Some(&self.parsed_answer.1));
                    }
                    if let Some(failure) = &self.error
                        && let Some(chosen) = failure_box(ui, failure, labels, texts)
                    {
                        action = chosen;
                    }
                    // Only when the reader is away: at the end the roll is already stuck to it, and an
                    // explicit scroll would only unstick it by the width of a gap.
                    if to_end && away {
                        ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                    }
                });
                let at_bottom = output.state.clamped_offset().y >= (output.content_size.y - output.inner_rect.height() - 2.0).max(0.0);
                self.stick = at_bottom;
                self.away = !at_bottom;
            });
        });

        action
    }
}

/// Whether an answer has words (not nothing, not only spaces and line breaks).
fn has_words(text: &str) -> bool {
    !text.trim().is_empty()
}

/// The failed request: a sentence for what happened, the provider's own words cut short, the whole
/// text folded under "Details", and the ways on (retry, and the connections form when that is
/// where the fix is).
fn failure_box(ui: &mut egui::Ui, failure: &Failure, labels: &ChatLabels<'_>, texts: &ChatTexts<'_>) -> Option<ChatAction> {
    let mut action = None;
    let problem = &failure.problem;
    let tint = ui.visuals().warn_fg_color.gamma_multiply(0.12);
    // The box's own fill, under its words: the colours are measured against it.
    let background = crate::contrast::over(tint, ui.visuals().panel_fill);
    let warn = crate::contrast::warning(ui.visuals(), background);
    let weak = crate::contrast::quiet(ui.visuals(), background);
    ui.add_space(4.0);
    egui::Frame::new().fill(tint).inner_margin(6.0).corner_radius(4.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        match texts.sentence(problem.kind) {
            Some(sentence) => {
                ui.label(egui::RichText::new(sentence).color(warn));
                let line = problem.line();
                if !line.is_empty() {
                    ui.label(egui::RichText::new(line).size(12.0).color(weak));
                }
            }
            None => {
                ui.label(egui::RichText::new(problem.line()).size(13.0).color(warn));
            }
        }
        if problem.has_details() {
            egui::CollapsingHeader::new(egui::RichText::new(texts.details).size(12.0)).id_salt("ai-chat-error-details").show(ui, |ui| {
                ui.label(egui::RichText::new(&problem.details).size(12.0).color(weak));
            });
        }
        ui.horizontal(|ui| {
            if ui.small_button(labels.retry).clicked() {
                action = Some(ChatAction::Retry);
            }
            // No connection: the way to make one, reached by Tab like any button.
            let unconfigured =
                failure.unconfigured || (!labels.not_configured.trim().is_empty() && failure.raw.trim() == labels.not_configured.trim());
            if (unconfigured || problem.wants_settings()) && ui.small_button(labels.configure).clicked() {
                action = Some(ChatAction::Settings);
            }
        });
    });
    action
}

/// The app's note under a turn, in a smaller face: quiet, or in the warning colour, either one
/// readable on the panel (4.5:1). A label, so its text is its accessible name.
fn note_line(ui: &mut egui::Ui, note: &Note) {
    ui.add_space(2.0);
    // 12 points, not egui's `small` (about 9): the note is read, not glanced at.
    let text = egui::RichText::new(&note.text).size(12.0);
    let text = match note.tone {
        NoteTone::Quiet => text.color(quiet(ui)).italics(),
        NoteTone::Warning => text.color(crate::contrast::warning(ui.visuals(), ui.visuals().panel_fill)),
    };
    ui.label(text);
}

/// egui's weak text, readable on the panel's fill.
fn quiet(ui: &egui::Ui) -> egui::Color32 {
    crate::contrast::quiet(ui.visuals(), ui.visuals().panel_fill)
}

/// One turn of the roll: who said it, and the text in the colour of that role.
fn turn(ui: &mut egui::Ui, role: Role, text: &str, parsed: Option<&crate::markdown::Parsed>) {
    ui.add_space(4.0);
    match role {
        Role::User => {
            ui.label(egui::RichText::new(format!("› {text}")).strong());
        }
        Role::Assistant => match parsed {
            Some(parsed) => crate::markdown::show(ui, parsed, 14.0),
            None => crate::markdown::show(ui, &crate::markdown::parse(text), 14.0),
        },
        Role::System => {
            ui.label(egui::RichText::new(text).small().color(quiet(ui)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{ContextKind, Side, Turns};

    fn panel() -> ChatPanel {
        let mut panel = ChatPanel::default();
        panel.set_system("sistema");
        panel.set_policy(WindowPolicy { turns: Turns::LastN(2), total_budget_chars: 200 });
        panel
    }

    #[test]
    fn a_sent_question_becomes_a_turn_and_a_request() {
        let mut panel = panel();
        panel.input = "  o que é sepse?  ".into();
        assert!(panel.submit());
        let request = panel.take_request().expect("a request");
        assert_eq!(request.last().map(|line| line.text.as_str()), Some("o que é sepse?"));
        assert_eq!(panel.lines().len(), 1);
        assert!(panel.input.is_empty());
        assert!(panel.busy());
    }

    #[test]
    fn the_windows_policy_cuts_the_document_before_the_turns() {
        let mut panel = panel();
        let source = ContextSource::new(ContextKind::Note, "a nota", "x".repeat(500), 1_000, Side::Tail);
        panel.set_context(Some(source));
        panel.input = "pergunta".into();
        assert!(panel.submit());
        let info = panel.context_info().expect("the chip's numbers");
        assert!(info.truncated());
        assert!(info.sent <= 200);
    }

    #[test]
    fn a_failure_keeps_the_partial_answer_and_the_request_to_retry() {
        let mut panel = panel();
        panel.input = "pergunta".into();
        assert!(panel.submit());
        let _ = panel.take_request();
        panel.push("meia resposta");
        panel.finish(Err("sem rede".into()));
        assert_eq!(panel.last_answer(), Some("meia resposta"), "what arrived stays");
        assert!(!panel.busy());
        assert!(panel.retry(), "the failed request is still there");
        assert!(panel.busy());
        assert!(panel.take_request().is_some());
    }

    #[test]
    fn stopping_keeps_the_partial_answer_and_offers_nothing_to_retry() {
        let mut panel = panel();
        panel.input = "p".into();
        assert!(panel.submit());
        let _ = panel.take_request();
        panel.push("até aqui");
        panel.stopped();
        assert_eq!(panel.last_answer(), Some("até aqui"));
        assert!(!panel.retry());
    }

    #[test]
    fn an_empty_or_busy_composer_sends_nothing() {
        let mut panel = panel();
        assert!(!panel.submit(), "nothing typed");
        panel.input = "p".into();
        assert!(panel.submit());
        panel.input = "outra".into();
        assert!(!panel.submit(), "one request at a time");
    }

    #[test]
    fn an_asked_question_takes_the_composer_and_the_same_path() {
        let mut panel = panel();
        assert!(panel.ask("Resuma o documento"), "an entry's action sends");
        assert!(panel.busy());
        assert!(panel.input.is_empty(), "the question left the composer");
        let request = panel.take_request().expect("the request");
        assert!(request.iter().any(|line| line.role == Role::User && line.text == "Resuma o documento"));
        assert!(!panel.ask("outra"), "one request at a time");
        assert!(panel.lines().iter().any(|line| line.role == Role::User && line.text == "Resuma o documento"));
    }

    /// The turns of a request, the system lines left out.
    fn turns(request: &[Line]) -> Vec<(Role, &str)> {
        request.iter().filter(|line| line.role != Role::System).map(|line| (line.role, line.text.as_str())).collect()
    }

    /// An answer without words leaves no turn in the roll, and the next request still alternates:
    /// the gap gets the silent turn, never the earlier answer twice nor two questions in a row.
    #[test]
    fn a_question_after_an_answer_without_words_keeps_the_roles_alternating() {
        let mut panel = panel();
        panel.set_policy(WindowPolicy { turns: Turns::All, total_budget_chars: 10_000 });
        assert!(panel.ask("primeira"));
        let _ = panel.take_request();
        panel.finish(Ok("um".into()));
        assert!(panel.ask("segunda"));
        let _ = panel.take_request();
        panel.finish(Ok("  ".into()));
        assert_eq!(panel.lines().len(), 3, "no turn in the roll for an answer without words");
        assert!(panel.ask("terceira"));
        let request = panel.take_request().expect("a request");
        assert_eq!(
            turns(&request),
            [(Role::User, "primeira"), (Role::Assistant, "um"), (Role::User, "segunda"), (Role::Assistant, SILENT_TURN), (Role::User, "terceira")]
        );
        let info = panel.context_info();
        assert!(info.is_none(), "no document, no chip");
    }

    /// A failure with nothing streamed, or a stop before the first word, is a gap too.
    #[test]
    fn a_failed_or_stopped_question_is_followed_by_the_silent_turn() {
        let mut panel = panel();
        panel.set_policy(WindowPolicy { turns: Turns::All, total_budget_chars: 10_000 });
        assert!(panel.ask("falhou"));
        let _ = panel.take_request();
        panel.finish(Err("HTTP 503 Service Unavailable".into()));
        assert!(panel.ask("parou"));
        let _ = panel.take_request();
        panel.stopped();
        assert!(panel.ask("agora"));
        let request = panel.take_request().expect("a request");
        assert_eq!(
            turns(&request),
            [(Role::User, "falhou"), (Role::Assistant, SILENT_TURN), (Role::User, "parou"), (Role::Assistant, SILENT_TURN), (Role::User, "agora")]
        );
    }

    /// The app's own words for the gap replace the default.
    #[test]
    fn the_app_can_word_the_silent_turn() {
        let mut panel = panel();
        panel.set_silent_turn("(só uma edição)");
        assert!(panel.ask("edite"));
        let _ = panel.take_request();
        panel.finish(Ok(String::new()));
        assert!(panel.ask("de novo"));
        let request = panel.take_request().expect("a request");
        assert_eq!(turns(&request), [(Role::User, "edite"), (Role::Assistant, "(só uma edição)"), (Role::User, "de novo")]);
    }

    /// A stream that failed half way, retried: the full answer replaces the partial one, and the
    /// next request alternates (one answer per question).
    #[test]
    fn a_retried_partial_answer_is_replaced_not_followed() {
        let mut panel = panel();
        panel.set_policy(WindowPolicy { turns: Turns::All, total_budget_chars: 10_000 });
        assert!(panel.ask("pergunta"));
        let _ = panel.take_request();
        panel.push("meia");
        panel.finish(Err("sem rede".into()));
        assert!(panel.retry());
        let _ = panel.take_request();
        panel.push("resposta inteira");
        panel.finish(Ok(String::new()));
        assert_eq!(panel.lines().len(), 2, "{:?}", panel.lines());
        assert_eq!(panel.last_answer(), Some("resposta inteira"));
        assert!(panel.ask("outra"));
        let request = panel.take_request().expect("a request");
        assert_eq!(turns(&request), [(Role::User, "pergunta"), (Role::Assistant, "resposta inteira"), (Role::User, "outra")]);
    }

    /// A retry that ends without words (a failure, a stop before the first word, an empty answer)
    /// keeps the earlier try's words: the partial answer is only replaced by words.
    #[test]
    fn a_retry_without_words_keeps_the_partial_answer() {
        type End = fn(&mut ChatPanel);
        let ends: [(&str, End); 3] = [
            ("a failure", |panel| panel.finish(Err("sem rede".into()))),
            ("a stop", |panel| panel.stopped()),
            ("an empty answer", |panel| panel.finish(Ok("  ".into()))),
        ];
        for (how, end) in ends {
            let mut panel = panel();
            assert!(panel.ask("pergunta"));
            let _ = panel.take_request();
            panel.push("meia");
            panel.finish(Err("sem rede".into()));
            assert!(panel.retry());
            let _ = panel.take_request();
            panel.push(" \n");
            end(&mut panel);
            assert_eq!(panel.lines().len(), 2, "{how}: {:?}", panel.lines());
            assert_eq!(panel.last_answer(), Some("meia"), "{how}");
        }
        // A second retry still replaces it once words come.
        let mut panel = panel();
        assert!(panel.ask("pergunta"));
        let _ = panel.take_request();
        panel.push("meia");
        panel.finish(Err("sem rede".into()));
        assert!(panel.retry());
        let _ = panel.take_request();
        panel.finish(Err("sem rede de novo".into()));
        assert!(panel.retry());
        let _ = panel.take_request();
        panel.finish(Ok("inteira".into()));
        assert_eq!(panel.lines().len(), 2, "{:?}", panel.lines());
        assert_eq!(panel.last_answer(), Some("inteira"));
    }

    /// A stream that sent only spaces and line breaks before failing or being stopped left no
    /// answer: nothing joins the roll, and there is nothing to insert.
    #[test]
    fn a_partial_answer_of_only_spaces_is_no_answer() {
        for stop in [false, true] {
            let mut panel = panel();
            assert!(panel.ask("pergunta"));
            let _ = panel.take_request();
            panel.push("  \n\t");
            if stop {
                panel.stopped();
            } else {
                panel.finish(Err("sem rede".into()));
            }
            assert_eq!(panel.lines().len(), 1, "stop {stop}: {:?}", panel.lines());
            assert_eq!(panel.last_answer(), None, "stop {stop}");
        }
    }

    /// Two answers in a row in the roll (a replayed transcript) go as one turn.
    #[test]
    fn two_answers_in_a_row_go_as_one_turn() {
        let mut panel = panel();
        panel.set_policy(WindowPolicy { turns: Turns::All, total_budget_chars: 10_000 });
        assert!(panel.ask("pergunta"));
        let _ = panel.take_request();
        panel.finish(Ok("um".into()));
        panel.push_answer("dois");
        assert!(panel.ask("outra"));
        let request = panel.take_request().expect("a request");
        assert_eq!(turns(&request), [(Role::User, "pergunta"), (Role::Assistant, "um\n\ndois"), (Role::User, "outra")]);
    }

    /// The chip counts the roll's turns: the stand-ins are not among them.
    #[test]
    fn the_chip_does_not_count_the_silent_turns() {
        let mut panel = panel();
        panel.set_policy(WindowPolicy { turns: Turns::All, total_budget_chars: 10_000 });
        panel.set_context(Some(ContextSource::new(ContextKind::Note, "a nota", "texto", 1_000, Side::Tail)));
        assert!(panel.ask("sem palavras"));
        let _ = panel.take_request();
        panel.finish(Ok(String::new()));
        assert!(panel.ask("outra"));
        let info = panel.context_info().expect("the chip's numbers");
        assert_eq!((info.turns, info.kept), (1, 1), "{info:?}");
    }

    /// Insert takes the answer to the last question: when that one had no words, there is nothing
    /// to insert, not the answer before it.
    #[test]
    fn the_last_answer_is_never_an_older_one() {
        let mut panel = panel();
        assert!(panel.ask("primeira"));
        let _ = panel.take_request();
        panel.finish(Ok("resposta antiga".into()));
        assert_eq!(panel.last_answer(), Some("resposta antiga"));
        assert!(panel.ask("segunda"));
        assert_eq!(panel.last_answer(), None, "a question waiting has no answer yet");
        let _ = panel.take_request();
        panel.finish(Ok(String::new()));
        assert_eq!(panel.last_answer(), None, "the answer without words left nothing to insert");
        assert!(panel.ask("terceira"));
        let _ = panel.take_request();
        panel.finish(Err("sem rede".into()));
        assert_eq!(panel.last_answer(), None, "a failure with nothing streamed neither");
    }
}
