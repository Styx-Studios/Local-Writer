//! The language of the interface before there is a window: what the person reads when no graphics can
//! open one (`failure_text` in `main.rs`) comes before the app and its preferences.

use std::path::Path;

use localwriter_ui_egui::i18n::{AUTO, Lang, normalize_pref};

/// The language the app would open in: the one saved in the preferences file `prefs`, or else the
/// system's (`LOCALWRITER_LANGUAGE` in its place, when set).
pub fn before_the_window(prefs: Option<&Path>) -> Lang {
    Lang::from_pref(prefs.and_then(saved).unwrap_or(AUTO))
}

/// Whatever can't be read is as if it weren't there, as for the app that opens.
fn saved(file: &Path) -> Option<&'static str> {
    let prefs: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    normalize_pref(prefs.get("language")?.as_str()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_temp::Folder;

    #[test]
    fn the_language_is_the_one_the_app_saved() {
        let folder = Folder::new("language-saved");
        let file = folder.path().join("ui.json");
        let system = Lang::from_pref(AUTO).code();
        assert_eq!(before_the_window(Some(&file)).code(), system, "no file yet");
        // What the app itself writes.
        for language in ["pt-br", "ja", "sr-latn"] {
            let mut ui = localwriter_ui_egui::UiState::default();
            ui.language = language.into();
            std::fs::write(&file, serde_json::to_string(&ui).unwrap()).unwrap();
            assert_eq!(before_the_window(Some(&file)).code(), language);
        }
        assert_eq!(before_the_window(None).code(), system, "a run without preferences");
    }

    #[test]
    fn preferences_that_cant_be_read_leave_the_language_of_the_system() {
        let folder = Folder::new("language-broken");
        let file = folder.path().join("ui.json");
        let system = Lang::from_pref(AUTO).code();
        for text in ["", "{", "[]", "{}", r#"{"language": 3}"#, r#"{"language": "nonsense"}"#] {
            std::fs::write(&file, text).unwrap();
            assert_eq!(before_the_window(Some(&file)).code(), system, "{text}");
        }
    }
}
