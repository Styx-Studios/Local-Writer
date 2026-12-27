//! Tests of the suite's shell guards (docs/planos/padrao-craft.md, "Identidade única"): the kittest
//! guards stay on (glyphs and accessibility), every dialog fits the narrowest window the app allows
//! in both axes, and the accent reads as text and on a button on both themes.

use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;

use localwriter_engine::Session;

use crate::WordApp;

/// The desktop shell's minimum inner size (apps/localwriter/src/main.rs).
const NARROW: f32 = 760.0;
const NARROW_HEIGHT: f32 = 480.0;

/// A 1×1 PNG: a real picture for the dialogs that ask for one.
const PIXEL_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFAAH/q842iQAAAABJRU5ErkJggg==";

fn app(text: &str) -> WordApp {
    let mut app = WordApp::new(Session::new(localwriter_doc::Document::from_text(text)), crate::Services::default());
    let _ = app.run("document.setText", serde_json::json!({ "text": text }));
    app
}

/// A document a reader would bring: a table, an inline picture and a selected word, so the dialogs
/// that ask for content open on it.
fn app_with_content() -> WordApp {
    let mut app = app("Alpha beta gamma delta epsilon");
    let _ = app.run("insert.table", serde_json::json!({ "rows": 2, "cols": 2 }));
    let _ = app.run("insert.picture", serde_json::json!({ "data": PIXEL_PNG }));
    let _ = app.run("select.text", serde_json::json!({ "text": "beta" }));
    app
}

/// The caret inside a table's first cell.
fn app_in_table() -> WordApp {
    let mut app = app("Alpha beta gamma delta epsilon");
    let _ = app.run("insert.table", serde_json::json!({ "rows": 2, "cols": 2 }));
    app
}

/// The picture selected.
fn app_picture() -> WordApp {
    let mut app = app("Alpha beta gamma");
    let _ = app.run("insert.picture", serde_json::json!({ "data": PIXEL_PNG }));
    let _ = app.run("select.objects", serde_json::json!({ "index": 0 }));
    app
}

/// A chart selected.
fn app_chart() -> WordApp {
    let mut app = app("Alpha beta gamma");
    let _ = app.run(
        "insert.chart",
        serde_json::json!({ "type": "column", "data": { "categories": ["A", "B"], "series": [{ "name": "S", "values": [1, 2] }] } }),
    );
    let _ = app.run("select.objects", serde_json::json!({ "index": 0 }));
    app
}

/// A word selected outside the table.
fn app_selected_text() -> WordApp {
    let mut app = app("Alpha beta gamma delta epsilon");
    let _ = app.run("select.text", serde_json::json!({ "text": "delta" }));
    app
}

/// The caret in a field, for Edit Field Code.
fn app_in_field() -> WordApp {
    let mut app = app("");
    let _ = app.run("insert.field", serde_json::json!({ "instr": "PAGE" }));
    let _ = app.run("caret.docStart", serde_json::json!({}));
    app
}

fn harness(app: WordApp, width: f32) -> Harness<'static, WordApp> {
    Harness::builder().with_size(egui::vec2(width, NARROW_HEIGHT)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut WordApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    )
}

