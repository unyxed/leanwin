//! Drawing: turns the app state into a screen. Reads the state, never changes it (except the
//! click targets, which the draw records for the mouse).

use lw_core::{Mode, Tier};
use lw_engine::{Plan, Removal, Status};
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};

use crate::app::{
    App, CleanRow, Confirm, Focus, HistoryTab, Hit, Load, Overlay, PlanKind, SIDEBAR, Screen,
    SettingsRow,
};
use crate::fmt::{bytes, clip, clip_middle, date_after, days_between, session_label};
use crate::strings as s;
use crate::theme::tier_badge;

mod analyzer;
mod system;

const SIDEBAR_WIDTH: u16 = 14;
const DETAIL_WIDTH: u16 = 38;
/// Terminal width from which the detail pane is shown next to the list.
const DETAIL_FROM: u16 = 100;
const SPINNER: [&str; 4] = ["|", "/", "-", "\\"];

/// Draws the whole screen.
pub fn draw(app: &App, frame: &mut Frame) {
    app.hits.borrow_mut().clear();
    let area = frame.area();
    if app.too_small() {
        draw_too_small(app, frame, area);
        return;
    }
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(area);
    draw_header(app, frame, header);
    let [side, main] =
        Layout::horizontal([Constraint::Length(SIDEBAR_WIDTH), Constraint::Min(0)]).areas(body);
    draw_sidebar(app, frame, side);
    match app.screen {
        Screen::Home => draw_home(app, frame, main),
        Screen::Clean => draw_clean(app, frame, main),
        Screen::Plan => draw_plan(app, frame, main),
        Screen::Run => draw_run(app, frame, main),
        Screen::Results => draw_results(app, frame, main),
        Screen::History => draw_history(app, frame, main),
        Screen::Settings => draw_settings(app, frame, main),
        Screen::Analyzer => analyzer::draw_analyzer(app, frame, main),
        Screen::System => system::draw_system(app, frame, main),
    }
    draw_footer(app, frame, footer);
    if let Some(overlay) = &app.overlay {
        draw_overlay(app, frame, area, overlay);
    }
}

fn draw_too_small(app: &App, frame: &mut Frame, area: Rect) {
    let text = vec![
        Line::styled(s::TOO_SMALL, app.theme.warn()),
        Line::from(""),
        Line::from(s::TOO_SMALL_HELP),
        Line::from(""),
        Line::styled(
            format!("Now {} x {}", app.size.0, app.size.1),
            app.theme.dim(),
        ),
    ];
    frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
}

fn title_of(screen: Screen) -> &'static str {
    match screen {
        Screen::Home => "Home",
        Screen::Clean => "Clean",
        Screen::Plan => "Plan: check this before anything happens",
        Screen::Run => "Cleaning",
        Screen::Results => "Results",
        Screen::History => "History and undo store",
        Screen::Settings => "Settings",
        Screen::Analyzer => "Analyzer: where the space went",
        Screen::System => "System: Windows storage",
    }
}

