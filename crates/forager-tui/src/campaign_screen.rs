use std::thread;

use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::{Value, json};

use crate::view::{FAINT, GREY, LOSS, MUTED, PAPER, SAGE, WARN, heading, quiet, text, wrap};
use crate::{App, Note, Panel, Wiring};

const LABEL_WIDTH: usize = 27;
const ID_WIDTH: usize = 6;
const GAIN_WIDTH: usize = 25;
const DECISION_WIDTH: usize = 20;
const LABEL_ROOM: usize = 22;
const PAUSED_HERE: &str = "paused by a person at the terminal";
const RESUMED_HERE: &str = "resumed by a person at the terminal";
const FORMS: &str =
    "Type /campaign new <objective>, /campaign pause, /campaign resume or /campaign report.";
const NO_STOP: &str =
    "The Campaign screen does not stop a campaign; run forager campaign stop at the terminal.";
const NO_OBJECTIVE: &str = "Type /campaign new and the campaign's objective.";

/// The title of screen s31: the campaign's id once the read has named it.
pub(crate) fn title(app: &App) -> String {
    app.panel_view
        .as_ref()
        .and_then(|view| text(view, &["id"]))
        .map_or_else(
            || "research campaign".to_owned(),
            |id| format!("campaign {id}"),
        )
}

/// The body of screen s31, the research campaign, at the panel's inner width.
pub(crate) fn lines(app: &App, view: &Value, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];
    if let Some(empty) = text(view, &["empty"]) {
        lines.extend(said(empty, width, MUTED));
        notice(app, &mut lines, width);
        return lines;
    }
    lines.extend([chain(view), Line::raw("")]);
    for (title, key) in [
        ("Baseline", "baseline"),
        ("Protocol", "protocol"),
        ("Progress", "progress"),
        ("Server results", "server"),
    ] {
        lines.push(heading(title));
        lines.extend(facts(&view[key], width));
        lines.push(Line::raw(""));
    }
    if let Some(unread) = text(view, &["not_read"]) {
        lines.extend(said(unread, width, MUTED));
        lines.push(Line::raw(""));
    }
    lines.extend(trials(view, width));
    notice(app, &mut lines, width);
    lines
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn chain(view: &Value) -> Line<'static> {
    let state = text(view, &["state"]).unwrap_or("—");
    let steps: Vec<&str> = rows(&view["chain"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut spans = vec![Span::raw(" ")];
    for (index, step) in steps.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", Style::default().fg(FAINT)));
        }
        let style = if *step == state {
            Style::default().fg(SAGE).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(MUTED)
        };
        spans.push(Span::styled((*step).to_owned(), style));
    }
    if !steps.contains(&state) {
        spans.push(Span::styled(" · ", Style::default().fg(FAINT)));
        spans.push(Span::styled(
            state.to_owned(),
            Style::default().fg(WARN).add_modifier(Modifier::BOLD),
        ));
    }
    spans.push(Span::styled("  │  ", Style::default().fg(FAINT)));
    let top: Vec<&str> = rows(&view["top"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    spans.push(Span::styled(top.join(" · "), Style::default().fg(GREY)));
    Line::from(spans)
}

fn facts(value: &Value, width: usize) -> Vec<Line<'static>> {
    let room = width.saturating_sub(LABEL_WIDTH + 3).max(12);
    let mut lines = Vec::new();
    for pair in rows(value) {
        let label = pair[0].as_str().unwrap_or("—");
        for (index, part) in wrap(pair[1].as_str().unwrap_or("—"), room)
            .into_iter()
            .enumerate()
        {
            let shown = if index == 0 { label } else { "" };
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {shown:<LABEL_WIDTH$} "),
                    Style::default().fg(GREY),
                ),
                Span::styled(part, Style::default().fg(PAPER)),
            ]));
        }
    }
    lines
}

fn trials(view: &Value, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![heading("Trials")];
    if let Some(none) = text(view, &["no_trial"]) {
        lines.push(quiet(none));
        return lines;
    }
    let fixed = ID_WIDTH + GAIN_WIDTH + DECISION_WIDTH + LABEL_ROOM + 9;
    let room = width.saturating_sub(fixed).max(12);
    let header = format!(
        " {:<ID_WIDTH$}  {:<room$}  {:>GAIN_WIDTH$}  {:<DECISION_WIDTH$}  LABEL",
        "TRIAL", "HYPOTHESIS", "GAIN · 90%", "DECISION"
    );
    lines.push(Line::styled(header, Style::default().fg(MUTED)));
    for row in rows(&view["trials"]) {
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {:<ID_WIDTH$}  ", text(row, &["id"]).unwrap_or("—")),
                Style::default().fg(PAPER),
            ),
            Span::styled(
                format!(
                    "{:<room$}  ",
                    clipped(text(row, &["hypothesis"]).unwrap_or("—"), room)
                ),
                Style::default().fg(GREY),
            ),
            Span::styled(
                format!("{:>GAIN_WIDTH$}  ", text(row, &["gain"]).unwrap_or("—")),
                toned(text(row, &["gain_tone"])),
            ),
            Span::styled(
                format!(
                    "{:<DECISION_WIDTH$}  ",
                    text(row, &["decision"]).unwrap_or("—")
                ),
                toned(text(row, &["decision_tone"])),
            ),
            Span::styled(
                text(row, &["label"]).unwrap_or("—").to_owned(),
                toned(text(row, &["label_tone"])),
            ),
        ]));
    }
    lines
}

