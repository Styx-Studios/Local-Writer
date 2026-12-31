//! Closing the app with something open in it: by an update, by its other ways out, and at the end of the
//! session of the system.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use egui_kittest::kittest::Queryable;
use localwriter_ai::Stream;
use serde_json::{Value, json};

use super::*;
use crate::file_dialogs::{AfterPick, FileDialogRequest};
use crate::{Services, file_browser, updates_ui};

/// A folder of one test, gone with it.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let name = format!("localwriter-closing-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir(&folder).unwrap();
        Self(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if let Err(why) = std::fs::remove_dir_all(&self.0) {
            eprintln!("left behind: {} ({why})", self.0.display());
        }
    }
}

/// An app with a document open, and nothing changed in it.
fn app() -> WordApp {
    WordApp::new(localwriter_engine::Session::new(localwriter_doc::Document::from_text("One two three.")), Services::default())
}

fn run(app: &mut WordApp, id: &str, params: Value) -> Value {
    app.run(id, params).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn change(app: &mut WordApp) {
    run(app, "text.insert", json!({"text": "New "}));
}

/// A second document in a window of its own, which is the one drawn.
fn another_window(app: &mut WordApp) {
    let windows = app.windows.others().count();
    run(app, "file.new", json!({}));
    app.sync_document();
    assert_eq!(app.windows.others().count(), windows + 1);
}

/// One turn of the update card, with `answer` in the place of the real card's. Returns what the card was
/// told about closing the app (what holds it, or `None`), and what the windows were asked.
fn card_step(app: &mut WordApp, input: egui::RawInput, answer: Action) -> (Option<String>, Vec<egui::ViewportCommand>) {
    let ctx = egui::Context::default();
    let mut answer = Some(answer);
    let mut told = None;
    let mut output = ctx.run_ui(input, |ui| {
        if let Some(answer) = answer.take() {
            app.update_step(ui.ctx(), |_, _, held_by| {
                told = Some(held_by.map(str::to_string));
                answer
            });
        }
    });
    // Nothing paints here.
    output.textures_delta.clear();
    // egui itself tells the window its theme in the first frame.
    let theirs = |command: &egui::ViewportCommand| matches!(command, egui::ViewportCommand::SetTheme(_));
    (told.unwrap(), output.viewport_output.into_values().flat_map(|view| view.commands).filter(|c| !theirs(c)).collect())
}

/// [`card_step`] as whether the app may close.
fn update_step(app: &mut WordApp, input: egui::RawInput, answer: Action) -> (bool, Vec<egui::ViewportCommand>) {
    let (held_by, commands) = card_step(app, input, answer);
    (held_by.is_none(), commands)
}

fn can_close(app: &mut WordApp) -> bool {
    update_step(app, egui::RawInput::default(), Action::None).0
}

// ── What an update waits for ────────────────────────────────────────────────────────────────────────────

/// Each kind of thing left open, one at a time in an app that could close.
#[test]
fn an_update_waits_for_what_a_close_would_lose() {
    type Open = fn(&mut WordApp);
    fn draft(app: &mut WordApp) {
        run(app, "select.all", json!({}));
        run(app, "review.newComment", json!({"text": "First"}));
        app.session.dirty = false;
        let id = *app.session.doc.comments.keys().next().unwrap();
        crate::panes::draft_for_test(app, id, "Typed");
    }
    fn dialog(app: &mut WordApp) {
        app.dialog = Dialog::open("watermark", app);
        assert!(app.dialog.is_some());
    }
    let cases: [(&str, Open); 18] = [
        ("an unsaved document", change),
        ("a document in another window", |app| {
            change(app);
            another_window(app);
        }),
        ("a comment being typed", draft),
        ("a comment typed in another window", |app| {
            draft(app);
            another_window(app);
        }),
        ("a dialog", dialog),
        ("a dialog in another window", |app| {
            dialog(app);
            another_window(app);
            assert!(app.dialog.is_none());
        }),
        ("a colour being mixed", |app| {
            run(app, "ui.dialog", json!({"name": "colors"}));
            assert!(app.colors.is_some());
        }),
        ("a colour being mixed in another window", |app| {
            run(app, "ui.dialog", json!({"name": "colors"}));
            another_window(app);
            assert!(app.colors.is_none());
        }),
        ("the password that restricts editing", |app| {
            app.restrict.open = true;
            app.restrict.asking = true;
        }),
        ("a file dialog", |app| {
            app.services.file_dialog = Some(Box::new(|_| {
                let (answer, rx) = std::sync::mpsc::channel();
                std::mem::forget(answer);
                rx
            }));
            run(app, "file.open", json!({}));
            assert!(app.file_dialog.is_some());
        }),
        ("the app's own file list", |app| {
            let open = FileDialogRequest::Open { purpose: "picture".into() };
            app.file_browser.open = Some(Box::new(file_browser::FileBrowser::new(open, AfterPick::Picture, std::env::temp_dir(), false)));
        }),
        ("the connections of the assistant", |app| app.ai.settings_open = true),
        ("what the assistant should write", |app| app.ai.artifact.dialog = true),
        ("an answer of the assistant", |app| {
            let (stream, deltas, done) = Stream::by_hand();
            std::mem::forget((deltas, done));
            app.ai.ask_for_test(stream);
        }),
        ("a document of the assistant", |app| {
            let (stream, deltas, done) = Stream::by_hand();
            std::mem::forget((deltas, done));
            app.ai.artifact.ask_for_test(stream);
        }),
        ("a citation", |app| app.zotero.busy = Some(localwriter_zotero::client::Command::Refresh)),
        ("a question of Zotero's", |app| app.zotero.alert_for_test()),
        ("a print job", |app| {
            app.printing.printers = vec![crate::printing::Printer { name: "Test Printer".into(), label: String::new(), default: true }];
            app.printing.settings.printer = "Test Printer".into();
            app.services.print_native = Some(Box::new(|_, _, _, _| {
                let (answer, rx) = std::sync::mpsc::channel();
                std::mem::forget(answer);
                rx
            }));
            run(app, "file.print", json!({}));
            run(app, "ui.print", json!({}));
        }),
    ];
    let missed: Vec<_> = cases
        .iter()
        .filter(|(what, open)| {
            let mut app = app();
            assert!(can_close(&mut app), "{what}: before");
            open(&mut app);
            can_close(&mut app)
        })
        .map(|(what, _)| what)
        .collect();
    assert!(missed.is_empty(), "closes over {missed:?}");
}

/// A dialog that holds what was typed or chosen in it holds the update; one that only shows, or asks
/// again, does not.
#[test]
fn an_update_waits_for_a_dialog_with_something_in_it() {
    let mut app = app();
    for (name, waits) in [
        ("font", true),
        ("paragraph", true),
        ("find", true),
        ("link", true),
        ("pageSetup", true),
        ("customizeKeyboard", true),
        ("about", false),
        ("wordCount", false),
        ("zoom", false),
    ] {
        app.dialog = Dialog::open(name, &mut app);
        assert!(app.dialog.is_some(), "{name}");
        assert_eq!(!can_close(&mut app), waits, "{name}");
    }
    app.dialog = Some(Dialog::DiscardRecovery { id: "1".into(), name: "Report".into() });
    assert!(can_close(&mut app), "the copy stays, and is offered again");
}

/// A server that never answers does not hold updates for good; an answer that still arrives does,
/// however long.
#[test]
fn work_that_stopped_moving_holds_an_update_for_a_while_only() {
    let mut app = app();
    let ctx = egui::Context::default();
    let start = Instant::now();
    let minutes = |n: u64| start + Duration::from_secs(n * 60);
    let (stream, deltas, done) = Stream::by_hand();
    app.ai.ask_for_test(stream);
    assert!(app.open_work(&ctx, start).is_some() && app.open_work(&ctx, minutes(9)).is_some());
    deltas.send("One more sentence.".into()).unwrap();
    app.ai.poll(&mut app.session, &mut |_| {});
    assert!(app.open_work(&ctx, minutes(12)).is_some() && app.open_work(&ctx, minutes(21)).is_some(), "it moved at 12");
    assert!(!app.open_work(&ctx, minutes(23)).is_some(), "nothing new in 11 minutes");
    done.send(Ok("One more sentence.".into())).unwrap();
    app.ai.poll(&mut app.session, &mut |_| {});
    assert!(!app.open_work(&ctx, minutes(24)).is_some());
    // The next piece of work starts anew.
    app.zotero.busy = Some(localwriter_zotero::client::Command::Refresh);
    assert!(app.open_work(&ctx, minutes(25)).is_some());
}

#[test]
fn an_update_waits_for_a_drag_only_while_the_button_is_down() {
    let mut app = app();
    let pos = egui::pos2(10.0, 10.0);
    let button = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    let input = |events| egui::RawInput { events, ..Default::default() };
    assert!(!update_step(&mut app, input(vec![egui::Event::PointerMoved(pos), button(true)]), Action::None).0);
    assert!(update_step(&mut app, input(vec![egui::Event::PointerMoved(pos), button(true), button(false)]), Action::None).0);
}

/// The card says what to do, and not "save your documents" whatever it is.
#[test]
fn an_update_says_what_it_waits_for() {
    let says = |app: &mut WordApp, input| card_step(app, input, Action::None).0.unwrap();
    let mut held = app();
    let pressed = egui::RawInput {
        events: vec![egui::Event::PointerButton {
            pos: egui::pos2(10.0, 10.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }],
        ..Default::default()
    };
    assert!(says(&mut held, pressed).starts_with("Finish or cancel what you are drawing or typing first"));
    held.zotero.busy = Some(localwriter_zotero::client::Command::Refresh);
    assert!(says(&mut held, Default::default()).starts_with("Wait for the work in progress to finish first"));
    change(&mut held);
    assert!(says(&mut held, Default::default()).starts_with("Save or close your documents first"));
    held.dialog = Dialog::open("bookmark", &mut held);
    assert!(says(&mut held, Default::default()).starts_with("Answer or close the open dialog first"));
}

// ── The close itself ────────────────────────────────────────────────────────────────────────────────────

/// The card closed the window it was drawn in: with another one open, the app stayed, and the update
/// waited for it for good.
#[test]
fn the_close_of_an_update_ends_the_app_with_every_window() {
    let mut app = app();
    another_window(&mut app);
    let link = "https://example.invalid/";
    assert_eq!(update_step(&mut app, egui::RawInput::default(), Action::OpenUrl(link.into())), (true, vec![]));
    assert!(!app.quit_requested);
    assert_eq!(update_step(&mut app, egui::RawInput::default(), Action::Close), (true, vec![]), "no window is closed by itself");
    assert!(app.quit_requested);
}

/// The document changed between the card's answer and the close: the question of every close comes up,
/// nothing is lost.
#[test]
fn the_close_of_an_update_still_asks_about_an_unsaved_document() {
    let mut app = app();
    change(&mut app);
    assert_eq!(update_step(&mut app, egui::RawInput::default(), Action::Close), (false, vec![]));
    assert!(!app.quit_requested && matches!(app.dialog, Some(Dialog::SaveChanges { .. })));
}

fn a_release() -> craft_update::Release {
    // No file of it is for any system: not even an app that forgets to refuse gets to the network or to a
    // file.
    let nothing = craft_update::Asset { name: "nothing.txt".into(), size: 0, url: String::new(), sha256: None };
    craft_update::Release {
        tag: "v99.0.0".into(),
        version: None,
        name: "Local Writer v99.0.0".into(),
        published_at: None,
        html_url: "https://example.invalid/v99.0.0".into(),
        notes: String::new(),
        prerelease: false,
        assets: vec![nothing],
    }
}

fn harness(app: WordApp) -> egui_kittest::Harness<'static, WordApp> {
    egui_kittest::Harness::builder().with_size(egui::vec2(1200.0, 900.0)).build_ui_state(
        |ui, app: &mut WordApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    )
}

/// The real card, as each frame shows it: over an unsaved document, UPDATE AND RESTART is refused and
/// nothing is installed.
///
/// A program run by cargo is offered only the download, unless a variable says otherwise, and a debug
/// build alone reads it: the test runs itself again with that variable.
#[cfg(debug_assertions)]
#[test]
fn the_update_card_of_the_frame_refuses_over_an_unsaved_document() {
    const NAME: &str = "closing::tests::the_update_card_of_the_frame_refuses_over_an_unsaved_document";
    if std::env::var_os(craft_update::self_update::DEV_VAR).is_none() {
        let mut again = std::process::Command::new(std::env::current_exe().unwrap());
        again.args(["--exact", NAME, "--nocapture"]).env(craft_update::self_update::DEV_VAR, "1").env_remove("CRAFT_UPDATE_TEST_DIR");
        let again = again.output().unwrap();
        let said = String::from_utf8_lossy(&again.stdout);
        assert!(again.status.success() && said.contains("1 passed"), "{said}\n{}", String::from_utf8_lossy(&again.stderr));
        return;
    }
    let folder = Folder::new();
    let mut app = app();
    change(&mut app);
    app.updates_rt.updater = updates_ui::updater_in(&folder.0);
    let mut h = harness(app);
    h.run_steps(2);
    h.state_mut().updates_rt.updater.offer_without_a_pause(a_release());
    h.run_steps(3);
    h.get_by_label("UPDATE AND RESTART").click();
    h.run_steps(3);
    h.get_by_label_contains("Save or close your documents first");
    assert!(h.state().session.dirty && !h.state().quit_requested);
}

/// The offer is drawn over everything: it goes before the app asks whether to save, whichever command
/// closes.
#[test]
fn the_offer_of_an_update_leaves_before_the_question_about_saving() {
    type Way = (&'static str, fn(&mut WordApp));
    let ways: [Way; 5] = [
        ("Close", |app| {
            app.run("file.close", json!({})).ok();
        }),
        ("New, in one window", |app| {
            app.windows.single();
            app.run("file.close", json!({"quit": true})).ok();
        }),
        ("the window", |app| assert!(!app.close_requested())),
        ("Exit", |app| assert!(!app.quit())),
        ("the window, with the document in another", |app| {
            another_window(app);
            app.updates_rt.updater.offer_without_a_pause(a_release());
            assert!(!app.close_requested());
        }),
    ];
    for (way, close) in ways {
        let mut app = app();
        change(&mut app);
        app.updates_rt.updater.offer_without_a_pause(a_release());
        assert!(app.updates_rt.updater.prompt_open());
        close(&mut app);
        assert!(matches!(app.dialog, Some(Dialog::SaveChanges { .. })), "{way}: nothing asked");
        assert!(!app.updates_rt.updater.prompt_open(), "{way}: the offer covers the question");
    }
}

/// Every question about saving is asked through the one way that puts the offer away.
#[test]
fn nothing_else_opens_the_question_about_saving() {
    let mut asking = Vec::new();
    for name in crate::system_tests::sources().iter().filter(|name| name.starts_with("crates/ui-egui/src/")) {
        let text = crate::system_tests::source(name);
        let code = text.strip_suffix(crate::system_tests::tests_of(name, &text)).unwrap();
        let code = crate::system_tests::squeezed(code);
        asking.extend(code.match_indices("Some(Dialog::SaveChanges{").chain(code.match_indices("Some(dialogs::Dialog::SaveChanges{")).filter_map(
            |(at, what)| {
                let made = code[..at].ends_with("self.dialog=") || code[..at].ends_with("app.dialog=");
                made.then(|| format!("{name}: {}", &code[at..(at + what.len() + 20).min(code.len())]))
            },
        ));
    }
    assert_eq!(asking.len(), 1, "asks by itself: {asking:#?}");
}

// ── What a person's close waits for ─────────────────────────────────────────────────────────────────────

const HELD: &str = "Something is still being edited. Finish or cancel it, then close.";

/// The dialog `name` as a person sees it, a few passes after it came up.
fn harness_with_dialog(name: &str) -> egui_kittest::Harness<'static, WordApp> {
    let mut h = harness(app());
    h.run_steps(3);
    let dialog = Dialog::open(name, h.state_mut());
    h.state_mut().dialog = dialog;
    h.run_steps(5);
    assert!(h.state().dialog.is_some(), "{name}");
    h
}

/// A dialog nobody touched goes with the window; one with something typed in it stays, says so where it is seen, and is
/// not replaced by the question about the document.
#[test]
fn a_changed_dialog_holds_the_close_and_says_so() {
    for name in ["watermark", "bookmark", "font", "paragraph", "pageSetup", "find"] {
        let mut h = harness_with_dialog(name);
        // At once, or as soon as the field that has the keyboard since the dialog opened lets it go.
        let closes = h.state_mut().close_requested();
        h.run_steps(3);
        assert!(closes || h.state().quit_requested, "{name}: nobody changed it");
    }
    for unsaved in [false, true] {
        let mut h = harness_with_dialog("bookmark");
        if unsaved {
            h.state_mut().session.dirty = true;
        }
        let Some(Dialog::Bookmark { name, .. }) = &mut h.state_mut().dialog else { panic!("the dialog") };
        name.push_str("Chapter");
        assert!(!h.state_mut().close_requested(), "unsaved {unsaved}");
        h.run_steps(2);
        assert!(matches!(&h.state().dialog, Some(Dialog::Bookmark { name, .. }) if name.ends_with("Chapter")), "unsaved {unsaved}");
        assert!(!h.state().quit_requested);
        assert!(h.query_all_by_label(HELD).count() > 1, "over the page and on the status bar");

        // Cancelled, nothing holds the close any more.
        h.state_mut().dialog = None;
        h.run_steps(2);
        assert_eq!(h.state_mut().close_requested(), !unsaved);
        assert_eq!(matches!(h.state().dialog, Some(Dialog::SaveChanges { .. })), unsaved);
    }
}

/// Another page of a dialog, or another row of its list, is no change: the close goes on. What is set on any page is.
#[test]
fn looking_around_in_a_dialog_does_not_hold_the_close() {
    type Turn = fn(&mut Dialog);
    let cases: [(&str, Turn, Turn); 7] = [
        (
            "paragraph",
            |d| {
                if let Dialog::Paragraph { tab, .. } = d {
                    *tab = 1
                }
            },
            |d| {
                if let Dialog::Paragraph { keep_next, .. } = d {
                    *keep_next = !*keep_next;
                }
            },
        ),
        (
            "borders",
            |d| {
                if let Dialog::Borders { form } = d {
                    form.tab = 2
                }
            },
            |d| {
                if let Dialog::Borders { form } = d {
                    form.fill = "FF0000".into();
                }
            },
        ),
        (
            "link",
            |d| {
                if let Dialog::Link { place, targets, .. } = d {
                    (*place, *targets) = (true, Some(json!([])));
                }
            },
            |d| {
                if let Dialog::Link { url, .. } = d {
                    url.push_str("example.org");
                }
            },
        ),
        (
            "bookmark",
            |d| {
                if let Dialog::Bookmark { by_location, .. } = d {
                    *by_location = !*by_location
                }
            },
            |d| {
                if let Dialog::Bookmark { name, .. } = d {
                    name.push_str("Chapter");
                }
            },
        ),
        (
            "symbol",
            |d| {
                if let Dialog::Insert(form) = d
                    && let InsertDialog::Symbol(f) = &mut **form
                {
                    f.tab = 1
                }
            },
            |d| {
                if let Dialog::Insert(form) = d
                    && let InsertDialog::Symbol(f) = &mut **form
                {
                    f.special = 3
                }
            },
        ),
        (
            "autoCorrect",
            |d| {
                if let Dialog::Review(form) = d
                    && let ReviewDialog::AutoCorrect(f) = &mut **form
                {
                    f.tab = 1
                }
            },
            |d| {
                if let Dialog::Review(form) = d
                    && let ReviewDialog::AutoCorrect(f) = &mut **form
                {
                    f.from.push_str("teh")
                }
            },
        ),
        (
            "customProperties",
            |d| {
                if let Dialog::CustomProperties(form) = d {
                    form.select(1)
                }
            },
            |d| {
                if let Dialog::CustomProperties(form) = d {
                    form.value.push_str(" and more");
                }
            },
        ),
    ];
    for (name, look, change) in cases {
        let mut app = app();
        let property = |name: &str| localwriter_doc::CustomProp { name: name.into(), kind: "lpwstr".into(), value: "Value".into() };
        app.session.doc.custom_props = vec![property("First"), property("Second")];
        let mut dialog = Dialog::open(name, &mut app).unwrap_or_else(|| panic!("{name}"));
        let mut begun = Begun::default();
        begun.see(&egui::Context::default(), egui::Id::unique(name), &dialog);
        look(&mut dialog);
        assert!(!begun.changed(&dialog), "{name}: nobody changed anything");
        change(&mut dialog);
        assert!(begun.changed(&dialog), "{name}: what was set would be lost");
    }
}

/// Paste Special carries the whole clipboard, which is not read to tell whether the person chose something.
#[test]
fn the_clipboard_in_paste_special_is_not_read_for_changes() {
    let dialog = |payload: &str, choice| Dialog::PasteSpecial {
        formats: vec!["html".into(), "text".into()],
        choice,
        payload: json!({"html": payload}),
        note: String::new(),
    };
    assert_eq!(content(&dialog("a", 0)), content(&dialog("another", 0)));
    assert_ne!(content(&dialog("a", 0)), content(&dialog("a", 1)));
}

/// Every way to close the document leaves a changed dialog where it is, and closes over one that nobody changed.
#[test]
fn no_way_to_close_a_document_takes_a_changed_dialog_with_it() {
    type Way = (&'static str, fn(&mut egui_kittest::Harness<'static, WordApp>));
    let ways: [Way; 3] = [
        ("Ctrl+W on the page", |h| {
            h.state_mut().canvas.want_focus = true;
            h.run_steps(3);
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::W);
        }),
        ("File › Close", |h| {
            run(h.state_mut(), "file.close", json!({}));
        }),
        ("the window's button", |h| {
            let shown = h.state().windows.shown();
            h.state_mut().close_window(shown);
        }),
    ];
    for (way, close) in ways {
        for unsaved in [false, true] {
            let mut h = harness_with_dialog("bookmark");
            let document = h.state().session.document_id();
            h.state_mut().session.dirty = unsaved;
            let Some(Dialog::Bookmark { name, .. }) = &mut h.state_mut().dialog else { panic!("the dialog") };
            name.push_str("Chapter");
            close(&mut h);
            h.run_steps(3);
            assert!(
                matches!(&h.state().dialog, Some(Dialog::Bookmark { name, .. }) if name.ends_with("Chapter")),
                "{way}, unsaved {unsaved}: the dialog is gone"
            );
            assert!(h.state().has_document() && h.state().session.is_open(document), "{way}, unsaved {unsaved}: closed");
            // Over the page and on the status bar.
            assert!(h.query_all_by_label(HELD).count() > 1, "{way}, unsaved {unsaved}: it does not say why");
        }
        let mut h = harness_with_dialog("bookmark");
        h.state_mut().session.dirty = true;
        close(&mut h);
        h.run_steps(3);
        assert!(matches!(h.state().dialog, Some(Dialog::SaveChanges { .. })), "{way}: nobody changed the dialog");
    }
}