fn draw_header(app: &App, frame: &mut Frame, area: Rect) {
    let mut spans = vec![
        Span::styled(format!(" {} ", s::APP_NAME), app.theme.accent()),
        Span::styled(title_of(app.screen), app.theme.text()),
    ];
    let busy = app.scan.is_loading() || app.found.is_loading() || app.analyzer.state.is_loading();
    if busy {
        spans.push(Span::styled(
            format!("  {} looking...", SPINNER[(app.tick % 4) as usize]),
            app.theme.dim(),
        ));
    }
    if app.overview.ready().is_some_and(|o| o.confined) {
        spans.push(Span::styled(
            format!("   [{}]", s::DEV_BUILD),
            app.theme.warn(),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_sidebar(app: &App, frame: &mut Frame, area: Rect) {
    let focused = app.focus == Focus::Sidebar;
    let block = Block::bordered().border_style(if focused {
        app.theme.accent()
    } else {
        app.theme.dim()
    });
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let active = match app.screen {
        Screen::Plan | Screen::Run | Screen::Results => Screen::Clean,
        other => other,
    };
    for (i, screen) in SIDEBAR.iter().enumerate() {
        let Ok(offset) = u16::try_from(i) else { break };
        if offset >= inner.height {
            break;
        }
        let rect = Rect::new(inner.x, inner.y + offset, inner.width, 1);
        let name = match screen {
            Screen::Home => s::SIDEBAR_HOME,
            Screen::Clean => s::SIDEBAR_CLEAN,
            Screen::History => s::SIDEBAR_HISTORY,
            Screen::Analyzer => s::SIDEBAR_ANALYZE,
            Screen::System => s::SIDEBAR_SYSTEM,
            _ => s::SIDEBAR_SETTINGS,
        };
        let marker = if *screen == active { ">" } else { " " };
        let line = Line::from(format!("{marker}{} {name}", i + 1));
        let style = if *screen == active {
            if focused {
                app.theme.selected()
            } else {
                app.theme.accent()
            }
        } else {
            app.theme.text()
        };
        frame.render_widget(Paragraph::new(line).style(style), rect);
        app.hits.borrow_mut().push((rect, Hit::Sidebar(*screen)));
    }
    if inner.height > 6 {
        let hint = Rect::new(inner.x, inner.y + inner.height - 1, inner.width, 1);
        frame.render_widget(
            Paragraph::new(Line::styled(s::SIDEBAR_HINT, app.theme.dim())),
            hint,
        );
    }
}

fn hints_for(app: &App) -> &'static str {
    match app.screen {
        Screen::Home => {
            "Enter clean safe  a analyze  r rescan  h history  v undo store  f free  q quit"
        }
        Screen::Analyzer => analyzer::hints(app),
        Screen::System => system::hints(app),
        Screen::Clean => {
            "Space tick  a all  n none  c plan  m mode  R remember  Enter about  / filter  ? help"
        }
        Screen::Plan => "Enter run   Right items   Space (un)check item   Esc back",
        Screen::Run => "Esc stop after this batch",
        Screen::Results => {
            "u undo this session   f free the whole undo store   Enter details   Esc done"
        }
        Screen::History => {
            "t tab  Space tick  u restore  x free chosen  p drop expired  f free all"
        }
        Screen::Settings => "m change   +/- undo days   a protect a folder   Esc back",
    }
}

fn draw_footer(app: &App, frame: &mut Frame, area: Rect) {
    let line = match &app.toast {
        Some(toast) => Line::styled(
            format!(" {}", clip(toast, usize::from(area.width) - 2)),
            app.theme.warn(),
        ),
        None => Line::styled(format!(" {}", hints_for(app)), app.theme.dim()),
    };
    frame.render_widget(Paragraph::new(line), area);
}

// ---- shared pieces -----------------------------------------------------------------------

/// `[####------]` of the given width (including the brackets).
fn bar(fraction: f64, width: usize) -> String {
    let inner = width.saturating_sub(2);
    let filled = ((fraction.clamp(0.0, 1.0) * inner as f64).round() as usize).min(inner);
    format!("[{}{}]", "#".repeat(filled), "-".repeat(inner - filled))
}

fn pad(text: &str, width: usize) -> String {
    let clipped = clip(text, width);
    format!("{clipped:<width$}")
}

fn rpad(text: &str, width: usize) -> String {
    let clipped = clip(text, width);
    format!("{clipped:>width$}")
}

fn window(cursor: usize, len: usize, height: usize) -> usize {
    if height == 0 || cursor < height {
        0
    } else {
        (cursor + 1 - height).min(len.saturating_sub(height))
    }
}

fn tier_from(name: &str) -> Tier {
    match name {
        "moderate" => Tier::Moderate,
        "system" => Tier::System,
        "review" => Tier::Review,
        _ => Tier::Safe,
    }
}

fn block<'a>(app: &App, title: &'a str) -> Block<'a> {
    Block::bordered()
        .title(Span::styled(format!(" {title} "), app.theme.accent()))
        .border_style(app.theme.dim())
}

/// Splits `main` into the list and a detail pane when the terminal is wide enough.
fn split_detail(app: &App, main: Rect) -> (Rect, Option<Rect>) {
    if app.size.0 >= DETAIL_FROM {
        let [list, detail] =
            Layout::horizontal([Constraint::Min(30), Constraint::Length(DETAIL_WIDTH)]).areas(main);
        (list, Some(detail))
    } else {
        (main, None)
    }
}

fn render_lines(app: &App, frame: &mut Frame, area: Rect, title: &str, lines: Vec<Line<'_>>) {
    let b = block(app, title);
    frame.render_widget(
        Paragraph::new(lines).block(b).wrap(Wrap { trim: false }),
        area,
    );
}

// ---- Home --------------------------------------------------------------------------------

fn draw_home(app: &App, frame: &mut Frame, main: Rect) {
    let drives = app.overview.ready().map_or(0, |o| o.drives.len().min(3));
    let drive_height = u16::try_from(drives.max(1) + 2).unwrap_or(5);
    let [a, b, c, d] = Layout::vertical([
        Constraint::Length(drive_height),
        Constraint::Length(6),
        Constraint::Length(5),
        Constraint::Min(3),
    ])
    .areas(main);
    draw_drives(app, frame, a);
    draw_reclaimable(app, frame, b);
    draw_undo_card(app, frame, c);
    draw_last_card(app, frame, d);
}

fn draw_drives(app: &App, frame: &mut Frame, area: Rect) {
    let mut lines = Vec::new();
    match &app.overview {
        Load::Ready(o) if o.drives.is_empty() => {
            lines.push(Line::styled(
                "Windows did not list any drives.",
                app.theme.dim(),
            ));
        }
        Load::Ready(o) => {
            for d in o.drives.iter().take(3) {
                let used = d.total_bytes.saturating_sub(d.free_bytes);
                let fraction = used as f64 / d.total_bytes.max(1) as f64;
                lines.push(Line::from(vec![
                    Span::raw(format!("{}: {:<4} ", d.letter, clip(&d.file_system, 4))),
                    Span::styled(
                        bar(fraction, 14),
                        if fraction > 0.9 {
                            app.theme.warn()
                        } else {
                            app.theme.good()
                        },
                    ),
                    Span::raw(format!(
                        " {:.0}% of {}, {} free",
                        fraction * 100.0,
                        bytes(d.total_bytes),
                        bytes(d.free_bytes)
                    )),
                ]));
            }
        }
        Load::Failed(e) => lines.push(Line::styled(e.clone(), app.theme.bad())),
        _ => lines.push(Line::styled("Reading your drives...", app.theme.dim())),
    }
    render_lines(app, frame, area, "Drives", lines);
}

fn tier_totals(app: &App) -> Option<[(u64, u64); 3]> {
    let scan = app.scan.ready()?;
    let mut totals = [(0u64, 0u64); 3];
    for rule in &scan.rules {
        if let Status::Scanned {
            files,
            folders,
            bytes,
            ..
        } = &rule.status
        {
            let slot = match rule.tier {
                "safe" => 0,
                "system" => 2,
                _ => 1,
            };
            totals[slot].0 += files + folders;
            totals[slot].1 += bytes;
        }
    }
    Some(totals)
}

fn draw_reclaimable(app: &App, frame: &mut Frame, area: Rect) {
    let mut lines = Vec::new();
    match (tier_totals(app), &app.scan) {
        (Some(t), _) => {
            let row = |label: &str, tier: Tier, v: (u64, u64), note: &str| {
                Line::from(vec![
                    Span::styled(format!("{} ", tier_badge(tier)), app.theme.tier(tier)),
                    Span::raw(format!("{} {} ", pad(label, 20), rpad(&bytes(v.1), 10))),
                    Span::styled(note.to_string(), app.theme.dim()),
                ])
            };
            lines.push(row("Safe", Tier::Safe, t[0], "one step: Enter"));
            lines.push(row(
                "Needs your review",
                Tier::Moderate,
                t[1],
                "go to Clean",
            ));
            lines.push(row("Windows system", Tier::System, t[2], "later version"));
            let total: u64 = t.iter().map(|v| v.1).sum();
            lines.push(Line::styled(
                format!(
                    "Together {}. This was a look only; nothing was changed.",
                    bytes(total)
                ),
                app.theme.dim(),
            ));
        }
        (None, Load::Failed(e)) => lines.push(Line::styled(e.clone(), app.theme.bad())),
        _ => lines.push(Line::styled(
            format!(
                "{} Looking at what could be cleaned...",
                SPINNER[(app.tick % 4) as usize]
            ),
            app.theme.dim(),
        )),
    }
    render_lines(app, frame, area, "Can be cleaned", lines);
}

fn draw_undo_card(app: &App, frame: &mut Frame, area: Rect) {
    let mut lines = Vec::new();
    match &app.library {
        Load::Ready(l) if l.waiting.is_empty() => {
            lines.push(Line::from("Nothing is waiting in the undo store."));
        }
        Load::Ready(l) => {
            let total: u64 = l.waiting.iter().map(|w| w.size).sum();
            let oldest = l.waiting.iter().map(|w| w.at).min().unwrap_or(app.now);
            lines.push(Line::from(format!(
                "{} item(s), {} still use space until they expire (oldest on {}).",
                l.waiting.len(),
                bytes(total),
                date_after(oldest, l.retention_days)
            )));
            lines.push(Line::styled(
                "f free it all now   v review and free single items",
                app.theme.dim(),
            ));
        }
        Load::Failed(e) => lines.push(Line::styled(e.clone(), app.theme.bad())),
        _ => lines.push(Line::styled("Checking the undo store...", app.theme.dim())),
    }
    if let Some(o) = app.overview.ready() {
        let who = if o.admin { s::ADMIN } else { s::NO_ADMIN };
        lines.push(Line::styled(who, app.theme.dim()));
    }
    render_lines(app, frame, area, "Undo store", lines);
}

fn draw_last_card(app: &App, frame: &mut Frame, area: Rect) {
    let mut lines = Vec::new();
    if let Some(note) = &app.startup_note {
        lines.push(Line::styled(note.clone(), app.theme.warn()));
    }
    match &app.library {
        Load::Ready(l) => {
            if let Some(last) = l.sessions.iter().find(|x| x.deleted + x.quarantined > 0) {
                lines.push(Line::from(format!(
                    "{}: removed {} item(s) for good ({}), moved {} to the undo store.",
                    session_label(&last.id),
                    last.deleted,
                    bytes(last.bytes_deleted),
                    last.quarantined
                )));
            } else {
                lines.push(Line::from(
                    "Welcome. LeanWin only removes what it can positively identify as",
                ));
                lines.push(Line::from(
                    "safe, shows you a plan first, and keeps an undo copy of anything",
                ));
                lines.push(Line::from(
                    "that is not trivially regenerated. Press Enter to begin.",
                ));
            }
        }
        _ => lines.push(Line::styled("Reading history...", app.theme.dim())),
    }
    render_lines(app, frame, area, "Last time", lines);
}

// ---- Clean -------------------------------------------------------------------------------

fn draw_clean(app: &App, frame: &mut Frame, main: Rect) {
    let (list_area, detail) = split_detail(app, main);
    let rows = app.clean_rows();
    let title = if app.clean.filter.is_empty() {
        "Clean".to_string()
    } else {
        format!("Clean (showing: {})", app.clean.filter)
    };
    let b = block(app, &title);
    let inner = b.inner(list_area);
    frame.render_widget(b, list_area);
    if rows.is_empty() {
        let text = match (&app.overview, &app.scan) {
            (Load::Failed(e), _) | (_, Load::Failed(e)) => Line::styled(e.clone(), app.theme.bad()),
            (Load::Ready(_), Load::Ready(_)) => Line::from("Nothing matches."),
            _ => Line::styled("Looking...", app.theme.dim()),
        };
        frame.render_widget(Paragraph::new(text), inner);
    }
    let height = usize::from(inner.height);
    let start = window(app.clean.cursor, rows.len(), height);
    let width = usize::from(inner.width);
    for (n, row) in rows.iter().enumerate().skip(start).take(height) {
        let y = inner.y + u16::try_from(n - start).unwrap_or(0);
        let rect = Rect::new(inner.x, y, inner.width, 1);
        let mut line = clean_line(app, row, width);
        if n == app.clean.cursor && !matches!(row, CleanRow::Group(_) | CleanRow::FoundHead) {
            line = line.style(app.theme.selected());
        }
        frame.render_widget(Paragraph::new(line), rect);
        app.hits.borrow_mut().push((rect, Hit::Row(n)));
    }
    if let Some(area) = detail {
        draw_clean_detail(app, frame, area, rows.get(app.clean.cursor));
    }
}

fn clean_line<'a>(app: &App, row: &CleanRow, width: usize) -> Line<'a> {
    match row {
        CleanRow::Group(name) => Line::styled(format!(" {name}"), app.theme.accent()),
        CleanRow::FoundHead => Line::styled(
            " Found by LeanWin: cache-like folders no rule covers",
            app.theme.accent(),
        ),
        CleanRow::Rule(i) => {
            let Some(rule) = app.overview.ready().and_then(|o| o.rules.get(*i)) else {
                return Line::from("");
            };
            let (items, size) = app.found_in(&rule.id);
            let ticked = app.clean.selected.contains(&rule.id);
            let boxed = if !app.selectable(rule) {
                "   "
            } else if ticked {
                "[x]"
            } else {
                "[ ]"
            };
            let right = if rule.enabled {
                let status = match app.scan_of(&rule.id).map(|r| &r.status) {
                    Some(Status::Unavailable { .. }) => "not on this PC".to_string(),
                    Some(Status::Scanned { .. }) if items == 0 => "nothing to clean".to_string(),
                    Some(Status::Scanned { .. }) => format!(
                        "{} {}",
                        rpad(&format!("{items}"), 7),
                        rpad(&bytes(size), 10)
                    ),
                    _ => "...".to_string(),
                };
                format!("{status}  {:<4}", s::mode_word(rule.mode))
            } else {
                "off in this version".to_string()
            };
            let name_width = width.saturating_sub(5 + 6 + 2 + right.chars().count() + 1);
            Line::from(vec![
                Span::raw(format!(" {boxed} ")),
                Span::styled(tier_badge(rule.tier), app.theme.tier(rule.tier)),
                Span::raw(format!(" {} ", pad(&rule.name, name_width))),
                Span::styled(
                    right,
                    if rule.enabled {
                        app.theme.text()
                    } else {
                        app.theme.dim()
                    },
                ),
            ])
        }
        CleanRow::Found(i) => {
            let Some(f) = app.found.ready().and_then(|f| f.folders.get(*i)) else {
                return Line::from("");
            };
            let ticked = app.clean.found_selected.contains(&f.path);
            let right = format!(
                "{} {}",
                rpad(&format!("{}", f.files), 7),
                rpad(&bytes(f.bytes), 10)
            );
            let name_width = width.saturating_sub(5 + 2 + right.chars().count() + 1);
            Line::from(vec![
                Span::raw(format!(
                    " {} {}",
                    if ticked { "[x]" } else { "[ ]" },
                    if f.remembered { "*" } else { " " }
                )),
                Span::raw(format!(
                    "{} ",
                    pad(
                        &format!("{}  {}", f.app, clip_middle(&f.path, 60)),
                        name_width + 1
                    )
                )),
                Span::raw(right),
            ])
        }
    }
}

fn draw_clean_detail(app: &App, frame: &mut Frame, area: Rect, row: Option<&CleanRow>) {
    let lines: Vec<Line<'_>> = match row {
        Some(CleanRow::Rule(i)) => app
            .overview
            .ready()
            .and_then(|o| o.rules.get(*i))
            .map(|r| s::rule_detail(r, app.found_in(&r.id)))
            .unwrap_or_default()
            .into_iter()
            .map(Line::from)
            .collect(),
        Some(CleanRow::Found(i)) => app
            .found
            .ready()
            .and_then(|f| f.folders.get(*i))
            .map(s::found_detail)
            .unwrap_or_default()
            .into_iter()
            .map(Line::from)
            .collect(),
        _ => vec![Line::styled(
            "Move to a rule to see what it is.",
            app.theme.dim(),
        )],
    };
    render_lines(app, frame, area, "About this", lines);
}

