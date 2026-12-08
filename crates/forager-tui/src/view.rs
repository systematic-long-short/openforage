use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use serde_json::Value;

use crate::App;

pub(crate) const CANVAS: Color = Color::Rgb(0x07, 0x08, 0x0a);
pub(crate) const SURFACE: Color = Color::Rgb(0x11, 0x14, 0x1a);
pub(crate) const PAPER: Color = Color::Rgb(0xf3, 0xf4, 0xf6);
pub(crate) const GREY: Color = Color::Rgb(0xaa, 0xb0, 0xbc);
pub(crate) const MUTED: Color = Color::Rgb(0x6b, 0x72, 0x80);
pub(crate) const SAGE: Color = Color::Rgb(0x7f, 0xb3, 0x9a);
pub(crate) const WARN: Color = Color::Rgb(0xd4, 0xa8, 0x47);
pub(crate) const LOSS: Color = Color::Rgb(0xd9, 0x7a, 0x6c);
pub(crate) const FAINT: Color = Color::Rgb(0x4b, 0x53, 0x60);
pub(crate) const SELECTED: Color = Color::Rgb(0x11, 0x16, 0x15);
const SIDEBAR: u16 = 36;
const MAX_BANNERS: usize = 3;
const UNSET: &str = "The first run is not in this build yet. Run forager start --headless --accept-terms to set up, then open forager again.";
const PLACEHOLDER: &str = "ask the Lead…";
const KEYS: [(&str, &str); 4] = [
    ("tab", "agents"),
    ("ctrl+p", "commands"),
    ("ctrl+x b", "sidebar"),
    ("esc", "interrupt"),
];

pub(crate) fn draw(frame: &mut Frame<'_>, app: &App) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(CANVAS)), area);
    let notices = banners(app.view.as_ref().map(|view| &view["status"]["warnings"]));
    let [top, warned, body, input, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(u16::try_from(notices.len()).unwrap_or(0)),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.render_widget(Paragraph::new(top_line(app, top.width)), top);
    frame.render_widget(
        Paragraph::new(notices).style(Style::default().bg(SURFACE)),
        warned,
    );
    draw_body(frame, app, body);
    frame.render_widget(
        Paragraph::new(input_line(app, input.width, PLACEHOLDER))
            .style(Style::default().bg(SURFACE)),
        input,
    );
    frame.render_widget(Paragraph::new(foot_line(app, foot.width)), foot);
}

fn draw_body(frame: &mut Frame<'_>, app: &App, body: Rect) {
    if app.sidebar && body.width >= SIDEBAR + 30 {
        let [main, side] =
            Layout::horizontal([Constraint::Min(30), Constraint::Length(SIDEBAR)]).areas(body);
        draw_transcript(frame, app, main);
        frame.render_widget(
            Paragraph::new(side_lines(app)).style(Style::default().bg(SURFACE)),
            side,
        );
    } else {
        draw_transcript(frame, app, body);
    }
}

pub(crate) fn banners(warnings: Option<&Value>) -> Vec<Line<'static>> {
    warnings
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |found| {
            found.iter().take(MAX_BANNERS).map(banner).collect()
        })
}

fn banner(warning: &Value) -> Line<'static> {
    let (mark, colour) = match text(warning, &["level"]) {
        Some("error") => ("✕", WARN),
        Some("warning") => ("!", WARN),
        _ => ("○", MUTED),
    };
    let said = text(warning, &["text"]).unwrap_or_default();
    let (first, rest) = said.split_once(". ").map_or_else(
        || (said.to_owned(), String::new()),
        |(first, rest)| (format!("{first}."), format!(" {rest}")),
    );
    Line::from(vec![
        Span::styled(format!(" {mark} "), Style::default().fg(colour)),
        Span::styled(
            first,
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(rest, Style::default().fg(GREY)),
    ])
}

pub(crate) fn text<'a>(value: &'a Value, path: &[&str]) -> Option<&'a str> {
    path.iter()
        .try_fold(value, |node, key| node.get(key))
        .and_then(Value::as_str)
}

const COUNTER_LABELS: [(&str, &str); 8] = [
    ("signal_tampering_failures_today", "signal tampering"),
    ("signal_is_rejections_today", "signal in-sample"),
    ("signal_correlation_rejections_today", "signal correlation"),
    ("signal_mi_rejections_today", "signal mutual information"),
    ("strategy_tampering_failures_today", "strategy tampering"),
    ("strategy_is_rejections_today", "strategy in-sample"),
    (
        "strategy_correlation_rejections_today",
        "strategy correlation",
    ),
    (
        "strategy_mi_rejections_today",
        "strategy mutual information",
    ),
];

