//! The API keys saved under the app's old keychain service (before the rename to Local Writer), copied
//! into the current one **once**.
//!
//! Once, and never again, because a missing key can be a decision: saving a connection without a
//! key for another destination removes its keychain entry (`local_ai::Connection::set_key`), and
//! copying the old key over it on the next start would put the old provider's key back. The
//! marker, not an empty entry, says whether the copy already happened, and it is written on the
//! first attempt whether every key made it or not: a key that wasn't copied costs one paste, a key
//! copied back after the user removed it can go to a provider it was never meant for.
//!
//! The copy is stored without a destination (`import_key`): `local-ai` releases it only to the
//! preset of the connection's own provider, or to this machine for a custom connection, so the
//! connections file (which anyone can edit) never decides where an imported key goes.

use std::path::Path;

use local_ai::Connection;

/// The marker, beside the connections file: `<data dir>/LocalWriter/legacy-keys-copied`.
pub(crate) const KEYS_MARKER: &str = "legacy-keys-copied";

/// Copies the old keys, once. Never fails: what goes wrong is logged. Returns how many keys were
/// copied.
pub fn migrate_legacy_keys() -> usize {
    let Some(dir) = crate::data_dir() else { return 0 };
    copy_once(
        &dir.join(KEYS_MARKER),
        crate::legacy_data_dir().as_deref(),
        || Connection::load_all(&crate::APP),
        |c| c.stored_key(&crate::APP).map(|key| !key.is_empty()),
        |c| c.stored_key(&crate::LEGACY_APP),
        |c, key| c.import_key(&crate::APP, key),
    )
}

/// [`migrate_legacy_keys`] with the marker, the old folder, the connections and the keychain passed
/// in (so the one-shot rule can be tested on a temporary folder).
///
/// While the old data folder is still waiting to be moved (the new one doesn't exist yet), nothing
/// is copied or marked: writing the marker would create the new folder and leave the old one
/// unmovable for good.
fn copy_once(
    marker: &Path,
    legacy_dir: Option<&Path>,
    load: impl FnOnce() -> Result<Vec<Connection>, String>,
    has_current: impl Fn(&Connection) -> Result<bool, String>,
    legacy_key: impl Fn(&Connection) -> Result<String, String>,
    set_current: impl Fn(&Connection, &str) -> Result<(), String>,
) -> usize {
    if marker.is_file() {
        return 0;
    }
    let Some(dir) = marker.parent() else { return 0 };
    if !dir.is_dir() && legacy_dir.is_some_and(Path::is_dir) {
        log::warn!("legacy AI keys: {} is waiting to be moved, so the keys aren't copied yet", dir.display());
        return 0;
    }
    let copied = match load() {
        Ok(all) => copy_keys(&all, has_current, legacy_key, set_current),
        Err(e) => {
            log::warn!("legacy AI keys: the connections can't be read ({e}); no key is copied");
            0
        }
    };
    mark(marker);
    copied
}

/// Writes the marker, creating its folder when needed. A marker another start already wrote is fine.
fn mark(marker: &Path) {
    if let Some(dir) = marker.parent()
        && let Err(e) = std::fs::create_dir_all(dir)
    {
        log::warn!("legacy AI keys: {} couldn't be created ({e}); the copy isn't marked as done", dir.display());
        return;
    }
    match std::fs::OpenOptions::new().write(true).create_new(true).open(marker) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => log::warn!("legacy AI keys: {} couldn't be written ({e}); the copy isn't marked as done", marker.display()),
    }
}

