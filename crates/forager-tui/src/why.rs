use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::view::{GREY, MUTED, PAPER, SAGE, WARN, heading, quiet, text, wrap};

const LABEL: usize = 16;
const FIELDS: [(&str, &str); 3] = [
    ("label", "label"),
    ("what it means", "description"),
    ("what to do", "recovery"),
];
const STAGES: [(&str, &str); 3] = [
    ("in-sample checks", "is_rejected"),
    ("out-of-sample", "os_failed"),
    ("useful", "not_useful"),
];

pub(crate) fn lines(view: &Value, width: usize) -> Vec<Line<'static>> {
    let reason = &view["reason"];
    let mut lines = vec![Line::raw(""), title(view), Line::raw("")];
    if reason.is_null() {
        lines.push(quiet(
            "The server gave this submission no reason: it was not rejected.",
        ));
    }
    for (label, key) in FIELDS {
        if let Some(said) = text(reason, &[key]) {
            lines.extend(field(label, said, width));
        }
    }
    if let Some(measured) = measured(&reason["machine"]) {
        lines.extend(field("measured", &measured, width));
    }
    if let Some(status) = text(view, &["status"]) {
        lines.extend([Line::raw(""), heading("Track"), track(status)]);
    }
    lines.push(Line::raw(""));
    lines.push(playbook(view));
    lines
}

fn title(view: &Value) -> Line<'static> {
    let Some(id) = text(view, &["submission"]) else {
        let key = text(&view["reason"], &["key"]).unwrap_or("—");
        return Line::styled(
            format!(" Reason {key}"),
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        );
    };
    let status = text(view, &["status"]).unwrap_or_default();
    Line::from(vec![
        Span::styled(
            format!(" Signal {}", id.get(..4).unwrap_or(id)),
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!(" · {}", outcome(status)), Style::default().fg(GREY)),
    ])
}

fn outcome(status: &str) -> &'static str {
    if status.ends_with("_not_useful")
        || status.ends_with("_os_failed")
        || status.ends_with("_is_rejected")
    {
        "not accepted"
    } else if status.ends_with("_useful") {
        "accepted"
    } else {
        "in review"
    }
}

fn field(label: &str, said: &str, width: usize) -> Vec<Line<'static>> {
    let room = width.saturating_sub(LABEL + 2);
    wrap(said, room)
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let lead = if index == 0 {
                format!(" {label:<LABEL$}")
            } else {
                " ".repeat(LABEL + 1)
            };
            Line::from(vec![
                Span::styled(lead, Style::default().fg(MUTED)),
                Span::styled(line, Style::default().fg(PAPER)),
            ])
        })
        .collect()
}

fn number(value: &Value) -> Option<String> {
    value
        .as_f64()
        .map(|number| format!("{number}"))
        .or_else(|| value.as_str().map(ToOwned::to_owned))
}

fn measured(machine: &Value) -> Option<String> {
    let metric = text(machine, &["metric"])?;
    let value = number(&machine["value"]).map_or_else(String::new, |value| format!(" {value}"));
    let limit =
        number(&machine["threshold"]).map_or_else(String::new, |limit| format!(" · limit {limit}"));
    Some(format!("{}{value}{limit}", metric.replace('_', " ")))
}

fn track(status: &str) -> Line<'static> {
    let failed_at = STAGES
        .iter()
        .position(|(_, failed)| status.ends_with(failed));
    let useful = status.ends_with("_useful") && failed_at.is_none();
    let mut spans = vec![
        Span::styled(" found ", Style::default().fg(GREY)),
        Span::styled("✓", Style::default().fg(SAGE)),
    ];
    for (index, (stage, _)) in STAGES.iter().enumerate() {
        let after = failed_at.is_some_and(|failed| index > failed);
        spans.push(Span::styled(
            format!(" → {stage} "),
            Style::default().fg(if after { MUTED } else { GREY }),
        ));
        if failed_at == Some(index) {
            spans.push(Span::styled("✕", Style::default().fg(WARN)));
        } else if useful || failed_at.is_some_and(|failed| index < failed) {
            spans.push(Span::styled("✓", Style::default().fg(SAGE)));
        }
    }
    Line::from(spans)
}

fn playbook(view: &Value) -> Line<'static> {
    let entries: Vec<&str> = view["playbook"]
        .as_array()
        .map_or_else(Default::default, |ids| ids.iter().filter_map(Value::as_str).collect());
    if entries.is_empty() {
        return quiet("No playbook entry covers this reason yet.");
    }
    Line::from(vec![
        Span::styled(" Playbook  ", Style::default().fg(MUTED)),
        Span::styled(entries.join(", "), Style::default().fg(PAPER)),
    ])
}
