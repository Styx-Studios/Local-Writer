//! Which presses of a key answer a question: "Save changes?", the OK of a dialog, the Escape that puts one away.
//!
//! Three things make a key answer what nobody has read yet:
//! - egui clicks the focused widget on Enter and Space and leaves the key in the input, so the Enter on a ribbon button
//!   also reached the OK of the dialog that button opens, drawn later in the same pass.
//! - A key held down repeats, and `key_pressed`, `consume_key` and that click all take a repeat for a press.
//! - A system file dialog that Enter closes gives the window back with the key still down. egui forgets the keys that are
//!   down when the window loses the keyboard, so their next repeat arrives as a new press. The same goes for a key held
//!   while the next question opens in another window of the app: egui counts the repeats window by window.
//!
//! So a question takes a key only from the pass after the one that first showed it ([`asking`]), only when it goes down
//! ([`enter`], [`escape`]), and never the one a file dialog left behind ([`begin_pass`]). A key that a question heard is
//! spent until it goes up: the page, which comes back when the question closes, doesn't get its repeats. A shortcut held
//! while it brings another window forward stays a repeat there too, so that a held Mod+W closes one document.
//!
//! Enter is the default answer, the button nobody has to reach. It is something else in a field of several lines (a new
//! line), on a button the person moved to (its click), in an open list (its choice), and when what has the keyboard is
//! behind the question, as the page is behind Find and Replace.

use std::collections::HashMap;

use egui::{Context, Event, Id, Key, LayerId, ViewportId};

/// How long after a system dialog, or after an answer given in another window, a press can still be the key that did
/// that, when nothing said the key went up. The system waits up to a second before the first repeat of a key.
///
/// A key that is really pressed in that time is lost, and has to be pressed again: nothing tells it from the repeat. That
/// costs a second press; taking the repeat for one would answer, unread, whatever is on the screen now. (A key that goes
/// up in a window where it did not go down is not reported at all.)
const LEFT_DOWN: f64 = 1.2;

/// The keys that answer: the one a question heard means nothing else until it goes up.
const KEYS: [Key; 3] = [Key::Enter, Key::Space, Key::Escape];

/// An Enter that may still be down from a system dialog.
#[derive(Clone, Copy)]
struct FromDialog {
    /// The last sign that it is down: the dialog's end, the window having the keyboard back, then each press.
    down_at: f64,
    /// The keyboard has not come back from the dialog yet. Coming back from anywhere else says nothing of the key.
    returning: bool,
    /// The pass before this one is the one that was told: its clock can be the one from before the dialog closed.
    just_told: bool,
}

/// A key that a question heard and that has not gone up.
#[derive(Clone, Copy)]
struct Spent {
    /// The window that heard it, or the one that had its last repeat.
    window: ViewportId,
    /// The last sign that it is down: the pass after the answer, then each repeat.
    down_at: f64,
    /// It was heard in the pass before this one, whose clock is from before what the answer did (a file is written).
    just_heard: bool,
}

#[derive(Clone, Copy, Default)]
struct Held {
    /// A system dialog was open in the pass before this one.
    in_dialog: bool,
    from_dialog: Option<FromDialog>,
    /// By place in [`KEYS`].
    spent: [Option<Spent>; KEYS.len()],
    /// The shortcut key that went down last, while nothing said it went up.
    shortcut: Option<(Key, Spent)>,
}

impl Held {
    /// A pass starts at `now`, with a system dialog open or not: one may have closed since the last pass, or be long gone.
    fn starts(&mut self, in_dialog: bool, now: f64) {
        for spent in self.spent.iter_mut().flatten().chain(self.shortcut.as_mut().map(|(_, down)| down)) {
            if std::mem::take(&mut spent.just_heard) {
                spent.down_at = now;
            }
        }
        if std::mem::replace(&mut self.in_dialog, in_dialog) && !in_dialog {
            self.from_dialog = Some(FromDialog { down_at: now, returning: true, just_told: true });
        } else if let Some(from) = &mut self.from_dialog {
            if std::mem::take(&mut from.just_told) {
                from.down_at = now;
            } else if now - from.down_at >= LEFT_DOWN {
                self.from_dialog = None;
            }
        }
    }