/// The app does not quit over a dialog changed in another window.
#[test]
fn a_dialog_changed_in_another_window_holds_the_app() {
    let mut app = app();
    app.dialog = Dialog::open("bookmark", &mut app);
    let ctx = egui::Context::default();
    app.begun.see(&ctx, egui::Id::unique("the dialog"), app.dialog.as_ref().unwrap());
    let first = app.windows.shown();
    another_window(&mut app);
    assert!(app.quit(), "nobody changed it");
    app.quit_requested = false;
    app.show_window(first);
    let Some(Dialog::Bookmark { name, .. }) = &mut app.dialog else { panic!("the dialog") };
    name.push_str("Chapter");
    let other = app.windows.other_with(|_| true).unwrap();
    app.show_window(other);
    assert!(app.dialog.is_none());
    assert!(!app.quit() && !app.quit_requested);
    assert_eq!(app.windows.shown(), first, "the window that holds it comes forward");
}

/// The description of a table that is still in its field: the close asks about the document, which has it by then.
#[test]
fn what_is_in_a_field_is_asked_about() {
    type Way = (&'static str, fn(&mut WordApp));
    let ways: [Way; 2] = [
        ("the window", |app| assert!(!app.close_requested(), "the text is not in the document yet")),
        ("Ctrl+W", |app| {
            run(app, "file.close", json!({}));
        }),
    ];
    for (way, close) in ways {
        let mut h = harness(app());
        run(h.state_mut(), "insert.table", json!({"rows": 2, "cols": 2}));
        h.state_mut().session.view.alt_text_pane = true;
        h.run_steps(3);
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Title:").focus();
        h.run_steps(2);
        assert!(h.state().begun.field, "{way}: the field has the keyboard");
        h.event(egui::Event::Text("Prices".into()));
        h.run_steps(2);
        h.state_mut().session.dirty = false;
        close(h.state_mut());
        assert!(!h.state().quit_requested, "{way}");
        let has_it = |h: &egui_kittest::Harness<'static, WordApp>| serde_json::to_string(&h.state().session.doc).unwrap().contains("Prices");
        assert!(h.state().dialog.is_none() || has_it(&h), "{way}: it asked with the text still in the field");
        h.run_steps(3);
        assert!(matches!(h.state().dialog, Some(Dialog::SaveChanges { .. })), "{way}: nothing asked");
        assert!(serde_json::to_string(&h.state().session.doc).unwrap().contains("Prices"), "{way}: the text is lost");
    }
}

/// A field with nothing new in it delays the close by a pass, and does not stop it.
#[test]
fn an_unchanged_field_does_not_stop_the_close() {
    let mut h = harness(app());
    run(h.state_mut(), "insert.table", json!({"rows": 2, "cols": 2}));
    h.state_mut().session.view.alt_text_pane = true;
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Title:").focus();
    h.run_steps(2);
    h.state_mut().session.dirty = false;
    assert!(!h.state_mut().close_requested());
    h.run_steps(3);
    assert!(h.state().quit_requested);
}

/// Quitting asks about the unsaved document of one window, and not before the field in use in the window of another has
/// given its text: that document is asked about too.
#[test]
fn quitting_takes_the_text_of_a_field_in_another_window_first() {
    let mut h = harness(app());
    run(h.state_mut(), "insert.table", json!({"rows": 2, "cols": 2}));
    h.state_mut().session.view.alt_text_pane = true;
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Title:").focus();
    h.run_steps(2);
    h.event(egui::Event::Text("Prices".into()));
    h.run_steps(2);
    assert!(h.state().begun.field, "the field has the keyboard");
    h.state_mut().session.dirty = false;
    let table = h.state().session.document_id();

    another_window(h.state_mut());
    change(h.state_mut());
    let changed = h.state().session.document_id();
    assert_ne!(changed, table);
    assert!(!h.state_mut().close_requested());
    let has_it = |app: &mut WordApp| app.session.with_document(table, |s| serde_json::to_string(&s.doc).unwrap().contains("Prices")).unwrap();
    assert!(h.state().dialog.is_none() || has_it(h.state_mut()), "it asked with the text still in the field");
    h.run_steps(4);
    let mut asked = Vec::new();
    for _ in 0..2 {
        assert!(matches!(h.state().dialog, Some(Dialog::SaveChanges { .. })), "asked about {asked:?} only");
        let id = h.state().session.document_id();
        if id == table {
            assert!(serde_json::to_string(&h.state().session.doc).unwrap().contains("Prices"), "the text is lost");
        }
        asked.push(id);
        run(h.state_mut(), "ui.saveChanges", json!({"answer": "dontSave"}));
        h.run_steps(3);
    }
    asked.sort_unstable();
    let mut both = [table, changed];
    both.sort_unstable();
    assert_eq!(asked, both);
    assert!(h.state().quit_requested);
}

/// The menu of the page would be over the question, and take its keys.
#[test]
fn a_close_puts_the_open_menu_away() {
    let mut h = harness(app());
    h.run_steps(3);
    h.state_mut().canvas.context_menu_from_keys = true;
    h.run_steps(3);
    assert!(h.state().canvas.context_menu_open);
    change(h.state_mut());
    assert!(!h.state_mut().close_requested());
    h.run_steps(2);
    assert!(!h.state().canvas.context_menu_open && !egui::Popup::is_any_open(&h.ctx));
    assert!(matches!(h.state().dialog, Some(Dialog::SaveChanges { .. })));

    // A menu of the ribbon.
    let mut h = harness(app());
    h.state_mut().ui.tab = "Insert".into();
    h.run_steps(3);
    h.get_by_label("Add a Table").click();
    h.run_steps(3);
    assert!(egui::Popup::is_any_open(&h.ctx));
    change(h.state_mut());
    assert!(!h.state_mut().close_requested());
    h.run_steps(2);
    assert!(!egui::Popup::is_any_open(&h.ctx), "it covers the question");
    assert!(matches!(h.state().dialog, Some(Dialog::SaveChanges { .. })));
}

// ── The end of the session of the system ────────────────────────────────────────────────────────────────

/// The next run brings a comment and a reply that were being typed back to their fields, said to be not sent, and the
/// document has only what was sent.
#[test]
fn comments_being_typed_come_back_to_their_fields() {
    let folder = Folder::new();
    let root = folder.0.join("recovery");
    let mut before = app();
    before.session.enable_recovery(root.clone(), std::sync::Arc::new(|| {})).unwrap();
    run(&mut before, "select.all", json!({}));
    run(&mut before, "review.newComment", json!({"text": "First"}));
    let id = *before.session.doc.comments.keys().next().unwrap();
    crate::panes::draft_for_test(&mut before, id, "Being typed");
    crate::panes::reply_for_test(&mut before, id, "An answer");
    let left = before.save_for_session_end(Instant::now() + Duration::from_secs(20), || {});
    assert_eq!(left, SessionEndCopies::default());
    drop(before);

    let mut app = app();
    app.session.enable_recovery(root, std::sync::Arc::new(|| {})).unwrap();
    let mut h = egui_kittest::Harness::builder().with_size(egui::vec2(1440.0, 900.0)).build_ui_state(
        |ui, app: &mut WordApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    let until = |h: &mut egui_kittest::Harness<'_, WordApp>, what: &str, done: fn(&WordApp) -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(h.state()) {
            assert!(Instant::now() < end, "{what}");
            h.run_steps(1);
            std::thread::sleep(Duration::from_millis(5));
        }
        h.run_steps(4);
    };
    until(&mut h, "no copy", |app| !app.session.recovery_documents().is_empty());
    let copy = h.state().session.recovery_documents().remove(0).id;
    run(h.state_mut(), "file.recover", json!({"restore": copy}));
    until(&mut h, "never restored", |app| !app.session.doc.comments.is_empty());

    let app = h.state();
    let texts: Vec<_> = app.session.doc.comments.values().map(|c| app.session.doc.plain_text(localwriter_doc::StoryRef::Part(c.part))).collect();
    assert_eq!(texts, ["First"], "a comment nobody sent is in the document");
    assert_eq!(crate::panes::comment_draft(app, id).as_deref(), Some("Being typed"));
    let marks = egui_kittest::kittest::Queryable::query_all_by_label(&h, "Not sent").count();
    assert!(marks >= 2, "{marks} of the two fields say so");
    crate::panes::flush_comment_drafts(h.state_mut()).unwrap();
    assert_eq!(h.state().session.doc.comments.len(), 2, "sent when the person sends them");
}

