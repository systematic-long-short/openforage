use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::App;
use crate::view::{GREY, MUTED, PAPER, SAGE, text};

pub(crate) fn lines(app: &App, view: &Value) -> Vec<Line<'static>> {
    let address = text(view, &["address"]).unwrap_or("—").to_owned();
    let mut lines = vec![
        Line::raw(""),
        Line::styled(
            " Export the wallet key",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Line::raw(""),
        Line::styled(
            format!(
                " This writes the private key of {address} to a file. Anyone with it can move your USDC."
            ),
            Style::default().fg(GREY),
        ),
        Line::styled(
            " Agents cannot do this. Only a person at this keyboard can.",
            Style::default().fg(GREY),
        ),
        Line::raw(""),
    ];
    match app.export_last4.as_deref() {
        None => lines.push(prompt(
            "Type the last 4 characters of the address: ",
            &app.input,
        )),
        Some(typed) => {
            lines.push(Line::from(vec![
                Span::styled(" Last 4 characters: ", Style::default().fg(MUTED)),
                Span::styled(typed.to_owned(), Style::default().fg(PAPER)),
            ]));
            lines.push(prompt("Write it to which file? ", &app.input));
        }
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        " enter confirm   esc cancel",
        Style::default().fg(MUTED),
    ));
    lines
}

fn prompt(question: &str, typed: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {question}"), Style::default().fg(PAPER)),
        Span::styled(
            typed.to_owned(),
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled("▍", Style::default().fg(SAGE)),
    ])
}