// ---- Plan --------------------------------------------------------------------------------

fn removal_words(removal: Removal, days: u32) -> String {
    match removal {
        Removal::Delete => "deleted".to_string(),
        Removal::Quarantine => format!("undo store, {days}d"),
    }
}

fn draw_plan(app: &App, frame: &mut Frame, main: Rect) {
    let Some(plan) = &app.plan else { return };
    let days = app.overview.ready().map_or(7, |o| o.quarantine_days);
    let [top, list, notes] = Layout::vertical([
        Constraint::Length(5),
        Constraint::Min(4),
        Constraint::Length(5),
    ])
    .areas(main);

    // Summary.
    let mut summary = Vec::new();
    let mut rows_text: Vec<(String, Line<'_>)> = Vec::new();
    match &plan.kind {
        PlanKind::Rules(_) => {
            let eff = plan.effective.as_ref();
            let (del, quar) = eff.map_or((0, 0), split_by_method);
            let items: u64 = eff.map_or(0, |p| p.rules.iter().map(|r| r.files + r.folders).sum());
            summary.push(Line::from(format!(
                "{items} item(s), {} in total.",
                bytes(eff.map_or(0, Plan::total_bytes))
            )));
            summary.push(Line::from(format!(
                "Deleted now (they regenerate): {}",
                bytes(del)
            )));
            summary.push(Line::from(format!(
                "Moved to the undo store, back for {days} days: {}",
                bytes(quar)
            )));
            if let Some(e) = eff {
                for (k, &idx) in plan.rows.iter().enumerate() {
                    let rule = &e.rules[idx];
                    let tier = tier_from(rule.tier);
                    let ticked = plan.expanded.is_none() && k == plan.cursor;
                    let mut line = Line::from(vec![
                        Span::styled(format!("{} ", tier_badge(tier)), app.theme.tier(tier)),
                        Span::raw(format!(
                            "{} {} {}  {}",
                            pad(&rule.name, 22),
                            rpad(&format!("{}", rule.files + rule.folders), 7),
                            rpad(&bytes(rule.bytes), 10),
                            removal_words(rule.removal, days)
                        )),
                    ]);
                    if ticked {
                        line = line.style(app.theme.selected());
                    }
                    rows_text.push((rule.id.clone(), line));
                }
            }
        }
        PlanKind::Found(found) => {
            let files: u64 = found.folders.iter().map(|f| f.folder.files).sum();
            summary.push(Line::from(format!(
                "{files} file(s), {} in total.",
                bytes(found.total_bytes())
            )));
            summary.push(Line::from(format!(
                "Everything is moved to the undo store, back for {days} days. Nothing is deleted outright."
            )));
            summary.push(Line::styled(
                "These folders were found by looking, not by a rule.",
                app.theme.dim(),
            ));
            for (k, f) in found.folders.iter().enumerate() {
                let mut line = Line::from(format!(
                    "{} {} {}",
                    pad(
                        &format!("{}  {}", f.folder.app, clip_middle(&f.folder.path, 40)),
                        56
                    ),
                    rpad(&format!("{}", f.folder.files), 7),
                    rpad(&bytes(f.folder.bytes), 10)
                ));
                if k == plan.cursor {
                    line = line.style(app.theme.selected());
                }
                rows_text.push((f.folder.path.clone(), line));
            }
        }
    }
    render_lines(app, frame, top, "What will happen", summary);

    // List, or the items of the expanded rule.
    let b = block(
        app,
        if plan.expanded.is_some() {
            "Items (Space to uncheck)"
        } else {
            "Rules"
        },
    );
    let inner = b.inner(list);
    frame.render_widget(b, list);
    let height = usize::from(inner.height);
    if let Some(rule_index) = plan.expanded {
        let id = match &plan.kind {
            PlanKind::Rules(p) => p.rules[rule_index].id.clone(),
            PlanKind::Found(_) => String::new(),
        };
        let start = window(plan.entry_cursor, plan.entries.len(), height);
        for (n, entry) in plan.entries.iter().enumerate().skip(start).take(height) {
            let y = inner.y + u16::try_from(n - start).unwrap_or(0);
            let rect = Rect::new(inner.x, y, inner.width, 1);
            let off = plan.unchecked.contains(&(id.clone(), n));
            let mut line = Line::from(format!(
                " {} {} {}",
                if off { "[ ]" } else { "[x]" },
                rpad(&bytes(entry.bytes), 10),
                clip_middle(&entry.path, usize::from(inner.width).saturating_sub(18))
            ));
            if n == plan.entry_cursor {
                line = line.style(app.theme.selected());
            }
            frame.render_widget(Paragraph::new(line), rect);
            app.hits.borrow_mut().push((rect, Hit::Row(n)));
        }
    } else {
        let start = window(plan.cursor, rows_text.len(), height);
        for (n, (_, line)) in rows_text.into_iter().enumerate().skip(start).take(height) {
            let y = inner.y + u16::try_from(n - start).unwrap_or(0);
            let rect = Rect::new(inner.x, y, inner.width, 1);
            frame.render_widget(Paragraph::new(line), rect);
            app.hits.borrow_mut().push((rect, Hit::Row(n)));
        }
    }

    // Requirements, warnings, left out.
    let mut notes_lines = Vec::new();
    if let PlanKind::Rules(p) = &plan.kind {
        let apps: Vec<String> = p
            .rules
            .iter()
            .flat_map(|r| r.apps_closed().to_vec())
            .collect();
        notes_lines.push(Line::from(if apps.is_empty() {
            "Needs: nothing special. No admin rights, no programs to close.".to_string()
        } else {
            format!("Needs: these programs closed: {}.", apps.join(", "))
        }));
        if let Some(e) = &plan.effective {
            let large = e.large_rules();
            if !large.is_empty() {
                notes_lines.push(Line::styled(
                    format!(
                        "Unusually large: {}. You will be asked to confirm.",
                        large.join(", ")
                    ),
                    app.theme.warn(),
                ));
            }
        }
        for left in p.left_out.iter().take(2) {
            notes_lines.push(Line::styled(
                format!("Left out: {}: {}", left.name, clip(&left.reason, 60)),
                app.theme.dim(),
            ));
        }
    } else {
        notes_lines.push(Line::from(
            "Needs: nothing special. Close the app first if it is open.",
        ));
    }
    render_lines(app, frame, notes, "Before you go on", notes_lines);
}

fn split_by_method(plan: &Plan) -> (u64, u64) {
    plan.rules.iter().fold((0, 0), |(d, q), r| match r.removal {
        Removal::Delete => (d + r.bytes, q),
        Removal::Quarantine => (d, q + r.bytes),
    })
}

// ---- Run & Results -----------------------------------------------------------------------

fn draw_run(app: &App, frame: &mut Frame, main: Rect) {
    let Some(run) = &app.run else { return };
    let spin = SPINNER[(app.tick % 4) as usize];
    let mut lines = Vec::new();
    match &run.progress {
        Some(p) => {
            lines.push(Line::from(format!(
                "{spin} {}  (rule {} of {})",
                p.rule,
                p.rule_index + 1,
                p.rules_total
            )));
            let fraction = p.done as f64 / p.total.max(1) as f64;
            lines.push(Line::from(format!(
                "{} {} of {} items",
                bar(fraction, 40),
                p.done,
                p.total
            )));
            lines.push(Line::from(""));
            lines.push(Line::styled(
                format!("Given back to the disk so far: {}", bytes(p.freed_bytes)),
                app.theme.good(),
            ));
            lines.push(Line::from(format!(
                "Moved to the undo store so far: {}",
                bytes(p.quarantined_bytes)
            )));
        }
        None if run.found => lines.push(Line::from(format!(
            "{spin} Moving {} file(s) to the undo store...",
            run.total_items
        ))),
        None => lines.push(Line::from(format!("{spin} Starting..."))),
    }
    lines.push(Line::from(""));
    lines.push(if run.cancelling {
        Line::styled(
            "Stopping after the current step. What is done stays done.",
            app.theme.warn(),
        )
    } else {
        Line::styled(
            "Esc stops after the current step; nothing is ever left half done.",
            app.theme.dim(),
        )
    });
    render_lines(app, frame, main, "Working", lines);
}

fn draw_results(app: &App, frame: &mut Frame, main: Rect) {
    let Some(view) = &app.results else { return };
    let r = &view.report;
    let mut lines = Vec::new();
    if r.cancelled {
        lines.push(Line::styled(
            "You stopped this clean early. What was done is complete.",
            app.theme.warn(),
        ));
    }
    lines.push(Line::styled(
        format!("Freed now: {}", bytes(r.freed_bytes)),
        app.theme.good(),
    ));
    lines.push(Line::from(format!(
        "Held in the undo store: {}. This space is NOT free yet.",
        bytes(r.quarantined_bytes)
    )));
    if r.quarantined_bytes > 0 {
        lines.push(Line::styled(
            "It sits in a hidden .leanwin folder on the same drive. Free it in History (3), Undo store tab: x frees chosen items, f frees all.",
            app.theme.dim(),
        ));
    }
    lines.push(Line::styled(
        format!("Session {}", r.session),
        app.theme.dim(),
    ));
    lines.push(Line::from(""));
    for rule in &r.rules {
        let mut parts = Vec::new();
        if rule.deleted > 0 {
            parts.push(format!("{} removed", rule.deleted));
        }
        if rule.quarantined > 0 {
            parts.push(format!("{} moved to the undo store", rule.quarantined));
        }
        let left: u64 = rule.skipped.values().sum();
        let kept: u64 = rule.refused.values().sum();
        let failed: u64 = rule.failed.values().sum();
        if left > 0 {
            parts.push(format!("{left} left alone"));
        }
        if kept > 0 {
            parts.push(format!("{kept} kept safe by LeanWin"));
        }
        if failed > 0 {
            parts.push(format!("{failed} failed"));
        }
        if parts.is_empty() {
            parts.push("nothing to do".to_string());
        }
        lines.push(Line::from(format!(
            "{}  {}",
            pad(&rule.name, 30),
            parts.join(", ")
        )));
        if view.details {
            for (code, n) in &rule.skipped {
                lines.push(Line::styled(
                    format!("    {n} left alone: {}", s::reason_words(code)),
                    app.theme.dim(),
                ));
            }
            for (code, n) in &rule.refused {
                lines.push(Line::styled(
                    format!("    {n} kept safe: {}", s::reason_words(code)),
                    app.theme.dim(),
                ));
            }
            for (code, n) in &rule.failed {
                lines.push(Line::styled(
                    format!("    {n} failed: {code}"),
                    app.theme.bad(),
                ));
            }
        }
    }
    render_lines(app, frame, main, "What happened", lines);
}

// ---- History -----------------------------------------------------------------------------

fn draw_history(app: &App, frame: &mut Frame, main: Rect) {
    let [tabs, list] = Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(main);
    let tab = |label: &str, on: bool| {
        Span::styled(
            format!(" {label} "),
            if on {
                app.theme.selected()
            } else {
                app.theme.dim()
            },
        )
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            tab("Sessions", app.history.tab == HistoryTab::Sessions),
            Span::raw(" "),
            tab("Undo store", app.history.tab == HistoryTab::Waiting),
        ])),
        tabs,
    );
    let b = block(
        app,
        if app.history.tab == HistoryTab::Sessions {
            "Sessions, newest first"
        } else {
            "Waiting in the undo store"
        },
    );
    let inner = b.inner(list);
    frame.render_widget(b, list);
    let library = match &app.library {
        Load::Ready(l) => l,
        Load::Failed(e) => {
            frame.render_widget(
                Paragraph::new(Line::styled(e.clone(), app.theme.bad())),
                inner,
            );
            return;
        }
        _ => {
            frame.render_widget(
                Paragraph::new(Line::styled("Reading...", app.theme.dim())),
                inner,
            );
            return;
        }
    };
    let width = usize::from(inner.width);
    let lines: Vec<Line<'_>> = match app.history.tab {
        HistoryTab::Sessions => library
            .sessions
            .iter()
            .map(|x| {
                let status = if x.problem.is_some() {
                    "journal unreadable"
                } else if x.unfinished > 0 {
                    "interrupted"
                } else if x.refused + x.failed > 0 {
                    "partly done"
                } else if x.windows_changes > 0 {
                    "Windows cleanup done"
                } else {
                    "done"
                };
                Line::from(format!(
                    " {}  removed {:>6}  undo store {:>6}  restored {:>5}  {}",
                    session_label(&x.id),
                    x.deleted,
                    x.quarantined,
                    x.restored,
                    status
                ))
            })
            .collect(),
        HistoryTab::Waiting => library
            .waiting
            .iter()
            .map(|w| {
                let ticked = app.history.selected.contains(&(w.session.clone(), w.n));
                let expires = date_after(w.at, library.retention_days);
                let left = days_between(
                    app.now,
                    w.at.saturating_add(i64::from(library.retention_days) * 864_000_000_000),
                );
                Line::from(format!(
                    " {} {} {}  until {} ({}d)  {}",
                    if ticked { "[x]" } else { "[ ]" },
                    rpad(&bytes(w.size), 10),
                    pad(
                        &clip_middle(&w.original, width.saturating_sub(58)),
                        width.saturating_sub(58)
                    ),
                    expires,
                    left,
                    w.rule
                ))
            })
            .collect(),
    };
    if lines.is_empty() {
        let empty = if app.history.tab == HistoryTab::Sessions {
            "No sessions yet."
        } else {
            "The undo store is empty."
        };
        frame.render_widget(Paragraph::new(Line::styled(empty, app.theme.dim())), inner);
        return;
    }
    let height = usize::from(inner.height);
    let start = window(app.history.cursor, lines.len(), height);
    for (n, line) in lines.into_iter().enumerate().skip(start).take(height) {
        let y = inner.y + u16::try_from(n - start).unwrap_or(0);
        let rect = Rect::new(inner.x, y, inner.width, 1);
        let line = if n == app.history.cursor {
            line.style(app.theme.selected())
        } else {
            line
        };
        frame.render_widget(Paragraph::new(line), rect);
        app.hits.borrow_mut().push((rect, Hit::Row(n)));
    }
}

