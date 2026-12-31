//! A [`DragValue`] shows its number rounded. Passing through its text field must not store the
//! rounded number: only a text the person changed is read back.

#![expect(clippy::float_cmp_const)] // Not one bit of the number may change.

use core::ops::RangeInclusive;

use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
use egui::{
    Button, Context, DragValue, Event, Id, Key, Modifiers, PointerButton, Pos2, RawInput, Rect,
    Slider, SliderClamping, Ui, pos2, vec2,
};

/// Shown as "2.65".
const EXACT: f64 = 2.645_833_333;

/// Points shown as centimetres, as an app that keeps points and shows the person's unit does.
const CM_PER_PT: f64 = 2.54 / 72.0;

type Configure = for<'a> fn(DragValue<'a>) -> DragValue<'a>;

/// A drag value between two buttons.
struct Form {
    ctx: Context,
    time: f64,
    value: f64,
    /// How many times the widget wrote the value, and how many times it said `changed()`.
    writes: usize,
    changes: usize,
    configure: Configure,
    update_while_editing: bool,
    /// Keep only the whole part, as an integer of the app does.
    integer: bool,
    /// A dialog that closes takes the field away.
    shown: bool,
    /// The app disables the whole form (it is saving, or a question is up).
    enabled: bool,
    /// Ask for the focus after the field is drawn, as `response.request_focus()` does.
    ask_focus: bool,
    id: Id,
    rect: Rect,
    focused: bool,
}

impl Form {
    fn new(value: f64, update_while_editing: bool) -> Self {
        let mut form = Self {
            ctx: Context::default(),
            time: 0.0,
            value,
            writes: 0,
            changes: 0,
            configure: |drag_value| drag_value.speed(0.1).max_decimals(2),
            update_while_editing,
            integer: false,
            shown: true,
            enabled: true,
            ask_focus: false,
            id: Id::NULL,
            rect: Rect::NOTHING,
            focused: false,
        };
        form.frames(2);
        form
    }

    fn with(value: f64, update_while_editing: bool, configure: Configure) -> Self {
        let mut form = Self::new(value, update_while_editing);
        form.configure = configure;
        form.frames(2);
        form
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.time += 0.1;
        let ctx = self.ctx.clone();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| self.show(ui));
        output.textures_delta.clear();
    }

    fn show(&mut self, ui: &mut Ui) {
        if !self.enabled {
            ui.disable();
        }
        let _ = ui.add(Button::new("Before"));
        if self.shown {
            let (value, writes, integer) = (&mut self.value, &mut self.writes, self.integer);
            let drag_value = DragValue::from_get_set(|new| {
                if let Some(new) = new {
                    *value = if integer { new.trunc() } else { new };
                    *writes += 1;
                }
                *value
            });
            let drag_value =
                (self.configure)(drag_value).update_while_editing(self.update_while_editing);
            // Its own id: with the field away, the button after it would take an automatic one.
            let response = ui.push_id("field", |ui| ui.add(drag_value)).inner;
            self.changes += usize::from(response.changed());
            self.id = response.id;
            self.rect = response.rect;
            self.focused = response.has_focus();
            if core::mem::take(&mut self.ask_focus) {
                response.request_focus();
            }
        }
        let _ = ui.add(Button::new("After"));
    }

    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.frame(vec![]);
        }
    }

    fn press(&mut self, key: Key) {
        self.frame(vec![key_event(key, true), key_event(key, false)]);
        self.frames(1);
    }

    fn click(&mut self, pos: Pos2) {
        self.frame(vec![Event::PointerMoved(pos)]);
        self.frame(vec![pointer(pos, true)]);
        self.frame(vec![pointer(pos, false)]);
        self.frames(1);
    }

    /// One pass per character, over the text the field selects when it gets the focus.
    fn type_text(&mut self, text: &str) {
        for character in text.chars() {
            self.frame(vec![Event::Text(character.to_string())]);
        }
    }

    fn select_all(&mut self) {
        let modifiers = Modifiers::COMMAND;
        self.frame(vec![Event::Key {
            key: Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
    }

    fn focus(&mut self) {
        self.ask_focus = true;
        self.frames(2);
        assert!(self.focused, "the field did not take the focus");
        self.select_all();
    }

    fn accesskit(&mut self, action: Action, data: Option<ActionData>) {
        self.frame(vec![Event::AccessKitActionRequest(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: self.id.accesskit_id(),
            data,
        })]);
        self.frames(1);
    }

    #[track_caller]
    fn assert_untouched(&mut self, value: f64) {
        self.frames(3);
        assert!(!self.focused, "the field still has the focus");
        assert_eq!(
            (self.value, self.writes, self.changes),
            (value, 0, 0),
            "(value, writes, changed()), update_while_editing({})",
            self.update_while_editing
        );
    }
}

fn key_event(key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    }
}

