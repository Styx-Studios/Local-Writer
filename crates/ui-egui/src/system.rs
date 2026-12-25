//! The way to the system of the person at the window that the app does not get from its host
//! ([`crate::Services`]): the updater's network and folders, the AI connections with their keys, and
//! the speech program.
//!
//! An app is made without it ([`WordApp::new`]), and only the start of the desktop app turns it on
//! ([`WordApp::use_system`]): an app made by a test finds nothing and changes nothing.
//! `system_tests.rs` holds the sources to it.

use craft_update::updater::Updater;

use crate::WordApp;

impl WordApp {
    /// Gives the app the person's updates, AI connections and voice. Called by the start of the
    /// desktop app, and by no test.
    pub fn use_system(&mut self) {
        self.updates_rt.updater = updater();
        self.updates_rt.startup_check = true;
        self.ai.use_user_store();
        self.session.read_aloud.backend = localwriter_engine::speech::Backend::from_env();
    }
}

/// The updater of the desktop app: the network, and the app's folder of downloads with its
/// `window.lock`.
fn updater() -> Updater {
    Updater::new(&craft_update::suite::LOCALWRITER, env!("CARGO_PKG_VERSION"))
}
