use ratatui::style::Style;
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::view::{GREY, MUTED, PAPER, SAGE, WARN, heading, quiet, text, wrap};

const COLUMNS: [(&str, usize); 3] = [("File", 30), ("For", 16), ("What it says", 44)];

pub(crate) fn lines(view: &Value, width: usize) -> Vec<Line<'static>> {
    let files = view["files"].as_array().map_or(&[][..], Vec::as_slice);
    let mut lines = vec![Line::raw(""), header(view, files), Line::raw("")];
    if files.is_empty() {
        let folder = text(view, &["folder"]).unwrap_or("~/.forager");
        let words = format!(
            "No rules yet. Write {folder}/AGENTS.md, rules/<name>.md (front matter applies_to: lead, signals, views or all) or skills/<name>/SKILL.md; each agent reads them at its next turn."
        );
        lines.extend(
            wrap(&words, width.saturating_sub(2))
                .into_iter()
                .map(|line| quiet(&line)),
        );
        return lines;
    }
    let mut titles: Vec<Span<'static>> = COLUMNS
        .iter()
        .map(|(name, room)| Span::styled(format!(" {name:<room$}"), Style::default().fg(MUTED)))
        .collect();
    titles.push(Span::styled(" State", Style::default().fg(MUTED)));
    lines.push(Line::from(titles));
    lines.extend(files.iter().map(row));
    lines.push(Line::raw(""));
    lines.extend(suggestions(view));
    if view["limits_known"].as_array().is_none_or(Vec::is_empty) {
        lines.push(Line::raw(""));
        lines.push(quiet("Depth and node lines are checked once an era is synced; the tools refuse a graph over the era's limits either way."));
    }
    lines
}

fn header(view: &Value, files: &[Value]) -> Line<'static> {
    let folder = text(view, &["folder"]).unwrap_or("~/.forager");
    let count = |prefix: &str| {
        files
            .iter()
            .filter(|file| text(file, &["path"]).is_some_and(|path| path.starts_with(prefix)))
            .count()
    };
    let agents_file = if files
        .iter()
        .any(|file| text(file, &["path"]) == Some("AGENTS.md"))
    {
        " · AGENTS.md"
    } else {
        ""
    };
    let last = view["last_read_at_ms"].as_i64().map_or_else(
        || "not read by an agent yet".to_owned(),
        |at| format!("last {}", clock(at)),
    );
    Line::from(vec![
        Span::styled(
            format!(
                " {folder}{agents_file} · {} rules · {} skills",
                count("rules/"),
                count("skills/")
            ),
            Style::default().fg(PAPER),
        ),
        Span::styled(
            format!("  │  read at each agent's turn · {last}"),
            Style::default().fg(MUTED),
        ),
    ])
}

fn clock(at_ms: i64) -> String {
    let minutes = at_ms.div_euclid(60_000).rem_euclid(1440);
    format!("{:02}:{:02} UTC", minutes / 60, minutes % 60)
}

fn applies(file: &Value) -> String {
    let names: Vec<String> = file["applies_to"]
        .as_array()
        .map_or_else(Vec::new, |names| {
            names
                .iter()
                .filter_map(Value::as_str)
                .map(|name| {
                    if name == "all" {
                        name.to_owned()
                    } else {
                        capital(name)
                    }
                })
                .collect()
        });
    names.join(", ")
}

fn capital(name: &str) -> String {
    let mut letters = name.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

fn cell(said: &str, room: usize) -> String {
    let shown: String = said.chars().take(room.saturating_sub(1)).collect();
    format!(" {shown:<room$}")
}

fn row(file: &Value) -> Line<'static> {
    let path = text(file, &["path"]).unwrap_or("—");
    let shown_path = path.strip_suffix("SKILL.md").unwrap_or(path);
    let [(_, first), (_, second), (_, third)] = COLUMNS;
    let mut spans = vec![
        Span::styled(cell(shown_path, first), Style::default().fg(PAPER)),
        Span::styled(cell(&applies(file), second), Style::default().fg(GREY)),
        Span::styled(
            cell(text(file, &["says"]).unwrap_or_default(), third),
            Style::default().fg(GREY),
        ),
    ];
    if file["state"] == "ignored" {
        let line = file["line"]
            .as_u64()
            .map_or_else(String::new, |line| format!("line {line}: "));
        spans.push(Span::styled(
            format!(
                " ignored, {line}{}",
                text(file, &["meets"]).unwrap_or_default()
            ),
            Style::default().fg(WARN),
        ));
    } else {
        let kernel = if file["code"].as_array().is_some_and(|code| !code.is_empty()) {
            " · in its agents' kernels"
        } else {
            ""
        };
        spans.push(Span::styled(
            format!(" loaded{kernel}"),
            Style::default().fg(SAGE),
        ));
    }
    Line::from(spans)
}

fn suggestions(view: &Value) -> Vec<Line<'static>> {
    let waiting = view["suggestions"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let mut lines = vec![heading("Suggested by the agents")];
    if waiting.is_empty() {
        lines.push(quiet("No suggestions waiting. No agent edits your files."));
    }
    for suggestion in waiting {
        let from = text(suggestion, &["from"]).map_or_else(String::new, capital);
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {from} · {}: ", text(suggestion, &["path"]).unwrap_or("—")),
                Style::default().fg(MUTED),
            ),
            Span::styled(
                text(suggestion, &["text"]).unwrap_or_default().to_owned(),
                Style::default().fg(PAPER),
            ),
        ]));
    }
    lines
}
