//! Drawing the Analyzer screen: the drive picker, the scan in progress, and the three views of a
//! finished scan (folders, largest files, by kind).
//!
//! Why it exists: it is a child of `views` so it shares the small drawing helpers (bars,
//! padding, the detail pane) and keeps `views.rs` from growing without bound.

use std::fmt::Write as _;

use lw_engine::{Analysis, Cells, NodeId, category_of, extension_of, treemap_layout};
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use super::{SPINNER, block, clip, clip_middle, pad, render_lines, rpad, split_detail, window};
use crate::app::{AnalyzerTab, App, Hit, Load};
use crate::fmt::{bytes, count, date_after};
use crate::strings as s;

/// The footer hint for the Analyzer in its current state.
pub(super) fn hints(app: &App) -> &'static str {
    match &app.analyzer.state {
        Load::Loading => "Esc stop and show what was found",
        Load::Ready(_) => match app.analyzer.tab {
            AnalyzerTab::Folders => {
                "Enter open  Left up  d undo-store  v view  / other folder  r rescan  Esc back"
            }
            AnalyzerTab::Map => {
                "Enter open  Left up  d undo-store  j/k tile  v view  / other folder  Esc back"
            }
            AnalyzerTab::Largest => {
                "Enter show where  d undo-store  v view  / other folder  Esc back"
            }
            AnalyzerTab::Types => "v next view  / other folder  r rescan  n new  Esc back",
        },
        _ => "Enter scan  / type a folder  Esc back",
    }
}

pub(super) fn draw_analyzer(app: &App, frame: &mut Frame, main: Rect) {
    match &app.analyzer.state {
        Load::Ready(analysis) => draw_browse(app, frame, main, analysis),
        Load::Loading => draw_loading(app, frame, main),
        Load::Failed(e) => draw_picker(app, frame, main, Some(e)),
        Load::Idle => draw_picker(app, frame, main, None),
    }
}

fn draw_picker(app: &App, frame: &mut Frame, main: Rect, problem: Option<&String>) {
    let mut lines = Vec::new();
    if let Some(e) = problem {
        lines.push(Line::styled(clip(e, 200), app.theme.bad()));
        lines.push(Line::from(""));
    }
    let first_row = lines.len();
    let drives = app.overview.ready().map(|o| &o.drives);
    match drives {
        Some(drives) if !drives.is_empty() => {
            for (i, d) in drives.iter().enumerate() {
                let used = d.total_bytes.saturating_sub(d.free_bytes);
                let text = format!(
                    " {}:\\   {:<5} {} used of {}",
                    d.letter,
                    clip(&d.file_system, 5),
                    bytes(used),
                    bytes(d.total_bytes)
                );
                lines.push(if i == app.analyzer.picker {
                    Line::styled(
                        pad(&text, usize::from(main.width).saturating_sub(4)),
                        app.theme.selected(),
                    )
                } else {
                    Line::from(text)
                });
            }
        }
        _ => lines.push(Line::styled("Reading your drives...", app.theme.dim())),
    }
    lines.push(Line::from(""));
    lines.push(Line::styled(s::ANALYZE_PICK_HINT, app.theme.dim()));
    let area = main;
    let inner_x = area.x + 1;
    render_lines(app, frame, area, s::ANALYZE_PICK, lines);
    if let Some(drives) = drives {
        for i in 0..drives.len() {
            let y = area.y + 1 + u16::try_from(first_row + i).unwrap_or(0);
            if y < area.y + area.height.saturating_sub(1) {
                let rect = Rect::new(inner_x, y, area.width.saturating_sub(2), 1);
                app.hits.borrow_mut().push((rect, Hit::Row(i)));
            }
        }
    }
}

