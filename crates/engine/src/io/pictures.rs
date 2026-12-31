//! The pictures of a Markdown file, which holds only the paths to them: they are written beside it, in a folder with the
//! file's name. Nothing that is there already is replaced: a file with the same bytes is used as it is, so that saving again
//! writes no second copy, and any other keeps its name. A picture that the text there leads to already, wherever that is
//! beside it, keeps its link: a file opened and saved has the links it had.
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Names tried for the folder and for each picture before giving up.
const MAX_NAMES: usize = 100_000;

/// A file that was in the folder before this save.
struct Found {
    path: PathBuf,
    name: String,
    len: u64,
}

/// The folder of the pictures, by its name in the text.
struct Folder {
    path: PathBuf,
    name: String,
    found: Vec<Found>,
}

/// The largest text read for the links it has.
const MAX_TEXT: u64 = 64 << 20;

/// The pictures of one save of the file `beside`.
pub(super) struct Pictures<'a> {
    beside: &'a Path,
    /// Those the file leads to before this save, with the link to each as its name. Read for the first picture.
    linked: Option<Vec<Found>>,
    folder: Option<Folder>,
    /// Those written or found, with the link to each.
    placed: Vec<(Arc<Vec<u8>>, String)>,
    /// The number of the last name tried.
    last: usize,
}

impl<'a> Pictures<'a> {
    pub fn new(beside: &'a Path) -> Self {
        Self { beside, linked: None, folder: None, placed: Vec::new(), last: 0 }
    }

    /// Puts a picture in the folder, unless the file leads to it already. Returns the link to it from the text: as it was, or
    /// relative, with `/`, escaped as in a URL.
    pub fn place(&mut self, data: &Arc<Vec<u8>>, ext: &str) -> Result<String, String> {
        if let Some((_, link)) = self.placed.iter().find(|(placed, _)| Arc::ptr_eq(placed, data) || placed == data) {
            return Ok(link.clone());
        }
        let linked = self.linked.get_or_insert_with(|| linked_from(self.beside));
        if let Some(found) = linked.iter().find(|f| f.len == data.len() as u64 && same(&f.path, data)) {
            self.placed.push((data.clone(), found.name.clone()));
            return Ok(found.name.clone());
        }
        let folder = match self.folder.take() {
            Some(folder) => folder,
            None => Folder::beside(self.beside)?,
        };
        let folder = self.folder.insert(folder);
        let name = match folder.found.iter().find(|f| f.len == data.len() as u64 && same(&f.path, data)) {
            Some(found) => found.name.clone(),
            None => write_new(folder, &mut self.last, data, ext)?,
        };
        let link = format!("{}/{}", escape(&folder.name), escape(&name));
        self.placed.push((data.clone(), link.clone()));
        Ok(link)
    }
}

impl Folder {
    /// `notes` for `notes.md`, or `notes-2` when a file has that name.
    fn beside(file: &Path) -> Result<Self, String> {
        let stem = folder_name(&file.file_stem().ok_or("the file has no name")?.to_string_lossy());
        for n in 1..=MAX_NAMES {
            let name = if n == 1 { stem.clone() } else { format!("{stem}-{n}") };
            let path = file.with_file_name(&name);
            crate::file_access::check_write(&path.to_string_lossy())?;
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Self { path, name, found: Vec::new() }),
                Err(e) if e.kind() == ErrorKind::AlreadyExists && path.is_dir() => {
                    let found = found_in(&path)?;
                    return Ok(Self { path, name, found });
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
        Err(format!("{}: no free name for the folder of its pictures", file.display()))
    }
}

/// The name of the folder for a file named `stem`, one that every system takes as it is written: Windows leaves out the
/// spaces and dots a name ends with, and the link would lead nowhere, and gives no file the name of a device.
fn folder_name(stem: &str) -> String {
    let name = stem.trim_end_matches([' ', '.']);
    let device = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    let numbered = |kind: &str| device.strip_prefix(kind).is_some_and(|n| n.len() == 1 && n.bytes().all(|b| b.is_ascii_digit()));
    if name.is_empty() {
        "pictures".into()
    } else if matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT") {
        format!("pictures-{name}")
    } else {
        name.to_owned()
    }
}

