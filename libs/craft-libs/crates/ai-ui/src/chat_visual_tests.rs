//! Visual QA of the chat panel: renders it with kittest's wgpu renderer to PNGs, light and dark, narrow
//! and wide. Not golden comparisons: the pictures are for a person (or a vision pass) to look at.
//! `CRAFT_AI_UI_SNAPSHOT_DIR=<dir> cargo test -p craft-ai-ui --features snapshot chat_visual`; without
//! the variable the test does nothing. `CRAFT_AI_UI_SNAPSHOT_FONTS=<local-libs>/assets/craft-fonts/fonts/inter`
//! draws with Inter and a `semibold` family, as the suite's themes do; without it, egui's own faces
//! (no bold face: bold is the strong colour only).

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use crate::chat::{ChatPanel, NoteTone};
use crate::chat_ui_tests::{State, asked, fonts};

const MARKDOWN: &str = "# Release plan\n\nThe **December** build is *almost* ready; ~~Friday~~ Monday is the date. Run `cargo test` first.\n\n## Steps\n\n1. Update the **changelog**\n2. Tag the release\n   - check the *CI*\n   - check the `deny` job\n3. Publish\n\n### Code\n\n```rust\nfn main() {\n    let message = \"a line of code that is much longer than the panel is wide, so it has to wrap or scroll somehow\";\n    println!(\"{message}\");\n}\n```\n\n> A quote from the release notes,\n> over two lines.\n\n---\n\n| Item | State |\n|---|---|\n| Build | **done** |\n| Notes | pending |\n\nSee [the guide](https://example.com/guide) for more.";

fn scenes() -> Vec<(&'static str, ChatPanel, bool)> {
    let mut markdown = asked("Plan the release");
    markdown.finish(Ok(MARKDOWN.into()));

    let mut failure = asked("hello");
    failure.finish(Err(r#"HTTP 401 Unauthorized: {"error":{"message":"Incorrect API key provided: sk-abc***xyz. You can find your API key at https://platform.openai.com/account/api-keys.","type":"invalid_request_error","code":"invalid_api_key"}}"#.into()));

    let mut notes = asked("Rewrite the document");
    notes.finish(Ok("I rewrote the introduction and kept the rest.".into()));
    notes.set_note("The document was not changed.", NoteTone::Quiet);
    assert!(notes.ask("Shorten it"));
    let _ = notes.take_request();
    notes.finish(Ok("Here is a shorter version.".into()));
    notes.set_note("The document was not changed: the document is too long.", NoteTone::Warning);

    let mut streaming = asked("Write code");
    streaming.push("Here is the function:\n\n```rust\nfn total(items: &[u32]) -> u32 {\n    items.iter().sum()");

    vec![("markdown", markdown, false), ("falha", failure, true), ("notas", notes, false), ("streaming", streaming, false)]
}

#[test]
fn renders_the_chat_panel_for_visual_qa() {
    let Some(dir) = std::env::var_os("CRAFT_AI_UI_SNAPSHOT_DIR").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
    // Inter and Inter SemiBold, read here (a test may fail loudly; the helpers may not).
    let inter = std::env::var_os("CRAFT_AI_UI_SNAPSHOT_FONTS").map(std::path::PathBuf::from).map(|fonts| {
        let read = |name: &str| std::fs::read(fonts.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
        (read("Inter-Regular.ttf"), read("Inter-SemiBold.ttf"))
    });
    for (theme_name, theme) in [("claro", egui::Theme::Light), ("escuro", egui::Theme::Dark)] {
        for width in [320.0, 520.0] {
            for (scene, panel, open_details) in scenes() {
                let state = State { panel, not_configured: "", actions: Vec::new() };
                let mut harness = Harness::builder()
                    .with_size(egui::vec2(width, 900.0))
                    .with_theme(theme)
                    .with_context_setup({
                        let inter = inter.clone();
                        move |ctx| suite_fonts(ctx, inter)
                    })
                    .wgpu()
                    .build_ui_state(
                        |ui, state: &mut State| {
                            let labels = crate::chat_ui_tests::labels("");
                            egui::Frame::central_panel(ui.style()).show(ui, |ui| {
                                state.panel.show(ui, &labels);
                            });
                        },
                        state,
                    );
                harness.run_steps(4);
                if open_details {
                    harness.get_by_label("Details").click();
                    harness.run_steps(4);
                }
                let image = harness.render().unwrap_or_else(|error| panic!("render: {error}"));
                let path = dir.join(format!("{scene}-{theme_name}-{width}.png"));
                write_png(&path, image.width(), image.height(), image.as_raw()).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            }
        }
    }
}

/// egui's faces, plus Inter and Inter SemiBold (as the `semibold` family) when the folder is given.
fn suite_fonts(ctx: &egui::Context, inter: Option<(Vec<u8>, Vec<u8>)>) {
    let Some((regular, semibold)) = inter else {
        fonts(ctx, true);
        return;
    };
    let mut defs = egui::FontDefinitions::default();
    defs.font_data.insert("Inter".into(), std::sync::Arc::new(egui::FontData::from_owned(regular)));
    defs.font_data.insert("InterSemiBold".into(), std::sync::Arc::new(egui::FontData::from_owned(semibold)));
    defs.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "Inter".into());
    defs.families.insert(egui::FontFamily::Name("semibold".into()), vec!["InterSemiBold".into(), "Inter".into()]);
    ctx.set_fonts(defs);
}

/// An RGBA image as a PNG with stored (uncompressed) deflate blocks: no encoder dependency.
fn write_png(path: &std::path::Path, width: u32, height: u32, rgba: &[u8]) -> std::io::Result<()> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = crc32(&out[start..]);
        out.extend(crc.to_be_bytes());
    }
    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks(row) {
        raw.push(0);
        raw.extend(line);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (index, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(index + 1 == blocks.len()));
        let len = block.len() as u16;
        zlib.extend(len.to_le_bytes());
        zlib.extend((!len).to_le_bytes());
        zlib.extend(*block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut header = Vec::new();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"IDAT", &zlib);
    chunk(&mut out, b"IEND", &[]);
    std::fs::write(path, out)
}
