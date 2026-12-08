use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use serde_json::Value;

use crate::view::{GREY, PAPER, SAGE, heading, quiet, text};

pub(crate) fn lines(view: &Value) -> Vec<Line<'static>> {
    let mut out = vec![Line::raw("")];
    out.push(heading("Thread"));
    out.push(Line::styled(
        format!(
            " thread {} · template {} · tried {} · sent {}",
            shown(&view["id"]),
            shown(&view["template"]),
            shown(&view["tried"]),
            shown(&view["sent"])
        ),
        Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
    ));
    out.push(Line::styled(
        format!(" settings: {}", view["settings"]),
        Style::default().fg(GREY),
    ));
    out.push(Line::styled(
        format!(" era: {}", view["era"]),
        Style::default().fg(GREY),
    ));
    if let Some(err) = text(view, &["last_error"]) {
        out.push(quiet(&format!("last error: {err}")));
    }
    out.push(Line::raw(""));
    out.push(heading("Experiments"));
    let rows = view["experiments"].as_array().map_or(&[][..], Vec::as_slice);
    if rows.is_empty() {
        out.push(quiet("No experiments recorded for this thread yet."));
    } else {
        for row in rows.iter().take(12) {
            out.push(Line::styled(
                format!(
                    " {} · {} · {} · {}",
                    shown(&row["id"]),
                    shown(&row["label"]),
                    shown(&row["decision"]),
                    shown(&row["hypothesis"])
                ),
                Style::default().fg(SAGE),
            ));
        }
    }
    out
}

fn shown(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}