    /// The window lost the keyboard: to the dialog itself, if it is not back from there yet. A key a question heard here
    /// is new when it comes back, and may go on in another window.
    fn away(&mut self) {
        self.from_dialog = self.from_dialog.filter(|from| from.returning);
    }

    /// The window has the keyboard back. `true`: from a system dialog.
    fn back(&mut self, now: f64) -> bool {
        let Some(from) = self.from_dialog.as_mut().filter(|from| from.returning) else { return false };
        from.down_at = now;
        true
    }

    /// Enter went down or up. `true`: it is the one that closed a system dialog.
    fn enter(&mut self, pressed: bool, now: f64) -> bool {
        match &mut self.from_dialog {
            Some(from) if pressed && now - from.down_at < LEFT_DOWN => {
                from.down_at = now;
                true
            }
            _ => {
                self.from_dialog = None;
                false
            }
        }
    }

    /// A shortcut's `key` went down in `window`, a `repeat` as far as that window knows. `true`: it is down since before, in
    /// this window or in the one that had the keyboard until now.
    fn shortcut(&mut self, key: Key, window: ViewportId, repeat: bool, now: f64) -> bool {
        let went_on = |down: &Spent| down.window != window && now - down.down_at < LEFT_DOWN;
        let again = repeat || self.shortcut.as_ref().is_some_and(|(k, down)| *k == key && went_on(down));
        self.shortcut = Some((key, Spent { window, down_at: now, just_heard: true }));
        again
    }

    /// `key` went up.
    fn shortcut_up(&mut self, key: Key) {
        self.shortcut = self.shortcut.filter(|(k, _)| *k != key);
    }

    /// The key at `place` went down in `window`, a `repeat` as far as that window knows, or up. `true`: it is still the
    /// press that a question heard.
    fn again(&mut self, place: usize, window: ViewportId, pressed: bool, repeat: bool, now: f64) -> bool {
        let Some(slot) = self.spent.get_mut(place) else { return false };
        match slot {
            Some(spent) if pressed && (repeat || (spent.window != window && now - spent.down_at < LEFT_DOWN)) => {
                *spent = Spent { window, down_at: now, just_heard: false };
                true
            }
            _ => {
                *slot = None;
                false
            }
        }
    }
}

/// What the pass of a window found when it started, before anything was drawn.
#[derive(Clone, Copy)]
struct Start {
    pass: u64,
    /// A list or menu was open: Enter and Escape are its own.
    list: bool,
    /// A menu or a list of the kind egui counts was open.
    menu: bool,
    /// Where the widget with the keyboard is.
    focus_layer: Option<LayerId>,
}

/// The question asked last at a place, and what it knows of the keyboard.
#[derive(Clone, Copy)]
struct Asked {
    pass: u64,
    question: Id,
    turn: Turn,
    layer: LayerId,
    /// It has a default answer: it asked for [`enter`].
    has_default: bool,
    /// The control that got the keyboard because the question opened ([`given`]), while the person hasn't moved it.
    given: Option<Id>,
    /// Enter went down on [`Asked::given`] in this pass.
    default_enter: bool,
}

/// Whether a question hears the keyboard in this pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    /// Nobody has seen it yet: the keys of this pass are of whatever put it up.
    New,
    /// Something is over it: every key is that one's.
    Covered,
    /// It is on the screen with nothing over it.
    Ours,
}

/// By window and place.
type Shown = HashMap<(ViewportId, Id), Asked>;

fn held_id() -> Id {
    Id::unique("localwriter.answer_keys.held")
}

fn shown_id() -> Id {
    Id::unique("localwriter.answer_keys.shown")
}

fn start_id(window: ViewportId) -> Id {
    Id::unique("localwriter.answer_keys.start").with(window.0)
}

fn list_id(window: ViewportId) -> Id {
    Id::unique("localwriter.answer_keys.list").with(window.0)
}

fn place_of(key: Key) -> Option<usize> {
    KEYS.iter().position(|k| *k == key)
}