pub(crate) fn rejections(value: &Value) -> String {
    match (value["used"].as_u64(), value["limit"].as_u64()) {
        (Some(used), Some(limit)) => format!("{used} of {limit}{}", counter_label(value)),
        _ => text(value, &["reason"])
            .unwrap_or("not read")
            .replace('_', " "),
    }
}

fn counter_label(value: &Value) -> String {
    text(value, &["counter"])
        .and_then(|counter| COUNTER_LABELS.iter().find(|(name, _)| *name == counter))
        .map_or_else(Default::default, |(_, label)| format!(" ({label})"))
}

fn status(app: &App) -> Option<&Value> {
    app.view.as_ref().map(|view| &view["status"])
}

fn short_wallet(wallet: &str) -> String {
    let head: String = wallet.chars().take(6).collect();
    let tail: String = wallet
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}…{tail}")
}

pub(crate) fn spaced(
    left: Vec<Span<'static>>,
    right: Vec<Span<'static>>,
    width: u16,
) -> Line<'static> {
    let used: usize = left.iter().chain(right.iter()).map(Span::width).sum();
    let gap = usize::from(width).saturating_sub(used).max(1);
    let mut spans = left;
    spans.push(Span::raw(" ".repeat(gap)));
    spans.extend(right);
    Line::from(spans)
}

fn top_line(app: &App, width: u16) -> Line<'static> {
    let wallet = status(app)
        .and_then(|value| text(value, &["wallet"]))
        .map_or_else(|| "no wallet yet".to_owned(), short_wallet);
    let left = vec![
        Span::styled(
            " ▍OpenForage",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("   {wallet}"), Style::default().fg(GREY)),
    ];
    let (mark, label, colour) = connection(app);
    spaced(
        left,
        vec![Span::styled(
            format!("{mark} {label} "),
            Style::default().fg(colour),
        )],
        width,
    )
}

fn connection(app: &App) -> (&'static str, String, Color) {
    if let Some(reason) = &app.failure {
        return ("○", format!("not connected · {reason}"), WARN);
    }
    match status(app).and_then(|value| text(value, &["unavailable"])) {
        Some(reason) => ("○", format!("library not ready · {reason}"), WARN),
        None if app.view.is_some() => ("●", "connected".to_owned(), SAGE),
        None => ("○", "starting".to_owned(), MUTED),
    }
}

pub(crate) fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut current = String::new();
        for word in paragraph.split_whitespace() {
            if !current.is_empty() && current.chars().count() + 1 + word.chars().count() > width {
                lines.push(std::mem::take(&mut current));
            }
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        }
        lines.push(current);
    }
    lines
}

fn item_lines(item: &Value, width: usize) -> Vec<Line<'static>> {
    let body = text(item, &["text"]).unwrap_or_default();
    match text(item, &["kind"]) {
        Some("user") => wrap(body, width.saturating_sub(2))
            .into_iter()
            .map(|line| {
                Line::from(vec![
                    Span::styled("▎ ", Style::default().fg(SAGE)),
                    Span::styled(line, Style::default().fg(PAPER)),
                ])
            })
            .collect(),
        Some("tool") => {
            let name = text(item, &["name"]).unwrap_or("tool");
            wrap(&format!("{name} → {body}"), width.saturating_sub(2))
                .into_iter()
                .map(|line| {
                    Line::from(vec![
                        Span::styled("◇ ", Style::default().fg(MUTED)),
                        Span::styled(line, Style::default().fg(GREY)),
                    ])
                })
                .collect()
        }
        _ => wrap(body, width)
            .into_iter()
            .map(|line| Line::styled(line, Style::default().fg(PAPER)))
            .collect(),
    }
}

fn transcript_lines(app: &App, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let set_up = app
        .view
        .as_ref()
        .is_none_or(|view| view["set_up"].as_bool() == Some(true));
    if !set_up {
        lines.extend(
            wrap(UNSET, width)
                .into_iter()
                .map(|line| Line::styled(line, Style::default().fg(WARN))),
        );
        lines.push(Line::raw(""));
    }
    let items = app
        .view
        .as_ref()
        .and_then(|view| view["transcript"].as_array())
        .cloned()
        .unwrap_or_default();
    for item in &items {
        lines.extend(item_lines(item, width));
        lines.push(Line::raw(""));
    }
    if app.thinking {
        lines.push(Line::styled(
            "… the Lead is working",
            Style::default().fg(MUTED),
        ));
    }
    if let Some(notice) = &app.notice {
        lines.extend(
            wrap(notice, width)
                .into_iter()
                .map(|line| Line::styled(line, Style::default().fg(WARN))),
        );
    }
    lines
}