/// Comments typed and not yet sent, in the window drawn and in another, are in the copies, and only
/// there: the end may be cancelled, and nobody sent them.
#[test]
fn the_end_of_the_session_copies_the_comments_being_typed_and_sends_none() {
    let folder = Folder::new();
    let root = folder.0.join("recovery");
    let mut app = app();
    app.session.enable_recovery(root.clone(), std::sync::Arc::new(|| {})).unwrap();
    let drafts = |app: &mut WordApp, text: &str, reply: &str| {
        run(app, "select.all", json!({}));
        run(app, "review.newComment", json!({"text": "First"}));
        let id = *app.session.doc.comments.keys().next().unwrap();
        crate::panes::draft_for_test(app, id, text);
        crate::panes::reply_for_test(app, id, reply);
        id
    };
    let first = app.session.document_id();
    drafts(&mut app, "Typed in one", "Answered in one");
    another_window(&mut app);
    change(&mut app);
    let id = drafts(&mut app, "Typed in the other", "Answered in the other");
    let comments = |app: &mut WordApp| {
        let mut texts = Vec::new();
        for d in app.session.documents() {
            let of = |s: &mut localwriter_engine::Session| {
                let parts: Vec<_> = s.doc.comments.values().map(|c| c.part).collect();
                parts.into_iter().map(|part| s.doc.plain_text(localwriter_doc::StoryRef::Part(part))).collect::<Vec<_>>()
            };
            texts.extend(app.session.with_document(d.id, of).unwrap());
        }
        texts.sort();
        texts
    };
    let revision = app.session.rev();
    // Both phases: the first says nothing of how it ends.
    for phase in ["Query", "Ending"] {
        let mut meanwhile = false;
        let left = app.save_for_session_end(Instant::now() + Duration::from_secs(20), || meanwhile = true);
        assert!(meanwhile && left == SessionEndCopies::default(), "{phase}: {left:?}");
        let copies: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().filter(|e| e.path().is_dir()).collect();
        assert_eq!(copies.len(), 2, "{phase}");
        for text in ["Typed in one", "Answered in one", "Typed in the other", "Answered in the other"] {
            let holds = |copy: &&std::fs::DirEntry| {
                let mut files: Vec<_> = std::fs::read_dir(copy.path()).unwrap().flatten().map(|e| e.path()).collect();
                files.retain(|p| p.extension().is_some_and(|e| e == "json"));
                files.sort();
                std::fs::read_to_string(files.last().unwrap()).unwrap().contains(text)
            };
            assert_eq!(copies.iter().filter(holds).count(), 1, "{phase}: {text}");
        }
    }
    assert!(app.dialog.is_none() && !app.quit_requested);
    // Cancelled: nothing was sent, and the fields have what was typed.
    assert_eq!(comments(&mut app), ["First", "First"]);
    assert_eq!(app.session.rev(), revision);
    assert_eq!(crate::panes::comment_draft(&app, id).as_deref(), Some("Typed in the other"));
    app.show_document(first).unwrap();
    assert_eq!(crate::panes::comment_draft(&app, id).as_deref(), Some("Typed in one"));
    crate::panes::flush_comment_drafts(&mut app).unwrap();
    assert_eq!(comments(&mut app), ["Answered in one", "First", "Typed in one"]);
}