/// Whether the window loses the keyboard right after a release, `events` being what follows it. The system reports then
/// that every key went up, the ones still down too.
fn loses_the_keyboard(events: &[Event]) -> bool {
    let until = events.iter().take_while(|e| !matches!(e, Event::Key { pressed: true, .. } | Event::WindowFocused(true)));
    until.into_iter().any(|e| matches!(e, Event::WindowFocused(false)))
}

/// Takes out of `events` those at the places `gone`, and the space a press of Space also typed.
fn take_out(events: &mut Vec<Event>, gone: &[usize]) {
    if gone.is_empty() {
        return;
    }
    let space = gone.iter().any(|at| matches!(events.get(*at), Some(Event::Key { key: Key::Space, .. })));
    let mut at = 0;
    events.retain(|e| {
        let stays = !gone.contains(&at) && !(space && matches!(e, Event::Text(text) if text == " "));
        at += 1;
        stays
    });
}

/// The widget with the keyboard, when it is one that Enter and Space click: a button, a check box, a link, a row. A text
/// field, a number field and the page also take drags.
fn focused_button(ctx: &Context) -> Option<(Id, LayerId)> {
    let id = ctx.memory(|m| m.focused())?;
    let response = ctx.read_response(id)?;
    (response.sense.senses_click() && !response.sense.senses_drag()).then_some((id, response.layer_id))
}

/// Start of a window's pass, before anything reads the keyboard: takes out the Enter a system dialog left down
/// (`in_dialog`: one is open now), the repeats of a key that answered something, and those that would click a button again.
pub(crate) fn begin_pass(ctx: &Context, in_dialog: bool) {
    let window = ctx.viewport_id();
    let pass = ctx.cumulative_pass_nr();
    let focus_layer = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).map(|r| r.layer_id);
    let own_list = ctx.data(|d| d.get_temp::<u64>(list_id(window))).is_some_and(|at| at + 1 >= pass);
    let menu = egui::Popup::is_any_open(ctx);
    let start = Start { pass, list: own_list || menu, menu, focus_layer };
    let on_button = focused_button(ctx).is_some();
    let mut held = ctx.data(|d| d.get_temp::<Held>(held_id())).unwrap_or_default();
    ctx.input_mut(|i| {
        let now = i.time;
        held.starts(in_dialog, now);
        // Two dialogs in a row give the keyboard back twice in one pass, so it is over only at the end.
        let mut back = false;
        // A press and a release can share a pass, so they are read in order.
        let mut gone = Vec::new();
        let mut repeats = Vec::new();
        for (at, event) in i.events.iter().enumerate() {
            match event {
                Event::WindowFocused(true) => back |= held.back(now),
                Event::WindowFocused(false) => held.away(),
                Event::Key { key, pressed, repeat, modifiers, .. } => {
                    if !*pressed && i.events.get(at + 1..).is_some_and(loses_the_keyboard) {
                        continue;
                    }
                    if !*pressed {
                        held.shortcut_up(*key);
                    } else if crate::keys::is_global_shortcut(*key, *modifiers) && held.shortcut(*key, window, *repeat, now) {
                        repeats.push(at);
                    }
                    let Some(place) = place_of(*key) else { continue };
                    let left = *key == Key::Enter && held.enter(*pressed, now);
                    let spent = !left && held.again(place, window, *pressed, *repeat, now);
                    if left || spent || (on_button && *pressed && *repeat && *key != Key::Escape) {
                        gone.push(at);
                    }
                }
                _ => {}
            }
        }
        if back && let Some(from) = &mut held.from_dialog {
            from.returning = false;
        }
        for at in repeats {
            if let Some(Event::Key { repeat, .. }) = i.events.get_mut(at) {
                *repeat = true;
            }
        }
        take_out(&mut i.events, &gone);
    });
    // The next pass has the clock that counts from here. Left to the next event, it would be the pass of a real press.
    if held.from_dialog.is_some_and(|from| from.just_told) {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| {
        d.insert_temp(held_id(), held);
        d.insert_temp(start_id(window), start);
    });
}