fn pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

const EMPTY_SPOT: Pos2 = pos2(300.0, 250.0);

/// The ways out of the field that confirm what was typed.
const WAYS_OUT: [fn(&mut Form); 3] = [
    |form| form.press(Key::Enter),
    |form| form.press(Key::Tab),
    |form| form.click(EMPTY_SPOT),
];

// ---- Looking at a number

#[test]
fn tab_through_the_field_keeps_the_number() {
    for update in [true, false] {
        let mut form = Form::new(EXACT, update);
        form.press(Key::Tab);
        assert!(!form.focused);
        form.press(Key::Tab);
        assert!(form.focused, "the second Tab reaches the field");
        form.press(Key::Tab);
        form.assert_untouched(EXACT);
    }
}

#[test]
fn a_click_and_any_way_out_keep_the_number() {
    for update in [true, false] {
        for leave in WAYS_OUT {
            let mut form = Form::new(EXACT, update);
            form.click(form.rect.center());
            assert!(form.focused);
            form.frames(2);
            leave(&mut form);
            form.assert_untouched(EXACT);
        }
    }
}

/// A dialog that focuses its first field and closes: nobody touched the field. It may be drawn
/// again at once (the pass that closed it did not draw it).
#[test]
fn a_field_that_goes_away_with_the_focus_keeps_the_number() {
    for update in [true, false] {
        for passes_away in [1, 2, 5] {
            let mut form = Form::new(EXACT, update);
            form.focus();
            form.shown = false;
            form.frames(passes_away);
            form.shown = true;
            form.frames(1);
            form.assert_untouched(EXACT);
        }
    }
}

/// What was typed in a field that went away is not what the person sees when it comes back.
#[test]
fn the_text_of_a_field_that_went_away_does_not_come_back() {
    let mut form = Form::new(EXACT, false);
    form.focus();
    form.type_text("9");
    form.shown = false;
    form.frames(3);
    form.shown = true;
    form.focus();
    form.press(Key::Enter);
    form.assert_untouched(EXACT);
}

#[test]
fn prefix_suffix_and_unit_keep_the_number() {
    let configurations: [Configure; 3] = [
        |drag_value| {
            drag_value
                .speed(0.1)
                .max_decimals(2)
                .prefix("x: ")
                .suffix(" cm")
        },
        // Points in the app, centimetres on the screen: 75 pt is "2.65".
        |drag_value| {
            drag_value
                .custom_formatter(|pt, _| format!("{:.2}", pt * CM_PER_PT))
                .custom_parser(|text| text.parse::<f64>().ok().map(|cm| cm / CM_PER_PT))
                .suffix(" cm")
        },
        // A text the parser does not read back.
        |drag_value| {
            drag_value
                .custom_formatter(|_, _| "Automatic".to_owned())
                .custom_parser(|text| text.parse().ok())
        },
    ];
    for update in [true, false] {
        for configure in configurations {
            let mut form = Form::with(75.0, update, configure);
            form.focus();
            form.press(Key::Tab);
            form.assert_untouched(75.0);
        }
    }
}

