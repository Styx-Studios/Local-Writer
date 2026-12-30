//! The app's own start: when it is made, with what, and what becomes of its outcome. eframe and that start are
//! scripts here: no window opens.

use super::{
    last_start::{Last, LastStart},
    launch::{Build, Launch, TryOpenGl, configured},
    launch_tests::{Blank, GPU, LINUX_BUILD, WARP, WINDOWS, WINDOWS_BUILD, graphics_error},
    opengl::Answer,
    record_tests::Folder,
    *,
};
use eframe::{AppCreator, CreationContext, Error, egui, egui::ViewportBuilder};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const X86: Platform = Platform::Windows { dx12_graphics: false };
const NAME: &str = "OpenGL without wgpu";

/// What a start does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    NoGraphics,
    NoWindowSystem,
    Runs,
    DiesLater,
}

/// What the app's own start does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Own {
    Does(Step),
    /// It has nothing to try.
    Declines,
    /// Another process opens the window: this one never creates the app.
    LeavesItToAnother,
}

struct Run {
    result: eframe::Result,
    /// How many times the app's own start was made, and what it was given: the errors, and whether OpenGL is out.
    own: Vec<(String, bool)>,
    created: usize,
    /// The body of each message, and whether the caller was told there was one.
    said: Vec<String>,
    told: bool,
    record: String,
}

fn create(creator: AppCreator<'_>) -> eframe::Result {
    creator(&CreationContext::_new_kittest(egui::Context::default())).map(drop).map_err(Error::AppCreation)
}

fn play(step: Step, creator: AppCreator<'_>, error: &str) -> eframe::Result {
    match step {
        Step::NoGraphics => Err(graphics_error(error)),
        Step::NoWindowSystem => Err(Error::UnsupportedConfiguration("no window system".into())),
        Step::Runs => create(creator),
        Step::DiesLater => create(creator).and_then(|()| Err(graphics_error("lost while running"))),
    }
}

/// An app on `platform`, where the DirectX 12 probe finds a GPU and WARP and the OpenGL driver gives `answer`; the
/// starts go as in `script`, and then the app's `own`, if it has one.
fn run(platform: Platform, asked: Option<Backends>, answer: Option<Answer>, script: &[Step], own: Option<Own>) -> Run {
    let enabled = if platform == Platform::Other { LINUX_BUILD } else { WINDOWS_BUILD };
    let (folder, created, given) = (Folder::new(), Rc::new(Cell::new(0)), Rc::new(RefCell::new(Vec::new())));
    let (count, log) = (Rc::clone(&created), Rc::clone(&given));
    let last = own.map(|own| Last {
        name: NAME.into(),
        open: Box::new(move |last: LastStart<'_>| {
            log.borrow_mut().push((last.error, last.opengl_refused));
            match own {
                Own::Does(step) => Some(play(step, last.creator, "no luck either")),
                Own::Declines => None,
                Own::LeavesItToAnother => Some(Ok(())),
            }
        }),
    });
    let try_opengl = answer.map(|answer| Box::new(move || answer) as TryOpenGl);
    let mut options = NativeOptions { viewport: ViewportBuilder::default().with_title("Test App"), ..Default::default() };
    if let (WgpuSetup::CreateNew(create), Some(asked)) = (&mut options.wgpu_options.wgpu_setup, asked) {
        create.instance_descriptor.backends = asked;
    }
    let (mut steps, mut said) = (script.iter(), Vec::new());
    let (result, told) = Launch::new("test-app").record_in(folder.file()).run_with(
        options,
        Box::new(move |_| {
            count.set(count.get() + 1);
            Ok(Box::new(Blank))
        }),
        Build { enabled, try_opengl, last },
        |options, _| configured(options, platform, enabled, asked, None, |_| vec![GPU, WARP]),
        |_, _, creator| play(*steps.next().expect("a start that was not expected"), creator, "no luck"),
        |_, body| said.push(body.to_owned()),
    );
    assert_eq!(steps.next(), None, "a start was not made");
    let record = std::fs::read_to_string(folder.file()).expect("the record");
    let own = given.borrow().clone();
    Run { result, own, created: created.get(), said, told, record }
}

