use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use serde_json::Value;

use crate::view::{CANVAS, GREY, MUTED, PAPER, SAGE, WARN, spaced, text, wrap};
use crate::{App, FirstRun};

pub(crate) const TERMS_URL: &str = "https://openforage.ai/terms";
const SIGNALS: &str = "Your agent searches for formulas over market data that predict price moves. Useful and accepted signals are paid in USDC.";
const MOVE_ON: &str = "You can move on now. It keeps downloading in the background, and if it stops, it carries on from where it was.";
const NAMES: [(&str, &str); 8] = [
    ("chatgpt-plan", "ChatGPT Plus / Pro"),
    ("claude-plan", "Claude Code Plan"),
    ("gemini-plan", "Gemini CLI Plan"),
    ("openrouter", "OpenRouter"),
    ("anthropic", "Anthropic"),
    ("openai", "OpenAI"),
    ("google", "Google Gemini API"),
    ("moonshot", "Moonshot (Kimi)"),
];
const KEYS: [&str; 5] = [
    "↑↓ space scroll   enter / a accept   d decline   o open in a browser",
    "↑↓ choose   enter connect   s skip for now   esc back",
    "↑↓ choose   enter continue   esc back",
    "enter continue   esc back",
    "enter start   esc back",
];

pub(crate) fn draw(frame: &mut Frame<'_>, app: &App, run: &FirstRun) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(CANVAS)), area);
    let [body, foot] = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).areas(area);
    let inner = Rect {
        x: body.x.saturating_add(1),
        width: body.width.saturating_sub(2),
        ..body
    };
    let view = app.first_view.as_ref().unwrap_or(&Value::Null);
    if run.step == 1 {
        terms(frame, view, run, inner);
    } else {
        let lines = match run.step {
            2 => providers(view, run, usize::from(inner.width)),
            3 => wallet(view, run, usize::from(inner.width)),
            4 => data(view, usize::from(inner.width)),
            _ => mine(view, usize::from(inner.width)),
        };
        frame.render_widget(Paragraph::new(lines), inner);
    }
    frame.render_widget(Paragraph::new(foot_line(run, foot.width)), foot);
}

fn foot_line(run: &FirstRun, width: u16) -> Line<'static> {
    let keys = KEYS
        .get(usize::from(run.step.saturating_sub(1)))
        .copied()
        .unwrap_or_default();
    spaced(
        vec![Span::styled(format!(" {keys}"), Style::default().fg(MUTED))],
        vec![Span::styled(
            format!("step {} of 5 ", run.step),
            Style::default().fg(MUTED),
        )],
        width,
    )
}

fn plain(line: &str) -> (String, bool) {
    let heading = line.starts_with('#');
    (
        line.trim_start_matches('#').trim().replace("**", ""),
        heading,
    )
}

pub(crate) fn terms_lines(view: &Value, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    for raw in text(view, &["terms", "text"]).unwrap_or_default().lines() {
        let (said, heading) = plain(raw);
        let style = if heading {
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(GREY)
        };
        if said.is_empty() {
            lines.push(Line::raw(""));
        }
        lines.extend(
            wrap(&said, width)
                .into_iter()
                .map(|part| Line::styled(part, style)),
        );
    }
    lines
}

