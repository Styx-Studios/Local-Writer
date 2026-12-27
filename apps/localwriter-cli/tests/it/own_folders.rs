//! The program looks for dictionaries in the folders the environment names: every test starts it
//! through `common`, which names folders of its own instead of the person's.

fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn no_test_starts_the_program_with_the_persons_folders() {
    let mut files = Vec::new();
    sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests"), &mut files);
    let by_hand: Vec<_> = files
        .iter()
        .filter(|f| !f.ends_with("common/mod.rs") && !f.ends_with("own_folders.rs"))
        .filter(|f| std::fs::read_to_string(f).unwrap().contains("CARGO_BIN_EXE_"))
        .collect();
    assert!(by_hand.is_empty(), "start the program with `common::cli()`: {by_hand:?}");
}
