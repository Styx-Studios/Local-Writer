//! Reading an installed dictionary, once per language however many threads ask for it.
//!
//! A big dictionary (`pt_BR` is 5 MB) takes long enough to read for the window to stop answering.
//! A program with a window turns on [`load_in_background`], and what draws the text asks through
//! [`without_waiting`]: the dictionary is then read on a thread of its own, the text shows
//! without marks meanwhile, and the program is told when it can draw it again. Everything else (a
//! command, the CLI) waits for the dictionary, so its answer is always the whole one. The search
//! for the files installed goes the same way, under a name of its own.

use std::cell::Cell;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

struct State {
    /// The dictionaries being read now.
    reading: Vec<&'static str>,
    /// Counts the changes of the search path: what was read from an older one isn't kept.
    path: u64,
}

static STATE: Mutex<State> = Mutex::new(State { reading: Vec::new(), path: 0 });
static DONE: Condvar = Condvar::new();
static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

thread_local! {
    static NO_WAITING: Cell<bool> = const { Cell::new(false) };
}

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// From now on [`without_waiting`] reads dictionaries on a thread of their own; `wake` is called
/// from it when one is ready and the text should be drawn again. The first call counts.
pub fn load_in_background(wake: impl Fn() + Send + Sync + 'static) {
    if WAKE.set(Box::new(wake)).is_err() {
        log::debug!("dictionaries already load in the background");
    }
}

/// Run `f` without waiting for a dictionary that isn't read yet: its language has no marks until
/// it is ([`load_in_background`]).
pub fn without_waiting<R>(f: impl FnOnce() -> R) -> R {
    struct Back(bool);
    impl Drop for Back {
        fn drop(&mut self) {
            NO_WAITING.set(self.0);
        }
    }
    let _back = Back(NO_WAITING.replace(true));
    f()
}

/// The search path changed: what is being read now is read again.
pub(crate) fn path_changed() {
    state().path += 1;
}

/// Takes a name off the list however the reading ends, so nobody waits for it forever.
struct Reading(&'static str);
impl Drop for Reading {
    fn drop(&mut self) {
        state().reading.retain(|n| *n != self.0);
        DONE.notify_all();
    }
}

/// The dictionary `name`: the one `kept`, or read with `read` and given to `keep` (which hands
/// back the one in place, an installed one included).
pub(crate) fn dictionary<T: Default + Send + Sync + 'static>(
    name: &'static str,
    kept: impl Fn() -> Option<Arc<T>>,
    read: impl Fn() -> T + Send + 'static,
    keep: impl Fn(Arc<T>) -> Arc<T> + Send + 'static,
) -> Arc<T> {
    loop {
        if let Some(d) = kept() {
            return d;
        }
        let background = NO_WAITING.get().then(|| WAKE.get()).flatten();
        let mut st = state();
        if st.reading.contains(&name) {
            if background.is_some() {
                return Arc::default();
            }
            drop(DONE.wait(st).unwrap_or_else(PoisonError::into_inner));
            continue;
        }
        // Kept between the look above and the lock.
        if let Some(d) = kept() {
            return d;
        }
        st.reading.push(name);
        drop(st);
        let reading = Reading(name);
        let work = move || {
            let _reading = reading;
            loop {
                let path = state().path;
                let d = Arc::new(read());
                let st = state();
                if st.path == path {
                    return keep(d);
                }
            }
        };
        let Some(wake) = background else { return work() };
        let started = std::thread::Builder::new().name(format!("dictionary {name}")).spawn(move || {
            work();
            crate::dictionaries_changed();
            wake();
        });
        if let Err(e) = started {
            // `work` went with the failed thread, and its claim with it: the next look tries again.
            log::warn!("dictionary {name}: {e}");
        }
        return Arc::default();
    }
}