const FAILED: [Step; 2] = [Step::NoGraphics, Step::NoGraphics];
const ENDED: Answer = Answer::Ended(Some(1));

#[test]
fn it_comes_after_the_others_failed_and_nobody_is_told_when_it_opens() {
    let run = run(WINDOWS, None, None, &FAILED, Some(Own::Does(Step::Runs)));
    assert!(run.result.is_ok(), "{:?}", run.result);
    assert_eq!((run.created, run.said.as_slice(), run.told), (1, &[][..], false));
    let error = "DirectX 12: Adapter selection failed: no luck; OpenGL: Adapter selection failed: no luck";
    assert_eq!(run.own, [(error.to_owned(), false)]);
    let end = "\nStart 2 failed: Adapter selection failed: no luck\nLast start, the app's own: OpenGL without wgpu\nThe window opened\n";
    assert!(run.record.ends_with(end), "{}", run.record);
}

/// A copy of the app that draws on the processor, say.
#[test]
fn a_window_another_process_opens_is_a_window_that_opened() {
    let run = run(WINDOWS, None, None, &FAILED, Some(Own::LeavesItToAnother));
    assert!(run.result.is_ok(), "{:?}", run.result);
    assert_eq!((run.own.len(), run.created, run.said.len(), run.told), (1, 0, 0, false));
}

#[test]
fn when_it_fails_too_the_person_is_told_of_both() {
    for (step, error) in [
        (Step::NoGraphics, "WGPU error: Adapter selection failed: no luck either"),
        // No other kind of error went unsaid either: the window never opened.
        (Step::NoWindowSystem, "unsupported configuration: no window system"),
    ] {
        let run = run(WINDOWS, None, None, &FAILED, Some(Own::Does(step)));
        assert!(run.result.is_err_and(|returned| returned.to_string() == error), "its error is the one returned");
        assert_eq!((run.own.len(), run.created, run.said.len(), run.told), (1, 0, 1, true));
        let tried = "\
What was tried:
- DirectX 12: Adapter selection failed: no luck
- OpenGL: Adapter selection failed: no luck
- OpenGL without wgpu: ";
        assert!(run.said[0].contains(&format!("{tried}{error}\n\nUpdating the video driver")), "{}", run.said[0]);
        assert!(run.record.ends_with(&format!("\nLast start, the app's own: {NAME}\nThe last start failed: {error}\n")), "{}", run.record);
    }
}

#[test]
fn an_app_with_nothing_to_try_is_as_one_with_no_last_start() {
    let without = run(WINDOWS, None, None, &FAILED, None);
    let declined = run(WINDOWS, None, None, &FAILED, Some(Own::Declines));
    assert_eq!((declined.own.len(), declined.created, declined.told), (1, 0, true));
    // But for the last line, where each has its own record.
    let message = |run: &Run| run.said.iter().filter_map(|body| Some(body.rsplit_once('\n')?.0.to_owned())).collect::<Vec<_>>();
    assert_eq!((message(&declined).len(), message(&declined)), (1, message(&without)));
    assert_eq!(declined.result.map_err(|e| e.to_string()), without.result.map_err(|e| e.to_string()));
    assert!(declined.record.ends_with("\nThe app had nothing to try\n"), "{}", declined.record);
}

/// As from any other start: the app was there to say it.
#[test]
fn an_error_after_the_app_was_created_comes_back_unsaid() {
    let run = run(WINDOWS, None, None, &FAILED, Some(Own::Does(Step::DiesLater)));
    assert!(run.result.is_err_and(|e| e.to_string().contains("lost while running")));
    assert_eq!((run.own.len(), run.created, run.said.len(), run.told), (1, 1, 0, false));
    assert!(run.record.ends_with("\nEnded with an error: WGPU error: Adapter selection failed: lost while running\n"), "{}", run.record);
}

