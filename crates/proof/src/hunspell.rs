//! Hunspell dictionaries: the suite's bundled ones (extracted once) and any installed on the
//! system, read at runtime.
//!
//! LocalWriter ships the main dictionaries (Brazilian Portuguese — VERO — and Spanish as spoken
//! in Spain — RLA-ES; their licenses travel with the files in `assets/dictionaries`). They are
//! extracted once into a directory the search below already visits, so spelling works out of the
//! box, and a dictionary the user (or their package manager) puts there first wins. For other
//! languages with an affix dictionary (Polish, Russian), it reads the standard Hunspell
//! `.aff`/`.dic` pair installed by the operating system, a package manager or LibreOffice, with
//! [`crate::affix::AffixDict::from_hunspell`]. When none is installed and none is bundled the
//! language has no spelling check (no marks, no errors), like Word without the language's
//! proofing tools.
//!
//! Search order: the directory in `LOCALWRITER_DICTIONARIES` (or one set with
//! [`set_dictionary_dir`]), then the usual system locations. On the web there are none.

use std::path::{Path, PathBuf};
use std::sync::RwLock;

use crate::affix::AffixDict;

/// Largest `.aff` or `.dic` file read (real ones are a few MB).
const MAX_FILE: u64 = 64 << 20;

/// The bundled Brazilian Portuguese pair (VERO, LGPL-3.0/MPL — see `assets/dictionaries`).
static PT_BR_AFF: &[u8] = include_bytes!("../../../assets/dictionaries/pt_BR.aff");
static PT_BR_DIC: &[u8] = include_bytes!("../../../assets/dictionaries/pt_BR.dic");
/// The bundled Spanish (Spain) pair (RLA-ES, GPL-3.0/LGPL-3.0/MPL). Written under the plain
/// `es` name as well: every Spanish variety's fallback list ends with `es`.
static ES_AFF: &[u8] = include_bytes!("../../../assets/dictionaries/es_ES.aff");
static ES_DIC: &[u8] = include_bytes!("../../../assets/dictionaries/es_ES.dic");

/// The directory the bundled dictionaries are extracted into: one the [`search_dirs`] list
/// already visits, so no search order changes. `None` where that place isn't known (no `HOME`).
fn bundled_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        home.map(|h| h.join("Library/Spelling"))
    } else if cfg!(target_family = "unix") {
        home.map(|h| h.join(".local/share/hunspell"))
    } else {
        // Windows: `%APPDATA%\LocalWriter\dictionaries`, one of the two variants `search_dirs`
        // visits (`LOCALAPPDATA` is its sibling, not `LocalWriter`'s own).
        std::env::var_os("APPDATA").filter(|v| !v.is_empty()).map(|d| PathBuf::from(d).join("LocalWriter").join("dictionaries"))
    }
}

/// What a dictionary file is, next to the bundled one of its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    Missing,
    /// Byte for byte the bundled one.
    Ours,
    /// The start of the bundled one and nothing else (at most zeros after it): a write of ours
    /// that never ended. Without this an interrupted first start left a language half checked
    /// for good, because the file was there. A few bytes alike prove nothing (many dictionaries
    /// start with `SET UTF-8`), so a short start is the user's; an empty file is nobody's.
    CutShort,
    /// Anything else: the user's, or their system's.
    Theirs,
}

/// Compare the file at `path` with the bundled `ours`. The usual case, a whole file, is told by
/// its size and its last bytes, so a start doesn't read megabytes.
fn compare(path: &Path, ours: &[u8]) -> std::io::Result<Found> {
    use std::io::{Read, Seek, SeekFrom};
    const TAIL: usize = 4096;
    let mut f = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Found::Missing),
        Err(e) => return Err(e),
    };
    let len = f.metadata()?.len();
    if len > ours.len() as u64 {
        return Ok(Found::Theirs);
    }
    if len == ours.len() as u64 {
        let tail = ours.get(ours.len().saturating_sub(TAIL)..).unwrap_or(ours);
        f.seek(SeekFrom::End(-(tail.len() as i64)))?;
        let mut end = Vec::new();
        f.read_to_end(&mut end)?;
        if end == tail {
            return Ok(Found::Ours);
        }
        f.seek(SeekFrom::Start(0))?;
    }
    let mut bytes = Vec::new();
    f.take(ours.len() as u64).read_to_end(&mut bytes)?;
    let same = bytes.iter().zip(ours).take_while(|(a, b)| a == b).count();
    let only_ours = bytes.iter().skip(same).all(|b| *b == 0) && (same >= TAIL || same == 0);
    Ok(if only_ours { Found::CutShort } else { Found::Theirs })
}

/// The name a dictionary is written under until it is whole.
fn unfinished(name: &str) -> String {
    format!(".{name}.{}.tmp", std::process::id())
}

