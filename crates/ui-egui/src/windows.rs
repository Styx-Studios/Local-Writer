//! One native window per open document. Each window is an egui viewport, driven by
//! [`craft_window::Viewports`]: one window draws in the root viewport, every other one in an
//! immediate viewport of its own, and each draws the whole interface (title bar, ribbon, page,
//! status bar, dialogs) for its own document. [`WordApp`]'s fields hold the drawn window's state
//! ([`crate::window_ui`]); the other windows keep theirs in their [`Window`]. Between frames the
//! fields hold the active window's (the one focused last), so the control channel, the MCP
//! bridge and the host's menus act on it.
//!
//! A frame: [`WordApp::logic`] does the app-wide work once (the control channel, recovery,
//! timers, printing). [`WordApp::ui`] then draws the windows in turn: for each it swaps the
//! window's state in, makes its document the session's active one, does the window's own work
//! (its file dialog, AutoSave, dropped files, Read Aloud, requests queued for it) and draws it.
//! Last, the active window's state comes back.
//!
//! Which window shows what follows the session ([`WordApp::sync_document`]): a document made
//! active that no window shows (New, Open) gets a new window, focused and cascaded from the last
//! one; a document a window shows brings that window to the front; a window whose document closed
//! closes, and the window focused before it comes forward. Opening a file replaces a blank
//! document nobody used in its own window, and the last window stays open with no document (the
//! empty window the Start screen also leaves). The web app has one window and switches documents
//! in it ([`crate::documents`]).
//!
//! View › New Window opens another window on a document. Each window on it has its own view of
//! it (selection, zoom, view mode, panes: [`WindowView`]); the session holds the drawn window's,
//! and the others keep theirs in their [`Window`]. What the app keeps per document
//! (AutoSave's file, comment drafts) stays in one place, shared by its windows. Closing one of a
//! document's windows leaves the document open and asks nothing; closing its last window closes
//! it.

use std::collections::HashMap;

use craft_window::{Document, Frame, Viewports, WindowEvent, WindowId, WindowList, WindowMenu, child_viewport_id};
use egui::{ViewportCommand, ViewportId};
use localwriter_engine::WindowView;
use serde_json::{Value, json};

use crate::{WordApp, closing::Close, documents, window_ui::WindowUi};

/// The app's name as people read it. `LocalWriter` (no space) is an id of folders and ProgIds,
/// never a title.
const APP_NAME: &str = "Local Writer";

/// The window title for a document called `name`.
pub(crate) fn title(name: &str, dirty: bool) -> String {
    format!("{name}{} - {APP_NAME}", if dirty { " •" } else { "" })
}

/// The title a native window opens with: its document's, or the app's own name while it has none.
fn viewport_title(titles: &HashMap<u64, String>, key: u64) -> String {
    match titles.get(&key).filter(|t| !t.is_empty()) {
        Some(t) => t.clone(),
        None => APP_NAME.to_string(),
    }
}

/// An open window.
pub(crate) struct Window {
    /// The app's key for the window. A window made while the windows are being drawn gets its
    /// [`WindowId`] once the frame's drawing ends.
    key: u64,
    id: Option<WindowId>,
    /// The document it shows.
    doc: u64,
    /// Its state while another window's is in [`WordApp`]'s fields; `None` for that window.
    ui: Option<Box<WindowUi>>,
    /// Requests commands made for its document while another window was drawn
    /// ([`WordApp::handle_request`]), handled when it draws next.
    requests: Vec<Value>,
    /// The title it last drew, for its viewport.
    title: String,
    /// Its view of the document (caret, zoom, view mode…) while another window on the same
    /// document is drawn. `None` while the session holds it: for the drawn window, and for the
    /// window on each other document whose view is parked with that document.
    view: Option<WindowView>,
}

/// The app's windows. See the module documentation.
pub struct Windows {
    /// Separate native windows (desktop). Off, one window shows every document in turn (backends
    /// that embed the viewports, such as tests).
    native: bool,
    /// Every window, with its key, for the viewport driver: opening and focus order, positions.
    /// Lent to the driver while the windows draw.
    list: WindowList<u64>,
    viewports: Option<Viewports>,
    /// Open windows in opening order.
    open: Vec<Window>,
    /// The window whose state is in [`WordApp`]'s fields.
    shown: u64,
    next_key: u64,
    /// The windows are being drawn: `list` is lent out, so windows opened or closed now join or
    /// leave it when the drawing ends.
    showing: bool,
    /// Window keys, most recently focused first, as the drawing started.
    recent: Vec<u64>,
    /// The window in the root viewport, as the drawing started: `viewports` is lent out too.
    root: Option<WindowId>,
    /// A window to bring to the front when the drawing ends.
    focus: Option<u64>,
    /// View › Window › Switch Windows and the window titles, as the frame's drawing started.
    menu: WindowMenu,
    /// What a new window's viewport starts from: size, icon, app id ([`WordApp::set_window_builder`]).
    builder: egui::ViewportBuilder,
    /// [`ViewportInput`] is registered with egui.
    input_plugin: bool,
    /// The viewport driver draws the windows this frame, and titles them.
    driven: bool,
}

/// Have the windows drawn though none is seen: with all of them minimized only the logic runs.
pub(crate) fn draw_hidden(ctx: &egui::Context) {
    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::RequestPaintWhileHidden);
    ctx.request_repaint_of(ViewportId::ROOT);
}

impl Windows {
    /// One window, showing document `doc`.
    pub(crate) fn new(doc: u64) -> Windows {
        let mut list = WindowList::new();
        let id = list.open(1);
        let mut viewports = Viewports::new(Frame::Desktop);
        viewports.set_root(Some(id));
        Windows {
            native: true,
            list,
            viewports: Some(viewports),
            open: vec![Window { key: 1, id: Some(id), doc, ui: None, requests: Vec::new(), title: String::new(), view: None }],
            shown: 1,
            next_key: 2,
            showing: false,
            recent: vec![1],
            root: Some(id),
            focus: None,
            menu: WindowMenu::default(),
            builder: egui::ViewportBuilder::default().with_inner_size([1440.0, 920.0]).with_min_inner_size([760.0, 480.0]),
            input_plugin: false,
            driven: false,
        }
    }

    /// Whether documents get native windows of their own.
    pub(crate) fn native(&self) -> bool {
        self.native
    }

    /// Whether window `key` is open.
    pub(crate) fn has(&self, key: u64) -> bool {
        self.get(key).is_some()
    }

    /// Whether every window is drawn, each in a viewport of its own, and not the active one alone.
    pub(crate) fn each_is_drawn(&self) -> bool {
        self.driven
    }

    /// One window for every document, as when the viewports are embedded.
    #[cfg(test)]
    pub(crate) fn single(&mut self) {
        self.native = false;
    }

    /// Whether the viewport driver titles the windows (else the drawn window sends its title).
    pub(crate) fn driven(&self) -> bool {
        self.driven
    }

    /// The key of the window whose state is in [`WordApp`]'s fields.
    pub(crate) fn shown(&self) -> u64 {
        self.shown
    }

    /// The state of every window but the drawn one, whose state is in [`WordApp`]'s fields.
    pub(crate) fn others(&self) -> impl Iterator<Item = &WindowUi> {
        self.open.iter().filter_map(|w| w.ui.as_deref())
    }

    /// A window other than the drawn one whose state is as `wanted` says.
    pub(crate) fn other_with(&self, wanted: impl Fn(&WindowUi) -> bool) -> Option<u64> {
        self.open.iter().find(|w| w.ui.as_deref().is_some_and(&wanted)).map(|w| w.key)
    }

    fn get(&self, key: u64) -> Option<&Window> {
        self.open.iter().find(|w| w.key == key)
    }

    fn get_mut(&mut self, key: u64) -> Option<&mut Window> {
        self.open.iter_mut().find(|w| w.key == key)
    }

    /// The window showing document `doc`, the most recently focused if several do.
    fn of_doc(&self, doc: u64) -> Option<u64> {
        self.recent_keys().into_iter().find(|&k| self.get(k).is_some_and(|w| w.doc == doc))
    }

    /// Open windows, most recently focused first; windows opened during this frame's drawing
    /// come first.
    fn recent_keys(&self) -> Vec<u64> {
        let mut keys: Vec<u64> = self.open.iter().rev().filter(|w| w.id.is_none()).map(|w| w.key).collect();
        let listed: Vec<u64> =
            if self.showing { self.recent.clone() } else { self.list.recent().filter_map(|id| self.list.get(id).copied()).collect() };
        keys.extend(listed.into_iter().filter(|&k| self.get(k).is_some()));
        for w in &self.open {
            if !keys.contains(&w.key) {
                keys.push(w.key);
            }
        }
        keys
    }

    /// The document of the window focused last before `key`'s, if any.
    fn next_doc(&self, key: u64) -> Option<u64> {
        if !self.native {
            return None;
        }
        self.recent_keys().into_iter().find(|&k| k != key).and_then(|k| self.get(k)).map(|w| w.doc)
    }

    /// The window's viewport, while the windows draw too: a command given in one of them is about its own window.
    fn viewport(&self, key: u64) -> ViewportId {
        match (self.get(key).and_then(|w| w.id), &self.viewports) {
            (Some(id), Some(v)) => v.viewport_id(id),
            (Some(id), None) if self.showing && self.root != Some(id) => child_viewport_id(id),
            _ => ViewportId::ROOT,
        }
    }

    /// The title View › Window › Switch Windows gives the window, as the frame started.
    fn menu_title(&self, key: u64) -> Option<&str> {
        self.menu.title(self.get(key)?.id?)
    }

    /// Bring the list up to date with the windows opened, closed and focused since it was last
    /// lent out, and give the root viewport a window when its own closed.
    fn settle(&mut self, ctx: Option<&egui::Context>) {
        if self.showing {
            return;
        }
        let gone: Vec<WindowId> = self.list.ids().filter(|id| !self.open.iter().any(|w| w.id == Some(*id))).collect();
        for id in gone {
            self.list.close(id);
        }
        let active = self.list.active();
        let mut opened = false;
        for w in self.open.iter_mut().filter(|w| w.id.is_none()) {
            w.id = Some(self.list.open(w.key));
            opened = true;
        }
        let focus = self.focus.take().and_then(|k| self.get(k)).and_then(|w| w.id);
        // A window opened behind the others (nothing asked to focus it) leaves the active one so.
        if let Some(id) = focus.or(active.filter(|_| opened)) {
            self.list.focus(id);
        }
        let Some(viewports) = self.viewports.as_mut() else { return };
        if !viewports.root().is_some_and(|r| self.list.contains(r))
            && let Some(next) = self.list.active()
        {
            match ctx {
                Some(ctx) => viewports.adopt(ctx, &self.list, next),
                None => viewports.set_root(Some(next)),
            }
        }
        if let (Some(id), Some(ctx)) = (focus, ctx) {
            viewports.focus(ctx, id);
        }
        if opened && let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }
}

/// Control-channel input for a window in a viewport of its own: eframe's raw-input hook
/// ([`WordApp::raw_input_hook`]) sees only the root viewport's input, and egui runs a plugin's
/// input hook for every viewport. On macOS it also reads Control-click as the secondary button
/// in those windows, as the raw-input hook does in the root's.
#[derive(Default)]
pub(crate) struct ViewportInput {
    /// The viewport the queued events go to, on its next pass.
    target: Option<ViewportId>,
    events: Vec<egui::Event>,
    /// A viewport whose pass got keyboard input this way, until its window has looked.
    keys_for: Option<ViewportId>,
    control_click: HashMap<ViewportId, bool>,
}

impl egui::Plugin for ViewportInput {
    fn debug_name(&self) -> &'static str {
        "localwriter_viewport_input"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let viewport = input.viewport_id;
        if viewport == ViewportId::ROOT {
            return;
        }
        if cfg!(target_os = "macos") {
            crate::control_click_as_secondary(&mut input.events, self.control_click.entry(viewport).or_default());
        }
        if self.target != Some(viewport) || self.events.is_empty() {
            return;
        }
        self.target = None;
        let events = std::mem::take(&mut self.events);
        if events.iter().any(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_))) {
            input.focused = true;
            self.keys_for = Some(viewport);
        }
        input.events.extend(events);
    }
}

impl WordApp {
    /// How many windows are open.
    pub fn window_count(&self) -> usize {
        if self.windows.native { self.windows.open.len() } else { 1 }
    }

    /// The egui viewport of the active window, the one focused last: control input,
    /// `ui.screenshot`, `ui.resize` and the saved window geometry are its. The root viewport
    /// when the windows don't have viewports of their own (the web app, embedded viewports).
    pub fn active_viewport(&self) -> ViewportId {
        if !self.windows.native || !self.windows.driven {
            return ViewportId::ROOT;
        }
        let key = self.windows.recent_keys().first().copied().unwrap_or(self.windows.shown);
        self.windows.viewport(key)
    }

    /// The active window's viewport and surface, for `ui.screenshot`: the root's from this
    /// frame's raw input, another window's from the input it last drew with (the host's raw-input
    /// hook sees only the root's).
    pub(crate) fn active_surface_geometry(&self, ctx: &egui::Context) -> (ViewportId, Option<crate::control::SurfaceGeometry>) {
        let viewport = self.active_viewport();
        if viewport == ViewportId::ROOT {
            return (viewport, self.surface_geometry);
        }
        let (info, screen_rect, max_texture_side) = ctx.input_for(viewport, |i| (i.viewport().clone(), i.raw.screen_rect, i.raw.max_texture_side));
        (viewport, crate::control::SurfaceGeometry::from_viewport(&info, screen_rect, max_texture_side, ctx))
    }

    /// The viewport new windows start from: the host's size, icon and app id. Their title and
    /// place are the app's.
    pub fn set_window_builder(&mut self, builder: egui::ViewportBuilder) {
        self.windows.builder = builder;
    }