/// Only what the person enters is clamped then, and looking enters nothing.
#[test]
fn a_number_out_of_a_range_that_does_not_clamp_it_is_kept() {
    const RANGE: RangeInclusive<f64> = 0.0..=1.0;
    let configure: Configure = |drag_value| drag_value.range(RANGE).clamp_existing_to_range(false);
    for update in [true, false] {
        let mut form = Form::with(1337.0, update, configure);
        form.focus();
        form.press(Key::Tab);
        form.assert_untouched(1337.0);

        form.focus();
        form.type_text("5");
        form.press(Key::Tab);
        assert_eq!(form.value, 1.0, "what is typed is clamped");
    }
    // Clamped as soon as it is shown, as ever.
    let mut form = Form::with(1337.0, true, |drag_value| drag_value.range(RANGE));
    assert_eq!(form.value, 1.0);
    form.focus();
    form.press(Key::Tab);
    assert_eq!(form.value, 1.0);
}

/// The number beside a `Slider` is a `DragValue`: `Tab` goes into it and out again.
#[test]
fn the_number_of_a_slider_is_kept() {
    use SliderClamping::{Always, Edits, Never};
    type Configure = for<'a> fn(Slider<'a>) -> Slider<'a>;
    let plain: Configure = |slider| slider;
    let stepped: Configure = |slider| slider.step_by(0.125);
    let logarithmic: Configure = |slider| slider.logarithmic(true);
    let cases = [
        (plain, EXACT, [Always, Edits, Never].as_slice()),
        (logarithmic, EXACT, &[Always, Edits, Never]),
        // On a step, but with more decimals than are shown.
        (stepped, 2.625, &[Always, Edits, Never]),
        // Between two steps, where a `Slider` that always clamps would not leave it.
        (stepped, EXACT, &[Edits, Never]),
    ];
    for (case, (configure, exact, clampings)) in cases.into_iter().enumerate() {
        for &clamping in clampings {
            let ctx = Context::default();
            let (mut value, mut changes) = (exact, 0);
            let mut in_the_number = Vec::new();
            for _ in 0..8 {
                let input = RawInput {
                    events: vec![key_event(Key::Tab, true), key_event(Key::Tab, false)],
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    let slider = configure(Slider::new(&mut value, 0.0..=100.0));
                    changes += usize::from(ui.add(slider.clamping(clamping)).changed());
                    let _ = ui.add(Button::new("After"));
                });
                output.textures_delta.clear();
                // The number is the only text field here.
                in_the_number.push(ctx.text_edit_focused());
            }
            let left = in_the_number.windows(2).any(|pass| pass == [true, false]);
            assert!(left, "Tab went in and out of the number: {in_the_number:?}");
            assert_eq!((value, changes), (exact, 0), "case {case}, {clamping:?}");
        }
    }
}

/// The app's own integer, with no closure in between.
#[test]
fn an_integer_is_kept_and_typed() {
    for update in [true, false] {
        for (typed, wanted, wanted_changes) in [
            ("", 1234, 0),
            ("1234", 1234, 0),
            ("57", 57, 1),
            ("7.9", 7, 1),
        ] {
            let ctx = Context::default();
            let (mut value, mut changes, mut was_focused) = (1234_i32, 0, false);
            let tab = || vec![key_event(Key::Tab, true), key_event(Key::Tab, false)];
            let text = (!typed.is_empty()).then(|| Event::Paste(typed.to_owned()));
            for events in [
                tab(),
                vec![],
                text.into_iter().collect(),
                tab(),
                vec![],
                vec![],
            ] {
                let input = RawInput {
                    events,
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    let drag_value = DragValue::new(&mut value).update_while_editing(update);
                    changes += usize::from(ui.add(drag_value).changed());
                    let _ = ui.add(Button::new("After"));
                });
                output.textures_delta.clear();
                was_focused |= ctx.text_edit_focused();
            }
            assert!(was_focused && !ctx.text_edit_focused());
            assert_eq!(
                (value, changes),
                (wanted, wanted_changes),
                "{typed:?}, {update}"
            );
        }
    }
}