fn draw_transcript(frame: &mut Frame<'_>, app: &App, area: Rect) {
    let inner = Rect {
        x: area.x.saturating_add(1),
        width: area.width.saturating_sub(2),
        ..area
    };
    let lines = transcript_lines(app, usize::from(inner.width));
    let skip = lines.len().saturating_sub(usize::from(inner.height));
    frame.render_widget(
        Paragraph::new(lines.into_iter().skip(skip).collect::<Vec<_>>()),
        inner,
    );
}

pub(crate) fn heading(title: &str) -> Line<'static> {
    Line::styled(
        format!(" {}", title.to_uppercase()),
        Style::default().fg(MUTED),
    )
}

fn row(label: &str, value: String) -> Line<'static> {
    let gap = usize::from(SIDEBAR)
        .saturating_sub(label.chars().count() + value.chars().count() + 3)
        .max(1);
    Line::from(vec![
        Span::styled(format!(" {label}"), Style::default().fg(GREY)),
        Span::raw(" ".repeat(gap)),
        Span::styled(value, Style::default().fg(PAPER)),
    ])
}

pub(crate) fn quiet(text: &str) -> Line<'static> {
    Line::styled(format!(" {text}"), Style::default().fg(MUTED))
}

fn side_lines(app: &App) -> Vec<Line<'static>> {
    let Some(view) = app.view.as_ref() else {
        return vec![Line::raw(""), quiet("reading…")];
    };
    let mut lines = vec![Line::raw("")];
    for section in [
        miners(view),
        objectives(view),
        earnings(view),
        playbooks(view),
        budget(view),
        models(view),
    ] {
        lines.extend(section);
        lines.push(Line::raw(""));
    }
    lines
}

fn miners(view: &Value) -> Vec<Line<'static>> {
    let signals = &view["status"]["miners"]["signals"];
    let state = text(signals, &["state"]).unwrap_or("off");
    let dot = if state == "running" { SAGE } else { MUTED };
    let detail = match state {
        "running" => format!(
            "{} threads · {} sent",
            count(&signals["threads"]),
            count(&signals["sent"])
        ),
        other => other.replace('_', " "),
    };
    let views = text(&view["status"]["miners"]["views"], &["state"]).unwrap_or("off");
    vec![
        heading("Miners"),
        Line::from(vec![
            Span::styled(" ● ", Style::default().fg(dot)),
            Span::styled("Signals ", Style::default().fg(PAPER)),
            Span::styled(detail, Style::default().fg(MUTED)),
        ]),
        Line::from(vec![
            Span::styled(" ○ ", Style::default().fg(MUTED)),
            Span::styled("Views ", Style::default().fg(PAPER)),
            Span::styled(views_label(views), Style::default().fg(MUTED)),
        ]),
    ]
}

fn views_label(state: &str) -> String {
    if state == "running" {
        "running".to_owned()
    } else {
        "coming soon".to_owned()
    }
}

fn count(value: &Value) -> String {
    value
        .as_u64()
        .map_or_else(|| "—".to_owned(), |number| number.to_string())
}

fn objectives(view: &Value) -> Vec<Line<'static>> {
    let signals = &view["status"]["objectives"]["signals"];
    let value = signals["value"]
        .as_f64()
        .map_or_else(|| "—".to_owned(), |score| format!("{score:.1}"));
    let mut lines = vec![heading("Objectives · 30 days"), row("signal score", value)];
    if let Some(reason) = text(signals, &["reason"]) {
        lines.push(quiet(&reason.replace('_', " ")));
    }
    lines
}

fn earnings(view: &Value) -> Vec<Line<'static>> {
    let owed = text(&view["status"]["earnings"], &["owed", "display"]);
    let earned = text(&view["payouts"], &["paid_on_chain_usdc"]);
    let note = if owed.is_some() {
        "FORAGE and the split: /earnings"
    } else {
        "unavailable: /earnings says why"
    };
    vec![
        heading("Earnings"),
        row(
            "USDC earned",
            earned.map_or_else(|| "—".to_owned(), ToOwned::to_owned),
        ),
        row(
            "USDC owed",
            owed.map_or_else(|| "—".to_owned(), ToOwned::to_owned),
        ),
        row("FORAGE earned", "—".to_owned()),
        row("FORAGE owed", "—".to_owned()),
        quiet(note),
    ]
}