/// Write `bytes` as `dir/name`, whole or not at all: a file of its own first, on the disk before
/// it takes the name.
fn write_whole(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = dir.join(unfinished(name));
    let written = std::fs::File::create(&tmp)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&tmp, dir.join(name)));
    if written.is_err() {
        // Best effort: the error that matters is the one above.
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// Remove what an interrupted [`write_whole`] of `name` left. A recent one may be another
/// window's, still writing.
fn remove_leftovers(dir: &Path, name: &str) {
    const OLD: std::time::Duration = std::time::Duration::from_secs(60 * 60);
    let start = format!(".{name}.");
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let file = e.file_name();
        let ours = file.to_str().is_some_and(|f| f.starts_with(&start) && f.ends_with(".tmp"));
        let old = || e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age > OLD));
        if ours && old() {
            // Best effort: a leftover is only a waste of space.
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Put the bundled pair in `dir` as `name.aff` and `name.dic`. Says whether `dir` has a whole
/// pair under that name now, ours or the user's.
///
/// The two files of a pair number the same affix rules, so ours never completes a file that is
/// the user's: a lone one stays alone, and the pair isn't written.
fn extract_pair(dir: &Path, name: &str, aff: &[u8], dic: &[u8]) -> Result<bool, String> {
    let files = [(format!("{name}.aff"), aff), (format!("{name}.dic"), dic)];
    let mut found = [Found::Missing; 2];
    for (slot, (file, ours)) in found.iter_mut().zip(&files) {
        *slot = compare(&dir.join(file), ours).map_err(|e| format!("{}: {e}", dir.join(file).display()))?;
    }
    if found == [Found::Ours; 2] || found == [Found::Theirs; 2] {
        return Ok(true);
    }
    if found.contains(&Found::Theirs) {
        // A whole file of ours next to one of theirs was there when they put theirs in: their
        // choice. The start of one is no dictionary for anybody.
        for ((file, _), what) in files.iter().zip(found) {
            if what == Found::CutShort {
                std::fs::remove_file(dir.join(file)).map_err(|e| format!("{}: {e}", dir.join(file).display()))?;
            }
        }
        return Ok(found.contains(&Found::Ours));
    }
    for ((file, bytes), what) in files.iter().zip(found) {
        if what != Found::Ours {
            remove_leftovers(dir, file);
            let path = dir.join(file);
            // Another window may have written it meanwhile.
            write_whole(dir, file, bytes)
                .or_else(|e| if matches!(compare(&path, bytes), Ok(Found::Ours)) { Ok(()) } else { Err(e) })
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(true)
}

/// Extract the bundled dictionaries into `dir` (see [`bundled_dir`]): each pair is written when
/// it isn't there yet and mended when a write of ours was cut short, so anything the user or
/// their system put there stays. One that fails doesn't keep the others from being written.
pub fn extract_bundled_into(dir: &Path) -> Result<(), String> {
    let mut errors = Vec::new();
    let mut note = |r: Result<bool, String>| {
        r.unwrap_or_else(|e| {
            errors.push(e);
            true
        })
    };
    // With a lone `pt_BR` file of the user's in the way, ours goes under the last name Portuguese
    // is looked for.
    if !note(extract_pair(dir, "pt_BR", PT_BR_AFF, PT_BR_DIC)) {
        note(extract_pair(dir, "pt", PT_BR_AFF, PT_BR_DIC));
    }
    note(extract_pair(dir, "es_ES", ES_AFF, ES_DIC));
    note(extract_pair(dir, "es", ES_AFF, ES_DIC));
    if errors.is_empty() { Ok(()) } else { Err(errors.join("; ")) }
}

/// Extract the suite's bundled dictionaries (Brazilian Portuguese and Spanish) into the
/// directory the dictionary search already visits, so those languages check spelling out of
/// the box. Files that are already there win: the user's own dictionary is never overwritten.
/// The desktop app calls this once, before any spelling. Errors are returned, not fatal: the
/// languages simply keep reading whatever the system has.
pub fn ensure_bundled() -> Result<(), String> {
    let Some(dir) = bundled_dir() else { return Ok(()) };
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    extract_bundled_into(&dir)
}

/// Whether the dictionaries of the system and of the person's own folders are looked for. Off
/// until a program turns it on ([`use_system_dictionaries`]), so a test's result never depends on
/// what the machine it runs on has installed.
static SYSTEM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Look for dictionaries in the usual places of the system too, from now on. The programs call
/// it when they start; before that only the dictionaries folder and the
/// `LOCALWRITER_DICTIONARIES` one are searched.
pub fn use_system_dictionaries() {
    if !SYSTEM.swap(true, std::sync::atomic::Ordering::Relaxed) {
        crate::search_again();
    }
}

/// An extra directory searched first (a setting), set by the front end.
static EXTRA_DIR: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Why an installed dictionary failed to load, by `.dic` name (`pt_BR`): the file and the reason.
/// Without it a file that is there but unreadable looks the same as no file (#2830).
static LOAD_ERRORS: RwLock<Vec<(String, PathBuf, String)>> = RwLock::new(Vec::new());

/// Remember (or, for `Ok`, forget) why the dictionary `key` found at `dic` failed to load, and
/// hand the result back unchanged.
pub fn note_load<T>(key: &str, dic: &Path, result: Result<T, String>) -> Result<T, String> {
    let mut errors = LOAD_ERRORS.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    errors.retain(|(k, _, _)| k != key);
    if let Err(e) = &result {
        errors.push((key.to_string(), dic.to_path_buf(), e.clone()));
    }
    result
}

/// Forget the load error of the dictionary `key` (none found, or it is about to be searched for again).
pub fn clear_load_error(key: &str) {
    LOAD_ERRORS.write().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|(k, _, _)| k != key);
}

/// The `.dic` file and the reason of the last failed load of the dictionary `key`, if any.
pub fn load_error(key: &str) -> Option<(PathBuf, String)> {
    LOAD_ERRORS.read().unwrap_or_else(std::sync::PoisonError::into_inner).iter().find(|(k, _, _)| k == key).map(|(_, p, e)| (p.clone(), e.clone()))
}

/// Search `dir` before the system locations (a "dictionaries folder" setting); `None` clears it.
/// Takes effect for dictionaries not loaded yet.
pub fn set_dictionary_dir(dir: Option<PathBuf>) {
    *EXTRA_DIR.write().unwrap_or_else(std::sync::PoisonError::into_inner) = dir;
    LOAD_ERRORS.write().unwrap_or_else(std::sync::PoisonError::into_inner).clear(); // they belong to the old search path
}

/// The LibreOffice extension directories a Hunspell dictionary name may live in: LibreOffice's
/// IDs are per dictionary — Polish is `dict-pl`, Brazilian Portuguese `dict-pt-BR` — so both
/// the primary-language folder and the dashed full name are tried.
fn lo_ext_dirs(name: &str) -> Vec<String> {
    let primary = name.split(['-', '_']).next().unwrap_or(name);
    let dashed = name.replace('_', "-");
    let first = format!("dict-{primary}");
    let full = format!("dict-{dashed}");
    if full == first { vec![first] } else { vec![first, full] }
}

/// Directories that may hold Hunspell dictionaries, most specific first. `lo_exts`, when a
/// language is being searched for, adds LibreOffice's extension folders for it (`dict-pt-BR`).
/// The system's own places come only after [`use_system_dictionaries`].
pub fn search_dirs(lo_exts: Option<&[String]>) -> Vec<PathBuf> {
    let mut dirs = chosen_dirs();
    if SYSTEM.load(std::sync::atomic::Ordering::Relaxed) {
        system_dirs(lo_exts, &mut dirs);
    }
    dirs
}

/// The folders somebody chose: the setting, then `LOCALWRITER_DICTIONARIES`.
fn chosen_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = EXTRA_DIR.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
        dirs.push(d);
    }
    if let Some(d) = std::env::var_os("LOCALWRITER_DICTIONARIES").or_else(|| std::env::var_os("LOCALOFFICE_DICTIONARIES")).filter(|v| !v.is_empty()) {
        dirs.push(PathBuf::from(d));
    }
    dirs
}