#[test]
fn it_is_not_made_unless_the_person_would_be_told() {
    for script in [
        &[Step::Runs][..],
        &[Step::NoGraphics, Step::Runs],
        &[Step::NoWindowSystem],
        &[Step::NoGraphics, Step::NoWindowSystem],
        &[Step::DiesLater],
        &[Step::NoGraphics, Step::DiesLater],
    ] {
        let run = run(WINDOWS, None, None, script, Some(Own::Does(Step::Runs)));
        assert_eq!((run.own.len(), run.said.len()), (0, 0), "{script:?}");
        assert!(!run.record.contains("Last start"), "{script:?}: {}", run.record);
    }
}

/// The message says that nothing else was tried.
#[test]
fn whoever_chose_with_wgpu_backend_gets_nothing_else() {
    for (platform, asked) in [(WINDOWS, Backends::GL), (WINDOWS, Backends::DX12), (Platform::Other, Backends::GL)] {
        let run = run(platform, Some(asked), None, &[Step::NoGraphics], Some(Own::Does(Step::Runs)));
        assert_eq!((run.own.len(), run.created, run.said.len()), (0, 0, 1), "{platform:?} {asked:?}");
        assert!(run.said[0].contains("the chosen graphics could not draw its window"), "{}", run.said[0]);
    }
}

#[test]
fn it_is_made_on_the_other_systems_too() {
    let run = run(Platform::Other, None, None, &[Step::NoGraphics], Some(Own::Does(Step::Runs)));
    assert!(run.result.is_ok());
    assert_eq!(run.own, [("Vulkan, OpenGL: Adapter selection failed: no luck".to_owned(), false)]);
}

/// The driver that ended the copy would end the app, whoever loads it.
#[test]
fn it_knows_that_the_opengl_driver_does_not_load() {
    let loads = Answer::Loads { adapter: true };
    for (platform, answer, script, refused, tried_first) in [
        (WINDOWS, ENDED, &[Step::NoGraphics][..], true, "DirectX 12"),
        (WINDOWS, loads.clone(), &FAILED, false, "DirectX 12"),
        // A 32-bit build has no start left to make.
        (X86, ENDED, &[], true, "OpenGL"),
        (X86, loads, &[Step::NoGraphics], false, "OpenGL"),
    ] {
        let run = run(platform, None, Some(answer), script, Some(Own::Declines));
        let own = run.own.first().expect("the app's own start");
        assert_eq!((run.own.len(), own.1), (1, refused), "{platform:?}");
        assert!(own.0.starts_with(&format!("{tried_first}: ")), "{}", own.0);
    }
}

/// What the app says of its own may name the person's files.
#[test]
fn an_error_of_the_app_is_told_and_only_its_kind_is_recorded() {
    let folder = Folder::new();
    let mut said = Vec::new();
    let last = Last { name: NAME.into(), open: Box::new(|_| Some(Err(Error::AppCreation("C:/Users/someone/secret".into())))) };
    let (_, told) = Launch::new("test-app").record_in(folder.file()).run_with(
        NativeOptions::default(),
        Box::new(|_| Ok(Box::new(Blank))),
        Build { enabled: WINDOWS_BUILD, try_opengl: None, last: Some(last) },
        |options, _| configured(options, WINDOWS, WINDOWS_BUILD, None, None, |_| vec![GPU]),
        |_, _, _| Err(graphics_error("no luck")),
        |_, body| said.push(body.to_owned()),
    );
    assert!(told && said[0].contains("secret"), "{said:?}");
    let record = std::fs::read_to_string(folder.file()).expect("the record");
    assert!(record.ends_with("\nThe last start failed with an error of the app\n") && !record.contains("secret"), "{record}");
}
