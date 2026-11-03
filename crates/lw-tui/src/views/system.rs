//! Drawing the System screen: the list of Windows storage areas and, on a wide terminal, the
//! report and action of the selected one.
//!
//! Why it exists: it is a child of `views` so it shares the small drawing helpers and keeps
//! `views.rs` from growing without bound.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

use super::{SPINNER, block, clip, pad, render_lines, split_detail, window};
use crate::app::{App, Hit, Load};
use crate::model::ActionState;
use crate::strings as s;

/// The footer hint for the System screen.
pub(super) fn hints(app: &App) -> &'static str {
    match app.system {
        Load::Ready(_) => "Enter details  s start the cleanup  r read again  Esc back",
        _ => "Esc back",
    }
}

pub(super) fn draw_system(app: &App, frame: &mut Frame, main: Rect) {
    let (list_area, detail) = split_detail(app, main);
    let b = block(app, s::SYSTEM_TITLE);
    let inner = b.inner(list_area);
    frame.render_widget(b, list_area);
    let view = match &app.system {
        Load::Ready(view) => view,
        Load::Failed(why) => {
            frame.render_widget(
                Paragraph::new(Line::styled(why.clone(), app.theme.bad())),
                inner,
            );
            return;
        }
        Load::Idle | Load::Loading => {
            let text = format!(
                " {} {}",
                SPINNER[(app.tick % 4) as usize],
                s::SYSTEM_LOADING
            );
            frame.render_widget(Paragraph::new(Line::styled(text, app.theme.dim())), inner);
            return;
        }
    };
    let width = usize::from(inner.width);
    let height = usize::from(inner.height);
    let start = window(app.system_cursor, view.rows.len(), height);
    for (n, row) in view.rows.iter().enumerate().skip(start).take(height) {
        let state = match row.action.as_ref().map(|a| a.state) {
            None => s::SYSTEM_STATE_REPORT,
            Some(ActionState::SwitchedOff) => s::SYSTEM_STATE_OFF,
            Some(ActionState::Ready) => s::SYSTEM_STATE_READY,
        };
        let name_width = (width / 2).clamp(18, 40);
        let text = format!(
            " {} {} {}",
            pad(&row.title, name_width),
            pad(state, 12),
            clip(&row.summary, width.saturating_sub(name_width + 16))
        );
        let y = inner.y + u16::try_from(n - start).unwrap_or(0);
        let rect = Rect::new(inner.x, y, inner.width, 1);
        let line = if n == app.system_cursor {
            Line::styled(text, app.theme.selected())
        } else {
            Line::from(text)
        };
        frame.render_widget(Paragraph::new(line), rect);
        app.hits.borrow_mut().push((rect, Hit::Row(n)));
    }
    if let Some(area) = detail {
        let lines: Vec<Line<'_>> = app
            .system_row()
            .map(s::system_detail)
            .unwrap_or_default()
            .into_iter()
            .map(Line::from)
            .collect();
        render_lines(app, frame, area, "About this", lines);
    }
}