fn terms(frame: &mut Frame<'_>, view: &Value, run: &FirstRun, area: Rect) {
    let [head, pane, state] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(3),
        Constraint::Length(2),
    ])
    .areas(area);
    let version = text(view, &["terms", "version"]).unwrap_or("—");
    frame.render_widget(
        Paragraph::new(vec![
            Line::styled(" OpenForage Terms and Conditions", Style::default().fg(PAPER).add_modifier(Modifier::BOLD)),
            Line::styled(format!(" Version {version} · openforage.ai/terms · Privacy notice: openforage.ai/privacy"), Style::default().fg(MUTED)),
        ]),
        head,
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED));
    let inside = block.inner(pane);
    let lines = terms_lines(view, usize::from(inside.width.saturating_sub(2)));
    let total = lines.len().max(1);
    let shown: Vec<Line<'static>> = lines
        .into_iter()
        .skip(usize::from(run.scroll))
        .take(usize::from(inside.height))
        .collect();
    frame.render_widget(block, pane);
    frame.render_widget(
        Paragraph::new(shown),
        Rect {
            x: inside.x.saturating_add(1),
            width: inside.width.saturating_sub(2),
            ..inside
        },
    );
    let seen = (usize::from(run.scroll) + usize::from(inside.height)).min(total);
    let read = seen.saturating_mul(100) / total;
    let mut left = vec![Span::styled(
        format!(
            " {read}% read{}",
            if read < 100 {
                " · scroll for more"
            } else {
                ""
            }
        ),
        Style::default().fg(MUTED),
    )];
    if let Some(said) = run.busy.as_deref() {
        left.push(Span::styled(
            format!("   {said}"),
            Style::default().fg(WARN),
        ));
    }
    let right = vec![
        Span::styled(
            " Accept ",
            Style::default()
                .fg(CANVAS)
                .bg(SAGE)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  "),
        Span::styled(
            " Decline ",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
    ];
    frame.render_widget(Paragraph::new(spaced(left, right, state.width)), state);
}

fn name_of(id: &str) -> &str {
    NAMES
        .iter()
        .find(|(key, _)| *key == id)
        .map_or(id, |(_, name)| name)
}

fn providers(view: &Value, run: &FirstRun, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::raw(""),
        Line::styled(
            " Welcome to OpenForage. Connect a model for your agents.",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Line::styled(
            " Your agents use it to search for signals and to build views.",
            Style::default().fg(GREY),
        ),
        Line::raw(""),
        Line::styled(
            format!(" {:<20}{:<12}{}", "Provider", "How", "Status"),
            Style::default().fg(MUTED),
        ),
    ];
    let rows = view["providers"].as_array().map_or(&[][..], Vec::as_slice);
    for (index, row) in rows.iter().enumerate() {
        let id = text(row, &["id"]).unwrap_or_default();
        let ready = row["ready"].as_bool() == Some(true);
        let marker = if index == run.chosen { "›" } else { " " };
        lines.push(Line::from(vec![
            Span::styled(
                format!("{marker}{:<20}", name_of(id)),
                Style::default().fg(PAPER),
            ),
            Span::styled(
                format!("{:<12}", text(row, &["how"]).unwrap_or_default()),
                Style::default().fg(GREY),
            ),
            Span::styled(
                text(row, &["status"]).unwrap_or_default().to_owned(),
                Style::default().fg(if ready { SAGE } else { MUTED }),
            ),
        ]));
    }
    lines.push(quiet_line("Everything else in the live catalogue connects with forager connect <provider> in a terminal."));
    lines.push(Line::raw(""));
    lines.extend(entry_line(run, "key", width));
    lines
}

fn quiet_line(said: &str) -> Line<'static> {
    Line::styled(format!(" {said}"), Style::default().fg(MUTED))
}

fn entry_line(run: &FirstRun, what: &str, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if run.typing {
        lines.push(Line::from(vec![
            Span::styled(format!(" Paste the {what}: "), Style::default().fg(PAPER)),
            Span::styled(
                "•".repeat(run.typed.chars().count()),
                Style::default().fg(PAPER),
            ),
            Span::styled("▍", Style::default().fg(SAGE)),
        ]));
    }
    if let Some(said) = run.busy.as_deref() {
        for wrapped in wrap(said, width.saturating_sub(2).max(20)) {
            lines.push(Line::styled(
                format!(" {wrapped}"),
                Style::default().fg(WARN),
            ));
        }
    }
    lines
}

fn wallet(view: &Value, run: &FirstRun, width: usize) -> Vec<Line<'static>> {
    let options = [
        (
            "Create a new wallet for this agent",
            "recommended",
            "The key is written to ~/.openforage/data/wallet.key (owner-only). Back it up: anyone with it can move your USDC.",
        ),
        (
            "Use a key you already have",
            "",
            "Paste a private key or point to a key file. It is copied to the same owner-only file.",
        ),
    ];
    let mut lines = vec![
        Line::raw(""),
        Line::styled(
            " Where should OpenForage pay your agent?",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Line::raw(""),
    ];
    for (index, (title, tag, said)) in options.iter().enumerate() {
        let dot = if index == run.chosen { "●" } else { "○" };
        lines.push(Line::from(vec![
            Span::styled(format!(" {dot} {title}  "), Style::default().fg(PAPER)),
            Span::styled((*tag).to_owned(), Style::default().fg(SAGE)),
        ]));
        lines.push(quiet_line(&format!("   {said}")));
    }
    if let Some(address) = text(view, &["wallet", "address"]) {
        lines.extend([
            Line::raw(""),
            Line::styled(
                format!(" Address {address}   Payouts USDC on Arbitrum One, sent to this address"),
                Style::default().fg(GREY),
            ),
        ]);
    }
    lines.push(Line::raw(""));
    lines.extend(entry_line(run, "private key or the key file's path", width));
    lines
}

