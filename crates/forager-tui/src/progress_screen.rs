use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::view::{GREY, MUTED, PAPER, SAGE, WARN, heading, quiet, text};
use crate::{Agent, App};

pub(crate) fn title(app: &App) -> String {
    match app.agent {
        Agent::Views => "Views · progress".to_owned(),
        _ => "Signals · progress".to_owned(),
    }
}

pub(crate) fn lines(app: &App, view: &Value) -> Vec<Line<'static>> {
    let key = match app.agent {
        Agent::Views => "views",
        _ => "signals",
    };
    let obj = if view.get("name").is_some() {
        view
    } else {
        &view[key]
    };
    let mut out = vec![Line::raw("")];
    out.push(heading("Objective · last 30 days"));
    let name = text(obj, &["name"]).unwrap_or("score");
    let score_line = if let Some(val) = obj["value"].as_f64() {
        format!(" {name}: {val:.4}")
    } else {
        let reason = text(obj, &["reason"]).unwrap_or("no_results_yet");
        format!(" {name}: — ({reason})")
    };
    out.push(Line::styled(
        score_line,
        Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
    ));
    out.push(Line::raw(""));
    out.push(heading("Live experiment"));
    if let Some(exp) = obj["experiment"].as_object() {
        let id = exp.get("id").and_then(Value::as_str).unwrap_or("—");
        let effect = exp.get("effect").and_then(Value::as_object);
        let desc = match effect.and_then(|e| e.get("delta").and_then(Value::as_f64)) {
            Some(delta) => format!(" {id} · delta {delta:+.4}"),
            None => format!(" {id} · no result yet"),
        };
        out.push(Line::styled(desc, Style::default().fg(SAGE)));
    } else {
        out.push(quiet("No live experiment right now."));
    }
    out.push(Line::raw(""));
    out.push(heading("The climb"));
    let climb = &obj["climb"];
    let state = text(climb, &["state"]).unwrap_or("flat");
    let since = climb["since_last_keep"].as_u64().unwrap_or(0);
    let reason = text(climb, &["reason"]);
    let colour = if state == "climbing" { SAGE } else { MUTED };
    out.push(Line::from(vec![
        Span::styled(format!(" {state} "), Style::default().fg(colour)),
        Span::styled(
            format!("· {since} decided since last keep"),
            Style::default().fg(GREY),
        ),
    ]));
    if let Some(why) = reason {
        out.push(quiet(why));
    }
    if let Some(kept) = climb["kept"].as_array()
        && !kept.is_empty()
    {
        for row in kept.iter().take(6) {
            out.push(Line::styled(
                format!(
                    " v{} · {} · exp {}",
                    shown(&row["version"]),
                    shown(&row["entry"]),
                    shown(&row["experiment"])
                ),
                Style::default().fg(PAPER),
            ));
        }
    }
    out.push(Line::raw(""));
    out.push(heading("Checks & funnel"));
    out.push(Line::styled(
        format!(" checks: {}", obj["checks"]),
        Style::default().fg(GREY),
    ));
    out.push(Line::styled(
        format!(" funnel: {}", obj["funnel"]),
        Style::default().fg(GREY),
    ));
    if let Some(notice) = app.notice.as_deref() {
        out.push(Line::raw(""));
        out.push(Line::styled(format!(" {notice}"), Style::default().fg(WARN)));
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