// ---- Typing

#[test]
fn a_typed_number_is_stored() {
    for update in [true, false] {
        for leave in WAYS_OUT {
            let mut form = Form::new(EXACT, update);
            form.focus();
            form.type_text("3.5");
            assert_eq!(form.value, if update { 3.5 } else { EXACT });
            leave(&mut form);
            form.frames(3);
            assert_eq!(form.value, 3.5);
            // "3", "3." and "3.5", or the end of the edit.
            assert_eq!(form.changes, if update { 2 } else { 1 });
        }
    }
}

/// Disabling the field takes the focus from it, and that ends the edit as any other way out.
#[test]
fn a_field_disabled_during_the_edit_stores_what_was_typed() {
    for update in [true, false] {
        for (typed, wanted) in [("9", 9.0), ("", EXACT)] {
            let mut form = Form::new(EXACT, update);
            form.focus();
            form.type_text(typed);
            form.enabled = false;
            form.frames(3);
            assert!(!form.focused);
            assert_eq!(form.value, wanted, "update_while_editing({update})");
            form.enabled = true;
            form.frames(3);
            assert_eq!(form.value, wanted, "update_while_editing({update})");
        }
    }
}

/// Typing the text that was there is no change, with nothing stored on the way.
#[test]
fn the_same_text_typed_again_keeps_the_number() {
    let mut form = Form::new(EXACT, false);
    form.focus();
    form.type_text("2.65");
    form.press(Key::Enter);
    form.assert_untouched(EXACT);

    // Pasted over itself, not even `update_while_editing` sees another text.
    let mut form = Form::new(EXACT, true);
    form.focus();
    form.frame(vec![Event::Paste("2.65".to_owned())]);
    form.press(Key::Enter);
    form.assert_untouched(EXACT);
}

/// Stored at each key, the number on the way is another one; back at the first text, it is the
/// exact number of before, not the rounded one.
#[test]
fn typing_back_to_the_first_text_brings_the_exact_number_back() {
    let mut form = Form::new(EXACT, true);
    form.focus();
    form.type_text("7");
    assert_eq!(form.value, 7.0);
    form.select_all();
    form.type_text("2.65");
    assert_eq!(form.value, EXACT);
    form.press(Key::Tab);
    form.frames(3);
    assert_eq!(form.value, EXACT);

    // The next edit starts from the number that was stored.
    form.focus();
    form.type_text("2.6");
    form.press(Key::Tab);
    form.focus();
    form.type_text("2.65");
    form.press(Key::Tab);
    assert_eq!(form.value, 2.65, "\"2.65\" is not the text of this edit");
}