fn draw_loading(app: &App, frame: &mut Frame, main: Rect) {
    let a = &app.analyzer;
    let spin = SPINNER[(app.tick % 4) as usize];
    let mut lines = vec![
        Line::from(format!("{spin} Reading {}", a.target)),
        Line::from(""),
    ];
    if let Some(p) = &a.progress {
        lines.push(Line::from(format!(
            "{} files in {} folders, {} so far",
            count(p.files),
            count(p.dirs),
            bytes(p.bytes)
        )));
        lines.push(Line::styled(
            clip_middle(&p.current, usize::from(main.width).saturating_sub(4)),
            app.theme.dim(),
        ));
    }
    lines.push(Line::from(""));
    lines.push(Line::styled(
        if a.cancelling {
            "Stopping..."
        } else {
            s::ANALYZE_READING
        },
        app.theme.dim(),
    ));
    render_lines(app, frame, main, "Analyzer", lines);
}

fn tab_span<'a>(app: &App, label: &str, on: bool) -> Span<'a> {
    Span::styled(
        format!(" {label} "),
        if on {
            app.theme.selected()
        } else {
            app.theme.dim()
        },
    )
}

fn percent(part: u64, whole: u64) -> u64 {
    if whole == 0 {
        0
    } else {
        u64::try_from(u128::from(part) * 100 / u128::from(whole)).unwrap_or(100)
    }
}

fn small_bar(part: u64, whole: u64) -> String {
    const WIDTH: u64 = 10;
    let filled = if whole == 0 {
        0
    } else {
        u64::try_from(u128::from(part) * u128::from(WIDTH) / u128::from(whole)).unwrap_or(WIDTH)
    };
    let filled = usize::try_from(filled.min(WIDTH)).unwrap_or(0);
    format!("{}{}", "#".repeat(filled), "-".repeat(10 - filled))
}

fn summary(app: &App, analysis: &Analysis) -> Vec<Line<'static>> {
    let stats = analysis.index.stats();
    let mut first = format!(
        "{} counted in {} files, {} folders",
        bytes(stats.total_alloc),
        count(stats.files),
        count(stats.dirs)
    );
    let mut second = Vec::new();
    if let Some(v) = &analysis.volume {
        let _ = write!(first, "; Windows says {} is in use", bytes(v.used));
        if v.reserved > 0 {
            second.push(Line::styled(
                format!("{} {}", bytes(v.reserved), s::ANALYZE_RESERVED),
                app.theme.dim(),
            ));
        }
        if v.not_counted > 0 {
            second.push(Line::styled(
                format!("{} {}", bytes(v.not_counted), s::ANALYZE_GAP),
                app.theme.dim(),
            ));
        }
    }
    if stats.cancelled {
        second.push(Line::styled(s::ANALYZE_PARTIAL, app.theme.warn()));
    } else if stats.unreadable > 0 {
        second.push(Line::styled(
            format!("{} folders could not be opened.", stats.unreadable),
            app.theme.dim(),
        ));
    }
    if app.analyzer.stale {
        second.push(Line::styled(s::ANALYZE_STALE, app.theme.warn()));
    }
    let mut lines = vec![Line::from(first)];
    lines.extend(second);
    lines
}