    /// Whether a close request for the root viewport closes only the window drawn there: true
    /// while other windows are open. [`WordApp::ui`] closes it (a [`WindowEvent::CloseRequested`]),
    /// and the host keeps the app running.
    pub fn closes_a_window(&self) -> bool {
        self.window_count() > 1 && !self.quit_requested
    }

    /// Quit the app (the app menu's Quit): ask about every document with unsaved work, each in
    /// its window, as [`WordApp::close_requested`] does. True when the app may quit now; the
    /// host closes it once `quit_requested` is set.
    pub fn quit(&mut self) -> bool {
        let go = self.close_requested();
        if go {
            self.quit_requested = true;
        }
        go
    }

    /// Put the drawn window's state away and draw window `key`, with its document active. False
    /// when there is no such window, or its document has closed ([`WordApp::prune_windows`]
    /// closes it then); the drawn window stays.
    pub(crate) fn enter_window(&mut self, key: u64) -> bool {
        if key == self.windows.shown {
            return true;
        }
        let session = &self.session;
        let Some(w) = self.windows.get_mut(key).filter(|w| w.ui.as_ref().is_some_and(|ui| session.is_open(ui.shown_document))) else {
            return false;
        };
        let Some(mut state) = w.ui.take() else { return false };
        let view = w.view.take();
        let from = self.shown_document;
        self.swap_window(&mut state);
        let left = std::mem::replace(&mut self.windows.shown, key);
        if let Some(w) = self.windows.get_mut(left) {
            w.doc = state.shown_document;
            w.ui = Some(state);
        }
        let to = self.shown_document;
        self.carry_document_state(from, to);
        if let Some(view) = view {
            self.swap_view_in(key, to, view);
        }
        true
    }

    /// Window `key`, on document `doc` (now the session's active one), brings its own view of the
    /// document: the view the session holds goes to the window on `doc` it belongs to (the one
    /// without a view of its own), and `view` takes its place, made valid for edits made since.
    fn swap_view_in(&mut self, key: u64, doc: u64, view: WindowView) {
        let held = self.session.take_view();
        if let Some(owner) = self.windows.open.iter_mut().find(|w| w.key != key && w.doc == doc && w.view.is_none()) {
            owner.view = Some(held);
        }
        self.session.put_view(view);
    }

    /// Open a new window for open document `doc`, focused, and draw it. The window that was drawn
    /// leaves the File page: whatever it was opening is open. `view` is the new window's view of
    /// a document another window shows (View › New Window); `None` for a document no window
    /// shows yet.
    fn open_window(&mut self, doc: u64, view: Option<WindowView>) {
        let key = self.windows.next_key;
        self.windows.next_key = self.windows.next_key.saturating_add(1);
        let mut state = Box::new(WindowUi::new(doc));
        // Faces borrowed for the interface (non-Latin file names) stay installed.
        state.canvas.ime_faces = self.canvas.ime_faces.clone();
        self.ui.backstage = false;
        self.windows.open.push(Window { key, id: None, doc, ui: Some(state), requests: Vec::new(), title: String::new(), view });
        self.enter_window(key);
        self.focus_window(key);
    }

    /// View › New Window: another window on the drawn window's document, with the same caret,
    /// zoom and view, focused and cascaded from the others. Each window then has its own caret
    /// and view; the document, its undo history and its save state are shared. In one window
    /// (the web app) and with no document open, nothing happens.
    pub(crate) fn new_window(&mut self) {
        if !self.windows.native || !self.has_document() {
            return;
        }
        let view = self.session.copy_view();
        self.open_window(self.shown_document, Some(view));
    }

    /// The window that comes forward when the drawn window closes and other windows show its
    /// document, which then stays open: the one of all the others focused last. `None` when the
    /// drawn window is its document's only one.
    pub(crate) fn other_window_on_document(&self) -> Option<u64> {
        let shown = self.windows.shown;
        let doc = self.windows.get(shown)?.doc;
        if !self.windows.native || !self.windows.open.iter().any(|w| w.key != shown && w.doc == doc) {
            return None;
        }
        self.windows.recent_keys().into_iter().find(|&k| k != shown)
    }

    /// Whether command `id` (File › Close) closes the drawn window alone, asking nothing: other
    /// windows show its document. Quitting closes documents, not windows.
    pub(crate) fn closes_only_its_window(&self, id: &str, params: &Value) -> bool {
        id == "file.close" && params.get("quit").and_then(Value::as_bool) != Some(true) && self.other_window_on_document().is_some()
    }

    /// Close the drawn window alone: other windows show its document, which stays open as it is.
    pub(crate) fn close_window_only(&mut self) -> bool {
        let Some(next) = self.other_window_on_document() else { return false };
        self.close_shown_window(next);
        true
    }

    /// The drawn window's document has closed: draw window `to` and close this one.
    fn close_shown_window(&mut self, to: u64) {
        let closing = self.windows.shown;
        if !self.enter_window(to) {
            return;
        }
        self.windows.open.retain(|w| w.key != closing);
        self.focus_window(to);
    }

    /// Bring window `key` to the front (now, or once the frame's drawing ends) and make it the
    /// active one.
    pub(crate) fn focus_window(&mut self, key: u64) {
        self.windows.focus = Some(key);
        self.settle_windows();
    }

    /// [`Windows::settle`]; a window that moved into the root viewport keeps its place on the
    /// page (the page's scroll state is the viewport's).
    fn settle_windows(&mut self) {
        let root = |w: &Windows| w.viewports.as_ref().and_then(Viewports::root);
        let before = root(&self.windows);
        self.windows.settle(self.ctx.as_ref());
        let Some(adopted) = root(&self.windows).filter(|r| before.is_some_and(|b| b != *r)) else { return };
        let Some(key) = self.windows.list.get(adopted).copied() else { return };
        // So does the keyboard: the page had it in the viewport that closed. That window was behind the one that was
        // answered, without the focus of the system.
        let settle = |canvas: &mut crate::canvas::CanvasState| {
            canvas.scroll_request = Some(canvas.scroll_offset);
            canvas.want_focus |= canvas.has_keyboard;
        };
        if key == self.windows.shown {
            settle(&mut self.canvas);
        } else if let Some(w) = self.windows.get_mut(key).and_then(|w| w.ui.as_mut()) {
            settle(&mut w.canvas);
        }
    }

    /// Keep a window for every open document: windows whose document closed (an agent closed it)
    /// close, and documents with no window (an agent made one while another was active) get one
    /// behind the others. The active document is left to [`WordApp::sync_document`].
    pub(crate) fn prune_windows(&mut self) {
        let shown = self.windows.shown;
        let session = &self.session;
        let before = self.windows.open.len();
        self.windows.open.retain(|w| w.key == shown || session.is_open(w.doc));
        let mut changed = self.windows.open.len() != before;
        let active = self.session.document_id();
        for d in self.session.documents() {
            if d.id == active || Some(d.id) == self.no_document || d.id == self.shown_document || self.windows.of_doc(d.id).is_some() {
                continue;
            }
            let key = self.windows.next_key;
            self.windows.next_key = self.windows.next_key.saturating_add(1);
            let mut state = Box::new(WindowUi::new(d.id));
            state.canvas.ime_faces = self.canvas.ime_faces.clone();
            self.windows.open.push(Window { key, id: None, doc: d.id, ui: Some(state), requests: Vec::new(), title: String::new(), view: None });
            changed = true;
        }
        if changed {
            self.settle_windows();
        }
    }

    /// [`WordApp::sync_document`] with native windows: the session's active document `id` isn't
    /// the drawn window's. Another open document shows in its window, which comes to the front,
    /// or in a new window; when the drawn window's document has closed, its window closes and the
    /// one showing `id` comes forward. The Start screen's empty window stays beside the window
    /// that shows `id`. False when the window itself is to show `id` instead: its document was
    /// replaced, or it is the Start screen's empty window and no other window shows `id`.
    pub(crate) fn follow_in_windows(&mut self, id: u64) -> bool {
        let left = self.shown_document;
        let stand_in = self.no_document == Some(left);
        let other = self.windows.of_doc(id).filter(|&k| k != self.windows.shown);
        if self.session.is_open(left) {
            match other {
                Some(key) if self.enter_window(key) => self.focus_window(key),
                _ if stand_in => return false,
                _ => self.open_window(id, None),
            }
            return true;
        }
        if let Some(key) = other {
            self.close_shown_window(key);
            return true;
        }
        false
    }

    /// The drawn window now shows document `id` (its own was replaced).
    pub(crate) fn window_shows(&mut self, id: u64) {
        let shown = self.windows.shown;
        if let Some(w) = self.windows.get_mut(shown) {
            w.doc = id;
        }
    }

    /// Close the active document. With windows, its window closes and the window focused before
    /// it comes forward; else the window shows the next document. The session leaves a new blank
    /// document when it was the last.
    pub(crate) fn close_shown_document(&mut self) -> Result<(), String> {
        let doc = self.session.document_id();
        let next = self.windows.next_doc(self.windows.shown);
        self.session.close_document(doc).map_err(|e| e.to_string())?;
        if let Some(next) = next
            && self.session.is_open(next)
            && let Err(e) = self.session.switch_document(next)
        {
            log::warn!("closing document {doc}: couldn't show document {next}: {e}");
        }
        self.sync_document();
        Ok(())
    }