/// A parser of the app that marks a text it cannot read hears of the first text as of any other.
#[test]
fn the_parser_hears_of_the_first_text_too() {
    fn configure(drag_value: DragValue<'_>) -> DragValue<'_> {
        drag_value.max_decimals(2).custom_parser(|text| {
            HEARD.with_borrow_mut(|heard| heard.push(text.to_owned()));
            text.parse().ok()
        })
    }
    thread_local! {
        static HEARD: core::cell::RefCell<Vec<String>> = const { core::cell::RefCell::new(Vec::new()) };
    }
    let mut form = Form::with(EXACT, true, configure);
    form.focus();
    form.type_text("?");
    form.select_all();
    form.frame(vec![Event::Paste("2.65".to_owned())]);
    assert_eq!(HEARD.take(), ["?", "2.65"]);
    form.press(Key::Tab);
    form.assert_untouched(EXACT);
}

#[test]
fn escape_gives_up_the_text() {
    for typed in ["", "9"] {
        let mut form = Form::new(EXACT, false);
        form.focus();
        form.type_text(typed);
        form.press(Key::Escape);
        form.assert_untouched(EXACT);
    }
    // Stored at each key already.
    let mut form = Form::new(EXACT, true);
    form.focus();
    form.type_text("9");
    form.press(Key::Escape);
    form.frames(3);
    assert_eq!(form.value, 9.0);
}

// ---- Other changes of the value

#[test]
fn the_arrows_step_and_the_step_stays() {
    for update in [true, false] {
        let mut form = Form::new(EXACT, update);
        form.focus();
        form.press(Key::ArrowUp);
        assert_eq!(form.value, 2.7);
        form.press(Key::ArrowUp);
        form.press(Key::ArrowDown);
        form.press(Key::Tab);
        form.frames(3);
        assert_eq!((form.value, form.writes, form.changes), (2.7, 3, 3));
    }
}

/// An integer keeps less than what is asked for: the text is of the number that stayed.
#[test]
fn an_integer_shows_and_keeps_what_was_stored() {
    let mut form = Form::with(1.0, false, |drag_value| drag_value.max_decimals(0));
    form.integer = true;
    form.focus();
    form.accesskit(Action::SetValue, Some(ActionData::NumericValue(2.7)));
    assert_eq!(form.value, 2.0);
    form.press(Key::Tab);
    form.frames(3);
    assert_eq!((form.value, form.changes), (2.0, 1));

    // The field shows "2", so "3" is another number.
    form.focus();
    form.accesskit(Action::SetValue, Some(ActionData::NumericValue(1.0)));
    form.accesskit(Action::SetValue, Some(ActionData::NumericValue(2.7)));
    form.select_all();
    form.type_text("3");
    form.press(Key::Enter);
    form.frames(3);
    assert_eq!(form.value, 3.0);
}

#[test]
fn a_value_changed_from_outside_during_the_edit_is_kept_exact() {
    for update in [true, false] {
        for typed in ["", "9"] {
            let mut form = Form::new(EXACT, update);
            form.focus();
            form.type_text(typed);
            form.value = 1.234_567;
            form.frames(1);
            form.writes = 0;
            form.changes = 0;
            form.press(Key::Tab);
            form.assert_untouched(1.234_567);
        }
    }
    // The app answers the stored number with another one before the pass that would store the
    // text once more.
    let mut form = Form::new(EXACT, false);
    form.focus();
    form.type_text("9");
    form.frame(vec![key_event(Key::Enter, true)]);
    assert_eq!(form.value, 9.0);
    form.value = 1.234_567;
    form.writes = 0;
    form.changes = 0;
    form.assert_untouched(1.234_567);
}

#[test]
fn a_screen_reader_sets_and_steps_the_value() {
    for update in [true, false] {
        for focused in [false, true] {
            let mut form = Form::new(EXACT, update);
            if focused {
                form.focus();
            }
            // The number on the screen, asked for: this is a change.
            form.accesskit(Action::SetValue, Some(ActionData::NumericValue(2.65)));
            assert_eq!((form.value, form.changes), (2.65, 1));
            form.accesskit(Action::Increment, None);
            assert_eq!((form.value, form.changes), (2.8, 2));
            form.accesskit(Action::SetValue, Some(ActionData::NumericValue(EXACT)));
            if focused {
                form.press(Key::Tab);
            }
            form.frames(3);
            assert_eq!((form.value, form.changes), (EXACT, 3));
        }
    }
}

#[test]
fn dragging_still_changes_the_value() {
    let mut form = Form::new(EXACT, true);
    let from = form.rect.center();
    form.frame(vec![Event::PointerMoved(from)]);
    form.frame(vec![pointer(from, true)]);
    form.frame(vec![Event::PointerMoved(from + vec2(20.0, 0.0))]);
    form.frame(vec![Event::PointerMoved(from + vec2(40.0, 0.0))]);
    form.frame(vec![pointer(from + vec2(40.0, 0.0), false)]);
    let dragged = form.value;
    assert!(dragged > 5.0, "{dragged}");
    form.frames(3);
    assert_eq!(form.value, dragged);
}