// ---- Settings ----------------------------------------------------------------------------

fn draw_settings(app: &App, frame: &mut Frame, main: Rect) {
    let (list_area, detail) = split_detail(app, main);
    let b = block(app, "Settings");
    let inner = b.inner(list_area);
    frame.render_widget(b, list_area);
    let rows = app.settings_rows();
    let Some(overview) = app.overview.ready() else {
        frame.render_widget(
            Paragraph::new(Line::styled("Reading...", app.theme.dim())),
            inner,
        );
        return;
    };
    let mut lines: Vec<Line<'_>> = Vec::new();
    for row in &rows {
        lines.push(match row {
            SettingsRow::Rule(i) => {
                let r = &overview.rules[*i];
                let modes: Vec<String> = if r.can_opt_in {
                    // Shipped off because it is not yet verified on a real PC; `m` switches it
                    // on (after a question) or off again.
                    vec![if r.opted_in {
                        "[on: asks first]".to_string()
                    } else {
                        "[off]  m: switch on (not yet verified)".to_string()
                    }]
                } else {
                    r.allowed
                        .iter()
                        .map(|m| {
                            if *m == r.mode {
                                format!("[{}]", s::mode_word(*m))
                            } else {
                                s::mode_word(*m).to_string()
                            }
                        })
                        .collect()
                };
                Line::from(vec![
                    Span::raw(" "),
                    Span::styled(tier_badge(r.tier), app.theme.tier(r.tier)),
                    Span::raw(format!(" {}  {}", pad(&r.name, 32), modes.join(" "))),
                ])
            }
            SettingsRow::Days => Line::from(format!(
                " Undo store keeps things {} days  (+ / - to change, 1 to 90)",
                overview.quarantine_days
            )),
            SettingsRow::Exclusion(i) => {
                Line::from(format!(" Protected: {}", overview.exclusions[*i]))
            }
            SettingsRow::Remembered(i) => Line::from(format!(
                " Remembered: {}  (Enter to forget)",
                overview.remembered[*i]
            )),
            SettingsRow::AddExclusion => {
                Line::styled(" + Protect another folder...", app.theme.accent())
            }
            SettingsRow::Contrast => Line::from(format!(
                " High contrast: {}  (this session only)",
                if app.theme.high_contrast { "on" } else { "off" }
            )),
        });
    }
    let height = usize::from(inner.height);
    let start = window(app.settings_cursor, lines.len(), height);
    for (n, line) in lines.into_iter().enumerate().skip(start).take(height) {
        let y = inner.y + u16::try_from(n - start).unwrap_or(0);
        let rect = Rect::new(inner.x, y, inner.width, 1);
        let line = if n == app.settings_cursor {
            line.style(app.theme.selected())
        } else {
            line
        };
        frame.render_widget(Paragraph::new(line), rect);
        app.hits.borrow_mut().push((rect, Hit::Row(n)));
    }
    if let Some(area) = detail {
        let mut text: Vec<Line<'_>> = Vec::new();
        if let Some(SettingsRow::Rule(i)) = rows.get(app.settings_cursor) {
            let r = &overview.rules[*i];
            text.extend(
                s::rule_detail(r, (0, 0))
                    .into_iter()
                    .take(7)
                    .map(Line::from),
            );
        } else {
            text.push(Line::from(
                "Folders you protect are never touched by any rule.",
            ));
            text.push(Line::from(
                "They can only be added here; take one out by editing the settings file.",
            ));
        }
        for p in &overview.problems {
            text.push(Line::styled(p.clone(), app.theme.bad()));
        }
        render_lines(app, frame, area, "About this", text);
    }
}