    /// A request made for open document `document`, which another window shows: that window
    /// handles it when it draws next (a dialog opens there). The active window and document stay
    /// as they are, so the control channel and agents go on working where they were. False when
    /// no other window shows the document (or windows aren't native).
    pub(crate) fn queue_for_window(&mut self, document: u64, req: &Value) -> bool {
        if !self.windows.native {
            return false;
        }
        let Some(key) = self.windows.of_doc(document).filter(|&k| k != self.windows.shown) else { return false };
        if let Some(w) = self.windows.get_mut(key) {
            w.requests.push(req.clone());
        }
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint();
        }
        true
    }

    /// View › Window › Switch Windows with native windows: every window by its title (two
    /// windows on one document as `Name:1`, `Name:2`) with its key, the active one marked,
    /// unsaved ones with the title bar's dot. Choosing one brings it to the front
    /// ([`WordApp::show_window`]).
    pub(crate) fn switch_windows_entries(&self) -> Vec<(u64, String, bool)> {
        self.windows
            .menu
            .entries()
            .iter()
            .filter_map(|e| {
                let w = self.windows.open.iter().find(|w| w.id == Some(e.id))?;
                Some((w.key, format!("{}{}", e.title, if e.dirty { " •" } else { "" }), w.key == self.windows.shown))
            })
            .collect()
    }

    /// Bring window `key` to the front and make it the active one, with its document.
    pub(crate) fn show_window(&mut self, key: u64) {
        if self.enter_window(key) {
            self.focus_window(key);
        }
    }

    /// The drawn window's title: its document's name as View › Window › Switch Windows gives it.
    pub(crate) fn window_title(&self) -> String {
        if !self.has_document() {
            return APP_NAME.to_string();
        }
        let name = self.windows.menu_title(self.windows.shown).map(str::to_string).unwrap_or_else(|| self.title_stem());
        title(&name, self.session.dirty || self.field_drafts.wait(self.session.document_id()))
    }

    /// Draw every window, each in its viewport (see the module documentation).
    pub(crate) fn windows_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.prune_windows();
        self.settle_windows();
        self.windows.menu = self.window_menu(&self.windows.list);
        // A backend that can't open native windows (egui embeds them in the root: tests,
        // `ui_shot`) shows the active window alone. Embedded, every window would draw the same
        // widgets in one viewport.
        self.windows.driven = !ctx.embed_viewports() && self.windows.viewports.is_some();
        if !self.windows.driven {
            let active = self.windows.recent_keys().first().copied().unwrap_or(self.windows.shown);
            self.draw_window(ui, active);
            self.after_windows();
            return;
        }
        let Some(mut viewports) = self.windows.viewports.take() else { return };
        let mut list = std::mem::take(&mut self.windows.list);
        self.windows.recent = list.recent().filter_map(|id| list.get(id).copied()).collect();
        let titles: HashMap<u64, String> = self.windows.open.iter().map(|w| (w.key, w.title.clone())).collect();
        let base = self.windows.builder.clone();
        self.windows.root = viewports.root();
        self.windows.showing = true;
        let events =
            viewports.show(ui, &mut list, |_, key| base.clone().with_title(viewport_title(&titles, *key)), |ui, _, key| self.draw_window(ui, *key));
        self.windows.showing = false;
        self.windows.list = list;
        self.windows.viewports = Some(viewports);
        self.window_events(&ctx, &events);
        self.after_windows();
    }

    /// After the frame's drawing: windows opened, closed or focused meanwhile settle, and the
    /// active window's state comes back.
    fn after_windows(&mut self) {
        self.close_again();
        self.prune_windows();
        self.settle_windows();
        if let Some(&active) = self.windows.recent_keys().first() {
            self.enter_window(active);
        }
    }

    /// View › Window › Switch Windows for the windows in `list`.
    fn window_menu(&self, list: &WindowList<u64>) -> WindowMenu {
        let docs = self.session.documents();
        let doc_of: HashMap<u64, u64> = self.windows.open.iter().map(|w| (w.key, w.doc)).collect();
        WindowMenu::new(list, |_, key| {
            let doc = doc_of.get(key).copied().unwrap_or_default();
            match docs.iter().find(|d| d.id == doc) {
                Some(d) => Document { key: doc, name: documents::display_title(d), dirty: d.dirty },
                None => Document { key: doc, name: String::new(), dirty: false },
            }
        })
    }

    /// Draw window `key` into its viewport's `ui`.
    fn draw_window(&mut self, ui: &mut egui::Ui, key: u64) {
        if !self.enter_window(key) {
            return;
        }
        let ctx = ui.ctx().clone();
        let queued = self.windows.get_mut(key).map(|w| std::mem::take(&mut w.requests)).unwrap_or_default();
        for req in queued {
            self.handle_request(&req);
        }
        self.control_keys_arrived(&ctx);
        self.window_work(&ctx);
        self.window_input(&ctx);
        if self.windows.shown != key {
            return;
        }
        self.window_ui(ui);
        // Drawing can close the window or bring another forward: the fields then hold another
        // window's state.
        if self.windows.shown != key {
            // The pass ended before the page, and egui takes the keyboard from a widget a pass leaves out.
            if let Some(left) = self.windows.get_mut(key).and_then(|w| w.ui.as_mut()) {
                left.canvas.want_focus |= left.canvas.focused;
            }
            return;
        }
        let title = self.sent_title.clone();
        if let Some(w) = self.windows.get_mut(key) {
            w.title = title;
        }
    }

    /// The windows' focus changes and close requests from this frame.
    fn window_events(&mut self, ctx: &egui::Context, events: &[WindowEvent]) {
        for event in events {
            let WindowEvent::CloseRequested(id) = *event else { continue };
            let Some(key) = self.windows.list.get(id).copied() else { continue };
            // The last window's close button quits: the host asks first ([`WordApp::close_requested`]).
            if self.windows.open.len() <= 1 || self.quit_requested {
                continue;
            }
            if self.windows.viewports.as_ref().and_then(Viewports::root) == Some(id) {
                ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::CancelClose);
            }
            self.close_window(key);
        }
    }

    /// The close button of window `key` (not the last one): File › Close in that window, which
    /// asks about unsaved changes first.
    pub(crate) fn close_window(&mut self, key: u64) {
        if !self.enter_window(key) {
            return;
        }
        self.focus_window(key);
        if !self.has_document() {
            // An empty window beside others: no document to ask about.
            if !self.held_by_a_dialog(Close::Document)
                && let Err(e) = self.close_shown_document()
            {
                self.hold_close(crate::said(&e));
            }
            return;
        }
        if let Err(e) = self.run("file.close", json!({})) {
            log::warn!("closing a window: {e}");
        }
    }

    /// The drawn window is asking something: out of the taskbar, where it can be answered.
    pub(crate) fn bring_back(&self) {
        let Some(ctx) = &self.ctx else { return };
        // One opened in this very frame has no place in the taskbar yet, and is not another window's to bring back.
        if self.windows.driven && self.windows.get(self.windows.shown).is_some_and(|w| w.id.is_none()) {
            return;
        }
        let viewport = if self.windows.driven { self.windows.viewport(self.windows.shown) } else { ViewportId::ROOT };
        if ctx.input(|i| i.raw.viewports.get(&viewport).and_then(|v| v.minimized)) == Some(true) {
            ctx.send_viewport_cmd_to(viewport, ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(viewport, ViewportCommand::Focus);
        }
    }

    /// The close buttons used from the taskbar while every window is minimized or covered: nothing is drawn then, so
    /// [`WordApp::window_events`] would not hear of them until a window came back. The host calls this after its own
    /// answer to the close of the last window.
    pub fn close_while_hidden(&mut self, ctx: &egui::Context) {
        // A capture or a close that waits for a field draws all the same.
        let draws = self.shots.in_flight() || !self.synthetic.is_empty() || self.waits_to_close();
        if !self.windows.driven || self.quit_requested || self.windows.open.len() <= 1 || draws {
            return;
        }
        let asked: Vec<u64> = ctx.input(|i| {
            let all = &i.raw.viewports;
            if all.values().any(|v| v.visible() != Some(false)) {
                return Vec::new();
            }
            let asked = |w: &&Window| all.get(&self.windows.viewport(w.key)).is_some_and(egui::ViewportInfo::close_requested);
            self.windows.open.iter().filter(asked).map(|w| w.key).collect()
        });
        if asked.is_empty() {
            return;
        }
        for key in asked {
            // The last one's close quits, and is asked of the host.
            if self.windows.open.len() > 1 {
                self.close_window(key);
            }
        }
        self.after_windows();
        // A window goes from the taskbar as the windows are drawn without it, which waits for one to come back otherwise.
        draw_hidden(ctx);
    }

    /// The control channel's next input, for the active window when it has a viewport of its own:
    /// handed to [`ViewportInput`], which gives it to that viewport's next pass.
    pub(crate) fn send_control_input(&mut self, ctx: &egui::Context) {
        if self.synthetic.is_empty() || self.control_input_is_roots(ctx) {
            return;
        }
        if !self.windows.input_plugin {
            ctx.add_plugin(ViewportInput::default());
            self.windows.input_plugin = true;
        }
        self.settle_windows();
        let target = self.active_viewport();
        // Input queued for a window that has closed since (or moved into the root viewport)
        // would wait forever.
        let live: Vec<ViewportId> = self.windows.open.iter().map(|w| self.windows.viewport(w.key)).filter(|&v| v != ViewportId::ROOT).collect();
        ctx.with_plugin(|p: &mut ViewportInput| {
            if p.target.is_some_and(|t| !live.contains(&t)) {
                p.target = None;
                p.events.clear();
            }
        });
        let waiting = ctx.with_plugin(|p: &mut ViewportInput| !p.events.is_empty()).unwrap_or(true);
        if waiting {
            return;
        }
        let Some(events) = self.next_synthetic() else { return };
        ctx.with_plugin(|p: &mut ViewportInput| {
            p.target = Some(target);
            p.events = events;
        });
        ctx.request_repaint_of(target);
    }

    /// Whether control input goes in through the root viewport's raw input: one window, the
    /// active window drawn there, or viewports embedded in the root (tests).
    pub(crate) fn control_input_is_roots(&self, ctx: &egui::Context) -> bool {
        !self.windows.native || ctx.embed_viewports() || self.active_viewport() == ViewportId::ROOT
    }

    /// Keys from the control channel reached this window's viewport: the page counts as focused
    /// when its widget has the keyboard, as [`WordApp::raw_input_hook`] does for the root.
    fn control_keys_arrived(&mut self, ctx: &egui::Context) {
        if !self.windows.input_plugin {
            return;
        }
        let viewport = ctx.viewport_id();
        let arrived = ctx
            .with_plugin(|p: &mut ViewportInput| {
                let hit = p.keys_for == Some(viewport);
                if hit {
                    p.keys_for = None;
                }
                hit
            })
            .unwrap_or(false);
        if arrived && let Some((id, _)) = self.canvas.widget_id {
            self.canvas.focused = ctx.memory(|m| m.has_focus(id));
        }
    }

    /// The id of the drawn window's own `name` in egui's memory, which every viewport shares: a
    /// search box's text, a gallery's first tile. It stays the window's when the window moves into another viewport.
    pub(crate) fn window_id(&self, name: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
        egui::Id::unique(name).with(self.windows.shown)
    }

    /// The windows other than the drawn one, for state every window contributes to (the faces
    /// borrowed for the interface).
    pub(crate) fn other_windows(&self) -> impl Iterator<Item = &WindowUi> {
        self.windows.open.iter().filter_map(|w| w.ui.as_deref())
    }
}

#[cfg(test)]
#[path = "field_tests.rs"]
mod field_tests;