fn draw_browse(app: &App, frame: &mut Frame, main: Rect, analysis: &Analysis) {
    let a = &app.analyzer;
    let notes = summary(app, analysis);
    let width = usize::from(main.width).max(1);
    let notes_height = notes
        .iter()
        .map(|l| l.width().div_ceil(width).max(1))
        .sum::<usize>()
        .min(4);
    let notes_height = u16::try_from(notes_height).unwrap_or(1);
    let [tabs, top, body] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(notes_height),
        Constraint::Min(3),
    ])
    .areas(main);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            tab_span(app, "Folders", a.tab == AnalyzerTab::Folders),
            Span::raw(" "),
            tab_span(app, "Map", a.tab == AnalyzerTab::Map),
            Span::raw(" "),
            tab_span(app, "Largest files", a.tab == AnalyzerTab::Largest),
            Span::raw(" "),
            tab_span(app, "By kind", a.tab == AnalyzerTab::Types),
        ])),
        tabs,
    );
    frame.render_widget(Paragraph::new(notes).wrap(Wrap { trim: true }), top);
    let (list_area, detail) = split_detail(app, body);
    let index = &analysis.index;
    let title = match a.tab {
        AnalyzerTab::Folders | AnalyzerTab::Map => clip_middle(
            &index.path(a.folder),
            usize::from(list_area.width).saturating_sub(6),
        ),
        AnalyzerTab::Largest => format!("The {} biggest files", a.largest.len()),
        AnalyzerTab::Types => "Space by kind of file".to_string(),
    };
    let b = block(app, &title);
    let inner = b.inner(list_area);
    frame.render_widget(b, list_area);
    let width = usize::from(inner.width);
    let total = index.info(a.folder).total_alloc;
    if a.tab == AnalyzerTab::Map {
        draw_map(app, frame, inner, analysis);
        if let (Some(area), Some(id)) = (detail, a.selected()) {
            draw_detail(app, frame, area, analysis, id);
        }
        return;
    }
    let lines: Vec<Line<'_>> = match a.tab {
        AnalyzerTab::Map => Vec::new(),
        AnalyzerTab::Folders => a
            .folder_rows
            .iter()
            .map(|id| folder_line(analysis, *id, total, width))
            .collect(),
        AnalyzerTab::Largest => a
            .largest
            .iter()
            .map(|id| {
                let size = rpad(&bytes(index.info(*id).alloc), 10);
                let lock = if analysis.protection_of(*id).is_some() {
                    "[P] "
                } else {
                    "    "
                };
                let path = clip_middle(&index.path(*id), width.saturating_sub(16));
                Line::from(format!(" {size}  {lock}{path}"))
            })
            .collect(),
        AnalyzerTab::Types => {
            let whole = analysis.index.stats().total_alloc;
            a.types
                .iter()
                .map(|t| {
                    Line::from(format!(
                        " {} {:>3}% {}  {} ({} files)",
                        small_bar(t.alloc, whole),
                        percent(t.alloc, whole),
                        rpad(&bytes(t.alloc), 10),
                        t.label,
                        t.files
                    ))
                })
                .collect()
        }
    };
    if lines.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled("Nothing here.", app.theme.dim())),
            inner,
        );
    }
    let height = usize::from(inner.height);
    let start = window(a.cursor, lines.len(), height);
    for (n, line) in lines.into_iter().enumerate().skip(start).take(height) {
        let y = inner.y + u16::try_from(n - start).unwrap_or(0);
        let rect = Rect::new(inner.x, y, inner.width, 1);
        let line = if n == a.cursor {
            line.style(app.theme.selected())
        } else {
            line
        };
        frame.render_widget(Paragraph::new(line), rect);
        app.hits.borrow_mut().push((rect, Hit::Row(n)));
    }
    if let (Some(area), Some(id)) = (detail, a.selected()) {
        draw_detail(app, frame, area, analysis, id);
    }
}

/// The folder's children as colored rectangles. Folders are blue; files take the color of their
/// kind. The selected tile is bold and marked with `>`, and every tile that fits is labeled.
fn draw_map(app: &App, frame: &mut Frame, inner: Rect, analysis: &Analysis) {
    let a = &app.analyzer;
    let index = &analysis.index;
    if a.folder_rows.is_empty() || inner.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::styled("Nothing here.", app.theme.dim())),
            inner,
        );
        return;
    }
    let weights: Vec<u64> = a
        .folder_rows
        .iter()
        .map(|id| index.info(*id).total_alloc)
        .collect();
    let tiles = treemap_layout(
        &weights,
        Cells {
            x: u32::from(inner.x),
            y: u32::from(inner.y),
            w: u32::from(inner.width),
            h: u32::from(inner.height),
        },
    );
    for (n, (id, tile)) in a.folder_rows.iter().zip(tiles).enumerate() {
        if tile.is_empty() {
            continue;
        }
        let to = |v: u32| u16::try_from(v).unwrap_or(u16::MAX);
        let rect = Rect::new(to(tile.x), to(tile.y), to(tile.w), to(tile.h));
        let info = index.info(*id);
        let color = if info.is_dir {
            0
        } else {
            1 + category_of(&extension_of(index.name(*id))) as usize
        };
        let mut style = app.theme.tile(color);
        let selected = n == a.cursor;
        if selected {
            style = style.add_modifier(Modifier::BOLD | Modifier::REVERSED);
        }
        let mark = if selected { ">" } else { "" };
        let width = usize::from(rect.width);
        let mut text = vec![Line::from(clip(
            &format!("{mark}{}", index.name(*id)),
            width,
        ))];
        if rect.height >= 2 {
            text.push(Line::from(clip(&bytes(info.total_alloc), width)));
        }
        frame.render_widget(Paragraph::new(text).style(style), rect);
        app.hits.borrow_mut().push((rect, Hit::Row(n)));
    }
}

