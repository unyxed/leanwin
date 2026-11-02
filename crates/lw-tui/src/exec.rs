//! Turns a [`Cmd`] into a call on the backend and the [`Reply`] that comes back.
//!
//! Why it exists: the real terminal loop runs each command on its own thread, and the test
//! [`Driver`] runs them inline; both must do exactly the same thing, so the translation lives
//! here once.

use std::sync::atomic::AtomicBool;

use crate::app::{App, Cmd, Msg, Reply};
use crate::backend::Backend;

/// Runs one command and hands every reply to `sink` (progress first, then the final answer).
/// `Quit` and `Cancel` are handled by the caller, not here.
pub fn execute(backend: &dyn Backend, cmd: Cmd, cancel: &AtomicBool, sink: &mut dyn FnMut(Reply)) {
    match cmd {
        Cmd::LoadOverview => sink(Reply::Overview(backend.overview())),
        Cmd::Scan => sink(Reply::Scan(backend.scan())),
        Cmd::Found => sink(Reply::Found(backend.found())),
        Cmd::PlanDelete(path) => sink(Reply::DeletePlan(backend.plan_delete(&path))),
        Cmd::Plan(ids) => sink(Reply::Plan(backend.plan(&ids))),
        Cmd::PlanFound(paths) => sink(Reply::PlanFound(backend.plan_found(&paths))),
        Cmd::Run(job) => {
            let mut progress = Vec::new();
            let result = backend.run(job, &mut |p| progress.push(p.clone()), cancel);
            // Progress is forwarded as it comes in the real loop (see term.rs); here the engine
            // call has finished, so the steps are replayed in order before the final answer.
            for p in progress {
                sink(Reply::Progress(p));
            }
            sink(Reply::RunDone(result));
        }
        Cmd::LoadLibrary => sink(Reply::Library(backend.library())),
        Cmd::Restore { session, items } => {
            sink(Reply::Restored(backend.restore(&session, &items)));
        }
        Cmd::Purge(scope) => sink(Reply::Purged(backend.purge(scope))),
        Cmd::Free(items) => sink(Reply::Purged(backend.free(&items))),
        Cmd::Change(change) => sink(Reply::Changed(backend.change(change))),
        Cmd::LoadSystem => sink(Reply::System(backend.system())),
        Cmd::StartSystem(action) => {
            sink(Reply::SystemStarted(backend.start_system_cleanup(action)));
        }
        Cmd::Analyze(path) => {
            let mut progress = Vec::new();
            let result = backend.analyze(&path, &mut |p| progress.push(p.clone()), cancel);
            for p in progress {
                sink(Reply::AnalyzeProgress(p));
            }
            sink(Reply::Analyzed(result));
        }
        Cmd::Cancel | Cmd::Quit => {}
    }
}

/// Runs the app against a backend with every command done inline: for tests and for scripted
/// walk-throughs. Not used by the real terminal loop.
pub struct Driver<'a> {
    /// The app being driven.
    pub app: App,
    backend: &'a dyn Backend,
    cancel: AtomicBool,
}

impl<'a> Driver<'a> {
    /// Starts the app and lets the first loads finish.
    pub fn start(mut app: App, backend: &'a dyn Backend) -> Driver<'a> {
        let cmds = app.start();
        let mut driver = Driver {
            app,
            backend,
            cancel: AtomicBool::new(false),
        };
        driver.run_all(cmds);
        driver
    }

    /// Sends one message and settles every command it causes.
    pub fn send(&mut self, msg: Msg) {
        let cmds = self.app.update(msg);
        self.run_all(cmds);
    }

    fn run_all(&mut self, cmds: Vec<Cmd>) {
        let mut queue = cmds;
        while !queue.is_empty() {
            let mut replies = Vec::new();
            for cmd in queue.drain(..) {
                execute(self.backend, cmd, &self.cancel, &mut |r| replies.push(r));
            }
            for reply in replies {
                queue.extend(self.app.update(Msg::Reply(reply)));
            }
        }
    }
}
