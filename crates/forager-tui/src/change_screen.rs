use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::App;
use crate::view::{GREY, MUTED, PAPER, WARN, heading, quiet, text, wrap};

/// The body of screen s20, one playbook change, at the panel's inner width.
pub(crate) fn lines(app: &App, view: &Value, width: usize) -> Vec<Line<'static>> {
    if let Some(empty) = text(view, &["empty"]) {
        return vec![Line::raw(""), quiet(empty)];
    }
    let mut lines = vec![
        Line::raw(""),
        top(view),
        Line::raw(""),
        heading("What changed"),
    ];
    for pair in rows(&view["changed"]) {
        lines.extend(fact(
            "Before",
            text(pair, &["before"]).unwrap_or("—"),
            width,
        ));
        lines.extend(fact("Now", text(pair, &["now"]).unwrap_or("—"), width));
    }
    section(&mut lines, "Why it was tried", text(view, &["why"]), width);
    lines.extend(test(&view["test"], width));
    for (title, key) in [
        ("How sure", "sure"),
        ("Decision", "decision"),
        ("Since then", "since"),
    ] {
        section(&mut lines, title, text(view, &[key]), width);
    }
    if let Some(undo) = text(view, &["undo"]) {
        lines.push(Line::raw(""));
        lines.extend(said(undo, width, MUTED));
    }
    if let Some(notice) = app.notice.as_deref() {
        lines.push(Line::raw(""));
        lines.extend(said(notice, width, WARN));
    }
    lines
}

fn rows(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn top(view: &Value) -> Line<'static> {
    let parts: Vec<&str> = rows(&view["top"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut spans = vec![Span::raw(" ")];
    for (index, part) in parts.iter().enumerate() {
        let style = if index == 0 {
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(GREY)
        };
        spans.push(Span::styled((*part).to_owned(), style));
        spans.push(Span::raw("   "));
    }
    Line::from(spans)
}

fn said(words: &str, width: usize, color: ratatui::style::Color) -> Vec<Line<'static>> {
    wrap(words, width.saturating_sub(2))
        .into_iter()
        .map(|line| Line::styled(format!(" {line}"), Style::default().fg(color)))
        .collect()
}

fn fact(label: &str, words: &str, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![Line::styled(format!(" {label}"), Style::default().fg(GREY))];
    lines.extend(
        wrap(words, width.saturating_sub(4))
            .into_iter()
            .map(|line| Line::styled(format!("   {line}"), Style::default().fg(PAPER))),
    );
    lines
}

fn section(lines: &mut Vec<Line<'static>>, title: &str, words: Option<&str>, width: usize) {
    if let Some(words) = words {
        lines.push(Line::raw(""));
        lines.push(heading(title));
        lines.extend(said(words, width, PAPER));
    }
}

fn test(test: &Value, width: usize) -> Vec<Line<'static>> {
    if test.is_null() {
        return Vec::new();
    }
    let mut lines = vec![Line::raw(""), heading("The test")];
    lines.extend(said(
        text(test, &["design"]).unwrap_or_default(),
        width,
        MUTED,
    ));
    for row in rows(&test["rows"]) {
        lines.extend(fact(
            text(row, &["label"]).unwrap_or_default(),
            text(row, &["text"]).unwrap_or("—"),
            width,
        ));
    }
    lines
}