/// The folder to name to somebody who is missing a dictionary: the one chosen, or Local Writer's
/// own, where the bundled ones are.
pub fn folder() -> Option<PathBuf> {
    chosen_dirs().into_iter().next().or_else(bundled_dir)
}

/// The usual places of the system and of the person's own folders ([`search_dirs`]).
fn system_dirs(lo_exts: Option<&[String]>, dirs: &mut Vec<PathBuf>) {
    // LibreOffice keeps each language under `…/share/extensions/<dict-xx>`.
    let lo_dirs =
        |prefix: &str| -> Vec<PathBuf> { lo_exts.map_or_else(Vec::new, |exts| exts.iter().map(|e| PathBuf::from(prefix).join(e)).collect()) };
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        for var in ["LOCALAPPDATA", "APPDATA"] {
            if let Some(base) = std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from) {
                dirs.push(base.join("LocalWriter").join("dictionaries"));
                dirs.push(base.join("hunspell"));
            }
        }
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from) {
                dirs.extend(lo_dirs(&base.join("LibreOffice").join("share").join("extensions").to_string_lossy()));
            }
        }
        // If LibreOffice is installed on another drive (e.g. D:\Program Files\LibreOffice), check drives C..Z
        for drive in b'C'..=b'Z' {
            let drive_char = drive as char;
            for pf in ["Program Files", "Program Files (x86)"] {
                let lo_base = PathBuf::from(format!(r"{drive_char}:\{pf}\LibreOffice\share\extensions"));
                if lo_base.is_dir() {
                    dirs.extend(lo_dirs(&lo_base.to_string_lossy()));
                }
            }
        }
    } else if cfg!(target_os = "macos") {
        if let Some(h) = &home {
            dirs.push(h.join("Library/Spelling"));
        }
        dirs.push(PathBuf::from("/Library/Spelling"));
        dirs.push(PathBuf::from("/opt/homebrew/share/hunspell"));
        dirs.push(PathBuf::from("/usr/local/share/hunspell"));
        dirs.extend(lo_dirs("/Applications/LibreOffice.app/Contents/Resources/extensions"));
    } else {
        if let Some(h) = &home {
            dirs.push(h.join(".local/share/hunspell"));
        }
        for d in ["/usr/share/hunspell", "/usr/share/myspell", "/usr/share/myspell/dicts", "/usr/local/share/hunspell", "/usr/local/share/myspell"] {
            dirs.push(PathBuf::from(d));
        }
        for d in ["/usr/lib/libreoffice/share/extensions", "/opt/libreoffice/share/extensions"] {
            dirs.extend(lo_dirs(d));
        }
    }
}