/// A list egui doesn't count as an open popup is on the screen, said in every pass that draws it: the next Enter and Escape
/// are its own.
pub(crate) fn list_open(ctx: &Context) {
    let (window, pass) = (ctx.viewport_id(), ctx.cumulative_pass_nr());
    ctx.data_mut(|d| d.insert_temp(list_id(window), pass));
}

/// What this pass of the window found when it started. `None` where nobody called [`begin_pass`].
fn start_of(ctx: &Context) -> Option<Start> {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<Start>(start_id(ctx.viewport_id()))).filter(|s| s.pass == pass)
}

/// Whether a list or menu was open when this pass started: Escape closes it and nothing else.
pub(crate) fn list_was_open(ctx: &Context) -> bool {
    start_of(ctx).is_some_and(|s| s.list)
}

/// Whether a menu was open when this pass started. A group of the ribbon that dropped down is none: the page is worked on
/// beside it.
pub(crate) fn menu_was_open(ctx: &Context) -> bool {
    start_of(ctx).is_some_and(|s| s.menu)
}

fn asked_at(ctx: &Context, place: Id) -> Option<Asked> {
    let key = (ctx.viewport_id(), place);
    ctx.data(|d| d.get_temp::<Shown>(shown_id())).unwrap_or_default().get(&key).copied()
}

fn change_asked(ctx: &Context, place: Id, change: impl FnOnce(&mut Asked)) {
    let key = (ctx.viewport_id(), place);
    ctx.data_mut(|d| {
        if let Some(asked) = d.get_temp_mut_or_default::<Shown>(shown_id()).get_mut(&key) {
            change(asked);
        }
    });
}

/// Called right before a question is drawn, in every pass that draws it: `layer` is where, `place` tells the questions
/// drawn by different code apart, and another `question` at the same place is a new one. `covered`: something that is not
/// an [`egui::Modal`] is over it (a modal is seen here).
///
/// In its first pass Enter, Space and Escape belong to whatever put it up, and nothing drawn from here on gets them; nor
/// does the button that had the focus keep it, for the next press is the question's. After that the repeats of a held key
/// click none of its buttons.
pub(crate) fn asking(ctx: &Context, layer: LayerId, place: Id, question: Id, covered: bool) -> Turn {
    let (window, pass) = (ctx.viewport_id(), ctx.cumulative_pass_nr());
    let before = asked_at(ctx, place).filter(|b| b.question == question && b.pass < pass && b.pass + 1 >= pass);
    let turn = match before {
        None => Turn::New,
        Some(_) if covered || !ctx.memory(|m| m.is_above_modal_layer(layer)) => Turn::Covered,
        Some(_) => Turn::Ours,
    };
    let button = focused_button(ctx);
    let focused = ctx.memory(|m| m.focused());
    let mut asked = Asked {
        pass,
        question,
        turn,
        layer,
        has_default: before.is_some_and(|b| b.has_default),
        given: before.and_then(|b| b.given).filter(|given| focused == Some(*given)),
        default_enter: false,
    };
    match (turn, button) {
        (Turn::New, Some((id, _))) => ctx.memory_mut(|m| m.surrender_focus(id)),
        // egui still clicks it in the pass after something comes over the question.
        (Turn::Covered, Some((id, on))) if on == layer => ctx.memory_mut(|m| m.surrender_focus(id)),
        _ => {}
    }
    if turn != Turn::Covered {
        let start = start_of(ctx);
        // Enter and Space write in a text field and on the page, and so do their repeats.
        let behind = start.and_then(|s| s.focus_layer).is_some_and(|on| on != layer);
        let writes = ctx.text_edit_focused() || (behind && button.is_none());
        let on_given = turn == Turn::Ours && asked.has_default && asked.given.is_some() && asked.given == button.map(|(id, _)| id);
        let default_on_given = on_given && !start.is_some_and(|s| s.list);
        let mut heard = [turn == Turn::New; KEYS.len()];
        ctx.input_mut(|i| {
            let mut gone = Vec::new();
            for (at, event) in i.events.iter().enumerate() {
                let Event::Key { key, pressed: true, repeat, .. } = event else { continue };
                let Some(place) = place_of(*key) else { continue };
                let writes = writes && *key != Key::Escape;
                if let Some(heard) = heard.get_mut(place) {
                    *heard |= !writes;
                }
                // The first control only has the keyboard because somebody must: Enter is still the default answer.
                let default = default_on_given && *key == Key::Enter && !*repeat;
                asked.default_enter |= default;
                if turn == Turn::New || default || (*repeat && !writes) {
                    gone.push(at);
                }
            }
            take_out(&mut i.events, &gone);
        });
        spend(ctx, heard);
    }
    ctx.data_mut(|d| {
        let shown = d.get_temp_mut_or_default::<Shown>(shown_id());
        shown.retain(|(w, _), asked| *w != window || asked.pass + 1 >= pass);
        shown.insert((window, place), asked);
    });
    turn
}

