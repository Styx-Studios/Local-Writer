//! The preferences file (`ui.json` in the settings folder): read once the app exists, written when a
//! preference has changed and stayed so for a moment, and again when the app closes or the session of
//! the system ends. A computer that loses power, or a process that is ended, keeps what was chosen
//! until a few seconds before.
//!
//! Several LocalWriter processes share the file: every write goes through [`prefs_merge`] and holds
//! [`lock`]. A run without preferences ([`enabled`]) has no [`Prefs`], and nothing here makes one but
//! `main`.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use localwriter_ui_egui::{UiState, WordApp, window_geometry::WindowGeometry};
use serde_json::Value;

use crate::{legacy, prefs_merge};

/// How long a save waits for another process's save to finish before going ahead anyway: a save
/// takes milliseconds, and a process stuck holding the lock mustn't stop this one from saving.
pub const LOCK_WAIT: Duration = Duration::from_secs(2);
/// The same at the end of the system's session, which gives the app a few seconds for everything.
pub const LOCK_WAIT_AT_SESSION_END: Duration = Duration::from_millis(150);

/// How often the preferences are compared with the file's: a changed one is saved when it is still
/// the same at the next look.
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// Preferences that keep changing (a window being moved about) are saved this often all the same.
const CHANGING_FOR: Duration = Duration::from_secs(5);
/// A save that failed is tried again after this long, or when the app closes.
const RETRY_AFTER: Duration = Duration::from_secs(30);

/// Runs without preferences (`LOCALWRITER_NO_PREFS`, agents' test runs) neither read nor write them.
pub fn enabled() -> bool {
    legacy::env_var_os("NO_PREFS").is_none()
}

/// The preferences file of the settings folder `dir`.
pub fn file_in(dir: &Path) -> PathBuf {
    dir.join("ui.json")
}

/// The window geometry saved in the preferences `file`, read before the window opens.
pub fn saved_window(file: &Path) -> Option<WindowGeometry> {
    UiState::from_json(&std::fs::read(file).ok()?)?.window?.sanitized()
}

/// The preferences of this process and the file they are kept in.
pub struct Prefs {
    file: PathBuf,
    /// The preferences as this process last loaded or saved them: a save writes only what it changed
    /// since (#3773, see `prefs_merge`).
    base: Option<Value>,
    watch: Watch,
}

impl Prefs {
    /// Applies what the settings folder `dir` holds to `app`: the preferences, and the user
    /// dictionary (`custom-dictionary.txt`: the words Add to Dictionary kept, #40).
    pub fn load(app: &mut WordApp, dir: &Path) -> Self {
        let file = file_in(dir);
        let base = load_from(app, Some(&file), Some(dir.join(localwriter_engine::Session::USER_DICT_FILE)));
        Self { file, base, watch: Watch::default() }
    }

    /// Called every frame: saves the preferences a moment after they changed. A change with no other
    /// frame after it asks `ctx` for the one that saves it.
    pub fn tick(&mut self, app: &WordApp, ctx: &egui::Context, now: Instant) {
        // Nothing to compare with: the save at the end writes them whole.
        let Some(base) = &self.base else { return };
        match self.watch.look(now, base, || serde_json::to_value(app.prefs()).ok()) {
            Look::Rest => {}
            Look::Again(after) => ctx.request_repaint_after(after),
            Look::Save(ours) => {
                let again = match lock(&self.file, Duration::ZERO) {
                    // Another process is saving: not worth a wait in the middle of a frame.
                    Lock::Busy => LOOK_EVERY,
                    held => match save_merged(&self.file, &mut self.base, ours, held) {
                        Ok(()) => return,
                        Err(e) => {
                            log::warn!("preferences: {e}");
                            RETRY_AFTER
                        }
                    },
                };
                self.watch.put_off(now, again);
                ctx.request_repaint_after(again);
            }
        }
    }