/// The first `<name>.aff`/`<name>.dic` pair found for any of `names` (`pl_PL`, `pl`), searching
/// [`search_dirs`] (including LibreOffice's extension folder for the first name). A folder
/// somebody chose wins whichever of the names it has; in the usual places the better name wins,
/// so the generic Spanish that comes with the app doesn't hide a Mexican one that was installed.
pub fn find(names: &[&str]) -> Option<(PathBuf, PathBuf)> {
    let lo = names.first().copied().map(lo_ext_dirs);
    let mut usual = Vec::new();
    if SYSTEM.load(std::sync::atomic::Ordering::Relaxed) {
        system_dirs(lo.as_deref(), &mut usual);
    }
    chosen_dirs().iter().find_map(|dir| find_in(dir, names)).or_else(|| find_best(&usual, names))
}

/// The pair with the first of `names` any of `dirs` has.
fn find_best(dirs: &[PathBuf], names: &[&str]) -> Option<(PathBuf, PathBuf)> {
    names.iter().find_map(|name| dirs.iter().find_map(|dir| find_in(dir, &[*name])))
}

/// The first `<name>.aff`/`<name>.dic` pair for any of `names` in `dir`.
pub fn find_in(dir: &Path, names: &[&str]) -> Option<(PathBuf, PathBuf)> {
    names.iter().find_map(|n| {
        let aff = dir.join(format!("{n}.aff"));
        let dic = dir.join(format!("{n}.dic"));
        (aff.is_file() && dic.is_file()).then_some((aff, dic))
    })
}

/// Read a dictionary file: a regular file of at most [`MAX_FILE`] bytes. The read itself is
/// bounded, so a file that grows after its size is checked (or a filesystem that reports a wrong
/// size) can't make it read more (#3661).
pub(crate) fn read_capped(p: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let err = |e: std::io::Error| format!("{}: {e}", p.display());
    let f = std::fs::File::open(p).map_err(err)?;
    let meta = f.metadata().map_err(err)?;
    if !meta.is_file() {
        return Err(format!("{}: not a regular file", p.display()));
    }
    if meta.len() > MAX_FILE {
        return Err(format!("{}: too large ({} bytes)", p.display(), meta.len()));
    }
    let mut buf = Vec::new();
    f.take(MAX_FILE + 1).read_to_end(&mut buf).map_err(err)?;
    if buf.len() as u64 > MAX_FILE {
        return Err(format!("{}: too large", p.display()));
    }
    Ok(buf)
}

/// Read a Hunspell pair from disk (size-capped), decoded per the `.aff`'s `SET` line.
pub fn load(aff: &Path, dic: &Path) -> Result<AffixDict, String> {
    let (aff_text, dic_text) = decode(&read_capped(aff)?, &read_capped(dic)?)?;
    let source = format!("Hunspell dictionary {}", dic.display());
    AffixDict::from_hunspell(&aff_text, &dic_text, &[source.as_str()])
}

/// ISO 8859-1: every byte is the code point of the same value (the original VERO pt_BR uses it).
fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// ISO 8859-9 (Latin-5, Turkish): ISO 8859-1 with Ğ İ Ş ğ ı ş in place of Ð Ý Þ ð ý þ. The
/// encoding of older Turkish dictionaries (`SET ISO8859-9`).
fn decode_latin5(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0xd0 => 'Ğ',
            0xdd => 'İ',
            0xde => 'Ş',
            0xf0 => 'ğ',
            0xfd => 'ı',
            0xfe => 'ş',
            _ => char::from(b),
        })
        .collect()
}

/// ISO 8859-2 code points 0xA0..=0xFF (0x00..=0x9F map to themselves).
const ISO_8859_2_HIGH: &str = "\u{a0}Ą˘Ł¤ĽŚ§¨ŠŞŤŹ\u{ad}ŽŻ°ą˛ł´ľśˇ¸šşťź˝žżŔÁÂĂÄĹĆÇČÉĘËĚÍÎĎĐŃŇÓÔŐÖ×ŘŮÚŰÜÝŢßŕáâăäĺćçčéęëěíîďđńňóôőö÷řůúűüýţ˙";