fn folder_line(analysis: &Analysis, id: NodeId, folder_total: u64, width: usize) -> Line<'static> {
    let index = &analysis.index;
    let info = index.info(id);
    let mark = if info.is_dir && !info.is_link && !info.is_cloud {
        "\\"
    } else if info.is_link {
        " ->"
    } else if info.is_cloud {
        " (online)"
    } else {
        ""
    };
    let note = if info.unreadable {
        " (no access)"
    } else if info.link_copy {
        " (same file)"
    } else {
        ""
    };
    let lock = if analysis.protection_of(id).is_some() {
        "[P] "
    } else {
        "    "
    };
    let name_width = width.saturating_sub(37);
    let name = format!("{lock}{}{mark}{note}", index.name(id));
    Line::from(format!(
        " {} {:>3}% {} {:>8}  {}",
        small_bar(info.total_alloc, folder_total),
        percent(info.total_alloc, folder_total),
        rpad(&bytes(info.total_alloc), 10),
        info.files,
        pad(&name, name_width)
    ))
}

/// A short explanation for folders people often misread, chosen by their full path.
fn special_note(path: &str) -> Option<&'static str> {
    path.to_lowercase()
        .ends_with("\\windows\\winsxs")
        .then_some(s::ANALYZE_WINSXS)
}

fn draw_detail(app: &App, frame: &mut Frame, area: Rect, analysis: &Analysis, id: NodeId) {
    let index = &analysis.index;
    let info = index.info(id);
    let mut lines = vec![
        Line::from(index.name(id).to_string()),
        Line::styled(
            clip_middle(&index.path(id), usize::from(area.width).saturating_sub(4)),
            app.theme.dim(),
        ),
        Line::from(""),
        Line::from(format!("On disk: {}", bytes(info.total_alloc))),
        Line::from(format!("Size: {}", bytes(info.total_size))),
    ];
    if info.is_dir {
        lines.push(Line::from(format!("Files inside: {}", info.files)));
    }
    if info.mtime > 0 {
        lines.push(Line::from(format!(
            "Changed: {}",
            date_after(info.mtime, 0)
        )));
    }
    if info.names > 1 {
        lines.push(Line::from(format!(
            "Also linked from {} other places.",
            info.names - 1
        )));
    }
    lines.push(Line::from(""));
    if let Some(why) = analysis.protection_of(id) {
        lines.push(Line::styled(
            format!("{}{why}", s::ANALYZE_LOCKED),
            app.theme.warn(),
        ));
        lines.push(Line::styled(s::ANALYZE_NOT_REMOVABLE, app.theme.dim()));
    }
    if let Some(note) = special_note(&index.path(id)) {
        lines.push(Line::styled(note, app.theme.dim()));
    }
    for (on, text) in [
        (info.is_link, s::ANALYZE_IS_LINK),
        (info.is_cloud, s::ANALYZE_IS_CLOUD),
        (info.unreadable, s::ANALYZE_UNREADABLE),
        (info.link_copy, s::ANALYZE_LINK_COPY),
    ] {
        if on {
            lines.push(Line::styled(text, app.theme.dim()));
        }
    }
    let b = block(app, "About this");
    frame.render_widget(
        Paragraph::new(lines).block(b).wrap(Wrap { trim: false }),
        area,
    );
}

#[cfg(test)]
mod tests {
    use super::special_note;

    #[test]
    fn winsxs_gets_its_explanation_and_nothing_else_does() {
        assert!(special_note("C:\\Windows\\WinSxS").is_some());
        assert!(special_note("c:\\windows\\winsxs").is_some());
        assert!(special_note("C:\\Windows\\System32").is_none());
        assert!(special_note("C:\\Users\\x\\WinSxS-backup").is_none());
    }
}