// ---- overlays ----------------------------------------------------------------------------

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width.saturating_sub(2));
    let h = height.min(area.height.saturating_sub(2));
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

/// How many screen rows a line needs when wrapped at `width` columns (greedy, by words, like the
/// `Paragraph` wrap that draws it). An empty line is one row.
fn wrapped_rows(text: &str, width: usize) -> usize {
    let width = width.max(1);
    let mut rows = 1;
    let mut used = 0;
    for word in text.split(' ') {
        let len = word.chars().count();
        if used == 0 {
            used = len;
        } else if used + 1 + len <= width {
            used += 1 + len;
        } else {
            rows += 1;
            used = len;
        }
        // A word longer than a row is broken across rows.
        while used > width {
            rows += 1;
            used -= width;
        }
    }
    rows
}

/// The height a popup of `width` columns needs to show all of `lines` (borders included), so
/// wrapped text never pushes the last line, the one that says how to answer, out of the box.
fn popup_height(lines: &[Line<'_>], width: u16) -> u16 {
    let inner = usize::from(width.saturating_sub(2));
    let rows: usize = lines
        .iter()
        .map(|l| {
            let text: String = l.spans.iter().map(|sp| sp.content.as_ref()).collect();
            wrapped_rows(&text, inner)
        })
        .sum();
    u16::try_from(rows + 2).unwrap_or(u16::MAX)
}

fn draw_overlay(app: &App, frame: &mut Frame, area: Rect, overlay: &Overlay) {
    match overlay {
        Overlay::Help => {
            let mut lines: Vec<Line<'_>> = s::HELP_KEYS.iter().map(|l| Line::from(*l)).collect();
            lines.push(Line::from(""));
            lines.extend(s::HELP_GLOSSARY.iter().map(|l| Line::from(*l)));
            lines.push(Line::from(""));
            lines.push(Line::styled("Esc closes this.", app.theme.dim()));
            let width = 76.min(area.width.saturating_sub(2));
            show(
                app,
                frame,
                centered(area, width, popup_height(&lines, width)),
                s::HELP_TITLE,
                lines,
            );
        }
        Overlay::Detail { title, body } => {
            let mut lines: Vec<Line<'_>> = body.iter().cloned().map(Line::from).collect();
            lines.push(Line::from(""));
            lines.push(Line::styled("Esc closes this.", app.theme.dim()));
            let width = 76.min(area.width.saturating_sub(2));
            show(
                app,
                frame,
                centered(area, width, popup_height(&lines, width)),
                title,
                lines,
            );
        }
        Overlay::Confirm(Confirm { title, body, .. }) => {
            let mut lines: Vec<Line<'_>> = body.iter().cloned().map(Line::from).collect();
            // Every question says how to answer it. Most spell out their own "y ... n ..." line;
            // one that does not gets the standard line, so no question can leave you stuck.
            if !body.iter().any(|l| l.starts_with("y ")) {
                lines.push(Line::from(""));
                lines.push(Line::styled(
                    s::CONFIRM_HINT,
                    app.theme.accent().add_modifier(Modifier::BOLD),
                ));
            }
            let width = 70.min(area.width.saturating_sub(2));
            show(
                app,
                frame,
                centered(area, width, popup_height(&lines, width)),
                title,
                lines,
            );
        }
        Overlay::Input(input) => {
            let lines = vec![
                Line::from(format!("> {}_", input.text)),
                Line::styled("Enter accepts, Esc cancels.", app.theme.dim()),
            ];
            show(app, frame, centered(area, 70, 5), &input.title, lines);
        }
    }
}

fn show(app: &App, frame: &mut Frame, rect: Rect, title: &str, lines: Vec<Line<'_>>) {
    frame.render_widget(Clear, rect);
    let b = Block::bordered()
        .title(Span::styled(
            format!(" {title} "),
            app.theme.accent().add_modifier(Modifier::BOLD),
        ))
        .border_style(Style::new().patch(app.theme.accent()));
    frame.render_widget(
        Paragraph::new(lines)
            .block(b)
            .wrap(Wrap { trim: false })
            .alignment(Alignment::Left),
        rect,
    );
}

/// The mode words, for the Settings screen tests.
#[must_use]
pub fn all_mode_words() -> [&'static str; 3] {
    [
        s::mode_word(Mode::Off),
        s::mode_word(Mode::Ask),
        s::mode_word(Mode::Auto),
    ]
}
