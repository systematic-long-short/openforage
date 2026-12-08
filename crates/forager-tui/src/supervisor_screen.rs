use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::view::{GREY, MUTED, PAPER, SAGE, WARN, heading, quiet, text, wrap};

const LABEL: usize = 34;

pub(crate) fn lines(view: &Value, width: usize) -> Vec<Line<'static>> {
    let supervisor = &view["supervisor"];
    let mut lines = vec![Line::raw(""), state_line(supervisor), Line::raw("")];
    let release = text(supervisor, &["release"]).unwrap_or("—");
    lines.push(fact(&format!("{release} · no edits of its own"), "release"));
    lines.push(fact("—", "last good version: not in this build"));
    let spent = view["spent_today_usd"].as_f64().unwrap_or(0.0);
    let cap = view["cap_usd"]
        .as_f64()
        .map_or_else(|| "—".to_owned(), |cap| format!("${cap:.2}"));
    lines.push(fact(&format!("${spent:.2} of {cap}"), "spent today"));
    let owed = text(view, &["owed", "display"])
        .map_or_else(|| "—".to_owned(), |owed| format!("{owed} USDC"));
    let source = if text(view, &["owed", "display"]).is_some() {
        "owed · from the central ledger"
    } else {
        "owed · the ledger is unavailable (/earnings)"
    };
    lines.push(fact(&owed, source));
    lines.push(Line::raw(""));
    lines.extend([
        heading("Waiting for you"),
        quiet(
            "Nothing is waiting for you: proposals that need a person are not in this build yet.",
        ),
    ]);
    lines.push(Line::raw(""));
    lines.extend(decisions(view));
    lines.push(Line::raw(""));
    lines.push(fact(
        "never",
        "went back to the last good version (going back is not in this build)",
    ));
    lines.push(fact(
        "none",
        "web read today (web reading is not in this build)",
    ));
    lines.push(Line::raw(""));
    lines.extend(reach(view, width));
    lines
}

fn state_line(supervisor: &Value) -> Line<'static> {
    let mark = |on: bool| if on { ("● ", SAGE) } else { ("○ ", MUTED) };
    let sandbox = text(supervisor, &["sandbox"]) == Some("on");
    let editing = text(supervisor, &["self_edit"]) == Some("on");
    let reason = text(supervisor, &["reason"]).map_or_else(String::new, |reason| {
        format!(" ({})", reason.replace('_', " "))
    });
    let (sandbox_mark, sandbox_colour) = mark(sandbox);
    let (edit_mark, edit_colour) = mark(editing);
    Line::from(vec![
        Span::styled(
            " Supervisor ",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            "drawn here, not by the agent   ",
            Style::default().fg(MUTED),
        ),
        Span::styled(sandbox_mark, Style::default().fg(sandbox_colour)),
        Span::styled(
            format!("sandbox {}{reason}   ", if sandbox { "on" } else { "off" }),
            Style::default().fg(GREY),
        ),
        Span::styled(edit_mark, Style::default().fg(edit_colour)),
        Span::styled(
            format!("self-editing {}", if editing { "on" } else { "off" }),
            Style::default().fg(GREY),
        ),
    ])
}

fn fact(value: &str, label: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {value:<LABEL$}"), Style::default().fg(PAPER)),
        Span::styled(label.to_owned(), Style::default().fg(MUTED)),
    ])
}

fn decisions(view: &Value) -> Vec<Line<'static>> {
    let rows = view["decisions"].as_array().map_or(&[][..], Vec::as_slice);
    let mut lines = vec![heading("Last decisions")];
    if rows.is_empty() {
        lines.push(quiet("No playbook decision yet."));
    }
    for row in rows {
        let at = text(row, &["at"]).map_or_else(String::new, |at| {
            at.get(..16).unwrap_or(at).replace('T', " ")
        });
        let miner = text(row, &["miner"]).unwrap_or_default();
        let action = text(row, &["action"]).unwrap_or_default();
        let entry = text(row, &["entry"]).map_or_else(String::new, |entry| format!(" {entry}"));
        let version = row["version"]
            .as_u64()
            .map_or_else(String::new, |version| format!(" · {miner} v{version}"));
        lines.push(Line::from(vec![
            Span::styled(format!(" {at:<18}"), Style::default().fg(MUTED)),
            Span::styled(
                format!("{action}{entry}{version}"),
                Style::default().fg(PAPER),
            ),
        ]));
    }
    lines
}

fn reach(view: &Value, width: usize) -> Vec<Line<'static>> {
    let said = if view["supervisor"]["sandbox"] == "on" {
        "Out of the agent's reach: your keys, your limit, the judge and your rules."
    } else if view["run_code"].as_bool() == Some(true) {
        "The sandbox is off, so code an agent writes runs with your user's permissions and could reach your keys. Turn running code off with forager settings set agents.run_code=false."
    } else {
        "The sandbox is off and agents run no code of their own here (agents.run_code is off): they act only through the tools, and the supervisor holds your model keys and your spending limit."
    };
    let colour =
        if view["supervisor"]["sandbox"] != "on" && view["run_code"].as_bool() == Some(true) {
            WARN
        } else {
            GREY
        };
    wrap(said, width.saturating_sub(2))
        .into_iter()
        .map(|line| Line::styled(format!(" {line}"), Style::default().fg(colour)))
        .collect()
}