/// Every control the screen announces stays inside the window, in both axes. The page panel is left
/// out: it is scrollable content, wider than the window at 100% zoom, and the view clips it — the
/// rulers' margin handles sit at page coordinates, far down the page.
///
/// A dialog body taller than the window scrolls, with its title and its row of buttons outside the
/// `ScrollArea`. AccessKit reports the scrolled content unclipped, so what hangs below the window is
/// accepted only when it comes before a vertical scroll bar inside the window and in its column (the
/// bar is drawn after the content, and the buttons after the bar). Everything else is shell: it fits
/// whole. Nothing may go above the window or past its sides.
fn inside_problems<S>(harness: &Harness<'_, S>, width: f32) -> Vec<String> {
    const TOL: f64 = 0.5;
    let (w, h) = (f64::from(width), f64::from(NARROW_HEIGHT));
    let mut nodes = Vec::new();
    inside_nodes(&harness.root(), &mut nodes);
    // Every vertical scroll bar in the window, by the index it was drawn at.
    let bars: Vec<(usize, egui::accesskit::Rect)> = nodes
        .iter()
        .enumerate()
        .filter_map(|(i, node)| {
            let rect = node.accesskit_node().bounding_box()?;
            let vertical = rect.y1 - rect.y0 > rect.x1 - rect.x0;
            let inside = rect.x0 >= -TOL && rect.x1 <= w + TOL && rect.y0 >= -TOL && rect.y1 <= h + TOL;
            (node.accesskit_node().role() == egui::accesskit::Role::ScrollBar && vertical && inside).then_some((i, rect))
        })
        .collect();
    let mut outside: Vec<String> = Vec::new();
    for (i, node) in nodes.iter().enumerate() {
        let role = node.accesskit_node().role();
        let Some(rect) = node.accesskit_node().bounding_box() else { continue };
        if rect.width() <= 0.0 {
            continue;
        }
        let label = node.accesskit_node().label().unwrap_or_default();
        if rect.x0 < -TOL || rect.x1 > w + TOL {
            outside.push(format!("{role:?} {label:?} outside the {w} px sides: {rect:?}"));
            continue;
        }
        // A list that opens on its chosen row has rows scrolled out above it, and only its rows
        // are excused: a dialog too tall for the window loses its title first.
        let in_a_list = |&(bar_at, bar): &(usize, egui::accesskit::Rect)| rect.y0 < bar.y0 && scrolled_by(node, &nodes[bar_at]);
        let row = matches!(role, egui::accesskit::Role::Button | egui::accesskit::Role::ListBoxOption);
        if rect.y0 < -TOL && row && bars.iter().any(in_a_list) {
            continue;
        }
        if rect.y0 < -TOL {
            outside.push(format!("{role:?} {label:?} above the {h} px window: {rect:?}"));
            continue;
        }
        if rect.y1 <= h + TOL {
            continue;
        }
        if role == egui::accesskit::Role::ScrollBar {
            outside.push(format!("{role:?} {label:?} below the {h} px window: {rect:?}"));
            continue;
        }
        let scrolled = bars.iter().any(|&(bar_at, bar)| bar_at > i && rect.x1 <= bar.x1 + TOL && bar.y0 <= rect.y0 + TOL);
        if !scrolled {
            outside.push(format!("{role:?} {label:?} below the {h} px window, outside a body that scrolls: {rect:?}"));
        }
    }
    outside
}

/// Whether `node` is inside what the scroll bar `bar` scrolls: the container drawn just before it.
fn scrolled_by(node: &egui_kittest::Node<'_>, bar: &egui_kittest::Node<'_>) -> bool {
    let bar = bar.accesskit_node();
    let Some(around) = bar.parent() else { return false };
    let body = around
        .children()
        .take_while(|c| c.id() != bar.id())
        .filter(|c| c.role() == egui::accesskit::Role::GenericContainer && c.children().next().is_some())
        .last();
    let Some(body) = body else { return false };
    let mut up = node.accesskit_node().parent();
    while let Some(n) = up {
        if n.id() == body.id() {
            return true;
        }
        up = n.parent();
    }
    false
}

/// Rows a list scrolled out above the window are where they belong; a button lost up there isn't,
/// though it is drawn before the list and no wider.
#[test]
fn only_the_rows_of_a_list_are_excused_above_the_window() {
    let mut h = Harness::builder().with_size(egui::vec2(NARROW, NARROW_HEIGHT)).build_ui(|ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            let above = egui::Rect::from_min_size(egui::pos2(20.0, -40.0), egui::vec2(60.0, 20.0));
            let _ = ui.new_child(egui::UiBuilder::new().max_rect(above)).button("Lost");
            egui::ScrollArea::vertical().max_height(150.0).vertical_scroll_offset(400.0).show(ui, |ui| {
                for i in 0..60 {
                    let _ = ui.button(format!("Row {i}"));
                }
            });
        });
    });
    h.run_steps(3);
    let problems = inside_problems(&h, NARROW);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("\"Lost\" above"), "{problems:?}");
}