/// Copies the old key of every connection whose current entry is empty. An entry that can't be
/// read is left alone (it may hold a key bound to its destination), and so is an old key that
/// can't be read.
fn copy_keys(
    all: &[Connection],
    has_current: impl Fn(&Connection) -> Result<bool, String>,
    legacy_key: impl Fn(&Connection) -> Result<String, String>,
    set_current: impl Fn(&Connection, &str) -> Result<(), String>,
) -> usize {
    let mut copied = 0;
    for connection in all {
        match has_current(connection) {
            Ok(false) => {}
            Ok(true) => continue,
            Err(e) => {
                log::warn!("legacy AI keys: the current entry of connection `{}` can't be read ({e}); not copied", connection.id);
                continue;
            }
        }
        let key = match legacy_key(connection) {
            Ok(key) if !key.is_empty() => key,
            Ok(_) => continue,
            Err(e) => {
                log::warn!("legacy AI keys: the old key of connection `{}` can't be read ({e})", connection.id);
                continue;
            }
        };
        match set_current(connection, &key) {
            Ok(()) => {
                log::info!("copied the API key of connection `{}` to the Local Writer keychain entry", connection.id);
                copied += 1;
            }
            Err(e) => log::warn!("legacy AI keys: couldn't copy the API key of connection `{}`: {e}", connection.id),
        }
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn temp(tag: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("localwriter-legacy-keys-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn connection(id: &str) -> Connection {
        Connection { id: id.into(), provider: "openai".into(), label: id.into(), base_url: String::new(), model: String::new() }
    }

    /// A keychain in memory: the current entries and the old ones.
    struct Keychain {
        current: RefCell<HashMap<String, String>>,
        legacy: HashMap<String, String>,
    }

    impl Keychain {
        fn new(current: &[(&str, &str)], legacy: &[(&str, &str)]) -> Self {
            let map = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect::<HashMap<_, _>>();
            Self { current: RefCell::new(map(current)), legacy: map(legacy) }
        }

        fn run(&self, marker: &Path, legacy_dir: Option<&Path>, all: &[Connection]) -> usize {
            copy_once(
                marker,
                legacy_dir,
                || Ok(all.to_vec()),
                |c| Ok(self.current.borrow().get(&c.id).is_some_and(|k| !k.is_empty())),
                |c| Ok(self.legacy.get(&c.id).cloned().unwrap_or_default()),
                |c, key| {
                    self.current.borrow_mut().insert(c.id.clone(), key.to_owned());
                    Ok(())
                },
            )
        }

        fn current(&self, id: &str) -> Option<String> {
            self.current.borrow().get(id).cloned()
        }
    }

    #[test]
    fn old_keys_are_copied_without_overwriting() {
        let root = temp("copy");
        let all = [connection("a"), connection("b"), connection("c"), connection("d")];
        let keychain = Keychain::new(&[("b", "new-b")], &[("a", "old-a"), ("b", "old-b"), ("d", "")]);
        assert_eq!(keychain.run(&root.join(KEYS_MARKER), None, &all), 1, "only `a` has an old key and no new one");
        assert_eq!(keychain.current("a").as_deref(), Some("old-a"));
        assert_eq!(keychain.current("b").as_deref(), Some("new-b"), "an existing key is kept");
        assert!(keychain.current("c").is_none() && keychain.current("d").is_none());
        assert!(root.join(KEYS_MARKER).is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    /// The user switched a connection to another provider without a key, which removed its entry:
    /// the next start must not bring the old provider's key back.
    #[test]
    fn a_key_the_user_removed_is_not_copied_back() {
        let root = temp("removed");
        let marker = root.join(KEYS_MARKER);
        let all = [connection("a")];
        let keychain = Keychain::new(&[], &[("a", "old-a")]);
        assert_eq!(keychain.run(&marker, None, &all), 1);
        keychain.current.borrow_mut().remove("a");
        assert_eq!(keychain.run(&marker, None, &all), 0, "the second start copies nothing");
        assert_eq!(keychain.current("a"), None);
        let _ = std::fs::remove_dir_all(root);
    }

    /// A current entry the keychain can't read may hold a key bound to its destination: never
    /// overwritten by the old one.
    #[test]
    fn a_current_entry_that_cannot_be_read_is_not_overwritten() {
        let root = temp("unreadable");
        let written = RefCell::new(Vec::new());
        let copied = copy_once(
            &root.join(KEYS_MARKER),
            None,
            || Ok(vec![connection("a")]),
            |_| Err("locked".to_owned()),
            |_| Ok("old-a".to_owned()),
            |c, _| {
                written.borrow_mut().push(c.id.clone());
                Ok(())
            },
        );
        assert_eq!(copied, 0);
        assert!(written.borrow().is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_old_key_that_cannot_be_read_is_skipped() {
        let all = [connection("a"), connection("b")];
        let copied = RefCell::new(Vec::new());
        let legacy = |c: &Connection| if c.id == "a" { Err("locked".to_owned()) } else { Ok("old-b".to_owned()) };
        let count = copy_keys(
            &all,
            |_| Ok(false),
            legacy,
            |c, key| {
                copied.borrow_mut().push((c.id.clone(), key.to_owned()));
                Ok(())
            },
        );
        assert_eq!(count, 1);
        assert_eq!(*copied.borrow(), vec![("b".to_owned(), "old-b".to_owned())]);
    }

    /// A keychain that refuses costs one paste, and the copy is still marked as done: retrying on a
    /// later start is the dangerous direction.
    #[test]
    fn a_keychain_that_refuses_is_not_fatal_and_still_marks() {
        let root = temp("refuses");
        let marker = root.join(KEYS_MARKER);
        let refused = copy_once(&marker, None, || Ok(vec![connection("a")]), |_| Ok(false), |_| Ok("k".into()), |_, _| Err("locked".into()));
        assert_eq!(refused, 0);
        assert!(marker.is_file());
        let keychain = Keychain::new(&[], &[("a", "k")]);
        assert_eq!(keychain.run(&marker, None, &[connection("a")]), 0);
        let _ = std::fs::remove_dir_all(root);
    }

    /// While the old folder waits to be moved, the new one must not be created by the marker.
    #[test]
    fn nothing_happens_while_the_old_folder_waits_to_be_moved() {
        let root = temp("waiting");
        let old = root.join("Old");
        std::fs::create_dir_all(&old).expect("old folder");
        let new = root.join("New");
        let keychain = Keychain::new(&[], &[("a", "old-a")]);
        assert_eq!(keychain.run(&new.join(KEYS_MARKER), Some(&old), &[connection("a")]), 0);
        assert!(!new.exists(), "the new folder was not created");
        assert_eq!(keychain.current("a"), None);
        // once the folder moved (the new one exists), the copy runs
        std::fs::create_dir_all(&new).expect("moved");
        assert_eq!(keychain.run(&new.join(KEYS_MARKER), Some(&old), &[connection("a")]), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn connections_that_cannot_be_read_copy_nothing_and_mark() {
        let root = temp("broken");
        let marker = root.join(KEYS_MARKER);
        let copied = copy_once(&marker, None, || Err("broken".into()), |_| Ok(false), |_| Ok("k".into()), |_, _| panic!("nothing to copy"));
        assert_eq!(copied, 0);
        assert!(marker.is_file());
        let _ = std::fs::remove_dir_all(root);
    }
}