    /// Saves `ours`, the preferences now ([`WordApp::prefs`] as JSON), waiting up to `wait` for
    /// another process that is saving.
    pub fn save(&mut self, ours: Result<Value, serde_json::Error>, wait: Duration) {
        let saved = ours.map_err(|e| format!("cannot serialize: {e}")).and_then(|ours| {
            if let Some(dir) = self.file.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            }
            let held = lock(&self.file, wait);
            if matches!(held, Lock::Busy) {
                log::warn!("preferences: another process is still saving, saving without waiting for it");
            }
            save_merged(&self.file, &mut self.base, ours, held)
        });
        if let Err(e) = saved {
            log::warn!("preferences: {e}");
        }
    }
}

/// When the preferences are looked at, and what they were at the last look.
#[derive(Default)]
struct Watch {
    /// Not looked at before then.
    next: Option<Instant>,
    /// Changed preferences not saved yet, and when a change was first seen.
    changed: Option<(Value, Instant)>,
}

#[derive(Debug, PartialEq)]
enum Look {
    Rest,
    /// Too soon to say: look again after this long.
    Again(Duration),
    Save(Value),
}

impl Watch {
    /// Compares the preferences `now` with the `base` last loaded or saved.
    fn look(&mut self, now: Instant, base: &Value, prefs: impl FnOnce() -> Option<Value>) -> Look {
        if let Some(next) = self.next
            && now < next
        {
            return Look::Again(next.saturating_duration_since(now));
        }
        self.next = Some(now + LOOK_EVERY);
        let Some(ours) = prefs() else { return Look::Rest };
        if ours == *base {
            self.changed = None;
            return Look::Rest;
        }
        let (settled, since) = match &self.changed {
            Some((last, since)) => (*last == ours, *since),
            None => (false, now),
        };
        if settled || now.saturating_duration_since(since) >= CHANGING_FOR {
            self.changed = None;
            return Look::Save(ours);
        }
        self.changed = Some((ours, since));
        Look::Again(LOOK_EVERY)
    }

    /// The save did not happen: nothing is looked at before `after`.
    fn put_off(&mut self, now: Instant, after: Duration) {
        self.next = Some(now + after);
    }
}

/// Apply the preferences saved at `prefs` to `app`, then load the user dictionary at `dict`
/// (`custom-dictionary.txt`, #40), and give back the preferences as `prefs()` does after both:
/// the words only the dictionary file has are part of what was loaded, so a word another process
/// removes from `ui.json` isn't written back as one added here (#3773).
fn load_from(app: &mut WordApp, prefs: Option<&Path>, dict: Option<PathBuf>) -> Option<Value> {
    if let Some(p) = prefs
        && let Ok(bytes) = std::fs::read(p)
        && let Some(ui) = UiState::from_json(&bytes)
    {
        app.apply_prefs(ui);
    }
    if let Some(p) = dict {
        localwriter_proof::load_user_dictionary(&p);
        app.session.user_dict_path = Some(p);
    }
    // As `prefs()` gives them back, so a setting nobody touched compares equal at exit.
    serde_json::to_value(app.prefs()).ok()
}

/// Writes `ours` to `path`, merged with what other LocalWriter processes saved there since this one
/// loaded or saved `base` (`merged_prefs`), and makes `ours` the new `base`: a setting changed here
/// before this save and by another process after it then takes the other's value at the next save.
/// `held` lasts from the read to the rename.
fn save_merged(path: &Path, base: &mut Option<Value>, ours: Value, held: Lock) -> Result<(), String> {
    let merged = merged_prefs(path, base.as_ref(), ours.clone());
    let bytes = serde_json::to_vec_pretty(&merged).map_err(|e| format!("cannot serialize: {e}"))?;
    write_prefs(path, &bytes).map_err(|e| format!("cannot save {}: {e}", path.display()))?;
    drop(held);
    *base = Some(ours);
    Ok(())
}