/// The nodes [`inside_problems`] measures, in drawing order, without the page panel: the CentralPanel
/// that holds the document node draws the pages and their rulers, and its viewport clips them.
fn inside_nodes<'a>(root: &egui_kittest::Node<'a>, out: &mut Vec<egui_kittest::Node<'a>>) {
    for child in root.children() {
        let page = child.accesskit_node().role() == egui::accesskit::Role::Pane
            && child.children_recursive().any(|n| n.accesskit_node().role() == egui::accesskit::Role::Document);
        if page {
            continue;
        }
        out.push(child);
        inside_nodes(&child, out);
    }
}

/// [`inside_problems`] as an assertion for the shell, the panes and the update card.
fn assert_inside<S>(harness: &Harness<'_, S>, what: &str, width: f32) {
    let problems = inside_problems(harness, width);
    assert!(problems.is_empty(), "{what}: outside the {width}×{NARROW_HEIGHT} px window: {problems:#?}");
}

/// The dialogs that open on a document with content.
const DIALOGS: &[&str] = &[
    "font",
    "paragraph",
    "tabs",
    "borders",
    "pageBorders",
    "shading",
    "find",
    "replace",
    "goto",
    "insertTable",
    "pageSetup",
    "bookmark",
    "wordCount",
    "zoom",
    "watermark",
    "phonetic",
    "newStyle",
    "manageStyles",
    "newTableStyle",
    "commands",
    "icons",
    "enclose",
    "pasteSpecial",
    "renameDocument",
    "about",
    "contributors",
    "models",
    "customizeKeyboard",
    "customizeRibbon",
    "customizeQuickAccess",
    "noteOptions",
    "templates",
    "organizer",
    "customProperties",
    "defineList",
    "trackChangesOptions",
    "language",
    "lineNumbers",
    "hyphenation",
    "manualHyphenation",
    "envelopes",
    "labels",
    "pageNumbers",
    "columns",
    "symbol",
    "specialCharacters",
    "field",
    "insertSmartArt",
    "insertChart",
    "crossReference",
    "index",
    "markEntry",
    "toc",
    "tableOfFigures",
    "sourceManager",
    "createSource",
    "caption",
    "compare",
    "combine",
    "autoCorrect",
    "ruleIf",
    "matchFields",
    "mergeRecords",
    "recipientList",
    "insertMergeField",
    "findRecipient",
    "fieldCode",
    "editFieldCode",
    "encryptPassword",
    "tableProperties",
    "tableCellMargins",
    "tableFormula",
    "tableSort",
    "splitCells",
    "tableToText",
    "link",
    "textToTable",
    "pictureSize",
    "changeChartType",
    "chartData",
];

/// Every dialog of the app fits the narrowest window in both axes: with a document open no control
/// passes the window's edges, the title stays below the top edge and the row of buttons above the
/// bottom one (a body too tall for the window scrolls), so nothing is cut off or covered.
#[test]
fn every_dialog_fits_the_narrow_window() {
    let builders: [(&str, fn() -> WordApp); 6] = [
        ("a document", app_with_content),
        ("a table", app_in_table),
        ("a picture", app_picture),
        ("a chart", app_chart),
        ("selected text", app_selected_text),
        ("a field", app_in_field),
    ];
    let mut failed: Vec<&str> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for &name in DIALOGS {
        let mut opened = None;
        for (_, build) in builders {
            let mut app = build();
            if let Some(dialog) = crate::dialogs::Dialog::open(name, &mut app) {
                opened = Some((app, dialog));
                break;
            }
        }
        let Some((mut app, dialog)) = opened else {
            failed.push(name);
            continue;
        };
        app.dialog = Some(dialog);
        let mut h = harness(app, NARROW);
        h.run_steps(4);
        problems.extend(inside_problems(&h, NARROW).into_iter().map(|p| format!("{name}: {p}")));
    }
    assert!(problems.is_empty(), "{} dialog(s) outside the {NARROW}×{NARROW_HEIGHT} px window:\n{}", problems.len(), problems.join("\n"));
    assert!(failed.is_empty(), "these dialogs did not open on any document the test builds: {failed:?}");
}

