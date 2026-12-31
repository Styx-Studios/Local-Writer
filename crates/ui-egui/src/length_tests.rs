//! The length fields in every unit: the limits are lengths, not numbers, and showing a field changes nothing.

use egui::accesskit::Role;
use egui::{Event, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use localwriter_doc::props::{HeightRule, TabStop};
use localwriter_doc::section::LineNumbering;
use localwriter_doc::{Document, StoryRef, Table};
use localwriter_engine::Session;
use localwriter_engine::cmd::lists::{caret_list, level_json, levels_of};
use localwriter_geom::Unit;
use serde_json::{Value, json};

use crate::dialogs::Dialog;
use crate::options::UNITS;
use crate::{Services, WordApp};

type App = Harness<'static, WordApp>;

/// 160 mm, a common column, and 30 inches, over the 22 that can be typed.
const LENGTHS: [f32; 2] = [160.0 * 72.0 / 25.4, 30.0 * 72.0];
/// 5 inches: a whole number in every unit, so that showing it with two decimals says it all.
const WHOLE: f32 = 360.0;
/// 22 inches.
const LONGEST: f32 = 1584.0;

fn run(h: &mut App, command: &str, params: Value) {
    h.state_mut().run(command, params).unwrap_or_else(|e| panic!("{command}: {e}"));
}

/// The caret in the first cell of a table where every length is `pt`, as a file can bring it: no command would write some.
fn app(pt: f32, unit: Unit) -> App {
    let mut made = Session::new(Document::from_text("One."));
    made.run("insert.table", &json!({"rows": 2, "cols": 2})).unwrap();
    let caret = made.sel.focus.path.clone();
    let (path, row, column) = caret.cell().unwrap();
    assert_eq!((row, column), (0, 0));

    let mut doc = made.doc.clone();
    let table = doc.table_mut(StoryRef::Body, &path).unwrap();
    table.grid.fill(pt);
    table.props.width = Some(pt);
    table.props.indent = Some(pt);
    table.rows[0].props.height = Some(pt);
    table.rows[0].props.height_rule = HeightRule::AtLeast;
    table.rows[0].cells[0].props.width = Some(pt);
    let para = &mut doc.para_mut(StoryRef::Body, &caret).unwrap().props;
    para.indent_left = Some(pt);
    para.indent_right = Some(pt);
    para.space_before = Some(pt);
    para.space_after = Some(pt);
    para.tabs = Some(vec![TabStop { pos: pt, align: Default::default(), leader: Default::default() }]);
    doc.settings.default_tab = pt;
    doc.settings.hyphenation_zone = pt;
    doc.last_section.line_numbers = Some(LineNumbering { distance: pt, ..Default::default() });
    let normal = &mut doc.styles.get_mut("Normal").unwrap().para;
    normal.space_before = Some(pt);
    normal.space_after = Some(pt);

    let mut session = Session::new(doc);
    session.sel = made.sel.clone();
    shown(session, unit)
}

fn shown(session: Session, unit: Unit) -> App {
    let mut app = WordApp::new(session, Services::default());
    app.run("file.options", json!({"units": unit})).unwrap();
    // Wide enough for every group of the ribbon to be open.
    let mut h = Harness::builder().with_size(egui::vec2(2560.0, 1000.0)).build_ui_state(
        |ui, app: &mut WordApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(3);
    h.state_mut().session.dirty = false;
    h
}

fn table(h: &App) -> &Table {
    let session = &h.state().session;
    let (path, _, _) = session.sel.focus.path.cell().unwrap();
    session.doc.table(StoryRef::Body, &path).unwrap()
}

fn unchanged(h: &App, before: &Document, what: &str) {
    assert!(h.state().session.doc == *before, "{what}: the document is another");
    assert!(!h.state().session.dirty, "{what}: the document counts as changed");
}

/// Types over what the `nth` number called `name` has.
fn type_in(h: &mut App, name: &str, nth: usize, text: &str) {
    h.get_all_by_role_and_label(Role::SpinButton, name).nth(nth).expect(name).scroll_to_me();
    h.run_steps(2);
    h.get_all_by_role_and_label(Role::SpinButton, name).nth(nth).expect(name).click();
    h.run_steps(2);
    h.get_all_by_role_and_label(Role::SpinButton, name).nth(nth).expect(name).type_text(text);
    h.run_steps(3);
}

fn ok(h: &mut App) {
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    let left = h.state().dialog.as_ref().map(Dialog::name);
    assert!(left.is_none(), "OK closes the dialog: {left:?}, {:?}", h.state().status_msg);
}

/// Define New Multilevel List, once it has the height it stays with: it grows for some frames, and its fields move.
fn open_list(h: &mut App) {
    run(h, "ui.dialog", json!({"name": "defineList"}));
    h.run_steps(12);
}

/// What is typed, and the length it is: the number in that unit, and never more than 22 inches.
fn typed(unit: Unit) -> [(&'static str, f32); 2] {
    [("25", (25.0 * unit.pt_per_unit()).min(LONGEST)), ("99999", LONGEST)]
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn showing_the_ribbon_changes_no_length() {
    for (unit, _) in UNITS {
        for pt in LENGTHS {
            let mut h = app(pt, unit);
            let before = h.state().session.doc.clone();
            for (tab, fields) in [("Table Layout", &["Height:", "Width:"][..]), ("Layout", &["Left:", "Right:", "Before:", "After:"])] {
                run(&mut h, "ui.tab", json!({"tab": tab}));
                h.run_steps(6);
                for field in fields {
                    h.get_by_role_and_label(Role::SpinButton, field);
                }
                unchanged(&h, &before, &format!("{tab}, {pt} pt in {unit:?}"));
            }
        }
    }
}

#[test]
fn opening_a_dialog_changes_no_length() {
    for (unit, _) in UNITS {
        for pt in LENGTHS {
            let mut h = app(pt, unit);
            run(&mut h, "list.define", json!({"levels": vec![json!({"indentAt": pt, "alignedAt": pt, "tabAt": pt}); 9]}));
            h.run_steps(2);
            h.state_mut().session.dirty = false;
            let before = h.state().session.doc.clone();
            for name in
                ["tableProperties", "tableCellMargins", "defineList", "tabs", "lineNumbers", "hyphenation", "columns", "pageSetup", "modifyStyle"]
            {
                if name == "modifyStyle" {
                    let dialog = Dialog::modify_style(h.state(), "Normal");
                    h.state_mut().dialog = dialog;
                } else {
                    run(&mut h, "ui.dialog", json!({"name": name}));
                }
                let read = serde_json::to_value(&h.state().dialog).unwrap();
                assert_eq!(h.state().dialog.as_ref().map(Dialog::name), Some(name));
                h.run_steps(5);
                assert_eq!(serde_json::to_value(&h.state().dialog).unwrap(), read, "{name}, {pt} pt in {unit:?}");
                run(&mut h, "ui.closeDialog", json!({}));
                h.run_steps(2);
            }
            unchanged(&h, &before, &format!("{pt} pt in {unit:?}"));
        }
    }
}

#[test]
fn ok_with_nothing_touched_changes_no_length() {
    for (unit, _) in UNITS {
        let mut h = app(WHOLE, unit);
        let before = h.state().session.doc.clone();
        run(&mut h, "ui.dialog", json!({"name": "tableProperties"}));
        h.run_steps(4);
        ok(&mut h);
        unchanged(&h, &before, &format!("Table Properties in {unit:?}"));

        // This one always defines a list: the same one.
        let lengths = |h: &App| -> Vec<f64> {
            let session = &h.state().session;
            let levels = levels_of(session, caret_list(session).unwrap()).unwrap();
            levels.iter().map(level_json).flat_map(|l| ["alignedAt", "indentAt", "tabAt"].map(|key| l[key].as_f64().unwrap())).collect()
        };
        run(&mut h, "list.define", json!({"levels": vec![json!({"alignedAt": WHOLE, "indentAt": 2.0 * WHOLE, "tabAt": 3.0 * WHOLE}); 9]}));
        let before = lengths(&h);
        assert_eq!(before[..3], [360.0, 720.0, 1080.0]);
        open_list(&mut h);
        ok(&mut h);
        let after = lengths(&h);
        assert!(before.iter().zip(&after).all(|(a, b)| (a - b).abs() < 0.01), "{unit:?}: {after:?}");
    }
}

/// A table with every length over 22 inches: Tab goes past one of them, and OK leaves them all so. It needs the `DragValue`
/// that doesn't write back a number nobody typed in.
#[test]
fn ok_with_nothing_touched_keeps_a_table_too_wide() {
    for (unit, _) in UNITS {
        let mut h = app(LENGTHS[1], unit);
        let before = h.state().session.doc.clone();
        run(&mut h, "ui.dialog", json!({"name": "tableProperties"}));
        h.run_steps(4);
        // From the check box to its number, and out of it: that is when a number is written.
        h.key_press(Key::Tab);
        h.run_steps(3);
        assert!(h.ctx.text_edit_focused(), "{unit:?}: the width of the table has the keyboard");
        h.key_press(Key::Tab);
        h.run_steps(3);
        ok(&mut h);
        unchanged(&h, &before, &format!("{unit:?}"));
    }
}

#[test]
fn a_length_typed_in_a_dialog_has_the_limits_of_its_unit() {
    for (unit, _) in UNITS {
        for (text, want) in typed(unit) {
            let mut h = app(WHOLE, unit);
            run(&mut h, "ui.dialog", json!({"name": "tableProperties"}));
            h.run_steps(4);
            // The table's, the column's and the cell's have the same name, in this order.
            type_in(&mut h, "Preferred width:", 1, text);
            ok(&mut h);
            assert!(near(table(&h).grid[0], want), "column, {text} in {unit:?}: {}", table(&h).grid[0]);

            run(&mut h, "ui.dialog", json!({"name": "tableProperties"}));
            h.run_steps(4);
            type_in(&mut h, "Indent from left:", 0, text);
            ok(&mut h);
            let indent = table(&h).props.indent.unwrap();
            assert!(near(indent, want), "indent, {text} in {unit:?}: {indent}");

            open_list(&mut h);
            type_in(&mut h, "Text indent at:", 0, text);
            ok(&mut h);
            let session = &h.state().session;
            let indent = levels_of(session, caret_list(session).unwrap()).unwrap()[0].indent;
            assert!(near(indent, want), "list, {text} in {unit:?}: {indent}");
        }
    }
}

#[test]
fn a_length_typed_in_the_ribbon_has_the_limits_of_its_unit() {
    for (unit, _) in UNITS {
        for (text, want) in typed(unit) {
            let mut h = app(WHOLE, unit);
            run(&mut h, "ui.tab", json!({"tab": "Table Layout"}));
            h.run_steps(4);
            type_in(&mut h, "Width:", 0, text);
            assert!(near(table(&h).grid[0], want), "width, {text} in {unit:?}: {}", table(&h).grid[0]);
            type_in(&mut h, "Height:", 0, text);
            let height = table(&h).rows[0].props.height.unwrap();
            assert!(near(height, want), "height, {text} in {unit:?}: {height}");
        }
    }
}

/// 160 mm one key at a time: the 1 is less than a column can have, and the field goes on with what is typed. It belongs to
/// the cell it was typed for.
#[test]
fn a_width_is_typed_one_key_at_a_time() {
    let mut h = app(WHOLE, Unit::Millimeters);
    run(&mut h, "ui.tab", json!({"tab": "Table Layout"}));
    h.run_steps(4);
    h.get_by_role_and_label(Role::SpinButton, "Width:").click();
    h.run_steps(2);
    for key in ["1", "6", "0"] {
        h.event(Event::Text(key.into()));
        h.run_steps(3);
    }
    assert!(near(table(&h).grid[0], LENGTHS[0]), "{}", table(&h).grid[0]);

    let mut next = h.state().session.sel.focus.clone();
    let at = next.path.0.len() - 2;
    next.path.0[at] = 1;
    h.state_mut().session.sel = localwriter_engine::Selection::caret(next);
    h.run_steps(3);
    // The next cell shows the width it was laid out with, whatever it is, and not what was typed for the first.
    let shown = h.get_by_role_and_label(Role::SpinButton, "Width:").value().unwrap_or_default();
    assert!(!shown.is_empty() && !shown.starts_with("160"), "the next cell shows {shown:?}");
    assert!(near(table(&h).grid[1], WHOLE), "{}", table(&h).grid[1]);
}

/// Columns of `set` points in the 6.5 inches of a new page, and then the text has only `text` points.
fn columns(set: &[[f32; 2]], text: f32) -> App {
    let mut session = Session::new(Document::from_text("One."));
    session.run("layout.columns", &json!({"widths": set})).unwrap();
    let page = localwriter_engine::cmd::page::sect(&session).page_w;
    session.run("layout.margins", &json!({"left": (page - text) / 2.0, "right": (page - text) / 2.0})).unwrap();
    let section = localwriter_engine::cmd::page::sect(&session);
    assert!(near(section.text_width(), text));
    assert_eq!(section.columns.widths.len(), set.len());
    assert!(section.columns.widths.iter().zip(set).all(|(a, b)| near(a.0, b[0])), "the margins leave the columns as they were");
    shown(session, Unit::Inches)
}

fn open_columns(h: &mut App) {
    run(h, "ui.dialog", json!({"name": "columns"}));
    h.run_steps(4);
}

/// Columns set for a wider text: OK with nothing touched leaves them, and with a line between them it makes them fit.
#[test]
fn columns_wider_than_the_text_are_made_to_fit() {
    let mut h = columns(&[[300.0, 36.0], [132.0, 0.0]], 280.0);
    let before = h.state().session.doc.clone();
    open_columns(&mut h);
    ok(&mut h);
    unchanged(&h, &before, "nothing touched");

    open_columns(&mut h);
    h.get_by_role_and_label(Role::CheckBox, "Line between").click();
    h.run_steps(2);
    ok(&mut h);
    let set = localwriter_engine::cmd::page::sect(&h.state().session).columns;
    assert!(set.separator, "the line was not applied");
    // 18 pt each, and what is left of 280 after the space shared as they had it: 282 to 114.
    let want = [(166.12, 36.0), (77.88, 0.0)];
    assert!(set.widths.len() == 2 && set.widths.iter().zip(want).all(|(a, b)| near(a.0, b.0) && near(a.1, b.1)), "{:?}", set.widths);
}

/// Twelve columns have no place in 180 points: the dialog says so and stays, with the document as it was.
#[test]
fn columns_that_cannot_fit_keep_the_dialog_open() {
    let mut h = columns(&[[30.0, 6.0]; 12], 180.0);
    let before = h.state().session.doc.clone();
    open_columns(&mut h);
    h.get_by_role_and_label(Role::CheckBox, "Line between").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert_eq!(h.state().dialog.as_ref().map(Dialog::name), Some("columns"));
    assert!(h.query_all_by_label_contains("too narrow for this many columns").next().is_some(), "the dialog says why");
    unchanged(&h, &before, "refused");
}
