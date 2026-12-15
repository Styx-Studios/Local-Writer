//! The chat panel drawn in a headless egui (kittest): what the reader sees and reaches with the
//! keyboard. No network, no store: the panel is fed by hand, as the apps' streams feed it.

use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use crate::chat::{ChatAction, ChatLabels, ChatPanel, NoteTone};
use crate::policy::ContextInfo;

fn chip(_: &ContextInfo) -> String {
    String::new()
}

/// The words of a Writer-like app: `not_configured` is set only while there is no connection.
pub(crate) fn labels(not_configured: &'static str) -> ChatLabels<'static> {
    ChatLabels {
        title: "AI assistant",
        not_configured,
        configure: "Open settings",
        settings: "Settings",
        clear: "Clear",
        close: "Close",
        send: "Send",
        stop: "Stop",
        insert: "Insert",
        retry: "Retry",
        dismiss: "Dismiss",
        empty: "Ask about the document.",
        input_hint: "Write to the assistant.",
        chip: &chip,
        model: "qa-model",
        suggestions: &[],
        to_end: "To the end",
    }
}

pub(crate) struct State {
    pub panel: ChatPanel,
    pub not_configured: &'static str,
    /// Every action the panel returned, in order (`None` left out).
    pub actions: Vec<ChatAction>,
}

/// egui's own faces (the tests turn its `default_fonts` on), as an app installs its fonts:
/// `monospace` keeps the code face, or leaves that family out (an app that never asked for one).
pub(crate) fn fonts(ctx: &egui::Context, monospace: bool) {
    let mut defs = egui::FontDefinitions::default();
    if !monospace {
        defs.families.remove(&egui::FontFamily::Monospace);
    }
    ctx.set_fonts(defs);
}

pub(crate) fn harness(panel: ChatPanel, not_configured: &'static str) -> Harness<'static, State> {
    harness_with(panel, not_configured, true)
}

pub(crate) fn harness_with(panel: ChatPanel, not_configured: &'static str, monospace: bool) -> Harness<'static, State> {
    let state = State { panel, not_configured, actions: Vec::new() };
    let mut harness = Harness::builder().with_size(egui::vec2(420.0, 640.0)).with_context_setup(move |ctx| fonts(ctx, monospace)).build_ui_state(
        |ui, state: &mut State| {
            let labels = labels(state.not_configured);
            let action = state.panel.show(ui, &labels);
            if action != ChatAction::None {
                state.actions.push(action);
            }
        },
        state,
    );
    harness.run_steps(3);
    harness
}

/// A panel with one question asked, its request taken, as the app does before streaming.
pub(crate) fn asked(question: &str) -> ChatPanel {
    let mut panel = ChatPanel::default();
    assert!(panel.ask(question));
    assert!(panel.take_request().is_some());
    panel
}

// ---- 1. A provider's error reads as a short sentence -------------------------------------------

/// The report's case: a 401 whose body is the provider's JSON. The roll says, in words, that the
/// key was refused and what the provider said; the JSON itself is not what the reader gets.
#[test]
fn a_refused_key_reads_as_a_sentence_not_as_json() {
    let mut panel = asked("hello");
    panel.finish(Err(r#"HTTP 401 Unauthorized: {"error":{"message":"Incorrect API key provided: sk-abc***xyz.","type":"invalid_request_error","code":"invalid_api_key"}}"#.into()));
    let harness = harness(panel, "");
    harness.get_by_label_contains("refused the API key");
    harness.get_by_label_contains("HTTP 401");
    assert!(harness.query_by_label_contains("\"type\"").is_none(), "the raw JSON is not the message");
    harness.get_by_label("Retry");
}

/// The whole text is one fold away, without the key, and a refused key leads to the form.
#[test]
fn the_details_and_the_form_are_a_click_away_from_a_refused_key() {
    let mut panel = asked("hello");
    panel.finish(Err(
        r#"HTTP 401 Unauthorized: {"error":{"message":"Incorrect API key provided: sk-abc***xyz.","type":"invalid_request_error"}}"#.into()
    ));
    let mut harness = harness(panel, "");
    harness.get_by_label("Details").click();
    harness.run_steps(3);
    harness.get_by_label_contains("invalid_request_error");
    assert!(harness.query_by_label_contains("sk-abc").is_none(), "the key never shows");
    harness.get_by_label("Open settings").click();
    harness.run_steps(2);
    assert_eq!(harness.state().actions, vec![ChatAction::Settings]);
}

/// A long HTML page from a gateway (a 502) is cut: the reader gets the sentence, not the page.
#[test]
fn an_unavailable_provider_reads_as_a_sentence() {
    let mut panel = asked("hello");
    let page = format!("HTTP 502 Bad Gateway: <html><body>{}</body></html>", "upstream connect error ".repeat(40));
    panel.finish(Err(page));
    let harness = harness(panel, "");
    harness.get_by_label_contains("unavailable");
    assert!(
        harness
            .query_all_by_label_contains("upstream connect error")
            .all(|node| node.accesskit_node().label().unwrap_or_default().chars().count() < 400),
        "the page is cut"
    );
}

/// A message the app wrote itself (not a provider's answer) is shown as it is.
#[test]
fn an_apps_own_error_is_shown_as_it_is() {
    let mut panel = asked("hello");
    panel.finish(Err("No AI connection yet. Open the AI settings and add one.".into()));
    let harness = harness(panel, "");
    harness.get_by_label("No AI connection yet. Open the AI settings and add one.");
}

// ---- 2. The assistant's Markdown is rendered ---------------------------------------------------

/// Headings, bold and code reach the reader as text without the Markdown signs.
#[test]
fn an_answer_in_markdown_is_rendered_without_its_signs() {
    let mut panel = ChatPanel::default();
    panel.push_answer("# The plan\n\nThis is **important** and `code`.\n\n- first item\n- second item\n\n> a quote");
    let harness = harness(panel, "");
    harness.get_by_label("The plan");
    harness.get_by_label("This is important and code.");
    harness.get_by_label_contains("first item");
    harness.get_by_label_contains("second item");
    harness.get_by_label("a quote");
    assert!(harness.query_by_label_contains("**").is_none(), "no bold signs left");
    assert!(harness.query_by_label_contains("# The plan").is_none(), "no heading sign left");
}

/// Mid-stream, an open fence and an unclosed `**` neither break the roll nor lose text: the code so
/// far shows as code, the half-written bold as it is.
#[test]
fn a_half_streamed_answer_draws_what_it_has() {
    let mut panel = asked("write code");
    panel.push("Here:\n\n```rust\nfn main() {\n    let x = 1;");
    let mut harness = harness(panel, "");
    harness.get_by_label_contains("let x = 1;");
    assert!(harness.query_by_label_contains("```").is_none(), "the fence is not text");
    harness.state_mut().panel.push("\n}\n```\n\nAnd **half");
    harness.run_steps(2);
    harness.get_by_label_contains("And **half");
    harness.get_by_label_contains("fn main()");
}

/// Copy and insert still get the Markdown the model wrote, not the rendered text.
#[test]
fn the_last_answer_keeps_the_markdown() {
    let mut panel = ChatPanel::default();
    panel.push_answer("**bold** and `code`");
    let harness = harness(panel, "");
    assert_eq!(harness.state().panel.last_answer(), Some("**bold** and `code`"));
}

/// The last question got no words: Insert has nothing to write, and is off rather than pointing at
/// the answer before it.
#[test]
fn insert_is_off_after_an_answer_without_words() {
    let mut panel = asked("primeira");
    panel.finish(Ok("resposta antiga".into()));
    assert!(panel.ask("segunda"));
    assert!(panel.take_request().is_some());
    panel.finish(Ok(String::new()));
    let harness = harness(panel, "");
    assert!(harness.get_by_label("Insert").accesskit_node().is_disabled(), "Insert would write the older answer");
}

/// A stream that sent only blanks and then failed left no answer: Insert stays off.
#[test]
fn insert_is_off_after_a_partial_answer_of_only_spaces() {
    let mut panel = asked("pergunta");
    panel.push("   \n");
    panel.finish(Err("sem rede".into()));
    let harness = harness(panel, "");
    assert!(harness.get_by_label("Insert").accesskit_node().is_disabled(), "Insert would write blanks");
}

/// An app with no monospace face: code is drawn in the body face instead of failing.
#[test]
fn code_without_a_monospace_face_still_draws() {
    let mut panel = ChatPanel::default();
    panel.push_answer("Run `cargo test`:\n\n```\ncargo test\n```");
    let harness = harness_with(panel, "", false);
    harness.get_by_label("Run cargo test:");
    harness.get_by_label("cargo test");
}

/// The rendered answer passes kittest's accessibility check (every control named) once the ui
/// settles.
#[test]
fn a_rendered_answer_passes_the_accessibility_check() {
    let mut panel = ChatPanel::default();
    panel.push_answer("## Steps\n\n1. **Open** the file\n2. Save it\n\n```\ncode\n```");
    let mut harness = harness(panel, "");
    harness.run();
    harness.get_by_label("Steps");
    harness.get_by_label("1. Open the file");
}

/// A finished answer is read once, not every frame; while an answer streams, only it is read again,
/// and only when it grew.
#[test]
fn finished_answers_are_not_parsed_again_every_frame() {
    let parses = || crate::markdown::PARSES.with(std::cell::Cell::get);
    let mut panel = ChatPanel::default();
    panel.push_answer("# One\n\n**long** answer");
    panel.push_answer("- two\n- items");
    let mut harness = harness(panel, "");
    let settled = parses();
    harness.run_steps(10);
    assert_eq!(parses(), settled, "ten frames, no new parse");

    let panel = &mut harness.state_mut().panel;
    assert!(panel.ask("more"));
    let _ = panel.take_request();
    panel.push("Streaming **so far");
    harness.run_steps(5);
    assert_eq!(parses(), settled + 1, "the streaming answer once, the finished ones not at all");
    harness.state_mut().panel.push(" and more**");
    harness.run_steps(5);
    assert_eq!(parses(), settled + 2, "read again only because it grew");

    // Clearing and a new answer of the same length: read anew, never the old blocks.
    let panel = &mut harness.state_mut().panel;
    panel.clear();
    panel.push_answer("- ONE\n- items");
    harness.run_steps(2);
    harness.get_by_label_contains("ONE");
}

// ---- 3. "Configure a connection first." opens the connection --------------------------------------

/// With no connection, the failure says so and offers the way to the connections form, which the
/// keyboard reaches too.
#[test]
fn no_connection_offers_the_connections_form() {
    let mut panel = asked("hello");
    panel.finish(Err("Configure a connection first.".into()));
    let mut harness = harness(panel, "Configure a connection first.");
    harness.get_by_label("Configure a connection first.");
    harness.get_by_label("Open settings").click();
    harness.run_steps(2);
    assert_eq!(harness.state().actions, vec![ChatAction::Settings]);

    // The keyboard: focus the button, then Enter.
    harness.state_mut().actions.clear();
    harness.get_by_label("Open settings").focus();
    harness.run_steps(1);
    harness.key_press(egui::Key::Enter);
    harness.run_steps(2);
    assert_eq!(harness.state().actions, vec![ChatAction::Settings]);
}

/// A connection that is there: an ordinary failure offers retry, not the form.
#[test]
fn an_ordinary_failure_does_not_offer_the_form() {
    let mut panel = asked("hello");
    panel.finish(Err("Something else went wrong.".into()));
    let harness = harness(panel, "");
    harness.get_by_label("Retry");
    assert!(harness.query_by_label("Open settings").is_none());
}

/// An app whose sentence is not its `not_configured` label says so with `finish_unconfigured`.
#[test]
fn an_app_can_say_there_is_no_connection_in_its_own_words() {
    let mut panel = asked("hello");
    panel.finish_unconfigured("No AI connection yet. Open the AI settings and add one.");
    let mut harness = harness(panel, "");
    harness.get_by_label("No AI connection yet. Open the AI settings and add one.");
    harness.get_by_label("Open settings").click();
    harness.run_steps(2);
    assert_eq!(harness.state().actions, vec![ChatAction::Settings]);
    harness.get_by_label("Retry").click();
    harness.run_steps(2);
    assert_eq!(harness.state().actions, vec![ChatAction::Settings, ChatAction::Retry], "retry stays for after the form");
}

// ---- 4. The app's note stays out of the model's history ----------------------------------------

/// The Writer's case: a line of the app's own under the answer. The reader sees it under the
/// answer; the next request, the copy and the insert never carry it.
#[test]
fn the_apps_note_is_drawn_but_never_sent_copied_or_inserted() {
    let mut panel = asked("Rewrite the document");
    panel.finish(Ok("I rewrote it for you.".into()));
    assert!(panel.set_note("The document was not changed.", NoteTone::Quiet));
    assert_eq!(panel.note(), Some(("The document was not changed.", NoteTone::Quiet)));
    assert_eq!(panel.last_answer(), Some("I rewrote it for you."), "copy and insert get the answer alone");

    let mut harness = harness(panel, "");
    harness.get_by_label("The document was not changed.");
    let answer = harness.get_by_label("I rewrote it for you.").rect();
    let note = harness.get_by_label("The document was not changed.").rect();
    assert!(note.min.y >= answer.max.y, "the note is under its answer");

    let panel = &mut harness.state_mut().panel;
    assert!(panel.ask("And now?"));
    let request = panel.take_request().expect("the next request");
    assert!(request.iter().all(|line| !line.text.contains("was not changed")), "{request:?}");
    assert!(request.iter().any(|line| line.text == "I rewrote it for you."), "the answer itself still goes");
}

/// A warning note is drawn in the warning colour and keeps its text as its accessible name.
#[test]
fn a_warning_note_keeps_its_name() {
    let mut panel = asked("Shorten it");
    panel.finish(Ok("Here it is.".into()));
    assert!(panel.set_note("The document was not changed: it is too long.", NoteTone::Warning));
    let harness = harness(panel, "");
    harness.get_by_label("The document was not changed: it is too long.");
}

/// An answer with no words of its own (only an edit the app applied): the note goes under the
/// question, and still not to the model.
#[test]
fn a_note_without_an_answer_goes_under_the_question() {
    let mut panel = asked("Format it");
    panel.finish(Ok(String::new()));
    assert!(panel.set_note("Edited the document.", NoteTone::Quiet));
    assert_eq!(panel.last_answer(), None);
    assert!(panel.ask("Thanks"));
    let request = panel.take_request().expect("the next request");
    assert!(request.iter().all(|line| !line.text.contains("Edited the document.")), "{request:?}");
}

/// A note replaces the one before on the same turn; clearing the conversation clears the notes;
/// with nothing in the roll there is nothing to put a note under.
#[test]
fn notes_follow_their_turns() {
    let mut panel = ChatPanel::default();
    assert!(!panel.set_note("orphan", NoteTone::Quiet), "no turn to put it under");
    panel.push_answer("answer");
    assert!(panel.set_note("first", NoteTone::Quiet));
    assert!(panel.set_note("second", NoteTone::Warning));
    assert_eq!(panel.note(), Some(("second", NoteTone::Warning)));
    panel.clear();
    assert_eq!(panel.note(), None);
}

/// The colour `text` was painted in (the first text shape that holds it).
fn painted(harness: &Harness<'_, State>, text: &str) -> egui::Color32 {
    painted_any(harness, text)
}

/// The app's quiet note, the failure's provider line and the chip are read, not glanced at: each
/// one reaches WCAG AA (4.5:1) on egui's dark and light panels. egui's weak text is about 2.7:1 on
/// its dark panel.
#[test]
fn the_quiet_texts_reach_aa_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut panel = asked("pergunta");
        panel.finish(Ok("resposta".into()));
        assert!(panel.set_note("The document was not changed.", NoteTone::Quiet));
        assert!(panel.ask("outra"));
        assert!(panel.take_request().is_some());
        panel.finish(Err(r#"HTTP 401 Unauthorized: {"error":{"message":"Incorrect API key provided."}}"#.into()));
        let state = State { panel, not_configured: "", actions: Vec::new() };
        let mut harness =
            Harness::builder().with_size(egui::vec2(420.0, 640.0)).with_theme(theme).with_context_setup(|ctx| fonts(ctx, true)).build_ui_state(
                |ui, state: &mut State| {
                    let _ = state.panel.show(ui, &labels(state.not_configured));
                },
                state,
            );
        harness.run_steps(3);
        let visuals = harness.ctx.global_style().visuals.clone();
        let failure = crate::contrast::over(visuals.warn_fg_color.gamma_multiply(0.12), visuals.panel_fill);
        for (text, background) in [
            ("The document was not changed.", visuals.panel_fill),
            ("Incorrect API key provided.", failure),
            ("The provider refused the API key.", failure),
            ("qa-model", visuals.panel_fill),
        ] {
            let contrast = crate::contrast::ratio(crate::contrast::over(painted(&harness, text), background), background);
            assert!(contrast >= crate::contrast::AA_TEXT, "{theme:?}: {text:?} at {contrast:.2}:1");
        }
    }
}

fn chip_words(_: &ContextInfo) -> String {
    "reading: the note".to_string()
}

/// The panel and its strip and form as an app shows them: a streaming answer in the strip, a
/// request with a document behind it (the chip), and the connections form open.
struct Whole {
    panel: ChatPanel,
    strip: crate::strip::StatusStrip,
    form: crate::connections::ConnectionsPanel,
}

/// The chip, the strip and the form's captions reach WCAG AA too, on the fill each is painted on.
#[test]
fn the_chip_the_strip_and_the_form_captions_reach_aa_in_both_themes() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let mut panel = ChatPanel::default();
        panel.set_context(Some(crate::policy::ContextSource::new(
            crate::policy::ContextKind::Note,
            "the note",
            "text",
            1_000,
            crate::policy::Side::Tail,
        )));
        assert!(panel.ask("pergunta"));
        assert!(panel.take_request().is_some());
        let mut strip = crate::strip::StatusStrip::default();
        strip.begin();
        strip.push("the streaming tail");
        let mut form = crate::connections::ConnectionsPanel::default();
        form.open_with(None);
        let mut harness =
            Harness::builder().with_size(egui::vec2(900.0, 700.0)).with_theme(theme).with_context_setup(|ctx| fonts(ctx, true)).build_ui_state(
                |ui, whole: &mut Whole| {
                    let _ = whole.strip.show(ui, crate::strip::StripLabels { stop: "Stop", dismiss: "Dismiss" });
                    let mut words = labels("");
                    words.chip = &chip_words;
                    let _ = whole.panel.show(ui, &words);
                    let _ = whole.form.show(ui.ctx(), &form_labels());
                },
                Whole { panel, strip, form },
            );
        harness.run_steps(3);
        let visuals = harness.ctx.global_style().visuals.clone();
        for (text, background) in [
            ("reading: the note", visuals.panel_fill),
            ("the streaming tail", visuals.panel_fill),
            ("Provider", visuals.window_fill),
            ("Empty uses the provider's own address.", visuals.window_fill),
        ] {
            let contrast = crate::contrast::ratio(crate::contrast::over(painted_any(&harness, text), background), background);
            assert!(contrast >= crate::contrast::AA_TEXT, "{theme:?}: {text:?} at {contrast:.2}:1");
        }
    }
}

/// [`painted`] for any harness state.
fn painted_any<S>(harness: &Harness<'_, S>, text: &str) -> egui::Color32 {
    fn find(shape: &egui::Shape, text: &str) -> Option<egui::Color32> {
        match shape {
            egui::Shape::Text(shape) if shape.galley.job.text.contains(text) => {
                let section = shape.galley.job.sections.first().map_or(egui::Color32::PLACEHOLDER, |section| section.format.color);
                let color = if section == egui::Color32::PLACEHOLDER { shape.fallback_color } else { section };
                Some(shape.override_text_color.unwrap_or(color))
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| find(shape, text)),
            _ => None,
        }
    }
    harness.output().shapes.iter().find_map(|clipped| find(&clipped.shape, text)).unwrap_or_else(|| panic!("{text:?} was not painted"))
}

fn form_labels() -> crate::connections::Labels<'static> {
    crate::connections::Labels {
        title: "AI connections",
        provider: "Provider",
        base_url: "Base URL",
        model: "Model",
        api_key: "API key",
        list_models: "Fetch models",
        save: "Save",
        cancel: "Cancel",
        hint_url: "Empty uses the provider's own address.",
        hint_key: "The key stays in the keychain.",
        close: "Close",
        needs_key: "Paste the key first.",
        needs_url: "Choose a provider first.",
        needs_model: "Choose a model first.",
    }
}
