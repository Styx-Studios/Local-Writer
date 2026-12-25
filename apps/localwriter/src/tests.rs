//! The start of the program, and the end of the system's session as the desktop app lives it.

use eframe::{App as _, SessionEndPhase, SessionEnding};
use localwriter_ui_egui::i18n::{self, Lang};
use localwriter_ui_egui::theme::Appearance;
use serde_json::json;

use super::*;
use crate::test_temp::Folder;

/// `Launch` starts a copy of the program to try the OpenGL driver: nothing of `main` may run in it.
#[test]
fn the_opengl_probe_is_the_first_thing_main_does() {
    assert_eq!(craft_platform::graphics::main_answers_first(include_str!("main.rs")), Ok(()));
}

/// The nine sentences of a window that never opens, in every language of the app.
#[test]
fn every_language_says_that_no_graphics_open_the_window() {
    let missing = std::cell::RefCell::new(Vec::new());
    for lang in Lang::all().filter(|lang| lang.code() != "en") {
        let _sentences = FailureText::default().translated(|source| {
            if !i18n::has(lang, source) {
                missing.borrow_mut().push(format!("{}: {source}", lang.code()));
            }
            // The app's name, the backends: in their place in every language.
            for name in ["{app}", "{backends}", "WGPU_BACKEND"] {
                assert_eq!(source.contains(name), i18n::tr(lang, source).contains(name), "{}: {name} in {source}", lang.code());
            }
            String::new()
        });
    }
    assert!(missing.borrow().is_empty(), "{:#?}", missing.borrow());
}

#[test]
fn the_launch_speaks_the_language_set_and_keeps_its_record_with_the_logs() {
    let logs = Path::new("logs");
    let said = |automated, logs| format!("{:?}", graphics(craft_platform::graphics::answer_opengl_probe(), automated, logs));
    i18n::set_current(Lang::from_pref("pt-br"));
    let launch = said(false, Some(logs));
    i18n::set_current(Lang::from_pref("en"));
    let title = i18n::tr(Lang::from_pref("pt-br"), "{app} could not start");
    assert_ne!(title, "{app} could not start");
    assert!(launch.contains(title) && launch.contains("\"Local Writer\""), "{launch}");
    assert!(launch.contains("graphics.log") && launch.contains("OpenGlProbe") && launch.contains("automated: false"), "{launch}");
    let launch = said(true, None);
    assert!(launch.contains("{app} could not start") && launch.contains("automated: true") && !launch.contains("graphics.log"), "{launch}");
}

/// The desktop app over `folder`, as its settings folder, with nothing of the person's.
fn app_in(folder: &Folder) -> App {
    let ctx = egui::Context::default();
    let (_, dialogs) = file_dialogs::hook(&ctx);
    let mut app = WordApp::new(Session::new(localwriter_doc::Document::new()), Services::default());
    let prefs = Prefs::load(&mut app, folder.path());
    app.session.enable_recovery(folder.path().join("recovery"), std::sync::Arc::new(|| {})).unwrap();
    let key = folder.path().join("control-key.test");
    std::fs::write(&key, "key").unwrap();
    App {
        app,
        restored: None,
        key_file: Some(control_server::KeyFile::at(key)),
        dialogs,
        window: RawWindowState::default(),
        prefs: Some(prefs),
        #[cfg(target_os = "macos")]
        finder: fmv_macos_events::Inbox::default(),
    }
}

/// How many recovery copies the next start finds.
fn copies(folder: &Folder) -> usize {
    let Ok(records) = std::fs::read_dir(folder.path().join("recovery")) else { return 0 };
    records.flatten().filter(|record| record.path().is_dir()).count()
}

/// Logging off with work unsaved: the copies and the preferences are on the disk when the call
/// returns, and what a cancelled end leaves is an app that goes on.
#[test]
fn the_end_of_the_session_leaves_the_work_and_the_preferences_on_the_disk() {
    let folder = Folder::new("session-end");
    let mut app = app_in(&folder);
    app.app.run("text.insert", json!({"text": "First draft"})).unwrap();
    app.app.run("file.new", json!({})).unwrap();
    app.app.run("text.insert", json!({"text": "Second draft"})).unwrap();
    app.app.ui.theme = Appearance::Dark;
    let key = folder.path().join("control-key.test");

    app.on_session_end(&SessionEnding::new(SessionEndPhase::Query));
    assert_eq!(copies(&folder), 2);
    let saved = std::fs::read(folder.path().join("ui.json")).unwrap();
    assert_eq!(localwriter_ui_egui::UiState::from_json(&saved).unwrap().theme, Appearance::Dark);
    assert!(key.exists(), "another program may still cancel it");

    app.on_session_end(&SessionEnding::new(SessionEndPhase::Cancelled));
    assert_eq!(app.app.session.documents().len(), 2);
    assert!(app.app.dialog.is_none() && !app.app.quit_requested, "nothing is asked");

    app.on_session_end(&SessionEnding::new(SessionEndPhase::Ending));
    assert_eq!(copies(&folder), 2, "the same records");
    assert!(!key.exists(), "the key of a window that is gone");
}

/// A preference changed is in the file a moment later, with the app still open: it was written at the
/// exit alone, and a computer that lost power lost it.
#[test]
fn a_changed_preference_is_saved_by_the_frames_that_follow() {
    let folder = Folder::new("prefs-frames");
    let mut app = app_in(&folder);
    let file = folder.path().join("ui.json");
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let mut theme_saved = |app: &mut App| {
        ctx.run_ui(egui::RawInput::default(), |ui| app.logic(ui.ctx(), &mut frame)).drop_without_applying_deltas();
        std::fs::read(&file).ok().and_then(|saved| localwriter_ui_egui::UiState::from_json(&saved)).map(|ui| ui.theme)
    };
    assert_ne!(theme_saved(&mut app), Some(Appearance::Dark));
    app.app.ui.theme = Appearance::Dark;
    let deadline = Instant::now() + Duration::from_secs(20);
    while theme_saved(&mut app) != Some(Appearance::Dark) {
        assert!(Instant::now() < deadline, "never saved");
        std::thread::sleep(Duration::from_millis(50));
    }
    // Until something else changes there is nothing more to write.
    let written = std::fs::metadata(&file).unwrap().modified().unwrap();
    for _ in 0..30 {
        theme_saved(&mut app);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), written, "written again");
}