/// The top bar, the ribbon, the status bar and the Restrict Editing pane keep every control inside
/// the narrowest window, in both axes.
#[test]
fn the_shell_fits_the_narrow_window() {
    let mut h = harness(app_with_content(), NARROW);
    h.run_steps(3);
    assert_inside(&h, "shell", NARROW);

    // Restrict Editing is a pane, not a dialog: it opens beside the page.
    h.state_mut().restrict.open = true;
    h.run_steps(3);
    assert_inside(&h, "restrict editing", NARROW);
}

/// The update card (craft-update's `updater.offer`) fits the narrowest window, in both axes.
#[test]
fn the_update_card_fits_the_narrow_window() {
    let release = craft_update::Release { version: craft_update::version::parse("0.99.0"), tag: "v0.99.0".into(), ..Default::default() };
    let mut prompt = craft_update::StartupPrompt::new(&craft_update::suite::LOCALWRITER, release, env!("CARGO_PKG_VERSION"));
    let mut h = Harness::builder().with_size(egui::vec2(NARROW, NARROW_HEIGHT)).build_ui(|ui| {
        prompt.show(ui.ctx());
    });
    h.run_steps(3);
    assert_inside(&h, "update card", NARROW);
}

/// Relative luminance (WCAG 2.x).
fn luminance(color: egui::Color32) -> f32 {
    let channel = |c: u8| {
        let c = f32::from(c) / 255.0;
        if c <= 0.039_28 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

fn contrast(a: egui::Color32, b: egui::Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The accent as text (on the panel and on the ribbon) and as a filled button (its label on top)
/// reads at 4.5:1 or better on both themes.
#[test]
fn the_accent_reads_on_both_themes() {
    for theme in [crate::theme::Tokens::light(), crate::theme::Tokens::dark()] {
        let name = if theme.dark { "dark" } else { "light" };
        for (what, fg, bg) in [
            ("accent text on the panel", theme.accent_text, theme.panel),
            ("accent text on the ribbon", theme.accent_text, theme.ribbon),
            ("accent on the panel", theme.accent, theme.panel),
            ("label on an accent button", theme.on_accent, theme.accent),
        ] {
            let ratio = contrast(fg, bg);
            assert!(ratio >= 4.5, "{name}: {what} is {ratio:.2}:1 ({fg:?} on {bg:?})");
        }
    }
}

/// One screen of the keyboard-reach walk: its name, the app in that state, and the options for the walk.
type Reach = (String, Box<dyn Fn() -> WordApp>, craft_a11y::Options);

/// Every screen of the app: the shell with a document, each ribbon tab, the Backstage pages, each
/// pane, the AI panel, every dialog and the update card.
fn reach_screens() -> Vec<Reach> {
    let default = craft_a11y::Options::default;
    let mut out: Vec<Reach> = vec![
        ("document".into(), Box::new(app_with_content), default()),
        ("a table selected".into(), Box::new(app_in_table), default()),
        ("a picture selected".into(), Box::new(app_picture), default()),
        ("a chart selected".into(), Box::new(app_chart), default()),
    ];
    for tab in crate::ribbon::TABS.iter().filter(|t| **t != "File") {
        out.push((
            format!("ribbon tab {tab}"),
            Box::new(move || {
                let mut app = app_with_content();
                let _ = app.run("ui.tab", serde_json::json!({ "tab": tab }));
                app
            }),
            default(),
        ));
    }
    for page in ["home", "new", "open", "info", "recover", "save", "saveAs", "print", "export", "close", "options"] {
        out.push((
            format!("backstage {page}"),
            Box::new(move || {
                let mut app = app_with_content();
                let _ = app.run("ui.backstage", serde_json::json!({ "value": true, "page": page }));
                app
            }),
            default(),
        ));
    }
    for command in [
        "view.navigationPane",
        "edit.clipboardPane",
        "view.stylesPane",
        "styles.inspector",
        "view.accessibilityPane",
        "view.altTextPane",
        "view.formatShapePane",
        "view.commentsPane",
    ] {
        out.push((
            format!("pane {command}"),
            Box::new(move || {
                let mut app = app_picture();
                app.run(command, serde_json::json!({ "value": true })).unwrap_or_else(|e| panic!("{command}: {e}"));
                app
            }),
            default(),
        ));
    }
    for nav_tab in ["headings", "pages", "results"] {
        out.push((
            format!("navigation pane, {nav_tab}"),
            Box::new(move || {
                let mut app = app_with_content();
                let _ = app.run("view.navigationPane", serde_json::json!({ "value": true }));
                app.ui.nav_tab = nav_tab.into();
                app
            }),
            default(),
        ));
    }
    out.push((
        "pane Restrict Editing".into(),
        Box::new(|| {
            let mut app = app_with_content();
            app.restrict = crate::dialogs_review::RestrictPane {
                open: true,
                formatting: true,
                show_styles: true,
                editing: true,
                asking: true,
                ..Default::default()
            };
            app
        }),
        default(),
    ));
    // The AI panel never reads the user's store: no connection, or a stub one that sends nothing.
    out.push((
        "AI panel, no connection".into(),
        Box::new(|| {
            let mut app = app_with_content();
            app.ai.use_connection(None);
            app.ai.open = true;
            app
        }),
        default(),
    ));
    out.push((
        "AI panel, with a connection".into(),
        Box::new(|| {
            let mut app = app_with_content();
            app.ai.seed_for_visual_qa();
            app.ai.open = true;
            app
        }),
        default(),
    ));
    out.push((
        "AI connections".into(),
        Box::new(|| {
            let mut app = app_with_content();
            app.ai.use_connection(None);
            app.ai.open = true;
            app.ai.settings_open = true;
            app
        }),
        default(),
    ));
    for &name in DIALOGS {
        out.push((
            format!("dialog {name}"),
            Box::new(move || {
                let builders: [fn() -> WordApp; 6] = [app_with_content, app_in_table, app_picture, app_chart, app_selected_text, app_in_field];
                for build in builders {
                    let mut app = build();
                    if let Some(dialog) = crate::dialogs::Dialog::open(name, &mut app) {
                        app.dialog = Some(dialog);
                        return app;
                    }
                }
                panic!("the dialog did not open on any document the test builds");
            }),
            // The list of languages is one stop: the arrows choose in it.
            if name == "language" { default().without_composite_items() } else { default() },
        ));
    }
    out.push((
        "dialog newLabel".into(),
        Box::new(|| {
            let mut app = app_with_content();
            let form = crate::dialogs_refs::CaptionForm::read(&app);
            app.dialog = Some(crate::dialogs::Dialog::Refs(Box::new(crate::dialogs_refs::RefsDialog::NewLabel(form))));
            app
        }),
        default(),
    ));
    out.push((
        "update card".into(),
        Box::new(|| {
            let mut app = app_with_content();
            let release = craft_update::Release {
                version: craft_update::version::parse("99.0.0"),
                tag: "v99.0.0".into(),
                name: "Local Writer 99.0.0".into(),
                ..Default::default()
            };
            crate::updates_ui::offer_for_test(&mut app, release);
            app
        }),
        default(),
    ));
    out
}

/// A harness for the keyboard-reach walk.
///
/// TODO(a11y): the document surface owns Tab by design (it inserts a tab or indents: `canvas.rs`
/// sets a focus lock with `tab: true` while the page has the keyboard), so a walk that reaches it stops
/// there and everything after it in the order goes unchecked. Only that lock is lifted here, after
/// each frame, so Tab moves on from the page (and is not typed into it); the app's behaviour is unchanged.
/// The keyboard leaves the page with F6 (it moves through the open panes and back, `panes.rs`) or through the menus and
/// shortcuts; names and every other control are still checked.
fn reach_harness(app: WordApp) -> Harness<'static, WordApp> {
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 900.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut WordApp| {
            let ctx = ui.ctx().clone();
            // egui has moved the focus already; the page must not also type the Tab into the document
            if app.canvas.focused {
                ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Tab, .. })));
            }
            app.logic(&ctx);
            app.ui(ui);
            if let Some((id, _)) = app.canvas.widget_id {
                ctx.memory_mut(|m| {
                    if m.has_focus(id) {
                        m.set_focus_lock_filter(id, egui::EventFilter::default());
                    }
                });
            }
        },
        app,
    );
    h.run_steps(4);
    h
}

