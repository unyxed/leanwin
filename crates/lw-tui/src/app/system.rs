//! The System screen's state and keys: one list of Windows storage areas, each with its report,
//! and for some an action that starts the administrator window.
//!
//! Why it exists: `app.rs` is already the biggest file in the crate, and this screen has its own
//! small world (a loaded report and a cursor). It is a child module of `app` so it can use the
//! app's private helpers. Nothing here changes anything: pressing `s` only asks the backend to
//! start the administrator window, which shows its own plan and asks again (SAFETY section 6).

use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::{App, Cmd, Load, Overlay, Screen, step};
use crate::model::{ActionState, SystemRow};
use crate::strings as s;

impl App {
    pub(super) fn system_len(&self) -> usize {
        self.system.ready().map_or(0, |view| view.rows.len())
    }

    pub(crate) fn system_row(&self) -> Option<&SystemRow> {
        self.system
            .ready()
            .and_then(|view| view.rows.get(self.system_cursor))
    }

    pub(super) fn system_move(&mut self, delta: isize) {
        self.system_cursor = step(self.system_cursor, delta, self.system_len());
    }

    pub(super) fn system_set(&mut self, row: usize) {
        self.system_cursor = row.min(self.system_len().saturating_sub(1));
    }

    pub(super) fn system_key(&mut self, key: KeyEvent) -> Vec<Cmd> {
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.system_move(-1),
            KeyCode::Down | KeyCode::Char('j') => self.system_move(1),
            KeyCode::Enter | KeyCode::Char('d') => self.open_system_detail(),
            KeyCode::Char('s') => return self.start_system(),
            KeyCode::Char('r') if !self.system.is_loading() => {
                self.system = Load::Loading;
                return vec![Cmd::LoadSystem];
            }
            KeyCode::Char('q') | KeyCode::Esc => self.screen = Screen::Home,
            _ => {}
        }
        Vec::new()
    }

    fn open_system_detail(&mut self) {
        let Some(row) = self.system_row() else {
            return;
        };
        let (title, body) = (row.title.clone(), s::system_detail(row));
        self.overlay = Some(Overlay::Detail { title, body });
    }

    fn start_system(&mut self) -> Vec<Cmd> {
        let Some(row) = self.system_row() else {
            return Vec::new();
        };
        let Some((state, action)) = row.action.as_ref().map(|a| (a.state, a.action.clone())) else {
            self.toast = Some(s::SYSTEM_ONLY_REPORTS.to_string());
            return Vec::new();
        };
        match state {
            ActionState::SwitchedOff => {
                self.toast = Some(s::SYSTEM_SWITCHED_OFF.to_string());
                Vec::new()
            }
            ActionState::Ready => {
                self.toast = Some(s::SYSTEM_STARTING.to_string());
                vec![Cmd::StartSystem(action)]
            }
        }
    }
}