fn decode_latin2(bytes: &[u8]) -> String {
    let high: Vec<char> = ISO_8859_2_HIGH.chars().collect();
    bytes.iter().map(|&b| if b < 0xa0 { char::from(b) } else { high.get(usize::from(b - 0xa0)).copied().unwrap_or('\u{fffd}') }).collect()
}

/// KOI8-R code points 0x80..=0xFF (0x00..=0x7F are ASCII): the encoding of older Russian
/// dictionaries.
const KOI8_R_HIGH: &str =
    "─│┌┐└┘├┤┬┴┼▀▄█▌▐░▒▓⌠■∙√≈≤≥\u{a0}⌡°²·÷═║╒ё╓╔╕╖╗╘╙╚╛╜╝╞╟╠╡Ё╢╣╤╥╦╧╨╩╪╫╬©юабцдефгхийклмнопярстужвьызшэщчъЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ";

/// Windows-1251 code points 0x80..=0xFF (0x98 is unassigned): the other one Russian dictionaries
/// use.
const CP1251_HIGH: &str = "ЂЃ‚ѓ„…†‡€‰Љ‹ЊЌЋЏђ‘’“”•–—\u{fffd}™љ›њќћџ\u{a0}ЎўЈ¤Ґ¦§Ё©Є«¬\u{ad}®Ї°±Ііґµ¶·ё№є»јЅѕїАБВГДЕЖЗИЙКЛМНОПРСТУФХЦЧШЩЪЫЬЭЮЯабвгдежзийклмнопрстуфхцчшщъыьэюя";

/// Decode a single-byte encoding whose bytes 0x80..=0xFF are `high` (ASCII below).
fn decode_high(bytes: &[u8], high: &str) -> String {
    let high: Vec<char> = high.chars().collect();
    bytes.iter().map(|&b| if b < 0x80 { char::from(b) } else { high.get(usize::from(b - 0x80)).copied().unwrap_or('\u{fffd}') }).collect()
}