/// [`asking`] for an [`egui::Modal`] drawn with the id `modal`.
pub(crate) fn asking_modal(ctx: &Context, modal: Id, question: Id) -> Turn {
    asking(ctx, LayerId::new(egui::Order::Foreground, modal), modal, question, false)
}

/// The question at `place` opened with nothing asking for the keyboard, so `control`, its first one, got it: Enter there is
/// the default answer until the person moves to it.
pub(crate) fn given(ctx: &Context, place: Id, control: Id) {
    change_asked(ctx, place, |asked| asked.given = Some(control));
}

/// The turn of the question at `place`, as [`asking`] gave it in this pass.
pub(crate) fn turn(ctx: &Context, place: Id) -> Turn {
    let pass = ctx.cumulative_pass_nr();
    asked_at(ctx, place).filter(|asked| asked.pass == pass).map_or(Turn::New, |asked| asked.turn)
}

/// The keys `heard` in a pass that still holds them down mean nothing else until they go up.
fn spend(ctx: &Context, heard: [bool; KEYS.len()]) {
    let (down, now) = ctx.input(|i| (KEYS.map(|key| i.key_down(key)), i.time));
    let window = ctx.viewport_id();
    ctx.data_mut(|d| {
        let held = d.get_temp_mut_or_default::<Held>(held_id());
        for ((spent, heard), down) in held.spent.iter_mut().zip(heard).zip(down) {
            if heard && down {
                *spent = Some(Spent { window, down_at: now, just_heard: true });
            }
        }
    });
}

/// `key` did something that closed what heard it: its repeats mean nothing until it goes up.
pub(crate) fn used(ctx: &Context, key: Key) {
    spend(ctx, KEYS.map(|k| k == key));
}

/// Whether `key` went down in this pass. The repeats of a held one don't count.
fn went_down(ctx: &Context, key: Key) -> bool {
    ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key: k, pressed: true, repeat: false, .. } if *k == key)))
}

/// Whether Enter answers the question at `place` with its default, asked after its fields are drawn: a field of one line
/// has given the keyboard up by then, one of several lines has it still.
pub(crate) fn enter(ctx: &Context, place: Id) -> bool {
    let pass = ctx.cumulative_pass_nr();
    let Some(asked) = asked_at(ctx, place).filter(|asked| asked.pass == pass) else { return false };
    change_asked(ctx, place, |asked| asked.has_default = true);
    let start = start_of(ctx);
    let own_keyboard = start.is_none_or(|s| !s.list && s.focus_layer.is_none_or(|on| on == asked.layer));
    let pressed = own_keyboard && went_down(ctx, Key::Enter) && focused_button(ctx).is_none() && !ctx.text_edit_focused();
    let answers = asked.turn == Turn::Ours && (asked.default_enter || pressed);
    if answers {
        used(ctx, Key::Enter);
    }
    answers
}

/// Whether Escape puts the question at `place` away. With a list open it closes the list alone. The key is taken out of the
/// input: what is under the question is drawn after it, and has nothing over it by then.
pub(crate) fn escape(ctx: &Context, place: Id) -> bool {
    let answers = turn(ctx, place) == Turn::Ours && !list_was_open(ctx) && went_down(ctx, Key::Escape);
    if answers {
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { key: Key::Escape, pressed: true, .. })));
    }
    answers
}

#[cfg(test)]
#[path = "answer_keys_tests.rs"]
mod tests;