fn gigabytes(bytes: &Value) -> String {
    bytes
        .as_f64()
        .map_or_else(|| "—".to_owned(), |value| format!("{:.1}", value / 1e9))
}

fn data(view: &Value, width: usize) -> Vec<Line<'static>> {
    let progress = &view["data"];
    let mut lines = vec![
        Line::raw(""),
        Line::styled(
            " Getting market data",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Line::styled(
            " Your agent searches this data for signals. It downloads once, then keeps itself up to date.",
            Style::default().fg(GREY),
        ),
        Line::raw(""),
    ];
    if progress.is_null() {
        lines.push(quiet_line("The library has not reported its download yet."));
    } else {
        lines.push(Line::styled(
            format!(
                " downloaded {} of {} GB · {}",
                gigabytes(&progress["completed_bytes"]),
                gigabytes(&progress["total_bytes"]),
                text(progress, &["phase"]).unwrap_or("—")
            ),
            Style::default().fg(PAPER),
        ));
        lines.push(quiet_line("saved in ~/.openforage"));
    }
    lines.push(Line::raw(""));
    lines.extend(
        wrap(MOVE_ON, width.saturating_sub(2))
            .into_iter()
            .map(|line| Line::styled(format!(" {line}"), Style::default().fg(GREY))),
    );
    lines
}

fn fact(label: &str, value: &str, note: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label:<14}"), Style::default().fg(MUTED)),
        Span::styled(format!("{value:<28}"), Style::default().fg(PAPER)),
        Span::styled(note.to_owned(), Style::default().fg(MUTED)),
    ])
}

fn mine(view: &Value, width: usize) -> Vec<Line<'static>> {
    let hardware = &view["hardware"];
    let cores = format!(
        "{} of {} cores",
        hardware["cpu_cores"].as_u64().unwrap_or(0),
        hardware["cpu_cores_total"].as_u64().unwrap_or(0)
    );
    let memory = format!(
        "{} of {} GB",
        hardware["memory_gb"].as_u64().unwrap_or(0),
        hardware["memory_gb_total"].as_u64().unwrap_or(0)
    );
    let spend = view["budget"]["owner_cap_usd"]
        .as_f64()
        .map_or_else(|| "—".to_owned(), |cap| format!("up to ${cap:.2} a day"));
    let mut lines = vec![
        Line::raw(""),
        Line::styled(
            " What should your agent mine?",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Line::raw(""),
    ];
    lines.push(Line::from(vec![
        Span::styled(" ● Signals  ", Style::default().fg(PAPER)),
        Span::styled("recommended", Style::default().fg(SAGE)),
    ]));
    lines.extend(
        wrap(SIGNALS, width.saturating_sub(5))
            .into_iter()
            .map(|line| quiet_line(&format!("   {line}"))),
    );
    lines.push(Line::from(vec![
        Span::styled(" ○ Views  ", Style::default().fg(MUTED)),
        Span::styled("coming soon", Style::default().fg(MUTED)),
    ]));
    lines.extend([
        Line::raw(""),
        Line::styled(" This machine · set for you", Style::default().fg(MUTED)),
        Line::raw(""),
    ]);
    lines.push(fact("CPU", &cores, "every core but one"));
    lines.push(fact("memory", &memory, "the rest left for your system"));
    lines.push(fact("model spend", &spend, "paid to your model provider"));
    let sandbox = if view["run_code"].as_bool() == Some(false) {
        "not in this build; agents run no code of their own"
    } else {
        "not in this build; code your agents write runs with your permissions"
    };
    lines.push(fact("sandbox", "off", sandbox));
    lines.extend([
        Line::raw(""),
        quiet_line(if view["sharing"]["on"].as_bool() == Some(false) {
            "Nothing to set. Change any of it later in /settings. Contributor stats sharing is off (opt-out)."
        } else {
            "Nothing to set. Change any of it later in /settings. Contributor stats sharing is on by default (opt out any time)."
        }),
    ]);
    lines
}