/// In the narrowest window, the status bar says why the close was held with whole sentences, not with one cut in the middle.
#[test]
fn the_reason_of_a_held_close_is_whole_in_the_narrowest_window() {
    for code in ["en", "pt-br", "es", "de", "fr"] {
        let lang = crate::i18n::Lang::from_code(code).unwrap();
        let held = crate::i18n::tr(lang, HELD);
        let drawn = foot_of_the_narrowest_window(code, |a| {
            a.hold_close(held);
        });
        let first: String = held.chars().take(12).collect();
        let shown = drawn.iter().find(|t| t.starts_with(&first)).unwrap_or_else(|| panic!("{code}: not on the status bar: {drawn:?}"));
        assert!(held.starts_with(shown.as_str()) && shown.ends_with('.'), "{code}: {shown}");
    }
}

/// A refused text whose window closed is nowhere else: the narrowest window shows the text, whatever else does not fit.
#[test]
fn a_text_not_kept_is_read_in_the_narrowest_window() {
    for code in ["en", "pt-br", "es", "de", "fr", "it", "nl"] {
        let long = "A red box on a table, seen from the left, with its lid open and nothing in it";
        for (typed, read) in [("A red box", "A red box"), (long, "A red box on a table, seen from the left")] {
            let drawn = foot_of_the_narrowest_window(code, |a| {
                let line = crate::not_kept_line(tl!("Alt text"), typed);
                a.status(format!("{line} {}", tl!("The document is protected: only its editable regions can change.")));
            });
            assert!(drawn.iter().any(|t| t.contains(read)), "{code}: {drawn:?}");
        }
    }
}

/// What the foot of the narrowest window shows after `say`, in the language `code`. The other notice is at the top.
fn foot_of_the_narrowest_window(code: &str, say: impl Fn(&mut WordApp)) -> Vec<String> {
    let mut a = app();
    a.ui.language = code.into();
    let ctx = egui::Context::default();
    ctx.set_fonts(crate::theme::font_definitions(false, false));
    let mut drawn = Vec::new();
    for n in 0..8 {
        let input = egui::RawInput {
            time: Some(f64::from(n) * 0.05),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(760.0, 480.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            a.logic(&ctx.clone());
            a.ui(ui);
        });
        out.textures_delta.clear();
        if n == 3 {
            say(&mut a);
        }
        let foot = |s: &egui::epaint::ClippedShape| match &s.shape {
            egui::Shape::Text(t) if t.pos.y > 440.0 => Some(t.galley.job.text.clone()),
            _ => None,
        };
        drawn = out.shapes.iter().filter_map(foot).collect();
    }
    crate::i18n::set_current(crate::i18n::Lang::EN);
    drawn
}