/// The controls outside the open dialog, by role, name and place: Tab stays in the dialog.
fn behind_the_dialog(h: &Harness<'_, WordApp>) -> Vec<(egui::accesskit::Role, String, egui::Rect)> {
    let Some(dialog) = crate::dialogs::shown_id(&h.ctx).map(|id| id.accesskit_id()) else { return Vec::new() };
    let inside = |n: &egui_kittest::Node<'_>| std::iter::successors(n.accesskit_node().parent(), |p| p.parent()).any(|p| p.locate().0 == dialog);
    let input = |n: &egui_kittest::Node<'_>| egui::accessibility::is_input(n.accesskit_node().role());
    let all = h.root().children_recursive().filter(|n| input(n) && !inside(n));
    all.map(|n| (n.accesskit_node().role(), n.accesskit_node().label().unwrap_or_default(), n.rect())).collect()
}

/// Keyboard reach: with the whole app built in a harness, Tab stops at every enabled input widget of
/// each screen, pane and dialog (`craft_a11y::not_reached_by_tab`). With a dialog open, that is
/// every control of the dialog.
#[test]
fn tab_reaches_every_control() {
    let mut problems = Vec::new();
    for (name, build, options) in reach_screens() {
        // kittest's own check (a widget without an accessible name) panics: kept as a finding, so one
        // run lists every screen that has a problem
        let walked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut h = reach_harness(build());
            if name == "update card" {
                // the check answers from its own thread
                for _ in 0..100 {
                    h.run_steps(2);
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            let close_box = crate::window_close::geometry(&h.ctx).width;
            let behind = behind_the_dialog(&h);
            if h.state().dialog.is_some() {
                // A dialog with no control that takes the keyboard on opening leaves it to the page.
                h.ctx.memory_mut(|m| m.focused().into_iter().for_each(|id| m.surrender_focus(id)));
                h.run_steps(1);
            }
            craft_a11y::not_reached_by_tab(&mut h, &options)
                .into_iter()
                .filter(|f| {
                    // The title bar's close box of a floating window is pointer-only on purpose (`window_close.rs`:
                    // like a caption button, and Esc closes the dialog); a dialog button named Close has another size.
                    let close_box = f.role == egui::accesskit::Role::Button && f.name == "Close" && (f.rect.width() - close_box).abs() < 1.0;
                    // TODO(a11y): the shortcut box of Customize Keyboard records the next key combination, Tab
                    // included, by design (`dialogs_keyboard.rs`: it locks Tab and Esc closes the dialog), so the
                    // controls after it in the order are not walked. Only that trap is left out.
                    let shortcut_box = name == "dialog customizeKeyboard"
                        && matches!(f.problem, craft_a11y::Problem::Trap { .. })
                        && f.role == egui::accesskit::Role::Unknown
                        && f.name.is_empty();
                    let behind = f.problem == craft_a11y::Problem::NotReached && behind.contains(&(f.role, f.name.clone(), f.rect));
                    !close_box && !shortcut_box && !behind
                })
                .map(|f| f.to_string())
                .collect::<Vec<_>>()
        }));
        match walked {
            Ok(findings) => problems.extend(findings.into_iter().map(|f| format!("{name}: {f}"))),
            Err(payload) => {
                let why = payload.downcast_ref::<String>().cloned().or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_string()));
                problems.push(format!("{name}: panicked: {}", why.unwrap_or_default()));
            }
        }
    }
    assert!(problems.is_empty(), "Tab does not reach: {problems:#?}");
}