#[cfg(test)]
#[path = "refused_tests.rs"]
mod refused_tests;

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use egui::{RawInput, ViewportCommand, ViewportEvent, ViewportId, ViewportIdMap, ViewportInfo};
    use localwriter_doc::StoryRef;
    use localwriter_engine::Session;
    use serde_json::json;

    use crate::closing::Close;
    use crate::{Services, WordApp};

    /// The visible name is "Local Writer", with the space: the window's title, with or without a
    /// document, never says "LocalWriter" (that is the id of folders and ProgIds, not a name).
    #[test]
    fn window_titles_use_the_visible_name_with_its_space() {
        assert_eq!(super::title("Report", false), "Report - Local Writer");
        assert_eq!(super::title("Report", true), "Report • - Local Writer");
        let mut titles = HashMap::new();
        assert_eq!(super::viewport_title(&titles, 7), "Local Writer", "no document yet");
        titles.insert(7, String::new());
        assert_eq!(super::viewport_title(&titles, 7), "Local Writer", "an empty title is no title");
        titles.insert(7, "Report - Local Writer".to_string());
        assert_eq!(super::viewport_title(&titles, 7), "Report - Local Writer");
    }

    thread_local! {
        /// What the test backend tells each viewport about itself (focus, close requests).
        pub(super) static INFOS: RefCell<ViewportIdMap<ViewportInfo>> = RefCell::new(ViewportIdMap::default());
        /// What each viewport last said to screen readers, when that is on.
        pub(super) static NODES: RefCell<HashMap<ViewportId, Vec<(egui::accesskit::NodeId, egui::accesskit::Node)>>> = RefCell::new(HashMap::new());
        /// Input events for each viewport's next pass.
        pub(super) static EVENTS: RefCell<HashMap<ViewportId, Vec<egui::Event>>> = RefCell::new(HashMap::new());
        /// The viewports that drew in the last frame, in order.
        static DRAWN: RefCell<Vec<ViewportId>> = const { RefCell::new(Vec::new()) };
        /// Viewport commands the app sent, by viewport.
        pub(super) static COMMANDS: RefCell<HashMap<ViewportId, Vec<ViewportCommand>>> = RefCell::new(HashMap::new());
        /// Textures uploaded (page rasters, the font atlas) since the counter was reset.
        static UPLOADS: RefCell<usize> = const { RefCell::new(0) };
        /// Each viewport's last input-method output.
        static IME: RefCell<HashMap<ViewportId, Option<egui::output::IMEOutput>>> = RefCell::new(HashMap::new());
        /// What has the keyboard in each viewport after its last pass.
        static FOCUSED: RefCell<HashMap<ViewportId, Option<egui::Id>>> = RefCell::new(HashMap::new());
        /// How wide every window is.
        pub(super) static WIDTH: std::cell::Cell<f32> = const { std::cell::Cell::new(1440.0) };
    }

    fn input(id: ViewportId) -> RawInput {
        let mut raw = RawInput {
            viewport_id: id,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(WIDTH.get(), 900.0))),
            ..Default::default()
        };
        raw.viewports = INFOS.with(|i| i.borrow().clone());
        raw.focused = raw.viewports.entry(id).or_default().focused.unwrap_or(false);
        raw.events = EVENTS.with(|e| e.borrow_mut().remove(&id).unwrap_or_default());
        raw
    }

    fn keep(out: egui::FullOutput, id: ViewportId) {
        DRAWN.with(|d| d.borrow_mut().push(id));
        UPLOADS.with(|u| *u.borrow_mut() += out.textures_delta.set.len());
        IME.with(|i| i.borrow_mut().insert(id, out.platform_output.ime.clone()));
        if let Some(update) = &out.platform_output.accesskit_update {
            NODES.with(|n| n.borrow_mut().insert(id, update.nodes.clone()));
        }
        for (v, o) in &out.viewport_output {
            COMMANDS.with(|c| c.borrow_mut().entry(*v).or_default().extend(o.commands.iter().cloned()));
        }
        out.drop_without_applying_deltas();
    }

    /// A backend with native viewports, as eframe's: each immediate viewport runs a pass of its
    /// own, with its own input.
    pub(super) fn backend() -> egui::Context {
        INFOS.with(|i| i.borrow_mut().clear());
        EVENTS.with(|e| e.borrow_mut().clear());
        COMMANDS.with(|c| c.borrow_mut().clear());
        UPLOADS.with(|u| *u.borrow_mut() = 0);
        WIDTH.set(1440.0);
        let ctx = egui::Context::default();
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(|ctx, viewport| {
            let id = viewport.ids.this;
            let mut raw = input(id);
            raw.viewports.entry(id).or_default().parent = Some(viewport.ids.parent);
            let mut cb = viewport.viewport_ui_cb;
            let mut focused = None;
            let out = ctx.run_ui(raw, |ui| {
                cb(ui);
                focused = ui.memory(|m| m.focused());
            });
            FOCUSED.with(|f| f.borrow_mut().insert(id, focused));
            keep(out, id);
        });
        ctx
    }

    /// One frame of every window.
    pub(super) fn frame(ctx: &egui::Context, a: &mut WordApp) {
        DRAWN.with(|d| d.borrow_mut().clear());
        let mut raw = input(ViewportId::ROOT);
        a.raw_input_hook(ctx, &mut raw);
        let out = ctx.run_ui(raw, |ui| {
            a.logic(ui.ctx());
            a.ui(ui);
        });
        keep(out, ViewportId::ROOT);
        INFOS.with(|i| i.borrow_mut().values_mut().for_each(|v| v.events.clear()));
    }

    pub(super) fn frames(ctx: &egui::Context, a: &mut WordApp, n: usize) {
        for _ in 0..n {
            frame(ctx, a);
        }
    }

    /// Focus viewport `id` alone, as the desktop does when a window is clicked: the one that had it is told that it lost it, in
    /// a pass of its own, before anything is done in the other.
    pub(super) fn focus(id: ViewportId) {
        let told = INFOS.with(|i| {
            let mut i = i.borrow_mut();
            i.entry(id).or_default();
            let changed = i.iter_mut().filter_map(|(v, info)| {
                let had = info.focused.replace(*v == id) == Some(true);
                (had != (*v == id)).then_some((*v, *v == id))
            });
            changed.collect::<Vec<_>>()
        });
        EVENTS.with(|e| {
            for (v, has) in told {
                e.borrow_mut().entry(v).or_default().push(egui::Event::WindowFocused(has));
            }
        });
    }

    pub(super) fn sent(id: ViewportId, cmd: &ViewportCommand) -> bool {
        COMMANDS.with(|c| c.borrow().get(&id).is_some_and(|v| v.contains(cmd)))
    }

    pub(super) fn app(text: &str) -> WordApp {
        let mut a = WordApp::new(Session::new(localwriter_doc::Document::new()), Services::default());
        a.run("text.insert", json!({"text": text})).unwrap();
        a
    }

    pub(super) fn text(a: &WordApp) -> String {
        a.session.doc.plain_text(StoryRef::Body).trim().to_string()
    }

    /// The middle of the field that `window` told screen readers is called `label`.
    pub(super) fn field(window: ViewportId, role: egui::accesskit::Role, label: &str) -> egui::Pos2 {
        let nodes = NODES.with(|n| n.borrow().get(&window).cloned()).expect("the window says what it has");
        let says = |id: &egui::accesskit::NodeId| nodes.iter().any(|(n, node)| n == id && [node.label(), node.value()].contains(&Some(label)));
        let found = nodes.iter().find(|(_, node)| node.role() == role && node.labelled_by().iter().any(says));
        let bounds = found.and_then(|(_, node)| node.bounds()).unwrap_or_else(|| panic!("no field {label}"));
        egui::pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32)
    }

    /// The middle of the first control, among what `window` told screen readers, that is as `wanted` says.
    pub(super) fn middle(window: ViewportId, what: &str, wanted: impl Fn(&egui::accesskit::Node) -> bool) -> egui::Pos2 {
        let nodes = NODES.with(|n| n.borrow().get(&window).cloned()).expect("the window says what it has");
        let labels = || nodes.iter().filter_map(|(_, node)| node.label()).collect::<Vec<_>>();
        let bounds = nodes.iter().find(|(_, node)| wanted(node)).and_then(|(_, node)| node.bounds());
        let bounds = bounds.unwrap_or_else(|| panic!("no {what} in {:?}", labels()));
        egui::pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32)
    }

    pub(super) fn button(window: ViewportId, label: &str) -> egui::Pos2 {
        middle(window, label, |node| node.role() == egui::accesskit::Role::Button && node.label() == Some(label))
    }

    /// A click at `pos` of `window`, a frame for each event.
    pub(super) fn click(ctx: &egui::Context, a: &mut WordApp, window: ViewportId, pos: egui::Pos2) {
        let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        for event in [egui::Event::PointerMoved(pos), press(true), press(false)] {
            EVENTS.with(|e| e.borrow_mut().entry(window).or_default().push(event));
            frame(ctx, a);
        }
    }

    pub(super) fn prompt(a: &WordApp) -> Option<&'static str> {
        a.dialog.as_ref().map(|d| d.name())
    }

    /// New opens the document in a second native window, focused, with a fresh interface; the
    /// first keeps its document, its ribbon tab and its open dialog, and gets them back when it
    /// is focused again.
    #[test]
    fn new_opens_a_second_window_and_each_keeps_its_state() {
        let ctx = backend();
        let mut a = app("First");
        let first = a.session.document_id();
        frames(&ctx, &mut a, 3);
        a.ui.tab = "Insert".into();
        a.run("ui.dialog", json!({"name": "paragraph"})).unwrap();
        assert_eq!(prompt(&a), Some("paragraph"));

        a.run("file.new", json!({})).unwrap();
        let second = a.session.document_id();
        assert_ne!(second, first);
        assert_eq!(a.window_count(), 2);
        assert!(a.dialog.is_none() && a.ui.tab == crate::DEFAULT_TAB, "the new window starts afresh");
        frames(&ctx, &mut a, 3);
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT, "the new window has a viewport of its own");
        assert_eq!(DRAWN.with(|d| d.borrow().clone()), [child, ViewportId::ROOT], "both windows draw each frame");
        frames(&ctx, &mut a, 3);
        assert!(UPLOADS.with(|u| *u.borrow()) > 0, "the pages were rendered");
        UPLOADS.with(|u| *u.borrow_mut() = 0);
        frames(&ctx, &mut a, 2);
        assert_eq!(UPLOADS.with(|u| *u.borrow()), 0, "a window whose document didn't change renders no page again");
        assert!(a.sent_title.starts_with("Document2"), "{}", a.sent_title);
        assert_eq!(a.session.document_id(), second);
        a.run("text.insert", json!({"text": "Second"})).unwrap();

        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 2);
        assert_eq!(a.active_viewport(), ViewportId::ROOT);
        assert_eq!(a.session.document_id(), first);
        assert_eq!((text(&a), a.ui.tab.as_str(), prompt(&a)), ("First".into(), "Insert", Some("paragraph")));
        focus(child);
        frames(&ctx, &mut a, 2);
        assert_eq!((text(&a), a.ui.tab.as_str(), prompt(&a)), ("Second".into(), crate::DEFAULT_TAB, None));
    }

    fn push(id: ViewportId, events: Vec<egui::Event>) {
        EVENTS.with(|e| e.borrow_mut().entry(id).or_default().extend(events));
    }

    fn typed(id: ViewportId, text: &str) {
        push(id, vec![egui::Event::Text(text.into())]);
    }

    fn shortcut(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND }
    }

    /// Ctrl+N on the page, then typing with no click in between: the new window's page has the keyboard,
    /// and so has the first one's when it comes back.
    #[test]
    fn typing_right_after_ctrl_n_goes_to_the_new_document() {
        let ctx = backend();
        let mut a = app("First");
        let first = a.session.document_id();
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 4);
        assert!(a.canvas.focused, "the first page has the keyboard");
        push(ViewportId::ROOT, vec![shortcut(egui::Key::N, true), shortcut(egui::Key::N, false)]);
        frames(&ctx, &mut a, 2);
        assert_eq!(a.window_count(), 2);
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        focus(child);
        frames(&ctx, &mut a, 3);
        typed(child, "Second");
        frames(&ctx, &mut a, 2);
        assert_ne!(a.session.document_id(), first);
        assert_eq!(text(&a), "Second", "what was typed was lost");

        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        assert_eq!(a.session.document_id(), first);
        typed(ViewportId::ROOT, "!");
        frames(&ctx, &mut a, 2);
        assert_eq!(text(&a), "First!", "the page left behind lost the keyboard");
    }

    /// The main window closes and the other takes its place on the desktop: its page still has the keyboard.
    #[test]
    fn a_window_that_takes_the_place_of_another_keeps_the_keyboard() {
        let ctx = backend();
        let mut a = app("First");
        a.session.dirty = false;
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 4);
        a.run("file.new", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();
        focus(child);
        frames(&ctx, &mut a, 3);
        // The main window is on the File page: no page there leaves the keyboard to this one.
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        assert_eq!(text(&a), "First");
        a.run("ui.backstage", json!({"value": true})).unwrap();
        frames(&ctx, &mut a, 2);
        focus(child);
        frames(&ctx, &mut a, 3);
        typed(child, "Second");
        frames(&ctx, &mut a, 2);
        INFOS.with(|i| i.borrow_mut().entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close));
        frames(&ctx, &mut a, 3);
        assert_eq!((a.window_count(), a.active_viewport()), (1, ViewportId::ROOT));
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 2);
        typed(ViewportId::ROOT, "!");
        frames(&ctx, &mut a, 2);
        assert_eq!(text(&a), "Second!", "what was typed was lost");
    }

    /// A dialog of one window keeps Tab and the keyboard while the other windows, with none, draw too.
    #[test]
    fn a_dialog_keeps_the_keyboard_with_another_window_open() {
        let ctx = backend();
        let mut a = app("First");
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        a.run("file.new", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();
        focus(child);
        frames(&ctx, &mut a, 3);
        a.run("ui.dialog", json!({"name": "paragraph"})).unwrap();
        frames(&ctx, &mut a, 4);
        let focused = || FOCUSED.with(|f| f.borrow().get(&child).copied().flatten());
        let first = focused().expect("a control has the keyboard");
        let tab = |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        push(child, vec![tab(true), tab(false)]);
        frames(&ctx, &mut a, 3);
        let second = focused().expect("Tab went somewhere");
        assert_ne!(second, first, "the first control took the keyboard back");
        frames(&ctx, &mut a, 3);
        assert_eq!(focused(), Some(second));
        typed(child, "z");
        frames(&ctx, &mut a, 2);
        assert_eq!((prompt(&a), text(&a).as_str()), (Some("paragraph"), ""));
    }

    pub(super) fn docx_on_disk(name: &str, body: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("localwriter-windows-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.docx"));
        let mut s = Session::new(localwriter_doc::Document::new());
        s.run("text.insert", &json!({"text": body})).unwrap();
        s.run("file.save", &json!({"path": path.to_string_lossy()})).unwrap();
        path
    }

    /// One password is asked for at a time in the whole app: another window does not ask for the next one, opening a file
    /// brings the question forward, and the turn outlives the window that asked.
    #[test]
    fn one_password_is_asked_for_at_a_time() {
        let asked = |a: &WordApp| match &a.dialog {
            Some(crate::dialogs::Dialog::Password { name, .. }) => Some(name.clone()),
            _ => None,
        };
        let files = ["asked-one", "asked-two"].map(|name| {
            let path = docx_on_disk(name, name);
            let mut s = Session::new(localwriter_doc::Document::from_text(name));
            s.run("file.save", &json!({"path": path.to_string_lossy(), "password": "sesame"})).unwrap();
            path
        });
        let ctx = backend();
        let mut a = app("First");
        let first = a.windows.shown();
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        let (child, second) = (a.active_viewport(), a.windows.shown());
        focus(child);
        frames(&ctx, &mut a, 2);
        for path in &files {
            a.run("file.open", json!({"path": path.to_string_lossy()})).unwrap();
        }
        frames(&ctx, &mut a, 2);
        assert_eq!((a.windows.shown(), asked(&a).as_deref()), (second, Some("asked-one.docx")));

        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        assert_eq!((a.windows.shown(), prompt(&a)), (first, None), "the other window asks already");
        a.run("file.open", json!({"path": files[1].to_string_lossy()})).unwrap();
        assert_eq!((a.windows.shown(), asked(&a).as_deref()), (second, Some("asked-one.docx")), "the question comes forward");
        focus(child);
        frames(&ctx, &mut a, 2);

        a.close_window(second);
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 4);
        assert_eq!((a.window_count(), a.windows.shown()), (1, first));
        assert_eq!(asked(&a).as_deref(), Some("asked-one.docx"), "its turn went with the window");
        for next in [Some("asked-two.docx"), None] {
            a.run("ui.closeDialog", json!({})).unwrap();
            frames(&ctx, &mut a, 2);
            assert_eq!(asked(&a).as_deref(), next);
        }
        for path in files {
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }

    /// Open of a file a window already shows brings that window to the front; Open with only an
    /// untouched blank document open replaces it in its own window.
    #[test]
    fn open_focuses_the_files_window_or_reuses_a_blank_one() {
        let path = docx_on_disk("report", "Report");
        let ctx = backend();
        let mut a = WordApp::new(Session::new(localwriter_doc::Document::new()), Services::default());
        frames(&ctx, &mut a, 2);
        let window = a.windows.shown();
        a.run("file.open", json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!((a.window_count(), a.windows.shown(), text(&a).as_str()), (1, window, "Report"), "the blank document's window shows it");
        let report = a.session.document_id();

        a.run("file.new", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        assert_eq!(a.window_count(), 2);
        assert_ne!(a.session.document_id(), report);
        COMMANDS.with(|c| c.borrow_mut().clear());
        let r = a.run("file.open", json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(r["alreadyOpen"], true);
        assert_eq!((a.window_count(), a.windows.shown(), a.session.document_id()), (2, window, report));
        frames(&ctx, &mut a, 1);
        assert!(sent(ViewportId::ROOT, &ViewportCommand::Focus), "the file's window comes to the front");
        assert_eq!(a.session.document_id(), report);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    /// A window's close button closes it, asking first about unsaved changes; after Don't Save the
    /// other window comes forward. When the root viewport's window closes, the other window moves
    /// into the root viewport.
    #[test]
    fn closing_a_window_asks_first_and_the_root_adopts_another() {
        let ctx = backend();
        let mut a = app("Kept");
        a.run("file.save", json!({"path": docx_on_disk("kept", "Kept").to_string_lossy()})).unwrap();
        let kept = a.session.document_id();
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        a.run("text.insert", json!({"text": "Dropped"})).unwrap();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();

        INFOS.with(|i| i.borrow_mut().entry(child).or_default().events.push(ViewportEvent::Close));
        frame(&ctx, &mut a);
        assert_eq!(prompt(&a), Some("saveChanges"), "the dirty window asks");
        assert_eq!((a.window_count(), a.active_viewport()), (2, child));
        a.run("ui.saveChanges", json!({"answer": "dontSave"})).unwrap();
        assert_eq!((a.window_count(), a.session.document_id(), text(&a).as_str()), (1, kept, "Kept"));
        assert_eq!(a.active_viewport(), ViewportId::ROOT);
        frames(&ctx, &mut a, 2);
        assert_eq!(DRAWN.with(|d| d.borrow().clone()), [ViewportId::ROOT], "the closed window's viewport is gone");

        a.run("file.new", json!({})).unwrap();
        let other = a.windows.shown();
        frames(&ctx, &mut a, 2);
        COMMANDS.with(|c| c.borrow_mut().clear());
        INFOS.with(|i| i.borrow_mut().entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close));
        assert!(a.closes_a_window(), "the host leaves the root's close to the app");
        frame(&ctx, &mut a);
        assert!(sent(ViewportId::ROOT, &ViewportCommand::CancelClose), "the app keeps running");
        assert!(!a.quit_requested);
        assert_eq!((a.window_count(), a.windows.shown()), (1, other));
        assert_eq!(a.active_viewport(), ViewportId::ROOT, "the remaining window moved into the root viewport");
        assert_eq!(a.canvas.scroll_request, Some(a.canvas.scroll_offset), "its page stays where it was");
        frames(&ctx, &mut a, 2);
        assert_eq!(DRAWN.with(|d| d.borrow().clone()), [ViewportId::ROOT]);
        assert!(a.has_document() && a.session.documents().len() == 1);
    }

    /// A frame with every window in the taskbar, as eframe runs it: the logic alone, with no pass.
    pub(super) fn hidden_frame(ctx: &egui::Context, a: &mut WordApp) {
        let mut raw = input(ViewportId::ROOT);
        a.raw_input_hook(ctx, &mut raw);
        let out = ctx.run_logic(&raw, |ctx| {
            a.logic(ctx);
            // As the host does.
            let closing = ctx.input(|i| i.viewport().close_requested());
            if closing && !a.closes_a_window() {
                a.close_requested();
            }
            a.close_while_hidden(ctx);
        });
        COMMANDS.with(|c| out.viewport_commands.into_iter().for_each(|(v, sent)| c.borrow_mut().entry(v).or_default().extend(sent)));
        INFOS.with(|i| i.borrow_mut().values_mut().for_each(|v| v.events.clear()));
    }

    /// Every window that is open, minimized or not.
    pub(super) fn minimize(ids: &[ViewportId], minimized: bool) {
        INFOS.with(|i| ids.iter().for_each(|id| i.borrow_mut().entry(*id).or_default().minimized = Some(minimized)));
    }

    /// "Close window" on the taskbar, over a minimized window: the question comes up at once, with the window.
    #[test]
    fn the_close_of_a_minimized_window_asks_at_once() {
        let ctx = backend();
        let mut a = app("Unsaved");
        frames(&ctx, &mut a, 2);
        minimize(&[ViewportId::ROOT], true);
        COMMANDS.with(|c| c.borrow_mut().clear());
        INFOS.with(|i| i.borrow_mut().entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close));
        hidden_frame(&ctx, &mut a);
        assert_eq!(prompt(&a), Some("saveChanges"));
        assert!(sent(ViewportId::ROOT, &ViewportCommand::Minimized(false)), "the question is where it can be answered");
        // Put away again with its question, and closed again: it comes back as the first time.
        frames(&ctx, &mut a, 2);
        COMMANDS.with(|c| c.borrow_mut().clear());
        INFOS.with(|i| i.borrow_mut().entry(ViewportId::ROOT).or_default().events.push(ViewportEvent::Close));
        hidden_frame(&ctx, &mut a);
        assert_eq!(prompt(&a), Some("saveChanges"));
        assert!(sent(ViewportId::ROOT, &ViewportCommand::Minimized(false)), "the second close");

        // With two windows, the one closed is the one that asks, and the other stays in the taskbar.
        let ctx = backend();
        let mut a = app("First");
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        a.run("text.insert", json!({"text": "Second"})).unwrap();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        minimize(&[ViewportId::ROOT, child], true);
        COMMANDS.with(|c| c.borrow_mut().clear());
        INFOS.with(|i| i.borrow_mut().entry(child).or_default().events.push(ViewportEvent::Close));
        hidden_frame(&ctx, &mut a);
        assert_eq!((prompt(&a), text(&a).as_str()), (Some("saveChanges"), "Second"));
        assert!(sent(child, &ViewportCommand::Minimized(false)) && !sent(ViewportId::ROOT, &ViewportCommand::Minimized(false)));
        COMMANDS.with(|c| c.borrow_mut().clear());
        INFOS.with(|i| i.borrow_mut().entry(child).or_default().events.push(ViewportEvent::Close));
        hidden_frame(&ctx, &mut a);
        assert_eq!((prompt(&a), text(&a).as_str()), (Some("saveChanges"), "Second"));
        assert!(sent(child, &ViewportCommand::Minimized(false)), "the second close");
    }

    /// Alt+F4 and the button of a window that is not the last: the text of the field in use there goes to its document,
    /// which is asked about, as `Ctrl+W` does.
    #[test]
    fn the_close_of_one_window_takes_the_text_of_its_field() {
        let ctx = backend();
        ctx.enable_accesskit();
        let mut a = app("First");
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        a.run("insert.table", json!({"rows": 2, "cols": 2})).unwrap();
        a.session.view.alt_text_pane = true;
        frames(&ctx, &mut a, 3);
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        let title = field(child, egui::accesskit::Role::TextInput, "Title:");
        focus(child);
        click(&ctx, &mut a, child, title);
        EVENTS.with(|e| e.borrow_mut().entry(child).or_default().push(egui::Event::Text("Prices".into())));
        frame(&ctx, &mut a);
        assert_eq!(a.active_viewport(), child);
        assert!(a.begun.field, "the field has the keyboard");
        a.session.dirty = false;
        INFOS.with(|i| i.borrow_mut().entry(child).or_default().events.push(ViewportEvent::Close));
        frames(&ctx, &mut a, 4);
        assert_eq!(prompt(&a), Some("saveChanges"));
        assert!(serde_json::to_string(&a.session.doc).unwrap().contains("Prices"), "the text is in the document");
        assert_eq!(a.window_count(), 2, "nothing closed yet");
    }

    /// Two windows on Table Layout: 160 mm typed one key at a time in either is what its column gets, and the other's stays.
    #[test]
    fn a_width_typed_in_one_window_is_its_own() {
        let ctx = backend();
        // Wide enough for the ribbon to show the field.
        WIDTH.set(2560.0);
        ctx.enable_accesskit();
        let mut a = app("First");
        for second in [false, true] {
            if second {
                a.run("file.new", json!({})).unwrap();
            }
            a.run("file.options", json!({"units": "millimeters"})).unwrap();
            a.run("insert.table", json!({"rows": 2, "cols": 2})).unwrap();
            a.run("ui.tab", json!({"tab": "Table Layout"})).unwrap();
            frames(&ctx, &mut a, 4);
        }
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        let width = |a: &WordApp| {
            let (table, _, _) = a.session.sel.focus.path.cell().unwrap();
            a.session.doc.table(StoryRef::Body, &table).unwrap().grid[0]
        };
        let was = width(&a);
        let typed = 160.0 * 72.0 / 25.4;
        for (window, other, others) in [(child, ViewportId::ROOT, was), (ViewportId::ROOT, child, typed)] {
            focus(window);
            frames(&ctx, &mut a, 2);
            click(&ctx, &mut a, window, field(window, egui::accesskit::Role::SpinButton, "Width:"));
            for key in ["1", "6", "0"] {
                EVENTS.with(|e| e.borrow_mut().entry(window).or_default().push(egui::Event::Text(key.into())));
                frames(&ctx, &mut a, 3);
            }
            assert_eq!(a.active_viewport(), window);
            assert!((width(&a) - typed).abs() < 0.01, "{window:?}: {}", width(&a));
            focus(other);
            frames(&ctx, &mut a, 2);
            assert!((width(&a) - others).abs() < 0.01, "{other:?}: {}", width(&a));
        }
    }

    fn send(ctx: &egui::Context, a: &mut WordApp, window: ViewportId, event: egui::Event) {
        EVENTS.with(|e| e.borrow_mut().entry(window).or_default().push(event));
        frames(ctx, a, 3);
    }

    /// `key` goes down and up.
    pub(super) fn press(ctx: &egui::Context, a: &mut WordApp, window: ViewportId, key: egui::Key) {
        for pressed in [true, false] {
            send(ctx, a, window, egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
        }
    }

    /// Two windows on Picture Format: Escape in either throws away the size typed there.
    #[test]
    fn escape_cancels_a_size_with_another_window_on_the_same_tab() {
        let ctx = backend();
        WIDTH.set(2560.0);
        ctx.enable_accesskit();
        let mut png = Vec::new();
        image::RgbaImage::new(100, 50).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let data = localwriter_engine::cmd::insert::base64_encode(&png);
        let mut a = app("First");
        for second in [false, true] {
            if second {
                a.run("file.new", json!({})).unwrap();
            }
            a.run("insert.picture", json!({"data": data})).unwrap();
            a.run("ui.tab", json!({"tab": "Picture Format"})).unwrap();
            frames(&ctx, &mut a, 4);
        }
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        let size = |a: &WordApp| localwriter_engine::cmd::objects::selected(&a.session).and_then(|(_, o)| o.frame().map(|(w, h, _)| (w, h)));
        for window in [child, ViewportId::ROOT] {
            for (last, want) in [(egui::Key::Escape, (75.0, 37.5)), (egui::Key::Enter, (225.0, 112.5))] {
                focus(window);
                frames(&ctx, &mut a, 2);
                click(&ctx, &mut a, window, field(window, egui::accesskit::Role::SpinButton, "W:"));
                send(&ctx, &mut a, window, egui::Event::Text("300 px".into()));
                assert_eq!(size(&a), Some((75.0, 37.5)), "{window:?}: not while it is typed");
                press(&ctx, &mut a, window, last);
                assert_eq!((a.active_viewport(), size(&a)), (window, Some(want)), "{last:?}");
            }
        }
    }

    /// Two windows with the alternative text of a table: what is typed in one, a piece at a time, is not lost to the other, nor
    /// goes there.
    #[test]
    fn a_text_typed_in_one_window_is_its_own() {
        let ctx = backend();
        ctx.enable_accesskit();
        let mut a = app("First");
        let mut places = Vec::new();
        for second in [false, true] {
            if second {
                a.run("file.new", json!({})).unwrap();
                // The table is in the same place of both documents: its place is what the draft goes by.
                a.run("text.insert", json!({"text": "Second"})).unwrap();
            }
            a.run("insert.table", json!({"rows": 2, "cols": 2})).unwrap();
            places.push(a.session.sel.focus.path.clone());
            a.session.view.alt_text_pane = true;
            frames(&ctx, &mut a, 3);
        }
        assert_eq!(places[0], places[1]);
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        let has = |a: &WordApp, text: &str| serde_json::to_string(&a.session.doc).unwrap().contains(text);
        for (window, other, pieces) in [(child, ViewportId::ROOT, ["Pri", "ces"]), (ViewportId::ROOT, child, ["Sto", "cks"])] {
            focus(window);
            frames(&ctx, &mut a, 2);
            click(&ctx, &mut a, window, field(window, egui::accesskit::Role::TextInput, "Title:"));
            for piece in pieces {
                send(&ctx, &mut a, window, egui::Event::Text(piece.into()));
            }
            press(&ctx, &mut a, window, egui::Key::Tab);
            let text = pieces.concat();
            assert!(a.active_viewport() == window && has(&a, &text), "{window:?}: {text} was lost");
            focus(other);
            frames(&ctx, &mut a, 2);
            assert!(!has(&a, &text), "{text} went to {other:?}");
        }
    }

    pub(super) const CTRL: egui::Modifiers = egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE };

    /// `key` with `modifiers` goes down, in a pass with nothing after it.
    pub(super) fn strike(ctx: &egui::Context, a: &mut WordApp, window: ViewportId, modifiers: egui::Modifiers, key: egui::Key) {
        let event = egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        EVENTS.with(|e| e.borrow_mut().entry(window).or_default().push(event));
        frame(ctx, a);
    }

    pub(super) fn type_in(ctx: &egui::Context, a: &mut WordApp, window: ViewportId, text: &str) {
        for c in text.chars() {
            EVENTS.with(|e| e.borrow_mut().entry(window).or_default().push(egui::Event::Text(c.into())));
            frame(ctx, a);
        }
    }

    /// Two windows, the first with a picture selected on Picture Format and its Alt Text pane, and nothing to save in either.
    fn picture_and_another(ctx: &egui::Context) -> (WordApp, ViewportId) {
        WIDTH.set(2560.0);
        ctx.enable_accesskit();
        let mut png = Vec::new();
        image::RgbaImage::new(100, 50).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut a = app("First");
        a.run("insert.picture", json!({"data": localwriter_engine::cmd::insert::base64_encode(&png)})).unwrap();
        a.run("ui.tab", json!({"tab": "Picture Format"})).unwrap();
        a.session.view.alt_text_pane = true;
        a.session.dirty = false;
        focus(ViewportId::ROOT);
        frames(ctx, &mut a, 3);
        a.run("file.new", json!({})).unwrap();
        frames(ctx, &mut a, 3);
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        focus(child);
        frames(ctx, &mut a, 2);
        focus(ViewportId::ROOT);
        frames(ctx, &mut a, 3);
        assert_eq!(a.active_viewport(), ViewportId::ROOT);
        (a, child)
    }

    /// Where the alternative text of the picture is typed: the ribbon's field, or the pane's.
    fn alt_field(pane: bool) -> egui::Pos2 {
        let role = if pane { egui::accesskit::Role::MultilineTextInput } else { egui::accesskit::Role::TextInput };
        middle(ViewportId::ROOT, "field", |n| n.role() == role && (pane || n.placeholder() == Some("Alt text")))
    }

    fn alt(a: &WordApp) -> String {
        localwriter_engine::cmd::objects::selected(&a.session).map(|(_, o)| o.alt_text().to_string()).expect("the picture is selected")
    }

    /// File › Exit in one window while the alternative text of a picture is being typed in another, which has nothing else to
    /// save: that text goes to its document, which is asked about.
    #[test]
    fn exit_in_one_window_asks_about_the_text_in_a_field_of_another() {
        for pane in [false, true] {
            let ctx = backend();
            let (mut a, child) = picture_and_another(&ctx);
            click(&ctx, &mut a, ViewportId::ROOT, alt_field(pane));
            type_in(&ctx, &mut a, ViewportId::ROOT, "A blue square");
            focus(child);
            frames(&ctx, &mut a, 3);
            assert_eq!(a.active_viewport(), child);
            a.run("ui.backstage", json!({"value": true})).unwrap();
            frames(&ctx, &mut a, 3);
            click(&ctx, &mut a, child, button(child, "Exit"));
            frames(&ctx, &mut a, 4);
            assert!(!a.quit_requested, "pane {pane}: it closed without a word");
            assert_eq!((prompt(&a), a.active_viewport()), (Some("saveChanges"), ViewportId::ROOT), "pane {pane}");
            assert_eq!(alt(&a), "A blue square", "pane {pane}");
        }
    }

    /// Half a reply in one window, left out of a save there, and Exit in another: it is asked about, and Save writes it.
    #[test]
    fn exit_in_one_window_asks_about_the_reply_a_save_left_out_in_another() {
        struct Gone(std::path::PathBuf);
        impl Drop for Gone {
            fn drop(&mut self) {
                if let Err(why) = std::fs::remove_dir_all(&self.0) {
                    eprintln!("left behind: {} ({why})", self.0.display());
                }
            }
        }
        fn comments(doc: &localwriter_doc::Document) -> Vec<String> {
            doc.comments.values().map(|c| doc.plain_text(StoryRef::Part(c.part))).collect()
        }
        let ctx = backend();
        ctx.enable_accesskit();
        let root = ViewportId::ROOT;
        let path = docx_on_disk("reply-left-out", "Some text here");
        let _gone = Gone(path.parent().unwrap().to_path_buf());
        let mut a = app("Some text here");
        a.run("select.all", json!({})).unwrap();
        let id = a.run("review.newComment", json!({"text": "First"})).unwrap()["id"].as_u64().unwrap() as u32;
        a.session.view.comments_pane = true;
        a.run("file.save", json!({"path": path.to_string_lossy()})).unwrap();
        focus(root);
        frames(&ctx, &mut a, 3);
        a.run("file.new", json!({})).unwrap();
        frames(&ctx, &mut a, 3);
        let child = a.active_viewport();
        assert_ne!(child, root);
        focus(child);
        frames(&ctx, &mut a, 2);
        focus(root);
        frames(&ctx, &mut a, 3);
        click(&ctx, &mut a, root, button(root, "Reply"));
        type_in(&ctx, &mut a, root, "Half");
        strike(&ctx, &mut a, root, CTRL, egui::Key::S);
        frames(&ctx, &mut a, 3);
        assert_eq!((a.session.dirty, crate::panes::reply_draft(&a, id).as_deref()), (false, Some("Half")));
        assert_eq!(comments(&localwriter_engine::io::open_path(&path).unwrap()), ["First"]);

        focus(child);
        frames(&ctx, &mut a, 3);
        assert_eq!(a.active_viewport(), child);
        a.run("ui.backstage", json!({"value": true})).unwrap();
        frames(&ctx, &mut a, 3);
        click(&ctx, &mut a, child, button(child, "Exit"));
        frames(&ctx, &mut a, 4);
        assert!(!a.quit_requested, "it closed without a word");
        assert_eq!((prompt(&a), a.active_viewport()), (Some("saveChanges"), root));
        a.run("ui.saveChanges", json!({"answer": "save"})).unwrap();
        assert_eq!(comments(&localwriter_engine::io::open_path(&path).unwrap()), ["First", "Half"]);
    }

    /// Another window comes in front, or this one is minimized, with a text half typed: it is there on the way back, and the
    /// rest goes after it.
    #[test]
    fn a_text_half_typed_stays_while_the_window_is_behind() {
        for minimized in [false, true] {
            for pane in [false, true] {
                let ctx = backend();
                let (mut a, child) = picture_and_another(&ctx);
                let undo = a.session.undo_depth();
                click(&ctx, &mut a, ViewportId::ROOT, alt_field(pane));
                type_in(&ctx, &mut a, ViewportId::ROOT, "A blue ");
                focus(child);
                if minimized {
                    minimize(&[ViewportId::ROOT], true);
                }
                frames(&ctx, &mut a, 3);
                minimize(&[ViewportId::ROOT], false);
                focus(ViewportId::ROOT);
                frames(&ctx, &mut a, 3);
                type_in(&ctx, &mut a, ViewportId::ROOT, "square");
                press(&ctx, &mut a, ViewportId::ROOT, egui::Key::Tab);
                assert_eq!(alt(&a), "A blue square", "pane {pane}, minimized {minimized}");
                assert_eq!(a.session.undo_depth(), undo + 1, "pane {pane}, minimized {minimized}: half of it was a change of its own");
            }
        }
    }

    /// The window of a text half typed takes the place of the first one, which closed: the text goes to the document.
    #[test]
    fn a_text_half_typed_goes_with_its_window_to_the_place_of_the_first() {
        let ctx = backend();
        ctx.enable_accesskit();
        let mut a = app("First");
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        a.run("insert.table", json!({"rows": 2, "cols": 2})).unwrap();
        a.session.view.alt_text_pane = true;
        frames(&ctx, &mut a, 3);
        let child = a.active_viewport();
        focus(child);
        frames(&ctx, &mut a, 2);
        click(&ctx, &mut a, child, field(child, egui::accesskit::Role::TextInput, "Title:"));
        type_in(&ctx, &mut a, child, "Prices");
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        assert_eq!(text(&a), "First");
        a.run("file.close", json!({})).unwrap();
        frames(&ctx, &mut a, 3);
        a.run("ui.saveChanges", json!({"answer": "dontSave"})).unwrap();
        frames(&ctx, &mut a, 3);
        assert_eq!((a.window_count(), a.active_viewport()), (1, ViewportId::ROOT));
        assert!(serde_json::to_string(&a.session.doc).unwrap().contains("Prices"), "the text is lost");
    }

    /// A font half typed in the ribbon, and a width, one key at a time: the rest goes after what was typed before the window
    /// went behind another.
    #[test]
    fn a_font_and_a_width_half_typed_stay_while_the_window_is_behind() {
        let ctx = backend();
        WIDTH.set(2560.0);
        ctx.enable_accesskit();
        let mut a = app("First");
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        a.run("file.new", json!({})).unwrap();
        frames(&ctx, &mut a, 3);
        let child = a.active_viewport();
        focus(child);
        frames(&ctx, &mut a, 2);
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        a.run("select.all", json!({})).unwrap();
        click(
            &ctx,
            &mut a,
            ViewportId::ROOT,
            middle(ViewportId::ROOT, "Font", |n| n.role() == egui::accesskit::Role::TextInput && n.label() == Some("Font")),
        );
        strike(&ctx, &mut a, ViewportId::ROOT, CTRL, egui::Key::A);
        type_in(&ctx, &mut a, ViewportId::ROOT, "Cour");
        focus(child);
        frames(&ctx, &mut a, 3);
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        type_in(&ctx, &mut a, ViewportId::ROOT, "ier Nova");
        press(&ctx, &mut a, ViewportId::ROOT, egui::Key::Enter);
        let state = a.session.run("format.state", &json!({})).unwrap();
        assert_eq!(state["font"], "Courier Nova", "{state}");

        a.run("caret.docEnd", json!({})).unwrap();
        a.run("file.options", json!({"units": "millimeters"})).unwrap();
        a.run("insert.table", json!({"rows": 2, "cols": 2})).unwrap();
        a.run("ui.tab", json!({"tab": "Table Layout"})).unwrap();
        frames(&ctx, &mut a, 4);
        click(&ctx, &mut a, ViewportId::ROOT, field(ViewportId::ROOT, egui::accesskit::Role::SpinButton, "Width:"));
        type_in(&ctx, &mut a, ViewportId::ROOT, "1");
        focus(child);
        frames(&ctx, &mut a, 3);
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        type_in(&ctx, &mut a, ViewportId::ROOT, "60");
        let (table, _, _) = a.session.sel.focus.path.cell().unwrap();
        let width = a.session.doc.table(StoryRef::Body, &table).unwrap().grid[0];
        assert!((width - 160.0 * 72.0 / 25.4).abs() < 0.01, "{width}");
    }

    /// "Save changes?" comes up on Save. The person moves to Don't Save, goes to another program and comes back: Enter is still
    /// Don't Save, and nothing is written.
    #[test]
    fn the_answer_chosen_with_the_keyboard_stays_while_the_window_is_behind() {
        let ctx = backend();
        ctx.enable_accesskit();
        let root = ViewportId::ROOT;
        let mut a = app("Not to be kept");
        focus(root);
        frames(&ctx, &mut a, 3);
        a.run("file.close", json!({})).unwrap();
        frames(&ctx, &mut a, 4);
        let on = || {
            let id = ctx.memory(|m| m.focused()).map(|id| id.accesskit_id());
            let nodes = NODES.with(|n| n.borrow().get(&root).cloned()).expect("the window says what it has");
            nodes.iter().find(|(n, _)| Some(*n) == id).and_then(|(_, node)| node.label().map(str::to_string)).unwrap_or_default()
        };
        assert_eq!((prompt(&a), on().as_str()), (Some("saveChanges"), "Save"));
        // Tab goes round the dialog, whatever else it has.
        let mut met = Vec::new();
        while on() != "Don't Save" {
            met.push(on());
            assert!(met.len() < 20, "Tab does not get there: {met:?}");
            press(&ctx, &mut a, root, egui::Key::Tab);
        }
        focus(ViewportId::from_hash_of("another program"));
        frames(&ctx, &mut a, 3);
        focus(root);
        frames(&ctx, &mut a, 3);
        assert_eq!(on(), "Don't Save");
        press(&ctx, &mut a, root, egui::Key::Enter);
        assert_eq!((prompt(&a), a.has_document()), (None, false), "Enter was not Don't Save");
    }

    /// A property half typed on File › Info as the window goes behind another: the whole of it is one step to undo.
    #[test]
    fn a_property_typed_with_a_visit_elsewhere_is_one_step_to_undo() {
        let ctx = backend();
        ctx.enable_accesskit();
        let root = ViewportId::ROOT;
        let mut a = app("First");
        a.run("ui.backstage", json!({"value": true, "page": "info"})).unwrap();
        focus(root);
        frames(&ctx, &mut a, 4);
        let undo = a.session.undo_depth();
        click(&ctx, &mut a, root, field(root, egui::accesskit::Role::TextInput, "Title"));
        type_in(&ctx, &mut a, root, "My");
        focus(ViewportId::from_hash_of("another program"));
        frames(&ctx, &mut a, 3);
        focus(root);
        frames(&ctx, &mut a, 3);
        type_in(&ctx, &mut a, root, " book");
        assert_eq!(a.session.doc.core.title, "My book");
        assert_eq!(a.session.undo_depth(), undo + 1);
    }

    /// The position of a tab stop half typed as another window comes in front: the rows go back into order only when it is
    /// finished, so the rest goes to the same stop, and the other one stays where it was.
    #[test]
    fn a_tab_stop_half_typed_keeps_its_row_while_the_window_is_behind() {
        let ctx = backend();
        ctx.enable_accesskit();
        let mut a = app("First");
        let root = ViewportId::ROOT;
        a.run("file.options", json!({"units": "centimeters"})).unwrap();
        let cm = 72.0 / 2.54;
        a.run("para.tabs", json!({"set": [{"pos": 2.0 * cm}, {"pos": 5.0 * cm}]})).unwrap();
        a.run("ui.dialog", json!({"name": "tabs"})).unwrap();
        focus(root);
        frames(&ctx, &mut a, 4);
        let second = middle(root, "second stop", |n| n.label() == Some("Tab stop position: 2"));
        click(&ctx, &mut a, root, second);
        type_in(&ctx, &mut a, root, "1");
        focus(ViewportId::from_hash_of("another program"));
        frames(&ctx, &mut a, 3);
        focus(root);
        frames(&ctx, &mut a, 3);
        type_in(&ctx, &mut a, root, "2");
        click(&ctx, &mut a, root, button(root, "OK"));
        frames(&ctx, &mut a, 2);
        assert_eq!(prompt(&a), None, "the dialog is closed");
        let stops = a.session.doc.para_at(&a.session.sel.focus).unwrap().props.tabs.clone().unwrap_or_default();
        let at: Vec<f32> = stops.iter().map(|t| (t.pos / cm * 10.0).round() / 10.0).collect();
        assert_eq!(at, [2.0, 12.0]);
    }

    /// "Not sent" is for a text nobody is typing: not for a comment, nor a reply, whose window is behind another for a while.
    #[test]
    fn a_comment_being_typed_is_not_said_to_be_unsent_while_the_window_is_behind() {
        let says = |text: &str| {
            let nodes = NODES.with(|n| n.borrow().get(&ViewportId::ROOT).cloned()).expect("the window says what it has");
            nodes.iter().any(|(_, n)| [n.label(), n.value()].contains(&Some(text)))
        };
        let root = ViewportId::ROOT;
        for reply in [false, true] {
            let ctx = backend();
            ctx.enable_accesskit();
            let mut a = app("Some text here");
            a.run("select.all", json!({})).unwrap();
            let id = a.run("review.newComment", json!({"text": "First"})).unwrap()["id"].as_u64().unwrap() as u32;
            a.session.view.comments_pane = true;
            focus(root);
            if !reply {
                // Nobody is in the field: it is said.
                crate::panes::draft_for_test(&mut a, id, "Typed");
            }
            frames(&ctx, &mut a, 4);
            assert_eq!(says("Not sent"), !reply);
            if reply {
                click(&ctx, &mut a, root, button(root, "Reply"));
            } else {
                click(&ctx, &mut a, root, middle(root, "comment", |n| n.role() == egui::accesskit::Role::MultilineTextInput));
            }
            type_in(&ctx, &mut a, root, "Half");
            let draft = |a: &WordApp| if reply { crate::panes::reply_draft(a, id) } else { crate::panes::comment_draft(a, id) };
            assert!(draft(&a).is_some_and(|d| d.contains("Half")) && !says("Not sent"), "reply {reply}");
            focus(ViewportId::from_hash_of("another program"));
            frames(&ctx, &mut a, 3);
            assert!(draft(&a).is_some_and(|d| d.contains("Half")), "reply {reply}: it was sent");
            assert!(!says("Not sent"), "reply {reply}: it is still being typed");
        }
    }

    /// New Comment, by its shortcut, by the button of the pane and by the ribbon's: what is typed next is the comment.
    #[test]
    fn what_is_typed_after_new_comment_is_the_comment() {
        for way in ["shortcut", "shortcut and more", "pane", "ribbon"] {
            let ctx = backend();
            WIDTH.set(2560.0);
            ctx.enable_accesskit();
            let mut a = app("Some text here");
            focus(ViewportId::ROOT);
            a.session.view.comments_pane = way == "pane";
            a.run("ui.tab", json!({"tab": "Review"})).unwrap();
            a.canvas.want_focus = true;
            frames(&ctx, &mut a, 4);
            assert!(a.canvas.focused, "{way}: the page has the keyboard");
            let root = ViewportId::ROOT;
            match way {
                "shortcut" => strike(&ctx, &mut a, root, egui::Modifiers { alt: true, ..CTRL }, egui::Key::M),
                // Typed so fast that letters come in the same pass: they are nobody's, not the text's.
                "shortcut and more" => {
                    let modifiers = egui::Modifiers { alt: true, ..CTRL };
                    let key = egui::Event::Key { key: egui::Key::M, physical_key: None, pressed: true, repeat: false, modifiers };
                    EVENTS.with(|e| {
                        e.borrow_mut().entry(root).or_default().extend([key, egui::Event::Text("X".into()), egui::Event::Text("Y".into())])
                    });
                    frame(&ctx, &mut a);
                }
                "pane" => click(&ctx, &mut a, root, button(root, "New Comment")),
                // The large button has no name of its own: it is the one before Delete, in the same group.
                _ => click(&ctx, &mut a, root, button(root, "Delete Comment") - egui::vec2(66.0, 0.0)),
            }
            // From the very next pass on.
            type_in(&ctx, &mut a, root, "Check this");
            assert_eq!(text(&a), "Some text here", "{way}: it went into the text");
            let id = *a.session.doc.comments.keys().next().unwrap_or_else(|| panic!("{way}: no comment"));
            assert_eq!(crate::panes::comment_draft(&a, id).as_deref(), Some("Check this"), "{way}");
        }
    }

    /// A new comment in Focus, which has no panes: its field does not take the keyboard when the pane comes up, later on.
    #[test]
    fn a_new_comment_with_no_pane_does_not_take_the_keyboard_later() {
        let ctx = backend();
        let mut a = app("Some text here");
        focus(ViewportId::ROOT);
        a.run("view.focus", json!({"value": true})).unwrap();
        frames(&ctx, &mut a, 3);
        a.run("review.newComment", json!({"text": ""})).unwrap();
        frames(&ctx, &mut a, 3);
        a.run("view.focus", json!({"value": false})).unwrap();
        a.canvas.want_focus = true;
        frames(&ctx, &mut a, 4);
        type_in(&ctx, &mut a, ViewportId::ROOT, "!");
        assert!(text(&a).contains('!'), "{}", text(&a));
    }

    /// An agent's new comment takes the keyboard from nobody.
    #[test]
    fn a_comment_of_an_agent_leaves_the_keyboard_where_it_is() {
        let ctx = backend();
        let mut a = app("Some text here");
        focus(ViewportId::ROOT);
        a.canvas.want_focus = true;
        frames(&ctx, &mut a, 4);
        a.execute("review.newComment", json!({"text": ""})).unwrap();
        frames(&ctx, &mut a, 3);
        type_in(&ctx, &mut a, ViewportId::ROOT, "!");
        assert!(a.canvas.focused && text(&a).contains('!'), "{}", text(&a));
    }

    /// `Ctrl+N` on the Start screen: the new document is what shows, and what is typed goes to it.
    #[test]
    fn a_new_document_from_the_start_screen_is_shown_ready_to_type() {
        let ctx = backend();
        let mut a = WordApp::new(Session::new(localwriter_doc::Document::new()), Services::default());
        assert!(a.start_screen());
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 4);
        assert!(a.ui.backstage && !a.has_document());
        strike(&ctx, &mut a, ViewportId::ROOT, CTRL, egui::Key::N);
        frames(&ctx, &mut a, 2);
        type_in(&ctx, &mut a, ViewportId::ROOT, "Hello");
        assert!(a.has_document() && !a.ui.backstage, "the File page is still over the document");
        assert_eq!(text(&a), "Hello");
    }

    /// The first window closes, answered with Don't Save, and the other one takes its place on the screen: the keyboard is on
    /// its page, as it was before that window went behind.
    #[test]
    fn the_window_left_after_the_first_closes_can_be_typed_in() {
        let ctx = backend();
        let mut a = app("First");
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        a.run("file.new", json!({})).unwrap();
        a.canvas.want_focus = true;
        frames(&ctx, &mut a, 3);
        let child = a.active_viewport();
        focus(child);
        frames(&ctx, &mut a, 3);
        type_in(&ctx, &mut a, child, "Second");
        assert_eq!(text(&a), "Second");
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 3);
        assert_eq!(text(&a), "First");
        a.run("file.close", json!({})).unwrap();
        frames(&ctx, &mut a, 3);
        assert_eq!(prompt(&a), Some("saveChanges"));
        a.run("ui.saveChanges", json!({"answer": "dontSave"})).unwrap();
        frames(&ctx, &mut a, 3);
        assert_eq!((a.window_count(), a.active_viewport(), text(&a).as_str()), (1, ViewportId::ROOT, "Second"));
        type_in(&ctx, &mut a, ViewportId::ROOT, "!");
        assert_eq!(text(&a), "Second!", "nothing is typed until a click on the page");
    }

    /// Exit on the File page of one window, as the windows draw, with the other in the taskbar: the window that asks is the one
    /// that comes forward, and never the other over it.
    #[test]
    fn exit_brings_forward_the_window_that_asks() {
        // Two windows on one document: the second asks, and the first stays in the taskbar.
        let ctx = backend();
        ctx.enable_accesskit();
        let mut a = app("First");
        frames(&ctx, &mut a, 2);
        a.run("view.newWindow", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        focus(child);
        a.ui.backstage = true;
        frames(&ctx, &mut a, 3);
        minimize(&[ViewportId::ROOT], true);
        let exit = button(child, "Exit");
        COMMANDS.with(|c| c.borrow_mut().clear());
        click(&ctx, &mut a, child, exit);
        frames(&ctx, &mut a, 3);
        assert_eq!((prompt(&a), a.active_viewport()), (Some("saveChanges"), child));
        for command in [ViewportCommand::Minimized(false), ViewportCommand::Focus] {
            assert!(!sent(ViewportId::ROOT, &command), "{command:?}: the first window covers the question");
        }

        // The document to ask about is in the window that is in the taskbar.
        let ctx = backend();
        ctx.enable_accesskit();
        let mut a = app("First");
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        a.run("text.insert", json!({"text": "Second"})).unwrap();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 2);
        a.session.dirty = false;
        a.ui.backstage = true;
        frames(&ctx, &mut a, 3);
        minimize(&[child], true);
        let exit = button(ViewportId::ROOT, "Exit");
        COMMANDS.with(|c| c.borrow_mut().clear());
        click(&ctx, &mut a, ViewportId::ROOT, exit);
        frames(&ctx, &mut a, 3);
        assert_eq!((prompt(&a), text(&a).as_str()), (Some("saveChanges"), "Second"));
        assert!(sent(child, &ViewportCommand::Minimized(false)), "the question stays in the taskbar");
        assert!(!sent(ViewportId::ROOT, &ViewportCommand::Minimized(false)));

        // It is in the first window, in the taskbar too, and Exit in the second one.
        let ctx = backend();
        ctx.enable_accesskit();
        let mut a = app("First");
        a.run("text.insert", json!({"text": "Changed "})).unwrap();
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();
        assert_ne!(child, ViewportId::ROOT);
        focus(child);
        a.ui.backstage = true;
        frames(&ctx, &mut a, 3);
        minimize(&[ViewportId::ROOT], true);
        let exit = button(child, "Exit");
        COMMANDS.with(|c| c.borrow_mut().clear());
        click(&ctx, &mut a, child, exit);
        frames(&ctx, &mut a, 3);
        assert_eq!((prompt(&a), a.active_viewport()), (Some("saveChanges"), ViewportId::ROOT));
        assert!(sent(ViewportId::ROOT, &ViewportCommand::Minimized(false)), "the question stays in the taskbar");
        assert!(!sent(child, &ViewportCommand::Minimized(false)));
    }

    /// A window that was not drawn yet asks: it is not in the taskbar, and the first one, which is, stays there.
    #[test]
    fn a_window_not_drawn_yet_brings_no_other_back() {
        let ctx = backend();
        let mut a = app("First");
        frames(&ctx, &mut a, 2);
        a.run("view.newWindow", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        focus(a.active_viewport());
        minimize(&[ViewportId::ROOT], true);
        frames(&ctx, &mut a, 2);
        COMMANDS.with(|c| c.borrow_mut().clear());
        // In the same frame, as the windows draw: the new one has its viewport from the next.
        a.windows.showing = true;
        a.run("file.new", json!({})).unwrap();
        a.run("text.insert", json!({"text": "Second"})).unwrap();
        a.run("file.close", json!({})).unwrap();
        a.windows.showing = false;
        frames(&ctx, &mut a, 2);
        assert_eq!((prompt(&a), text(&a).as_str()), (Some("saveChanges"), "Second"));
        assert!(!sent(ViewportId::ROOT, &ViewportCommand::Minimized(false)));
    }

    /// Nothing to ask: the window goes, and none comes out of the taskbar.
    #[test]
    fn a_minimized_window_with_nothing_to_ask_closes_at_once() {
        let ctx = backend();
        let mut a = app("First");
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();
        minimize(&[ViewportId::ROOT, child], true);
        COMMANDS.with(|c| c.borrow_mut().clear());
        INFOS.with(|i| i.borrow_mut().entry(child).or_default().events.push(ViewportEvent::Close));
        hidden_frame(&ctx, &mut a);
        assert_eq!((a.window_count(), prompt(&a), text(&a).as_str()), (1, None, "First"));
        assert!(!sent(ViewportId::ROOT, &ViewportCommand::Minimized(false)));
        assert!(sent(ViewportId::ROOT, &ViewportCommand::RequestPaintWhileHidden), "nothing takes the window off the taskbar");
        frame(&ctx, &mut a);
        assert!(DRAWN.with(|d| !d.borrow().contains(&child)), "the closed window is still there");
    }

    /// A close that waits for a field ends with the window of the field: the close of the document is done, and the one of the
    /// app goes on.
    #[test]
    fn a_close_does_not_wait_for_a_window_that_is_gone() {
        for what in [Close::Document, Close::App] {
            let ctx = backend();
            let mut a = app("First");
            a.session.dirty = false;
            frames(&ctx, &mut a, 2);
            a.run("file.new", json!({})).unwrap();
            frames(&ctx, &mut a, 2);
            let document = a.session.document_id();
            a.begun.field = true;
            assert!(a.waits_for_a_field(what) && a.waits_to_close(), "{what:?}");
            // An agent's close, which asks nobody.
            a.session.close_document(document).unwrap();
            a.sync_document();
            frames(&ctx, &mut a, 2);
            assert_eq!(a.window_count(), 1, "{what:?}");
            assert!(!a.waits_to_close(), "{what:?}: it waits for good");
            assert_eq!(a.quit_requested, what == Close::App, "{what:?}");
            assert!(a.has_document() && text(&a) == "First", "{what:?}: the other document closed too");
        }
    }

    /// A request an agent's command makes for the document of another window is that window's:
    /// Print opens the Print page there when it draws, and the active window and document stay
    /// as they are, so the agent's next command works where it did.
    #[test]
    fn a_request_for_another_windows_document_is_handled_there() {
        let ctx = backend();
        let mut a = app("First");
        let first = a.session.document_id();
        let first_window = a.windows.shown();
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        let second = a.session.document_id();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();
        a.session.with_document(first, |s| s.run("file.print", &json!({}))).unwrap().unwrap();
        for req in std::mem::take(&mut a.session.ui_requests) {
            assert_eq!(req["document"], first);
            a.handle_request(&req);
        }
        assert_eq!((a.session.document_id(), a.active_viewport()), (second, child), "the active document stays");
        assert!(!a.ui.backstage);
        frames(&ctx, &mut a, 2);
        assert_eq!((a.session.document_id(), a.active_viewport()), (second, child));
        assert!(!a.ui.backstage, "the active window keeps its page");
        let other = a.windows.get(first_window).and_then(|w| w.ui.as_ref()).map(|w| (w.backstage, w.backstage_page.as_str()));
        assert_eq!(other, Some((true, "print")), "the Print page opened in the document's window");
    }

    /// Quitting from the Start screen's empty window asks about the documents other windows
    /// show (one an agent made and typed in).
    #[test]
    fn quitting_from_the_empty_window_asks_about_the_other_windows() {
        let ctx = backend();
        let mut a = WordApp::new(Session::new(localwriter_doc::Document::new()), Services::default());
        frames(&ctx, &mut a, 2);
        a.run("file.close", json!({})).unwrap();
        assert!(!a.has_document());
        let empty = a.windows.shown();
        let placeholder = a.session.document_id();
        let other = a.session.with_document(placeholder, |s| s.add_document(localwriter_doc::Document::new())).unwrap();
        a.session.with_document(other, |s| s.run("text.insert", &json!({"text": "Agent"}))).unwrap().unwrap();
        frames(&ctx, &mut a, 2);
        assert_eq!((a.window_count(), a.windows.shown()), (2, empty), "the agent's document has a window behind");
        assert!(!a.has_document());

        assert!(!a.quit());
        assert_eq!((a.session.document_id(), prompt(&a), text(&a).as_str()), (other, Some("saveChanges"), "Agent"));
        assert_ne!(a.windows.shown(), empty, "the document's own window asks");
        a.run("ui.saveChanges", json!({"answer": "dontSave"})).unwrap();
        assert!(a.quit_requested);
    }

    /// Mod+W in a window with no changes closes it; the keys typed after it in the same frame
    /// don't reach the window that comes forward.
    #[test]
    fn keys_after_closing_a_window_go_nowhere() {
        let ctx = backend();
        let mut a = app("First");
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        let child = a.active_viewport();
        focus(child);
        frames(&ctx, &mut a, 8);
        assert!(a.canvas.focused);
        let mac = cfg!(target_os = "macos");
        let modifiers = egui::Modifiers { ctrl: !mac, mac_cmd: mac, command: true, ..Default::default() };
        EVENTS.with(|e| {
            e.borrow_mut().entry(child).or_default().extend([
                egui::Event::Key { key: egui::Key::W, physical_key: None, pressed: true, repeat: false, modifiers },
                egui::Event::Text("x".into()),
            ])
        });
        frame(&ctx, &mut a);
        assert_eq!(a.window_count(), 1, "Mod+W closed the window");
        frames(&ctx, &mut a, 2);
        assert_eq!(text(&a), "First");
    }

    /// A window whose document closed without the windows following (an agent closed it) isn't
    /// drawn or made active; the next frame closes it.
    #[test]
    fn a_window_whose_document_closed_is_not_entered() {
        let ctx = backend();
        let mut a = app("First");
        let first = a.session.document_id();
        let first_window = a.windows.shown();
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        let (second, second_window) = (a.session.document_id(), a.windows.shown());
        frames(&ctx, &mut a, 2);
        a.session.close_document(first).unwrap();
        assert!(!a.enter_window(first_window));
        assert_eq!((a.windows.shown(), a.session.document_id()), (second_window, second));
        frames(&ctx, &mut a, 2);
        assert_eq!((a.window_count(), a.session.document_id()), (1, second));
    }

    /// A composition in one window shows and commits only there: the other window draws no
    /// composition and its document gets none of the text.
    #[test]
    fn a_composition_stays_in_its_window() {
        let ctx = backend();
        let mut a = app("A");
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        a.run("text.insert", json!({"text": "B"})).unwrap();
        let b = a.active_viewport();
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 8);
        assert_eq!(a.active_viewport(), ViewportId::ROOT);
        assert!(a.canvas.focused, "the page has the keyboard");
        EVENTS.with(|e| {
            e.borrow_mut()
                .entry(ViewportId::ROOT)
                .or_default()
                .push(egui::Event::Ime(egui::ImeEvent::Preedit { text: "にほん".into(), active_range_chars: None }))
        });
        frames(&ctx, &mut a, 2);
        assert_eq!(a.canvas.ime_preedit, "にほん");
        let other = a.windows.open.iter().find_map(|w| w.ui.as_ref());
        assert!(other.is_some_and(|w| w.canvas.ime_preedit.is_empty()), "the other window composes nothing");
        assert!(IME.with(|i| i.borrow().get(&ViewportId::ROOT).cloned().flatten()).is_some(), "the composing window places the candidate window");

        focus(b);
        frames(&ctx, &mut a, 2);
        assert!(a.canvas.ime_preedit.is_empty(), "the focused window has no composition");
        EVENTS.with(|e| e.borrow_mut().entry(ViewportId::ROOT).or_default().push(egui::Event::Ime(egui::ImeEvent::Commit("にほん".into()))));
        frames(&ctx, &mut a, 2);
        assert_eq!(text(&a), "B", "a commit in the other window doesn't land here");
    }

    /// Control-channel typing goes to the active window when it has a viewport of its own (the
    /// root's raw-input hook doesn't see that window's input), once.
    #[test]
    fn control_typing_reaches_the_active_window() {
        let ctx = backend();
        let mut a = app("First");
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        let child = a.active_viewport();
        focus(child);
        frames(&ctx, &mut a, 8);
        assert!(a.canvas.focused, "the new window's page has the keyboard");
        let (req, _reply) = crate::ControlRequest::new("ui.text", json!({"text": "Typed"}));
        assert!(matches!(crate::control::handle(&mut a, &ctx, &req), crate::control::Outcome::Done(_)));
        frames(&ctx, &mut a, 4);
        assert_eq!(text(&a), "Typed");
        assert!(a.synthetic.is_empty());
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 2);
        assert_eq!(text(&a), "First", "the other window got none of it");
    }

    /// `ui.screenshot` captures the active window: the capture is sized from its viewport and the
    /// command goes to that viewport. A capture still pending when another window comes forward
    /// fails with an error instead of capturing that window.
    #[test]
    fn screenshot_captures_the_active_window() {
        let ctx = backend();
        let mut a = app("First");
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        let child = a.active_viewport();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        INFOS.with(|i| i.borrow_mut().entry(child).or_default().inner_rect = Some(rect));
        focus(child);
        frames(&ctx, &mut a, 4);

        let (reply, replies) = std::sync::mpsc::channel();
        crate::control::admit_screenshot(&mut a, &ctx, None, reply);
        assert!(replies.try_recv().is_err(), "the capture is admitted");
        assert_eq!(a.shots.requests.iter().map(|s| (s.viewport, s.expected)).collect::<Vec<_>>(), [(child, [800, 600])]);
        a.shots.requests.iter_mut().for_each(|s| s.ready_at = 0.0);
        COMMANDS.with(|c| c.borrow_mut().clear());
        frames(&ctx, &mut a, 4);
        let shot_to =
            |id: ViewportId| COMMANDS.with(|c| c.borrow().get(&id).is_some_and(|v| v.iter().any(|c| matches!(c, ViewportCommand::Screenshot(_)))));
        assert!(shot_to(child), "the active window is captured");
        assert!(!shot_to(ViewportId::ROOT), "the first window is not");

        let (reply, later) = std::sync::mpsc::channel();
        crate::control::admit_screenshot(&mut a, &ctx, None, reply);
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 2);
        for r in [replies, later] {
            let v = r.try_recv().expect("the capture was answered");
            assert_eq!(v["ok"], false);
            assert!(v["error"].as_str().is_some_and(|e| e.contains("another window")), "{v}");
        }
        assert!(a.shots.requests.is_empty());
    }

    /// Quitting with two documents of unsaved changes asks about each in its window, the window
    /// coming to the front; Cancel keeps both.
    #[test]
    fn quitting_asks_about_each_document_in_its_window() {
        let ctx = backend();
        let mut a = app("One");
        let one = a.session.document_id();
        frames(&ctx, &mut a, 2);
        a.run("file.new", json!({})).unwrap();
        a.run("text.insert", json!({"text": "Two"})).unwrap();
        let two = a.session.document_id();
        let child = a.active_viewport();
        frames(&ctx, &mut a, 2);

        assert!(!a.quit());
        assert_eq!((a.session.document_id(), prompt(&a)), (two, Some("saveChanges")), "the active window asks first");
        a.run("ui.saveChanges", json!({"answer": "cancel"})).unwrap();
        assert!(!a.quit_requested);
        assert_eq!((a.window_count(), a.session.documents().len()), (2, 2), "Cancel keeps both");

        assert!(!a.quit());
        a.run("ui.saveChanges", json!({"answer": "dontSave"})).unwrap();
        assert_eq!((a.session.document_id(), prompt(&a)), (one, Some("saveChanges")), "then the other window asks");
        assert_eq!(a.window_count(), 1);
        COMMANDS.with(|c| c.borrow_mut().clear());
        frame(&ctx, &mut a);
        assert!(sent(ViewportId::ROOT, &ViewportCommand::Focus), "its window comes to the front");
        assert!(!DRAWN.with(|d| d.borrow().contains(&child)));
        a.run("ui.saveChanges", json!({"answer": "dontSave"})).unwrap();
        assert!(a.quit_requested);
    }

    fn window_labels(a: &WordApp) -> Vec<String> {
        let mut l: Vec<String> = a.switch_windows_entries().into_iter().map(|(_, label, _)| label).collect();
        l.sort();
        l
    }

    /// View › New Window opens a second window on the document, titled `Name:1` / `Name:2`. Text
    /// typed in one shows in the other; each keeps its own caret and zoom. Typing in a window
    /// whose caret was in text the other window deleted lands at the end of what is left, and
    /// Undo in that window undoes its own typing, then the other window's delete.
    #[test]
    fn new_window_shows_the_document_twice_each_with_its_own_caret_and_zoom() {
        let ctx = backend();
        let mut a = app("Hello world");
        let doc = a.session.document_id();
        frames(&ctx, &mut a, 2);
        a.run("view.newWindow", json!({})).unwrap();
        assert_eq!((a.window_count(), a.session.document_id()), (2, doc));
        frames(&ctx, &mut a, 3);
        let b = a.active_viewport();
        assert_ne!(b, ViewportId::ROOT);
        assert_eq!(window_labels(&a), ["Document1:1 •", "Document1:2 •"]);
        assert_eq!(a.window_title(), super::title("Document1:2", true));

        a.run("view.zoom", json!({"value": 150})).unwrap();
        a.run("text.insert", json!({"text": "!"})).unwrap();
        focus(ViewportId::ROOT);
        frames(&ctx, &mut a, 2);
        assert_eq!(a.active_viewport(), ViewportId::ROOT);
        assert_eq!(text(&a), "Hello world!", "the edit shows in the other window");
        assert_eq!((a.session.view.zoom, a.session.sel.focus.off), (1.0, 11), "window A keeps its zoom and caret");

        a.run("select.text", json!({"text": " world!"})).unwrap();
        a.run("text.delete", json!({})).unwrap();
        focus(b);
        frames(&ctx, &mut a, 2);
        assert_eq!(a.active_viewport(), b);
        assert!((a.session.view.zoom - 1.5).abs() < 1e-6, "window B keeps its zoom");
        a.run("text.insert", json!({"text": "?"})).unwrap();
        assert_eq!(text(&a), "Hello?", "B's caret was clamped into what is left");
        a.run("edit.undo", json!({})).unwrap();
        assert_eq!(text(&a), "Hello");
        a.run("edit.undo", json!({})).unwrap();
        assert_eq!(text(&a), "Hello world!", "Undo in B undoes A's delete");
        frames(&ctx, &mut a, 2);
        assert_eq!(a.session.documents().len(), 1);
    }

    /// Closing one of two windows on a document asks nothing, even with unsaved changes, and the
    /// other window goes back to the plain name; closing the last one asks. Quitting with a
    /// document in two windows asks once.
    #[test]
    fn closing_one_of_two_windows_on_a_document_asks_nothing() {
        let ctx = backend();
        let mut a = app("Kept");
        let doc = a.session.document_id();
        frames(&ctx, &mut a, 2);
        a.run("view.newWindow", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        let child = a.active_viewport();
        INFOS.with(|i| i.borrow_mut().entry(child).or_default().events.push(ViewportEvent::Close));
        frame(&ctx, &mut a);
        assert_eq!(prompt(&a), None, "no prompt while another window shows the document");
        assert_eq!((a.window_count(), a.session.document_id(), text(&a).as_str()), (1, doc, "Kept"));
        assert!(a.session.dirty);
        frames(&ctx, &mut a, 2);
        assert_eq!(a.window_title(), super::title("Document1", true));
        a.run("file.close", json!({})).unwrap();
        assert_eq!(prompt(&a), Some("saveChanges"), "the last window asks");
        a.run("ui.saveChanges", json!({"answer": "cancel"})).unwrap();

        a.run("view.newWindow", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        assert_eq!(a.window_count(), 2);
        assert!(!a.quit());
        assert_eq!(prompt(&a), Some("saveChanges"));
        a.run("ui.saveChanges", json!({"answer": "dontSave"})).unwrap();
        assert!(a.quit_requested, "one prompt for the document");
    }

    /// Two windows, the second (focused) on an untouched blank document: an app whose host
    /// answers file dialogs only when the test does, plus the dialog's answer channel.
    fn blank_beside_a_document() -> (egui::Context, WordApp, Shown, u64) {
        let shown: Shown = std::rc::Rc::default();
        let log = shown.clone();
        let services = Services {
            file_dialog: Some(Box::new(move |_| {
                let (tx, rx) = std::sync::mpsc::channel();
                log.borrow_mut().push(tx);
                rx
            })),
            ..Default::default()
        };
        let ctx = backend();
        let mut a = WordApp::new(Session::new(localwriter_doc::Document::new()), services);
        frames(&ctx, &mut a, 2);
        a.run("file.open", json!({"path": docx_on_disk("first", "First").to_string_lossy()})).unwrap();
        a.run("file.new", json!({})).unwrap();
        frames(&ctx, &mut a, 2);
        assert!(a.window_count() == 2 && a.session.is_untouched_blank());
        let blank = a.windows.shown();
        (ctx, a, shown, blank)
    }

    type Shown = std::rc::Rc<RefCell<Vec<std::sync::mpsc::Sender<crate::file_dialogs::FileDialogAnswer>>>>;

    /// Each way of opening a file replaces an untouched blank document in its own window, even
    /// when the file arrives while another window draws: File › Open, ⌘O and the File page's
    /// Browse (an asynchronous dialog), the File page's and Start screen's recent list, and
    /// Finder (between frames, in the focused window).
    #[test]
    fn every_open_replaces_an_untouched_blank_document_in_its_window() {
        let second = docx_on_disk("second", "Second");
        let path = second.to_string_lossy().to_string();
        let opens: [(&str, fn(&mut WordApp, &egui::Context, &Shown, &str)); 3] = [
            ("dialog", |a, ctx, shown, path| {
                a.run("ui.backstage", json!({"value": true, "page": "open"})).unwrap();
                a.run("ui.openFileDialog", json!({})).unwrap();
                frames(ctx, a, 2);
                let tx = shown.borrow_mut().pop().unwrap();
                tx.send(Ok(vec![path.to_string()])).unwrap();
                frames(ctx, a, 3);
            }),
            ("recent", |a, ctx, _, path| {
                crate::backstage::open_recent(a, path).unwrap();
                frames(ctx, a, 2);
            }),
            ("finder", |a, ctx, _, path| {
                a.open_file(path, None).unwrap();
                frames(ctx, a, 2);
            }),
        ];
        for (how, open) in opens {
            let (ctx, mut a, shown, blank) = blank_beside_a_document();
            open(&mut a, &ctx, &shown, &path);
            assert_eq!(a.window_count(), 2, "{how}: no third window");
            assert!(a.enter_window(blank), "{how}: the blank document's window is still open");
            assert_eq!(text(&a), "Second", "{how}: it shows the opened file");
        }
        std::fs::remove_dir_all(second.parent().unwrap()).ok();
    }
}