/// `ours` with what other LocalWriter processes saved to `path` since this one loaded or saved
/// `base`, for the settings this one left alone (#3773, see `prefs_merge`). `ours` as it is when
/// there's no `base`, or the file is missing or isn't preferences now.
fn merged_prefs(path: &Path, base: Option<&Value>, ours: Value) -> Value {
    let Some(base) = base else { return ours };
    let disk = match std::fs::read(path) {
        Ok(bytes) => prefs_merge::as_read(&bytes),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::debug!("preferences: cannot read {} to merge, saving this process's: {e}", path.display());
            }
            return ours;
        }
    };
    match disk {
        Some(disk) => prefs_merge::merge(base, ours, &disk),
        None => {
            log::debug!("preferences: {} isn't preferences, saving this process's", path.display());
            ours
        }
    }
}

/// The turn to read, merge and replace the preferences file.
enum Lock {
    /// Taken, until this is dropped.
    Held { _file: std::fs::File },
    /// Another process still has it.
    Busy,
    /// There is no lock to take: its file can't be opened or locked.
    None,
}

/// Takes the advisory lock beside `path` (`.ui.json.lock`), waiting up to `wait` for it, so that two
/// processes saving at once (logging out closes every window together) take turns at reading,
/// merging and replacing `ui.json` instead of one losing the other's changes.
fn lock(path: &Path, wait: Duration) -> Lock {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "ui.json".into());
    let lock = path.with_file_name(format!(".{name}.lock"));
    let file = match std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock) {
        Ok(f) => f,
        Err(e) => {
            log::debug!("preferences: cannot open {}, saving without it: {e}", lock.display());
            return Lock::None;
        }
    };
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => return Lock::Held { _file: file },
            Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < wait => std::thread::sleep(Duration::from_millis(10)),
            Err(std::fs::TryLockError::WouldBlock) => return Lock::Busy,
            Err(e) => {
                log::warn!("preferences: cannot lock {}, saving without it: {e}", lock.display());
                return Lock::None;
            }
        }
    }
}

/// Writes `bytes` to a sibling temporary file and renames it over `path`, so a failed or
/// interrupted write leaves the previous preferences in place.
fn write_prefs(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "ui.json".into());
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let written = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err()
        && let Err(e) = std::fs::remove_file(&tmp)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        log::debug!("preferences: {} stays behind: {e}", tmp.display());
    }
    written
}

#[cfg(test)]
mod tests {
    use localwriter_engine::Session;
    use localwriter_ui_egui::{Services, theme::Appearance};
    use serde_json::json;

    use super::*;
    use crate::test_temp::Folder;

    /// The preferences saved with `theme` (every other setting at its default).
    fn with_theme(theme: &str) -> Value {
        prefs_merge::as_read(&serde_json::to_vec(&json!({"theme": theme})).unwrap()).unwrap()
    }

    /// The theme the next process loads from `path`.
    fn saved_theme(path: &Path) -> Appearance {
        UiState::from_json(&std::fs::read(path).unwrap()).unwrap().theme
    }

    fn save(path: &Path, base: &mut Option<Value>, ours: Value) -> Result<(), String> {
        save_merged(path, base, ours, lock(path, LOCK_WAIT))
    }

    fn app() -> WordApp {
        WordApp::new(Session::new(localwriter_doc::Document::new()), Services::default())
    }

    #[test]
    fn a_setting_changed_by_another_process_after_a_save_here_keeps_its_value() {
        let dir = Folder::new("prefs-other-process");
        let path = file_in(dir.path());
        std::fs::write(&path, serde_json::to_vec(&with_theme("light")).unwrap()).unwrap();
        // A loads Light, switches to Dark, and the change is saved while it stays open.
        let mut a = Some(with_theme("light"));
        save(&path, &mut a, with_theme("dark")).unwrap();
        assert_eq!(saved_theme(&path), Appearance::Dark);
        // B starts, loads Dark, switches to Light and exits.
        save(&path, &mut Some(with_theme("dark")), with_theme("light")).unwrap();
        // A exits without touching the theme since its save: B's choice, made later, stays.
        save(&path, &mut a, with_theme("dark")).unwrap();
        assert_eq!(saved_theme(&path), Appearance::Light);
    }