fn playbooks(view: &Value) -> Vec<Line<'static>> {
    let mut lines = vec![heading("Playbooks")];
    for (miner, label) in [("signals", "Signals"), ("views", "Views")] {
        let book = &view["playbooks"][miner];
        if let Some(version) = book["version"].as_u64() {
            let when = text(book, &["updated_at"]).map_or(String::new(), |at| {
                format!(" · {}", at.get(..10).unwrap_or(at))
            });
            lines.push(row(label, format!("v{version}{when}")));
        }
    }
    lines
}

fn budget(view: &Value) -> Vec<Line<'static>> {
    let spent = view["spend"]["spent_today_usd"].as_f64().unwrap_or(0.0);
    let cap = view["status"]["budget"]["cap_usd"].as_f64().unwrap_or(0.0);
    let width = usize::from(SIDEBAR).saturating_sub(3);
    let filled = if cap > 0.0 {
        bar_cells(spent / cap, width)
    } else {
        0
    };
    vec![
        heading("Budget"),
        row("today", format!("${spent:.2} / ${cap:.2}")),
        Line::from(vec![
            Span::raw(" "),
            Span::styled("█".repeat(filled), Style::default().fg(SAGE)),
            Span::styled("░".repeat(width - filled), Style::default().fg(MUTED)),
        ]),
    ]
}

fn bar_cells(share: f64, width: usize) -> usize {
    let cells = u32::try_from(width).map_or(0.0, f64::from) * share.clamp(0.0, 1.0);
    (0..width)
        .take_while(|cell| u32::try_from(*cell).map_or(f64::MAX, f64::from) < cells.floor())
        .count()
}

fn models(view: &Value) -> Vec<Line<'static>> {
    let mut lines = vec![heading("Models")];
    for (agent, label) in [("lead", "Lead"), ("signals", "Signals")] {
        let model = text(&view["models"], &[agent]).map_or_else(|| "auto".to_owned(), routed);
        lines.push(row(label, model));
    }
    lines
}

fn routed(model: &str) -> String {
    let parts: Vec<&str> = model.split('/').collect();
    match parts.as_slice() {
        [_, provider, name] => format!("{provider}/{name}"),
        _ => model.to_owned(),
    }
}

fn badge(app: &App) -> String {
    let model = app
        .view
        .as_ref()
        .and_then(|view| text(&view["models"], &["lead"]))
        .unwrap_or("auto");
    let provider = model.split('/').next().unwrap_or("auto");
    let name = model.rsplit('/').next().unwrap_or(model);
    format!("Lead · {name} · {provider} ")
}

pub(crate) fn input_line(app: &App, width: u16, placeholder: &str) -> Line<'static> {
    let prompt = if app.input.is_empty() {
        vec![
            Span::styled(" › ", Style::default().fg(SAGE)),
            Span::styled(placeholder.to_owned(), Style::default().fg(MUTED)),
        ]
    } else {
        vec![
            Span::styled(" › ", Style::default().fg(SAGE)),
            Span::styled(format!("{}▍", app.input), Style::default().fg(PAPER)),
        ]
    };
    spaced(
        prompt,
        vec![Span::styled(badge(app), Style::default().fg(GREY))],
        width,
    )
}

fn foot_line(app: &App, width: u16) -> Line<'static> {
    let mut left = vec![Span::raw(" ")];
    for (key, label) in KEYS {
        left.push(Span::styled(
            key,
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ));
        left.push(Span::styled(
            format!(" {label}   "),
            Style::default().fg(MUTED),
        ));
    }
    let view = app.view.as_ref();
    let spent = view
        .and_then(|value| value["spend"]["spent_today_usd"].as_f64())
        .unwrap_or(0.0);
    let tokens = view
        .and_then(|value| value["spend"]["tokens_today"].as_u64())
        .unwrap_or(0);
    let cap = view
        .and_then(|value| value["status"]["budget"]["cap_usd"].as_f64())
        .unwrap_or(0.0);
    let share = if cap > 0.0 {
        format!(" · {:.0}%", spent / cap * 100.0)
    } else {
        String::new()
    };
    let right = format!("${spent:.2} today · {} tokens{share} ", thousands(tokens));
    spaced(
        left,
        vec![Span::styled(right, Style::default().fg(MUTED))],
        width,
    )
}

pub(crate) fn thousands(tokens: u64) -> String {
    if tokens < 1000 {
        return tokens.to_string();
    }
    format!("{}.{}k", tokens / 1000, (tokens % 1000) / 100)
}
