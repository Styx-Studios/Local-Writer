//! A start of the app's own, after every one of [`Launch`] failed and before the person is told.

use super::{
    launch::{Creator, Failure, LastAttempt, Launch, ending, exit_code},
    notice::names,
};
use eframe::{AppCreator, Error, NativeOptions};
use std::process::ExitCode;

/// What the app's own start gets from [`Launch`] ([`Launch::last_start`]).
#[non_exhaustive]
pub struct LastStart<'app> {
    /// What each start of [`Launch`] had and its error, in English, for the app's log.
    pub error: String,
    /// Whether the copy of the app that tried the OpenGL driver ([`Launch::probe_opengl`]) did not survive
    /// it. Loading that driver here would end the app with nothing said: don't, by any way.
    pub opengl_refused: bool,
    /// Creates the app: the creator given to `run`, which no start got to use.
    pub creator: AppCreator<'app>,
}

/// [`LastStart`] in the hands of the app, and what the person knows that start by.
pub(super) struct Last<'app> {
    pub name: String,
    pub open: Box<dyn FnOnce(LastStart<'app>) -> Option<eframe::Result> + 'app>,
}

impl Launch {
    /// Gives the app a start of its own when no start of this crate found graphics to draw with, before
    /// the person is told: eframe's other renderer, or a copy of the app that draws on the processor.
    ///
    /// ```no_run
    /// # fn without_wgpu(creator: eframe::AppCreator<'_>) -> eframe::Result { unimplemented!() }
    /// # fn app(options: eframe::NativeOptions, creator: eframe::AppCreator<'_>) -> eframe::Result {
    /// craft_platform::graphics::Launch::new("Local App")
    ///     .last_start("OpenGL without wgpu", |last| {
    ///         log::warn!("wgpu found no graphics: {}", last.error);
    ///         (!last.opengl_refused).then(|| without_wgpu(last.creator))
    ///     })
    ///     .run(options, creator)
    /// # }
    /// ```
    ///
    /// `name` is what the message and the record call it, in English, as they do the backends. What `open`
    /// returns is what [`Self::run`] does:
    ///
    /// - `Some(Ok(()))`: a window opened, and closed by now, or another process has it. Nobody is told
    ///   anything.
    /// - `Some(Err(_))`: with the app not created yet, the person is told of the starts of this crate and
    ///   of this one; an error of an app that was created comes back unsaid, as from any other start.
    /// - `None`: there was nothing to try. The person is told as if there were no such start.
    ///
    /// It runs at most once, on any system, and in the same cases in which the person would be told, but
    /// one: whoever chose with `WGPU_BACKEND` gets nothing else. The options of that window are the app's to
    /// make, `window_builder` included, and `run_and_return` stays on in them.
    pub fn last_start<'app>(
        self,
        name: impl Into<String>,
        open: impl FnOnce(LastStart<'app>) -> Option<eframe::Result> + 'app,
    ) -> LaunchWithLastStart<'app> {
        LaunchWithLastStart { launch: self, last: Last { name: name.into(), open: Box::new(open) } }
    }
}

/// A [`Launch`] with a last start of the app's own ([`Launch::last_start`]).
#[must_use = "`run` opens the window"]
pub struct LaunchWithLastStart<'app> {
    launch: Launch,
    last: Last<'app>,
}

impl<'app> LaunchWithLastStart<'app> {
    /// [`Launch::run`], with the app's own start after the others.
    pub fn run(self, options: NativeOptions, creator: AppCreator<'app>) -> eframe::Result {
        self.launch.run_here(options, creator, Some(self.last)).0
    }

    /// [`Launch::run_to_exit_code`], with the app's own start after the others.
    pub fn run_to_exit_code(self, options: NativeOptions, creator: AppCreator<'app>) -> ExitCode {
        let (result, told) = self.launch.run_here(options, creator, Some(self.last));
        exit_code(&result, told, &mut std::io::stderr())
    }
}

/// Lets the app try, after the starts that ended with `result` and `failure`. Returns what [`Launch`]
/// goes on with in their place.
pub(super) fn run<'app>(
    Last { name, open }: Last<'app>,
    result: eframe::Result,
    mut failure: Failure,
    opengl_refused: bool,
    creator: &Creator<'app>,
) -> (eframe::Result, Option<Failure>) {
    let record = &creator.record;
    let error = failure.attempts.iter().map(|attempt| format!("{}: {}", names(attempt.backends), attempt.error)).collect::<Vec<_>>().join("; ");
    record.line(&format!("Last start, the app's own: {name}"));
    let Some(last) = open(LastStart { error, opengl_refused, creator: creator.for_a_start() }) else {
        record.line("The app had nothing to try");
        return (result, Some(failure));
    };
    match last {
        Ok(()) => (Ok(()), None),
        Err(error) if creator.is_waiting() => {
            record.line(&match &error {
                Error::AppCreation(_) => "The last start failed with an error of the app".into(),
                error => format!("The last start failed: {error}"),
            });
            log::error!("graphics: the window did not open with {name} either: {error}");
            failure.last = Some(LastAttempt { name, error: error.to_string() });
            (Err(error), Some(failure))
        }
        Err(error) => {
            record.line(&ending(&error));
            (Err(error), None)
        }
    }
}