/// Decode an `.aff`/`.dic` pair to UTF-8 from the encoding the `.aff`'s `SET` line names
/// (UTF-8 when there is none; ISO 8859-2 is the other one Polish dictionaries use, ISO 8859-1 the
/// one the original Portuguese VERO uses, ISO 8859-9 the one older Turkish dictionaries use, KOI8-R
/// and Windows-1251 the ones older Russian dictionaries use).
pub fn decode(aff: &[u8], dic: &[u8]) -> Result<(String, String), String> {
    let head = String::from_utf8_lossy(aff.get(..aff.len().min(8192)).unwrap_or_default()).to_string();
    let set = head.lines().find_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("SET ")).map(str::trim).unwrap_or("UTF-8").to_ascii_uppercase();
    match set.as_str() {
        "UTF-8" | "UTF8" => {
            let text = |b: &[u8], what: &str| String::from_utf8(b.to_vec()).map_err(|e| format!("{what}: not UTF-8: {e}"));
            Ok((text(aff, ".aff")?, text(dic, ".dic")?))
        }
        "ISO8859-1" | "ISO-8859-1" => Ok((decode_latin1(aff), decode_latin1(dic))),
        "ISO8859-2" | "ISO-8859-2" => Ok((decode_latin2(aff), decode_latin2(dic))),
        "ISO8859-9" | "ISO-8859-9" => Ok((decode_latin5(aff), decode_latin5(dic))),
        "KOI8-R" | "KOI8R" => Ok((decode_high(aff, KOI8_R_HIGH), decode_high(dic, KOI8_R_HIGH))),
        "CP1251" | "WINDOWS-1251" | "MICROSOFT-CP1251" => Ok((decode_high(aff, CP1251_HIGH), decode_high(dic, CP1251_HIGH))),
        other => Err(format!("unsupported encoding {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bundled dictionaries (Brazilian Portuguese — VERO — and Spanish — RLA-ES) extract
    /// into the directory and load with the real parser: real files, real affix rules. A pair
    /// the user already has is never overwritten.
    #[test]
    fn the_bundled_dictionaries_extract_and_load() {
        let dir = std::env::temp_dir().join(format!("localwriter-bundled-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A pair the user already has: the extraction must keep it.
        std::fs::write(dir.join("es.aff"), b"SET UTF-8\n").unwrap();
        std::fs::write(dir.join("es.dic"), b"1\nhola\n").unwrap();
        extract_bundled_into(&dir).unwrap();
        let (aff, dic) = find_in(&dir, &["pt_BR", "pt"]).unwrap();
        let pt = load(&aff, &dic).unwrap();
        assert!(pt.check("coração"), "a real Portuguese word, accents and all");
        assert!(!pt.check("coraçao"), "the accent matters");
        let (aff, dic) = find_in(&dir, &["es_ES", "es-ES", "es_ANY", "es"]).unwrap();
        assert!(aff.ends_with("es_ES.aff"), "the Spain pair is the bundled one, not the user's plain `es`");
        let es = load(&aff, &dic).unwrap();
        assert!(es.check("ciencia"));
        assert!(es.check("también"), "a real Spanish word with its accent");
        assert!(!es.check("tambien"), "the accent matters");
        // The plain `es` pair kept the user's own file.
        let plain = std::fs::read_to_string(dir.join("es.dic")).unwrap();
        assert!(plain.contains("hola"), "the user's dictionary is never overwritten");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A folder of the test's own, gone at the end.
    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Folder {
            let dir = std::env::temp_dir().join(format!("localwriter-hunspell-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }
        fn put(&self, name: &str, bytes: &[u8]) {
            std::fs::write(self.0.join(name), bytes).unwrap();
        }
        fn read(&self, name: &str) -> Vec<u8> {
            std::fs::read(self.0.join(name)).unwrap()
        }
        fn has(&self, name: &str) -> bool {
            self.0.join(name).exists()
        }
        fn files(&self) -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A first start that was cut short (the power went, the disk filled) is mended by the next
    /// one, whatever part of our files it left: nothing, a piece, or a piece and zeros.
    #[test]
    fn a_bundled_dictionary_cut_short_is_written_again() {
        let dir = Folder::new("cut");
        let half = |b: &'static [u8]| b.get(..b.len() / 2).unwrap();
        let mut zeros = half(ES_DIC).to_vec();
        zeros.resize(ES_DIC.len(), 0);
        dir.put("pt_BR.aff", PT_BR_AFF);
        dir.put("pt_BR.dic", half(PT_BR_DIC));
        dir.put("es_ES.aff", b"");
        dir.put("es_ES.dic", &zeros);
        extract_bundled_into(&dir.0).unwrap();
        assert!(dir.read("pt_BR.dic") == PT_BR_DIC, "the half file is whole again");
        assert!(dir.read("es_ES.aff") == ES_AFF && dir.read("es_ES.dic") == ES_DIC);
        assert_eq!(dir.files(), ["es.aff", "es.dic", "es_ES.aff", "es_ES.dic", "pt_BR.aff", "pt_BR.dic"], "nothing else is left behind");
    }

    /// A start with everything in place writes nothing.
    #[test]
    fn whole_dictionaries_are_not_written_again() {
        let dir = Folder::new("whole");
        extract_bundled_into(&dir.0).unwrap();
        let when = |n: &str| std::fs::metadata(dir.0.join(n)).unwrap().modified().unwrap();
        let before: Vec<_> = dir.files().iter().map(|f| when(f)).collect();
        std::thread::sleep(std::time::Duration::from_millis(30));
        extract_bundled_into(&dir.0).unwrap();
        assert_eq!(dir.files().iter().map(|f| when(f)).collect::<Vec<_>>(), before);
    }

    /// What the user put there is never touched, and ours never completes a lone file of
    /// theirs: the `.dic` numbers the rules of its own `.aff`. Ours then goes under another name
    /// Portuguese is looked for, so the language is still checked.
    #[test]
    fn a_users_file_is_kept_and_never_paired_with_ours() {
        let dir = Folder::new("theirs");
        dir.put("pt_BR.aff", b"SET UTF-8\n");
        dir.put("es_ES.aff", b"SET UTF-8\n");
        dir.put("es_ES.dic", b"1\nhola\n");
        // The start of ours next to the user's own file is no dictionary.
        dir.put("es.aff", b"SET UTF-8\n");
        dir.put("es.dic", ES_DIC.get(..100_000).unwrap());
        extract_bundled_into(&dir.0).unwrap();
        assert_eq!(dir.read("pt_BR.aff"), b"SET UTF-8\n");
        assert!(!dir.has("pt_BR.dic"), "no pair of two origins");
        assert_eq!((dir.read("es_ES.aff"), dir.read("es_ES.dic")), (b"SET UTF-8\n".to_vec(), b"1\nhola\n".to_vec()));
        assert!(dir.has("es.aff") && !dir.has("es.dic"));
        let (aff, dic) = find_in(&dir.0, &["pt_BR", "pt-BR", "pt"]).unwrap();
        assert!(dic.ends_with("pt.dic"));
        assert!(load(&aff, &dic).unwrap().check("coração"));
    }

    /// One dictionary that can't be written doesn't cost the other language its own.
    #[test]
    fn a_failed_dictionary_does_not_stop_the_others() {
        let dir = Folder::new("failed");
        // A folder in the way: neither read nor replaced.
        std::fs::create_dir_all(dir.0.join("pt_BR.dic").join("inside")).unwrap();
        let e = extract_bundled_into(&dir.0).unwrap_err();
        assert!(e.contains("pt_BR"), "{e}");
        assert!(find_in(&dir.0, &["es_ES"]).is_some());
        assert!(!dir.files().iter().any(|f| f.ends_with(".tmp")), "{:?}", dir.files());
    }

    #[test]
    fn decodes_latin2_and_utf8() {
        let aff = b"SET ISO8859-2\nTRY a\n";
        let (a, d) = decode(aff, b"2\n\xbf\xf3\xb3w\n").unwrap();
        assert!(a.contains("TRY a"));
        assert_eq!(d, "2\nżółw\n");
        let (_, d) = decode("SET UTF-8\n".as_bytes(), "żółw".as_bytes()).unwrap();
        assert_eq!(d, "żółw");
        let (_, d) = decode(b"SET ISO8859-9\n", b"\xd0\xdd\xde\xf0\xfd\xfe\xd6\xe7").unwrap();
        assert_eq!(d, "ĞİŞğışÖç");
        assert!(decode(b"SET SHIFT_JIS\n", b"").is_err());
        assert!(decode(b"SET UTF-8\n", b"\xff\xfe").is_err());
    }

    /// #2830: a dictionary that is there but can't be read leaves its reason behind; a good
    /// load or no file clears it.
    #[test]
    fn load_error_is_remembered_until_the_next_good_load() {
        let key = "test_unreadable_2830";
        assert_eq!(load_error(key), None);
        let dic = Path::new("/dicts/test.dic");
        assert!(note_load(key, dic, decode(b"SET SHIFT_JIS\n", b"")).is_err());
        let (file, reason) = load_error(key).expect("error kept");
        assert_eq!(file, dic);
        assert_eq!(reason, "unsupported encoding SHIFT_JIS");
        assert!(note_load(key, dic, decode(b"SET UTF-8\n", b"")).is_ok());
        assert_eq!(load_error(key), None);
        let _ = note_load::<()>(key, dic, Err("too large".into()));
        clear_load_error(key);
        assert_eq!(load_error(key), None);
    }

    #[test]
    fn decodes_latin1() {
        // `orçamento esperávamos` in ISO 8859-1: ç = 0xE7, á = 0xE1.
        let (a, d) = decode(b"SET ISO8859-1\nTRY \xe7\n", b"1\nor\xe7amento/A\nesper\xe1vamos\n").unwrap();
        assert!(a.contains("TRY ç"), "{a}");
        assert_eq!(d, "1\norçamento/A\nesperávamos\n");
        assert!(decode(b"SET ISO-8859-1\n", b"\xe7").is_ok());
    }

    #[test]
    fn decodes_russian_single_byte_encodings() {
        // `ёлка` in KOI8-R (0xA3 0xCC 0xCB 0xC1) and in Windows-1251 (0xB8 0xEB 0xEA 0xE0).
        let (a, d) = decode(b"SET KOI8-R\nTRY \xcf\xc5\n", b"1\n\xa3\xcc\xcb\xc1/A\n").unwrap();
        assert!(a.contains("TRY ое"), "{a}");
        assert_eq!(d, "1\nёлка/A\n");
        let (_, d) = decode(b"SET microsoft-cp1251\n", b"1\n\xb8\xeb\xea\xe0 \xc4\xee\xec\n").unwrap();
        assert_eq!(d, "1\nёлка Дом\n");
        assert_eq!(decode_high(&[0x98], CP1251_HIGH), "\u{fffd}");
    }

    #[test]
    fn libreoffice_extension_dirs_follow_the_language() {
        // LibreOffice's IDs are per dictionary: Polish is `dict-pl`, Brazilian Portuguese
        // `dict-pt-BR`, so both the primary-language folder and the dashed full name are tried.
        assert_eq!(super::lo_ext_dirs("cs_CZ"), ["dict-cs", "dict-cs-CZ"]);
        assert_eq!(super::lo_ext_dirs("id_ID"), ["dict-id", "dict-id-ID"]);
        assert_eq!(super::lo_ext_dirs("pl_PL"), ["dict-pl", "dict-pl-PL"]);
        assert_eq!(super::lo_ext_dirs("pt_BR"), ["dict-pt", "dict-pt-BR"]);
        assert_eq!(super::lo_ext_dirs("de-DE"), ["dict-de", "dict-de-DE"]);
        let system = |exts: Option<&[String]>| {
            let mut dirs = Vec::new();
            super::system_dirs(exts, &mut dirs);
            dirs
        };
        let dirs = system(Some(&super::lo_ext_dirs("pt_BR")));
        assert!(dirs.iter().any(|d| d.ends_with("dict-pt-BR")), "{dirs:?}");
        assert!(system(None).iter().all(|d| !d.to_string_lossy().contains("dict-")), "no language: no LibreOffice guess");
    }

    #[test]
    fn a_regional_dictionary_wins_over_the_bundled_generic_one() {
        let root = std::env::temp_dir().join(format!("localwriter-hunspell-best-{}", std::process::id()));
        let dirs = [root.join("ours"), root.join("installed")];
        for (dir, name) in [(&dirs[0], "es"), (&dirs[0], "es_ES"), (&dirs[1], "es_MX")] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(format!("{name}.aff")), "SET UTF-8\n").unwrap();
            std::fs::write(dir.join(format!("{name}.dic")), "1\nx\n").unwrap();
        }
        let found = |names: &[&str]| find_best(&dirs, names).map(|(_, dic)| dic);
        assert_eq!(found(&["es_MX", "es"]), Some(dirs[1].join("es_MX.dic")));
        assert_eq!(found(&["es_UY", "es"]), Some(dirs[0].join("es.dic")));
        assert_eq!(found(&["pl_PL"]), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finds_and_loads_a_pair_in_a_directory() {
        let dir = std::env::temp_dir().join(format!("localwriter-hunspell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(find_in(&dir, &["xx_XX"]).is_none(), "no files: nothing found");
        std::fs::write(dir.join("xx_XX.aff"), "SET UTF-8\nSFX A Y 1\nSFX A 0 y .\n").unwrap();
        assert!(find_in(&dir, &["xx_XX"]).is_none(), "an .aff alone isn't a dictionary");
        std::fs::write(dir.join("xx_XX.dic"), "1\nkot/A\n").unwrap();
        let (aff, dic) = find_in(&dir, &["yy", "xx_XX"]).unwrap();
        let d = load(&aff, &dic).unwrap();
        assert!(d.check("kot") && d.check("koty") && !d.check("kotx"));
        assert!(load(&dir.join("missing.aff"), &dic).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_are_bounded_and_regular_files_only() {
        let dir = std::env::temp_dir().join(format!("localwriter-hunspell-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let aff = dir.join("xx.aff");
        std::fs::write(&aff, "SET UTF-8\n").unwrap();
        // One byte over the cap (sparse: nothing is written) is refused without reading it.
        let big = dir.join("big.dic");
        std::fs::File::create(&big).unwrap().set_len(MAX_FILE + 1).unwrap();
        assert!(load(&aff, &big).unwrap_err().contains("too large"));
        // A directory, and on Unix an endless device, are not dictionary files. (No clock: a
        // reader that read `/dev/zero` would never return, so the error itself is the proof.)
        // On Windows `File::open` of a directory fails with access denied before the file-type
        // check; either way a directory is never accepted as a dictionary.
        let refused = load(&aff, &dir).unwrap_err();
        if cfg!(windows) {
            assert!(!refused.is_empty(), "a directory is refused as a dictionary: {refused}");
        } else {
            assert!(refused.contains("not a regular file"), "a directory is refused as a dictionary: {refused}");
        }
        #[cfg(unix)]
        assert!(load(&aff, Path::new("/dev/zero")).unwrap_err().contains("not a regular file"));
        // Turkish reads through the same reader.
        let (tr_aff, tr_dic) = (dir.join("tr_TR.aff"), dir.join("tr_TR.dic"));
        std::fs::write(&tr_aff, "SET UTF-8\nSFX 1 Y 1\nSFX 1 0 lar .\n").unwrap();
        std::fs::write(&tr_dic, "1\nkitap/1\n").unwrap();
        assert!(crate::tr::load(&tr_aff, &tr_dic).unwrap().contains("kitaplar"));
        assert!(crate::tr::load(&tr_aff, &big).unwrap_err().contains("too large"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A Turkish dictionary in ISO 8859-9, the encoding older tr_TR dictionaries use, read from
    /// disk through the capped reader and decoded per its `SET` line: its words with Turkish
    /// letters (ğ ı ş İ, and ç ö ü from Latin-1) are found, as stems and with a suffix. Before the
    /// Turkish dictionary went through this reader it was read as UTF-8, which these bytes are not.
    #[test]
    fn a_turkish_dictionary_in_iso_8859_9_loads_from_disk() {
        let dir = std::env::temp_dir().join(format!("localwriter-hunspell-latin5-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (aff, dic) = (dir.join("tr_TR.aff"), dir.join("tr_TR.dic"));
        std::fs::write(&aff, b"SET ISO8859-9\nSFX 1 Y 2\nSFX 1 0 lar .\nSFX 1 0 \xfd .\nSFX 2 Y 1\nSFX 2 0 ler .\n").unwrap();
        // ağaç/1 (-lar, -ı), ışık, şişe/2 (-ler), İzmir, öğrenci/2, güneş.
        let words: &[u8] = b"6\na\xf0a\xe7/1\n\xfd\xfe\xfdk\n\xfei\xfee/2\n\xddzmir\n\xf6\xf0renci/2\ng\xfcne\xfe\n";
        std::fs::write(&dic, words).unwrap();
        assert!(String::from_utf8(words.to_vec()).is_err(), "the .dic is not UTF-8");
        let d = crate::tr::load(&aff, &dic).unwrap();
        for w in ["ağaç", "ağaçlar", "ağaçı", "ışık", "şişe", "şişeler", "İzmir", "öğrenci", "öğrenciler", "güneş"] {
            assert!(d.contains(w), "{w}");
        }
        // The six letters ISO 8859-9 puts in place of ISO 8859-1's aren't read as those.
        assert!(!d.contains("aðaç") && !d.contains("ýþýk") && !d.contains("Ýzmir"));
        assert!(!d.contains("ağaçs") && !d.contains("ışıklar") && !d.contains("şişelar"), "only the rules' suffixes, on the stems that take them");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