fn clipped(words: &str, room: usize) -> String {
    if words.chars().count() <= room {
        return words.to_owned();
    }
    let kept: String = words.chars().take(room.saturating_sub(1)).collect();
    format!("{kept}…")
}

fn toned(tone: Option<&str>) -> Style {
    let color: Color = match tone {
        Some("good") => SAGE,
        Some("bad") => LOSS,
        Some("warn") => WARN,
        Some("faint") => FAINT,
        _ => PAPER,
    };
    Style::default().fg(color)
}

fn said(words: &str, width: usize, color: Color) -> Vec<Line<'static>> {
    wrap(words, width.saturating_sub(2))
        .into_iter()
        .map(|line| Line::styled(format!(" {line}"), Style::default().fg(color)))
        .collect()
}

fn notice(app: &App, lines: &mut Vec<Line<'static>>, width: usize) {
    if let Some(words) = app.notice.as_deref() {
        lines.push(Line::raw(""));
        lines.extend(said(words, width, WARN));
    }
}

/// The footer's keys on s31, before esc.
pub(crate) fn keys(left: &mut Vec<Span<'static>>) {
    let key = Style::default().fg(PAPER).add_modifier(Modifier::BOLD);
    for (name, what) in [("p", " pause   "), ("r", " report   "), ("e", " trials   ")] {
        left.push(Span::styled(name, key));
        left.push(Span::styled(what, Style::default().fg(MUTED)));
    }
}

/// p pauses the open campaign or resumes a paused one, r reads the end report, e opens the experiments.
pub(crate) fn key(app: &mut App, code: KeyCode, wiring: &Wiring) {
    match code {
        KeyCode::Char('p') => steer(app, wiring, None),
        KeyCode::Char('r') => {
            let id = app
                .panel_view
                .as_ref()
                .and_then(|view| text(view, &["id"]))
                .map(str::to_owned);
            act(app, wiring, "campaign.report", json!({"id": id}));
        }
        KeyCode::Char('e') => crate::open(app, Panel::Experiments, wiring),
        _ => {}
    }
}

/// The slash forms: /campaign new <objective>, pause, resume and report.
pub(crate) fn slash(app: &mut App, rest: &str, wiring: &Wiring) {
    crate::open(app, Panel::Campaign, wiring);
    let (verb, words) = rest.split_once(' ').unwrap_or((rest, ""));
    match verb {
        "new" if words.trim().is_empty() => app.notice = Some(NO_OBJECTIVE.to_owned()),
        "new" => act(
            app,
            wiring,
            "campaign.open",
            json!({"objective": words.trim()}),
        ),
        "pause" => steer(app, wiring, Some(false)),
        "resume" => steer(app, wiring, Some(true)),
        "report" => act(app, wiring, "campaign.report", json!({})),
        "stop" => app.notice = Some(NO_STOP.to_owned()),
        _ => app.notice = Some(FORMS.to_owned()),
    }
}

fn steer(app: &mut App, wiring: &Wiring, resume: Option<bool>) {
    app.notice = Some("Asking campaign.transition…".to_owned());
    let notes = wiring.notes.clone();
    thread::spawn(move || {
        let outcome = crate::tool("campaign.status", json!({})).and_then(|status| {
            let target = status["resume_target"].as_str().map(str::to_owned);
            match (resume, target) {
                (Some(true) | None, Some(state)) => moved(&state, RESUMED_HERE),
                (Some(true), None) => Err(format!(
                    "{} is {}; only a paused campaign, or one waiting for input, resumes.",
                    text(&status, &["id"]).unwrap_or("—"),
                    text(&status, &["state"]).unwrap_or("—")
                )),
                _ => moved("paused", PAUSED_HERE),
            }
        });
        let _ = notes.send(Note::Acted(outcome));
    });
}

fn moved(to: &str, reason: &str) -> Result<String, String> {
    crate::tool("campaign.transition", json!({"to": to, "reason": reason})).map(|value| {
        if value["ok"] == json!(true) {
            format!(
                "Moved from {} to {} ({}).",
                text(&value, &["from"]).unwrap_or("—"),
                text(&value, &["to"]).unwrap_or("—"),
                text(&value, &["transition_id"]).unwrap_or("—")
            )
        } else {
            format!(
                "The campaign stays {}: {}'s guard did not pass. {}",
                text(&value, &["from"]).unwrap_or("—"),
                text(&value, &["guard", "id"]).unwrap_or("—"),
                text(&value, &["guard", "why"]).unwrap_or("—")
            )
        }
    })
}

fn act(app: &mut App, wiring: &Wiring, name: &'static str, args: Value) {
    app.notice = Some(format!("Asking {name}…"));
    let notes = wiring.notes.clone();
    thread::spawn(move || {
        let outcome = crate::tool(name, args).map(|value| answered(name, &value));
        let _ = notes.send(Note::Acted(outcome));
    });
}

fn answered(name: &str, value: &Value) -> String {
    let id = text(value, &["id"]).unwrap_or("—");
    if name == "campaign.open" {
        return format!(
            "Opened {id} for {} · {}.",
            text(value, &["owner"]).unwrap_or("—"),
            text(value, &["state"]).unwrap_or("—")
        );
    }
    let kept = rows(&value["trials"]).len();
    format!(
        "{id} ended {}: its report keeps {kept} {}, the failed and negative ones too, and its pending server results unknown; forager campaign report prints it.",
        text(value, &["outcome"]).unwrap_or("—"),
        if kept == 1 { "trial" } else { "trials" }
    )
}