fn found_in(folder: &Path) -> Result<Vec<Found>, String> {
    let read = fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let files = read.take(MAX_NAMES).filter_map(Result::ok).filter_map(|entry| {
        let meta = entry.metadata().ok().filter(fs::Metadata::is_file)?;
        // A name that isn't Unicode has no link.
        Some(Found { path: entry.path(), name: entry.file_name().into_string().ok()?, len: meta.len() })
    });
    Ok(files.collect())
}

/// The pictures that the text at `file` leads to, inside its folder. None when there is no such file, or it can't be read:
/// they are written again then.
fn linked_from(file: &Path) -> Vec<Found> {
    let Ok(text) = super::read_file_capped(&file.to_string_lossy(), MAX_TEXT, "text") else { return Vec::new() };
    let images = super::LocalImages::new(file.parent().unwrap_or(Path::new("")));
    let links = localwriter_formats::markdown::picture_links(&localwriter_formats::txt::decode(&text));
    let found = links.iter().take(MAX_NAMES).filter_map(|link| {
        let path = images.resolve(link)?;
        let len = fs::metadata(&path).ok().filter(fs::Metadata::is_file)?.len();
        Some(Found { path, name: link.to_string(), len })
    });
    found.collect()
}

/// Whether the file at `path` is `data`. One that can't be read is not.
fn same(path: &Path, data: &[u8]) -> bool {
    super::read_file_capped(&path.to_string_lossy(), data.len() as u64, "picture").is_ok_and(|bytes| bytes == data)
}

/// Writes `data` to the first `image<n>.<ext>` that no file has, after `last`. Returns its name.
fn write_new(folder: &Folder, last: &mut usize, data: &[u8], ext: &str) -> Result<String, String> {
    let ext = if !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric()) { ext } else { "png" };
    for _ in 0..MAX_NAMES {
        *last += 1;
        let name = format!("image{last}.{ext}");
        let path = folder.path.join(&name);
        crate::file_access::check_write(&path.to_string_lossy())?;
        let failed = |e: std::io::Error| format!("{}: {e}", path.display());
        // Only a file made here is written: not one that is there, nor what a link there leads to.
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(failed(e)),
        };
        if let Err(e) = file.write_all(data).and_then(|()| file.sync_all()) {
            drop(file);
            if let Err(left) = fs::remove_file(&path) {
                log::warn!("{}: {left}", path.display());
            }
            return Err(failed(e));
        }
        return Ok(name);
    }
    Err(format!("{}: no free name for a picture", folder.path.display()))
}

