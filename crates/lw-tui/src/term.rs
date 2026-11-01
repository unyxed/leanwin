//! The real terminal: raw mode, the event loop and the worker threads.
//!
//! Why it exists: this is the only file that talks to the terminal and starts threads. The UI
//! thread only draws and applies messages; every engine call runs on a worker thread and comes
//! back as a message, so a slow scan or clean never freezes the screen. Terminal state is
//! restored on every way out, including a panic (ratatui installs the hook).

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use ratatui::crossterm::execute;

use crate::app::{App, Cmd, Msg, Reply};
use crate::backend::Backend;
use crate::exec::execute;
use crate::theme::Theme;
use crate::views;

const TICK: Duration = Duration::from_millis(250);
const POLL: Duration = Duration::from_millis(50);

/// Runs the interface until the user quits.
pub fn run(backend: &Arc<dyn Backend>) -> io::Result<()> {
    let mut terminal = ratatui::init();
    // Mouse support is nice to have; a terminal that refuses it still works with the keyboard.
    let _ = execute!(io::stdout(), EnableMouseCapture);
    let result = event_loop(&mut terminal, backend);
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

fn event_loop(terminal: &mut DefaultTerminal, backend: &Arc<dyn Backend>) -> io::Result<()> {
    let (tx, rx): (Sender<Msg>, Receiver<Msg>) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let size = terminal.size()?;
    let mut app = App::new(
        Theme::detect(),
        lw_engine::now_filetime(),
        (size.width, size.height),
    );
    let first = app.start();
    dispatch(first, backend, &tx, &cancel);
    let mut last_tick = Instant::now();
    loop {
        terminal.draw(|frame| views::draw(&app, frame))?;
        let mut cmds = Vec::new();
        if event::poll(POLL)? {
            match event::read()? {
                Event::Key(key) => cmds.extend(app.update(Msg::Key(key))),
                Event::Mouse(mouse) => cmds.extend(app.update(Msg::Mouse(mouse))),
                Event::Resize(w, h) => cmds.extend(app.update(Msg::Resize(w, h))),
                _ => {}
            }
        }
        while let Ok(msg) = rx.try_recv() {
            cmds.extend(app.update(msg));
        }
        if last_tick.elapsed() >= TICK {
            last_tick = Instant::now();
            app.now = lw_engine::now_filetime();
            cmds.extend(app.update(Msg::Tick));
        }
        dispatch(cmds, backend, &tx, &cancel);
        if app.quit {
            return Ok(());
        }
    }
}

fn dispatch(
    cmds: Vec<Cmd>,
    backend: &Arc<dyn Backend>,
    tx: &Sender<Msg>,
    cancel: &Arc<AtomicBool>,
) {
    for cmd in cmds {
        match cmd {
            Cmd::Quit => {}
            Cmd::Cancel => cancel.store(true, Ordering::SeqCst),
            Cmd::Run(job) => {
                cancel.store(false, Ordering::SeqCst);
                let (backend, tx, cancel) = (Arc::clone(backend), tx.clone(), Arc::clone(cancel));
                std::thread::spawn(move || {
                    let progress_tx = tx.clone();
                    let result = backend.run(
                        job,
                        &mut |p| {
                            let _ = progress_tx.send(Msg::Reply(Reply::Progress(p.clone())));
                        },
                        &cancel,
                    );
                    let _ = tx.send(Msg::Reply(Reply::RunDone(result)));
                });
            }
            Cmd::Analyze(path) => {
                cancel.store(false, Ordering::SeqCst);
                let (backend, tx, cancel) = (Arc::clone(backend), tx.clone(), Arc::clone(cancel));
                std::thread::spawn(move || {
                    let progress_tx = tx.clone();
                    let result = backend.analyze(
                        &path,
                        &mut |p| {
                            let _ = progress_tx.send(Msg::Reply(Reply::AnalyzeProgress(p.clone())));
                        },
                        &cancel,
                    );
                    let _ = tx.send(Msg::Reply(Reply::Analyzed(result)));
                });
            }
            other => {
                let (backend, tx, cancel) = (Arc::clone(backend), tx.clone(), Arc::clone(cancel));
                std::thread::spawn(move || {
                    execute(backend.as_ref(), other, &cancel, &mut |reply| {
                        let _ = tx.send(Msg::Reply(reply));
                    });
                });
            }
        }
    }
}
