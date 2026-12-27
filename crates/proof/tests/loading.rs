//! Which dictionaries are read, when, and what is said of one that can't be: with folders of this
//! test's own. One test, as the search folder belongs to the whole program.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use localwriter_proof::{
    Checking, ProofLang, add_word, check_spelling_in, checking, dictionary_file, dictionary_generation, dictionary_load_error, ignore_word,
    installed_dictionaries, is_correct_in, load_in_background, remove_word, set_dictionaries_folder, without_waiting,
};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("localwriter-loading-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    fn with(self, name: &str, words: &str) -> Folder {
        std::fs::write(self.0.join(format!("{name}.aff")), "SET UTF-8\n").unwrap();
        std::fs::write(self.0.join(format!("{name}.dic")), format!("{}\n{words}\n", words.lines().count())).unwrap();
        self
    }

    /// A dictionary in an encoding the app doesn't read.
    fn with_broken(self, name: &str) -> Folder {
        std::fs::write(self.0.join(format!("{name}.aff")), "SET EBCDIC\n").unwrap();
        std::fs::write(self.0.join(format!("{name}.dic")), "1\nx\n").unwrap();
        self
    }

    fn search(&self) {
        set_dictionaries_folder(Some(Path::new(&self.0).to_path_buf()));
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn dictionaries_load_change_and_fail_in_the_open() {
    assert!(std::env::var_os("LOCALWRITER_DICTIONARIES").is_none(), "this test chooses the folder");
    // Nothing of the machine's: only the folder given is searched.
    assert_eq!(checking(Some("pt-BR")), Checking::NoDictionary("pt_BR"));
    assert_eq!(checking(Some("es-MX")), Checking::NoDictionary("es_MX"));
    assert_eq!(checking(Some("en-GB")), Checking::Checked);
    assert_eq!(checking(Some("ja-JP")), Checking::Unsupported);
    assert!(is_correct_in("zzz", ProofLang::Pt), "nothing to check with, nothing marked");

    // A folder chosen with the app open counts at once, without a restart.
    let first = Folder::new("first").with("pt_BR", "casa").with("es", "calle").with_broken("ru_RU").with_broken("cs_CZ").with_broken("pl_PL");
    first.search();
    assert_eq!(checking(Some("pt-BR")), Checking::Checked);
    assert_eq!(checking(Some("pt-PT")), Checking::Checked);
    assert!(is_correct_in("casa", ProofLang::Pt) && !is_correct_in("rua", ProofLang::Pt));
    // Every Spanish is checked with the generic one.
    for lang in [ProofLang::Es, ProofLang::EsMx, ProofLang::Es419, ProofLang::EsUy] {
        assert!(is_correct_in("calle", lang) && !is_correct_in("callle", lang), "{lang:?}");
    }

    // One that can't be read is said to be there, with the reason, in every language.
    for (tag, lang) in [("ru-RU", ProofLang::Ru), ("cs-CZ", ProofLang::Cs), ("pl-PL", ProofLang::Pl)] {
        assert!(is_correct_in("слово", lang), "nothing marked");
        assert!(matches!(checking(Some(tag)), Checking::Unreadable(_, reason) if reason.contains("EBCDIC")), "{tag}: {:?}", checking(Some(tag)));
        assert!(dictionary_load_error(lang).is_some_and(|e| e.contains("EBCDIC")), "{tag}");
    }

    // A word added while writing one language is right in the others, with either apostrophe; an
    // ignored one too.
    add_word("d’Zqávila");
    ignore_word("Zqignora");
    for lang in [ProofLang::Pt, ProofLang::Es, ProofLang::En] {
        for w in ["d'Zqávila", "d’Zqávila", "Zqignora"] {
            assert!(is_correct_in(w, lang), "{w} {lang:?}");
        }
    }
    assert!(remove_word("d'Zqávila") && !is_correct_in("d’Zqávila", ProofLang::Pt));

    // In a program with a window, drawing doesn't wait: no marks, then the word that it's ready.
    let (tx, rx) = mpsc::channel();
    load_in_background(move || tx.send(()).unwrap());
    let second = Folder::new("second").with("pt_BR", "rua");
    second.search();
    let before = dictionary_generation();
    let drawn = without_waiting(|| check_spelling_in("rua casa", ProofLang::Pt));
    assert!(drawn.is_empty(), "drawn before the dictionary is read: {drawn:?}");
    rx.recv_timeout(Duration::from_secs(30)).expect("the window is told");
    assert!(dictionary_generation() > before, "what was drawn without marks is drawn again");
    let drawn = without_waiting(|| check_spelling_in("rua casa", ProofLang::Pt));
    assert_eq!(drawn.iter().map(|i| (i.start, i.end)).collect::<Vec<_>>(), [(4, 8)]);

    // Nor does it wait for the search: that goes through many folders and drives, and a network
    // drive that doesn't answer holds it. What is there is said when it is known.
    let third = Folder::new("third").with("it_IT", "strada");
    third.search();
    assert_eq!(checking(Some("ru-RU")), Checking::Checked, "not known yet, so nothing is said to be missing");
    rx.recv_timeout(Duration::from_secs(30)).expect("the window is told");
    assert_eq!(checking(Some("ru-RU")), Checking::NoDictionary("ru_RU"));
    assert_eq!(checking(Some("it-IT")), Checking::Checked);
    // It is made once for each folder chosen, not for each word added.
    std::fs::remove_file(third.0.join("it_IT.dic")).unwrap();
    add_word("Zqoutra");
    assert!(dictionary_file(Some("it-IT")).is_some(), "searched again");
    assert!(remove_word("Zqoutra"));

    // A command waits for it: its answer is the whole one.
    first.search();
    assert!(!is_correct_in("rua", ProofLang::Pt));

    // No folder at all again.
    set_dictionaries_folder(None);
    assert!(installed_dictionaries().iter().all(|(_, file)| file.is_none()));
    assert_eq!(checking(Some("pt-BR")), Checking::NoDictionary("pt_BR"));
}