    #[test]
    fn the_loaded_preferences_include_the_words_of_the_dictionary_file() {
        // A word only `custom-dictionary.txt` has is loaded, not added here: if another process
        // removes it from `ui.json`, this one mustn't write it back.
        let dir = Folder::new("prefs-dictionary");
        let dict = dir.path().join(Session::USER_DICT_FILE);
        std::fs::write(file_in(dir.path()), br#"{"dictionary": ["zqxinjson"]}"#).unwrap();
        std::fs::write(&dict, "zqxinfile\n").unwrap();
        let mut app = app();
        let loaded = Prefs::load(&mut app, dir.path()).base.unwrap();
        assert_eq!(app.session.user_dict_path, Some(dict));
        let words = loaded["dictionary"].as_array().unwrap();
        for word in ["zqxinjson", "zqxinfile"] {
            assert!(words.contains(&json!(word)), "{word}: {words:?}");
        }
        localwriter_engine::proof::remove_word("zqxinjson");
        localwriter_engine::proof::remove_word("zqxinfile");
    }

    #[test]
    fn a_save_waits_for_another_process_saving_at_the_same_moment() {
        let dir = Folder::new("prefs-lock");
        let path = file_in(dir.path());
        // Another process is between reading and replacing `ui.json`.
        let held = lock(&path, Duration::ZERO);
        assert!(matches!(held, Lock::Held { .. }), "the lock is free");
        let saver = {
            let path = path.clone();
            std::thread::spawn(move || save(&path, &mut None, with_theme("dark")))
        };
        std::thread::sleep(Duration::from_millis(200));
        assert!(!path.exists(), "saved while another process held the lock");
        drop(held);
        saver.join().unwrap().unwrap();
        assert_eq!(saved_theme(&path), Appearance::Dark);
    }

    #[test]
    fn failed_preferences_write_keeps_the_old_file_and_reports_the_error() {
        let dir = Folder::new("prefs-failed");
        let path = file_in(dir.path());
        std::fs::write(&path, b"old").unwrap();
        write_prefs(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        // A directory squatting on the temporary name makes the preparation step fail.
        std::fs::create_dir(dir.path().join(format!(".ui.json.{}.tmp", std::process::id()))).unwrap();
        assert!(write_prefs(&path, b"newer").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
    }

    /// The app as `main` runs it, with no close: a theme chosen is in the file a moment later, and
    /// frames with nothing changed write nothing.
    #[test]
    fn a_changed_preference_is_saved_while_the_app_is_open() {
        let dir = Folder::new("prefs-debounce");
        let path = file_in(dir.path());
        std::fs::write(&path, serde_json::to_vec(&with_theme("light")).unwrap()).unwrap();
        let before = std::fs::read(&path).unwrap();
        let ctx = egui::Context::default();
        let mut app = app();
        let mut prefs = Prefs::load(&mut app, dir.path());
        let start = Instant::now();
        let mut at = |app: &WordApp, seconds: f32| prefs.tick(app, &ctx, start + Duration::from_secs_f32(seconds));
        for second in 0..8u8 {
            at(&app, f32::from(second));
        }
        assert_eq!(std::fs::read(&path).unwrap(), before, "nothing changed, nothing written");
        app.ui.theme = Appearance::Dark;
        at(&app, 8.0);
        assert_eq!(std::fs::read(&path).unwrap(), before, "not at the first look");
        at(&app, 8.5);
        assert_eq!(std::fs::read(&path).unwrap(), before, "nor at every frame");
        at(&app, 9.1);
        assert_eq!(saved_theme(&path), Appearance::Dark);
        // Another process's choice made after it is not written over by the frames that follow.
        std::fs::write(&path, serde_json::to_vec(&with_theme("light")).unwrap()).unwrap();
        for second in 11..20u8 {
            at(&app, f32::from(second));
        }
        assert_eq!(saved_theme(&path), Appearance::Light);
    }

    #[test]
    fn preferences_that_keep_changing_are_saved_every_few_seconds() {
        let (mut watch, start, base) = (Watch::default(), Instant::now(), json!(0));
        let mut saves = Vec::new();
        for second in 1..=13u64 {
            if let Look::Save(value) = watch.look(start + Duration::from_secs(second), &base, || Some(json!(second))) {
                saves.push(value);
            }
        }
        assert_eq!(saves, [json!(6), json!(12)]);
    }

    /// A look too soon says how long is left, for the change of the last frame before the app rests.
    #[test]
    fn the_last_change_gets_a_frame_of_its_own() {
        let (mut watch, start, base) = (Watch::default(), Instant::now(), json!(0));
        assert_eq!(watch.look(start, &base, || Some(json!(0))), Look::Rest);
        let soon = start + Duration::from_millis(400);
        let mut compared = false;
        let mut look = || {
            compared = true;
            None
        };
        assert_eq!(watch.look(soon, &base, &mut look), Look::Again(Duration::from_millis(600)));
        assert!(!compared, "compared too soon");
        assert_eq!(watch.look(start + LOOK_EVERY, &base, || Some(json!(1))), Look::Again(LOOK_EVERY));
        assert_eq!(watch.look(start + LOOK_EVERY * 2, &base, || Some(json!(1))), Look::Save(json!(1)));
    }

    /// A process that is saving holds nobody's frame, and the change is saved after it.
    #[test]
    fn a_busy_file_puts_the_save_off() {
        let dir = Folder::new("prefs-busy");
        let path = file_in(dir.path());
        std::fs::write(&path, serde_json::to_vec(&with_theme("light")).unwrap()).unwrap();
        let (ctx, mut app) = (egui::Context::default(), app());
        let mut prefs = Prefs::load(&mut app, dir.path());
        app.ui.theme = Appearance::Dark;
        let start = Instant::now();
        let held = lock(&path, Duration::ZERO);
        for second in 0..4 {
            prefs.tick(&app, &ctx, start + Duration::from_secs(second));
        }
        assert_eq!(saved_theme(&path), Appearance::Light);
        drop(held);
        for second in 4..8 {
            prefs.tick(&app, &ctx, start + Duration::from_secs(second));
        }
        assert_eq!(saved_theme(&path), Appearance::Dark);
    }

    /// A disk that refuses the file is not asked at every look, and gets the change in the end.
    #[test]
    fn a_failed_save_is_tried_again_after_a_while() {
        let dir = Folder::new("prefs-refused");
        let path = file_in(dir.path());
        std::fs::write(&path, serde_json::to_vec(&with_theme("light")).unwrap()).unwrap();
        let (ctx, mut app) = (egui::Context::default(), app());
        let mut prefs = Prefs::load(&mut app, dir.path());
        app.ui.theme = Appearance::Dark;
        // A folder in the place of the temporary file.
        let in_the_way = dir.path().join(format!(".ui.json.{}.tmp", std::process::id()));
        std::fs::create_dir(&in_the_way).unwrap();
        let start = Instant::now();
        let mut ticks = |app: &WordApp, seconds: std::ops::Range<u64>| {
            for second in seconds {
                prefs.tick(app, &ctx, start + Duration::from_secs(second));
            }
        };
        ticks(&app, 0..3);
        std::fs::remove_dir(&in_the_way).unwrap();
        ticks(&app, 3..30);
        assert_eq!(saved_theme(&path), Appearance::Light, "tried again too soon");
        ticks(&app, 30..36);
        assert_eq!(saved_theme(&path), Appearance::Dark);
    }
}