/// `name` as a part of a relative URL. Letters of any language stay as they are.
fn escape(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '~' | ',' | '+' | '=' | '@' | '!') {
            out.push(c);
        } else {
            out.extend(c.encode_utf8(&mut [0; 4]).bytes().map(|b| format!("%{b:02X}")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use localwriter_doc::props::CharProps;
    use localwriter_doc::{Document, InlineObject, Paragraph, para_block};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A folder of one test, gone with it.
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let name = format!("localwriter-md-pictures-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
            let folder = std::env::temp_dir().join(name);
            fs::create_dir(&folder).unwrap();
            Self(folder)
        }
        /// The paths of the files under it, with `/`, in order.
        fn files(&self) -> Vec<String> {
            fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
                for entry in fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        walk(&path, root, out);
                    } else {
                        out.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.0, &self.0, &mut out);
            out.sort();
            out
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            if let Err(why) = fs::remove_dir_all(&self.0) {
                eprintln!("left behind: {} ({why})", self.0.display());
            }
        }
    }

    /// Bytes that begin as a PNG does and differ by `shade`.
    fn picture(shade: u8) -> Vec<u8> {
        [b"\x89PNG\r\n\x1a\n".as_slice(), &[shade; 40]].concat()
    }

    /// A document with one picture for each of `shades`.
    fn document(shades: &[u8]) -> Document {
        let mut doc = Document::from_text("Pictures");
        for shade in shades {
            let media = doc.add_media(picture(*shade), "png");
            let mut p = Paragraph::with_text("", CharProps::default());
            let object =
                InlineObject::Image { media, w: 60.0, h: 30.0, alt: format!("n{shade}"), float: Default::default(), crop: [0.0; 4], ole: None };
            p.insert_object(0, object, &CharProps::default()).unwrap();
            doc.body.push(para_block(p));
        }
        doc
    }

    /// The links of the text at `path`, read back as the files they lead to.
    fn linked(path: &Path) -> Vec<Vec<u8>> {
        let text = fs::read_to_string(path).unwrap();
        let links = text.split("](").skip(1).map(|rest| rest.split(')').next().unwrap());
        links.map(|link| fs::read(path.parent().unwrap().join(link.replace("%20", " ").replace("%28", "(").replace("%29", ")"))).unwrap()).collect()
    }

    #[test]
    fn pictures_go_beside_a_markdown_file_and_the_links_lead_to_them() {
        let t = Temp::new();
        let path = t.0.join("My notes (1).md");
        crate::io::save_path(&path, &document(&[1, 2, 1])).unwrap();
        assert_eq!(t.files(), ["My notes (1).md", "My notes (1)/image1.png", "My notes (1)/image2.png"], "the same picture is written once");
        assert_eq!(linked(&path), [picture(1), picture(2), picture(1)]);
        assert!(fs::read_to_string(&path).unwrap().contains("![n1](My%20notes%20%281%29/image1.png)"));
    }

    /// Saving again uses what is there, a new picture gets a name of its own, and no file is written over.
    #[test]
    fn nothing_beside_a_markdown_file_is_replaced() {
        let t = Temp::new();
        let path = t.0.join("notes.md");
        fs::create_dir(t.0.join("notes")).unwrap();
        fs::write(t.0.join("notes/image1.png"), b"somebody's").unwrap();
        for _ in 0..3 {
            crate::io::save_path(&path, &document(&[1])).unwrap();
        }
        assert_eq!(t.files(), ["notes.md", "notes/image1.png", "notes/image2.png"]);
        assert_eq!(fs::read(t.0.join("notes/image1.png")).unwrap(), b"somebody's");
        assert_eq!(linked(&path), [picture(1)]);
        crate::io::save_path(&path, &document(&[2, 1])).unwrap();
        assert_eq!(linked(&path), [picture(2), picture(1)]);
        assert_eq!(t.files().len(), 4);
        // The text is gone, and its pictures are not: they are used again.
        fs::remove_file(&path).unwrap();
        crate::io::save_path(&path, &document(&[1, 2])).unwrap();
        assert_eq!(linked(&path), [picture(1), picture(2)]);
        assert_eq!(t.files().len(), 4);

        // A file has the folder's name.
        let path = t.0.join("list.markdown");
        fs::write(t.0.join("list"), b"a file").unwrap();
        crate::io::save_path(&path, &document(&[3])).unwrap();
        assert_eq!(fs::read(t.0.join("list")).unwrap(), b"a file");
        assert_eq!(linked(&path), [picture(3)]);
        assert!(t.0.join("list-2/image1.png").is_file());
    }

    /// The pictures in a document, in order.
    fn embedded(doc: &Document) -> Vec<Vec<u8>> {
        let paras = doc.body.iter().filter_map(|b| b.as_para());
        let images = paras.flat_map(|p| &p.objects).filter_map(|o| if let InlineObject::Image { media, .. } = o { Some(media) } else { None });
        images.map(|media| doc.media[media].to_vec()).collect()
    }

    /// A file that is opened and saved leads to what it led to: the pictures are in the document, from the files they are in,
    /// and those that can't be read keep their links. Nothing is written beside it.
    #[test]
    fn a_markdown_file_opened_and_saved_keeps_its_pictures() {
        let t = Temp::new();
        fs::create_dir(t.0.join("img")).unwrap();
        fs::write(t.0.join("img/my logo.png"), picture(1)).unwrap();
        fs::write(t.0.join("own.png"), picture(2)).unwrap();
        fs::write(t.0.join("not a picture.png"), b"text").unwrap();
        let links = [
            "![logo](img/my%20logo.png)",
            "![](own.png)",
            "[![badge](own.png)](https://example.org)",
            "![web](https://example.org/a.png?x=1&y=2)",
            "[![build](https://example.org/build.svg)](https://example.org/builds)",
            "![](https://example.org/no-words.png)",
            "![cdn](//example.org/a.png)",
            "![gone](img/gone.png)",
            "![other](<not a picture.png>)",
            "![above](../outside.png)",
            "![disk](C:\\pictures\\a.png)",
            "![twice](gone.png)![twice](gone.png)",
        ];
        let path = t.0.join("notes.md");
        fs::write(&path, links.join("\n\n")).unwrap();
        let before = t.files();
        for round in 1..=3 {
            let mut doc = crate::io::open_path(&path).unwrap();
            assert_eq!(embedded(&doc), [picture(1), picture(2), picture(2)], "round {round}");
            doc.body.push(para_block(Paragraph::with_text("More.", CharProps::default())));
            crate::io::save_path(&path, &doc).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            for link in links {
                assert!(text.contains(link), "round {round}: {link} is not in\n{text}");
            }
            assert_eq!(t.files(), before, "round {round}: a picture was written again");
        }
    }

    /// What this app wrote comes back with its pictures, and saving it again makes no other folder.
    #[test]
    fn a_saved_markdown_file_comes_back_with_its_pictures() {
        let t = Temp::new();
        let path = t.0.join("My notes.md");
        crate::io::save_path(&path, &document(&[1, 2])).unwrap();
        let before = (t.files(), fs::read(&path).unwrap());
        for _ in 0..2 {
            let doc = crate::io::open_path(&path).unwrap();
            assert_eq!(embedded(&doc), [picture(1), picture(2)]);
            crate::io::save_path(&path, &doc).unwrap();
            assert_eq!((t.files(), fs::read(&path).unwrap()), before);
        }
        // Another file has pictures of its own.
        let copy = t.0.join("copy.md");
        crate::io::save_path(&copy, &crate::io::open_path(&path).unwrap()).unwrap();
        assert_eq!(linked(&copy), [picture(1), picture(2)]);
        assert!(t.0.join("copy/image1.png").is_file());
    }

    /// Only what the file may read is read: nothing outside its folder, nor a picture over the limit.
    #[test]
    fn a_markdown_file_reads_no_picture_from_elsewhere() {
        let t = Temp::new();
        fs::create_dir(t.0.join("in")).unwrap();
        fs::write(t.0.join("outside.png"), picture(1)).unwrap();
        fs::write(t.0.join("in/large.png"), picture(2)).unwrap();
        let path = t.0.join("in/notes.md");
        let absolute = t.0.join("outside.png").to_string_lossy().replace('\\', "/");
        fs::write(&path, format!("![a](../outside.png) ![b](<{absolute}>) ![c](<file:///{absolute}>)")).unwrap();
        assert!(embedded(&crate::io::open_path(&path).unwrap()).is_empty());
        let images = crate::io::LocalImages::with_limits(&t.0.join("in"), 10, 100);
        let doc = localwriter_formats::markdown::import_with("![large](large.png)", &|src| images.load(src), &Default::default());
        assert!(embedded(&doc).is_empty());
        assert!(localwriter_formats::markdown::export(&doc).contains("![large](large.png)"));
    }

    /// The folder has a name that every system keeps as it is.
    #[test]
    fn the_folder_of_the_pictures_has_a_name_windows_takes() {
        for (stem, name) in [
            ("notes ", "notes"),
            ("notes. .", "notes"),
            ("v1.2", "v1.2"),
            (".. ", "pictures"),
            ("con", "pictures-con"),
            ("Aux.old", "pictures-Aux.old"),
            ("lpt1", "pictures-lpt1"),
            ("com10", "com10"),
            ("console", "console"),
        ] {
            assert_eq!(folder_name(stem), name, "{stem:?}");
        }
        let t = Temp::new();
        for name in ["notes .md", "list..md"] {
            let path = t.0.join(name);
            crate::io::save_path(&path, &document(&[1])).unwrap();
            assert_eq!(linked(&path), [picture(1)], "{name}");
        }
        assert_eq!(t.files(), ["list..md", "list/image1.png", "notes .md", "notes/image1.png"]);
    }

    /// A text with no pictures has no folder.
    #[test]
    fn a_markdown_file_with_no_pictures_is_alone() {
        let t = Temp::new();
        crate::io::save_path(&t.0.join("plain.md"), &document(&[])).unwrap();
        assert_eq!(t.files(), ["plain.md"]);
    }
}
