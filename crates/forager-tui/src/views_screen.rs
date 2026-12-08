use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use serde_json::Value;

use crate::tables::{self, Mode};
use crate::view::{
    CANVAS, GREY, MUTED, PAPER, SAGE, SURFACE, WARN, heading, input_line, quiet, spaced, text, wrap,
};
use crate::{Agent, App, Panel, Wiring};

const PLACEHOLDER: &str = "ask the Lead about Views…";
const KEYS: [(&str, &str); 6] = [
    ("tab", "agents"),
    ("ctrl+x →", "progress"),
    ("↑↓", "scroll"),
    ("enter", "a model"),
    ("/pipelines", ""),
    ("/why", "<id>"),
];

/// The Views screen's read, when the lock record says the server serves views and is fresh; s08 is drawn otherwise.
pub(crate) fn open_view(app: &App) -> Option<&Value> {
    app.views
        .as_ref()
        .filter(|view| view["open"].as_bool() == Some(true))
}

/// Whether the Views screen, s07, is the one in front.
pub(crate) fn shown(app: &App) -> bool {
    app.panel.is_none() && app.agent == Agent::Views && open_view(app).is_some()
}

/// Screen s07: the views stack at a glance.
pub(crate) fn draw(frame: &mut Frame<'_>, app: &App, view: &Value) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(CANVAS)), area);
    let [top, body, input, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.render_widget(Paragraph::new(top_line(view, top.width)), top);
    let inner = Rect {
        x: body.x.saturating_add(1),
        width: body.width.saturating_sub(2),
        ..body
    };
    frame.render_widget(
        Paragraph::new(body_lines(app, view, usize::from(inner.width))),
        inner,
    );
    frame.render_widget(
        Paragraph::new(input_line(app, input.width, PLACEHOLDER))
            .style(Style::default().bg(SURFACE)),
        input,
    );
    frame.render_widget(Paragraph::new(foot_line(view, foot.width)), foot);
}

fn top_line(view: &Value, width: u16) -> Line<'static> {
    let left = vec![
        Span::styled(
            " ▍Views",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("   {}", text(view, &["summary"]).unwrap_or_default()),
            Style::default().fg(GREY),
        ),
    ];
    let state = text(&view["views"], &["state"]).unwrap_or("reading");
    let colour = if state == "running" { SAGE } else { MUTED };
    spaced(
        left,
        vec![Span::styled(
            format!("● {} ", state.replace('_', " ")),
            Style::default().fg(colour),
        )],
        width,
    )
}

fn said(words: &str, width: usize) -> Vec<Line<'static>> {
    wrap(words, width.saturating_sub(2))
        .into_iter()
        .map(|line| quiet(&line))
        .collect()
}

fn section(title: &str, words: Option<&str>, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![heading(title)];
    lines.extend(said(words.unwrap_or_default(), width));
    lines.push(Line::raw(""));
    lines
}

fn models(view: &Value) -> &[Value] {
    view["models"].as_array().map_or(&[], Vec::as_slice)
}

fn chosen(app: &App, listed: &[Value]) -> usize {
    app.table
        .chosen
        .as_deref()
        .and_then(|id| listed.iter().position(|row| text(row, &["id"]) == Some(id)))
        .unwrap_or(0)
}

fn body_lines(app: &App, view: &Value, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];
    lines.extend(section("Open views", text(view, &["open_views"]), width));
    lines.extend(section(
        "Ended views · last 30 days",
        text(view, &["ended"]),
        width,
    ));
    lines.extend(section(
        "View score per day · last 30 days",
        text(view, &["score"]),
        width,
    ));
    lines.push(heading("Models"));
    let listed = models(view);
    if let Some(empty) = text(view, &["empty"]) {
        lines.extend(said(empty, width));
    } else {
        lines.extend(tables::views_models(listed, chosen(app, listed), width));
        if let Some(unread) = text(view, &["models_unread"]) {
            lines.push(Line::raw(""));
            lines.extend(said(unread, width));
        }
    }
    for extra in [app.failure.as_deref(), app.notice.as_deref()]
        .into_iter()
        .flatten()
    {
        lines.push(Line::raw(""));
        lines.extend(
            wrap(extra, width)
                .into_iter()
                .map(|line| Line::styled(line, Style::default().fg(WARN))),
        );
    }
    lines
}

fn foot_line(view: &Value, width: u16) -> Line<'static> {
    let mut left = vec![Span::raw(" ")];
    for (key, label) in KEYS {
        left.push(Span::styled(
            key,
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ));
        left.push(Span::styled(
            if label.is_empty() {
                "   ".to_owned()
            } else {
                format!(" {label}   ")
            },
            Style::default().fg(MUTED),
        ));
    }
    let spent = view["spent_today_usd"].as_f64().unwrap_or(0.0);
    spaced(
        left,
        vec![Span::styled(
            format!("model ${spent:.2} today "),
            Style::default().fg(MUTED),
        )],
        width,
    )
}

fn picked(app: &App, step: Option<KeyCode>) -> Option<String> {
    let listed = models(open_view(app)?);
    let at = chosen(app, listed);
    let next = match step {
        Some(KeyCode::Up) => at.saturating_sub(1),
        Some(KeyCode::Down) => (at + 1).min(listed.len().saturating_sub(1)),
        _ => at,
    };
    listed
        .get(next)
        .and_then(|row| text(row, &["id"]))
        .map(ToOwned::to_owned)
}

/// Up and down on the Views screen move the chosen model.
pub(crate) fn step(app: &mut App, code: KeyCode) {
    if let Some(id) = picked(app, Some(code)) {
        app.table.chosen = Some(id);
    }
}

/// Enter on the Views screen opens the Views pipelines screen on the chosen model's details; esc there comes back here.
pub(crate) fn enter(app: &mut App, wiring: &Wiring) {
    let Some(id) = picked(app, None) else {
        return;
    };
    crate::open(app, Panel::Pipelines, wiring);
    app.table.chosen = Some(id);
    app.table.mode = Mode::Inspect;
    app.table.from_views = true;
}
