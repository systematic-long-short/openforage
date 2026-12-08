use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use serde_json::Value;

use crate::view::{
    CANVAS, GREY, MUTED, PAPER, SAGE, SURFACE, WARN, banners, heading, input_line, quiet,
    rejections, spaced, text, wrap,
};
use crate::{App, REFRESH};

const PLACEHOLDER: &str = "ask the Lead about Signals…";
const SPARK: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const KEYS: [(&str, &str); 6] = [
    ("tab", "agents"),
    ("ctrl+x →", "progress"),
    ("/why", "<id>"),
    ("/threads", ""),
    ("/algorithms", ""),
    ("/pause", ""),
];
const NOT_YET: &str = "not in this build yet";
const NOT_ACCEPTED: [&str; 3] = ["not_useful", "os_failed", "is_rejected"];

pub(crate) fn draw_signals(frame: &mut Frame<'_>, app: &App) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(CANVAS)), area);
    let [top, body, input, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(area);
    let view = app.signals.as_ref();
    let notices = banners(view.map(|value| &value["warnings"]));
    let [top, warned] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(u16::try_from(notices.len()).unwrap_or(0)),
    ])
    .areas(Rect {
        height: top.height + body.height,
        ..top
    });
    let body = Rect {
        y: warned.y + warned.height,
        height: body.height.saturating_sub(warned.height),
        ..body
    };
    frame.render_widget(Paragraph::new(top_line(view, top.width)), top);
    frame.render_widget(
        Paragraph::new(notices).style(Style::default().bg(SURFACE)),
        warned,
    );
    let inner = Rect {
        x: body.x.saturating_add(1),
        width: body.width.saturating_sub(2),
        ..body
    };
    frame.render_widget(
        Paragraph::new(body_lines(app, view, usize::from(inner.width))),
        inner,
    );
    frame.render_widget(
        Paragraph::new(input_line(app, input.width, PLACEHOLDER))
            .style(Style::default().bg(SURFACE)),
        input,
    );
    frame.render_widget(Paragraph::new(foot_line(view, foot.width)), foot);
}

pub(crate) fn draw_views(frame: &mut Frame<'_>, app: &App) {
    if let Some(view) = crate::views_screen::open_view(app) {
        crate::views_screen::draw(frame, app, view);
        return;
    }
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(CANVAS)), area);
    let [body, foot] = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).areas(area);
    let middle = Rect {
        y: body.y.saturating_add(body.height / 2),
        height: 1,
        ..body
    };
    let words = if app.views.is_some() {
        "COMING SOON"
    } else {
        "reading…"
    };
    frame.render_widget(
        Paragraph::new(Line::styled(
            words,
            Style::default().fg(MUTED).add_modifier(Modifier::BOLD),
        ))
        .centered(),
        middle,
    );
    if let Some(failure) = app.failure.as_deref() {
        let below = Rect {
            y: middle.y.saturating_add(2),
            ..middle
        };
        frame.render_widget(
            Paragraph::new(Line::styled(failure.to_owned(), Style::default().fg(WARN))).centered(),
            below,
        );
    }
    let spent = app
        .views
        .as_ref()
        .and_then(|view| view["spent_today_usd"].as_f64())
        .or_else(|| {
            app.view
                .as_ref()
                .and_then(|view| view["spend"]["by_agent"]["views"].as_f64())
        })
        .unwrap_or(0.0);
    let left = vec![
        Span::raw(" "),
        Span::styled(
            "tab",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(" agents", Style::default().fg(MUTED)),
    ];
    frame.render_widget(
        Paragraph::new(spaced(
            left,
            vec![Span::styled(
                format!("model ${spent:.2} today "),
                Style::default().fg(MUTED),
            )],
            foot.width,
        )),
        foot,
    );
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64()
}

fn grouped(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn shown(value: Option<u64>) -> String {
    value.map_or_else(|| "—".to_owned(), grouped)
}

fn cores(view: Option<&Value>) -> (Option<u64>, Option<u64>) {
    let used = view.and_then(|value| number(&value["threads"]["cpu_cores_used"]));
    let budget = view.and_then(|value| number(&value["hardware"]["cpu_cores"]));
    (used, budget)
}

fn top_line(view: Option<&Value>, width: u16) -> Line<'static> {
    let threads = view
        .and_then(|value| value["threads"]["threads"].as_array())
        .map(Vec::len);
    let (used, budget) = cores(view);
    let left = vec![
        Span::styled(
            " ▍Signals",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(
                "   {} search threads · {} of {} cores",
                shown(threads.and_then(|count| u64::try_from(count).ok())),
                shown(used),
                shown(budget)
            ),
            Style::default().fg(GREY),
        ),
    ];
    let state = view
        .and_then(|value| text(&value["signals"], &["state"]))
        .unwrap_or("reading");
    let colour = if state == "running" { SAGE } else { MUTED };
    spaced(
        left,
        vec![Span::styled(
            format!("● {} ", state.replace('_', " ")),
            Style::default().fg(colour),
        )],
        width,
    )
}

fn spark(rates: &std::collections::VecDeque<u64>) -> String {
    let top = rates.iter().copied().max().unwrap_or(0).max(1);
    rates
        .iter()
        .map(|rate| {
            let step = usize::try_from(rate.saturating_mul(7) / top)
                .unwrap_or(7)
                .min(7);
            SPARK.get(step).copied().unwrap_or('▁')
        })
        .collect()
}

fn right_now(app: &App) -> Vec<Line<'static>> {
    let mut lines = vec![heading("Right now")];
    match app.rates.back() {
        Some(rate) => {
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {}", grouped(*rate)),
                    Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" signals simulated a second", Style::default().fg(GREY)),
            ]));
            lines.push(Line::styled(
                format!(" {}", spark(&app.rates)),
                Style::default().fg(SAGE),
            ));
            let seconds = u64::try_from(app.rates.len())
                .unwrap_or(0)
                .saturating_mul(REFRESH.as_secs());
            lines.push(quiet(&format!(
                "the last {} min, while this screen is open",
                seconds.div_ceil(60)
            )));
        }
        None => lines.push(quiet("measuring…")),
    }
    lines
}

fn passed(view: &Value) -> Option<u64> {
    view["threads"]["threads"].as_array().map(|threads| {
        threads
            .iter()
            .filter_map(|thread| thread["passed_local_checks"].as_u64())
            .sum()
    })
}

fn funnel(view: Option<&Value>) -> Vec<Line<'static>> {
    let Some(view) = view else {
        return vec![heading("Since the miner started"), quiet("reading…")];
    };
    let tried = number(&view["signals"]["tried"]);
    let checked = passed(view);
    let ratio = match (tried, checked) {
        (Some(all), Some(good)) if good > 0 => format!(" · 1 in {}", grouped(all / good)),
        _ => String::new(),
    };
    vec![
        heading("Since the miner started"),
        Line::from(vec![
            Span::styled(format!(" {} ", shown(tried)), Style::default().fg(PAPER)),
            Span::styled("simulated   ", Style::default().fg(MUTED)),
            Span::styled(format!("{} ", shown(checked)), Style::default().fg(PAPER)),
            Span::styled(
                format!("passed local checks{ratio}   "),
                Style::default().fg(MUTED),
            ),
            Span::styled(
                format!("{} ", shown(number(&view["signals"]["sent"]))),
                Style::default().fg(PAPER),
            ),
            Span::styled("sent   ", Style::default().fg(MUTED)),
            Span::styled(
                format!("{} ", shown(number(&view["verdicts"]["useful"]))),
                Style::default().fg(PAPER),
            ),
            Span::styled("accepted", Style::default().fg(MUTED)),
        ]),
    ]
}

fn summed(verdicts: &Value, names: &[&str]) -> u64 {
    names
        .iter()
        .filter_map(|name| verdicts[*name].as_u64())
        .sum()
}

fn verdict_lines(view: Option<&Value>) -> Vec<Line<'static>> {
    let Some(verdicts) = view
        .map(|value| &value["verdicts"])
        .filter(|verdicts| verdicts.is_object())
    else {
        return vec![quiet(
            "No verdicts yet: they come back once the library has sent a signal.",
        )];
    };
    let mut parts = vec![
        ("accepted", summed(verdicts, &["useful"]), SAGE),
        ("in review", summed(verdicts, &["pending"]), GREY),
        ("not accepted", summed(verdicts, &NOT_ACCEPTED), WARN),
    ];
    for name in ["rest", "other"] {
        let count = summed(verdicts, &[name]);
        if count > 0 {
            parts.push((name, count, GREY));
        }
    }
    let mut spans = vec![Span::raw(" ")];
    for (label, count, colour) in parts {
        spans.push(Span::styled(
            format!("{label} "),
            Style::default().fg(MUTED),
        ));
        spans.push(Span::styled(
            format!("{}   ", grouped(count)),
            Style::default().fg(colour).add_modifier(Modifier::BOLD),
        ));
    }
    let counted = view
        .map_or_else(Default::default, |value| rejections(&value["threads"]["daily_rejections"]));
    spans.push(Span::styled(
        format!("daily rejections: {counted}"),
        Style::default().fg(MUTED),
    ));
    vec![
        Line::from(spans),
        quiet("not accepted: not useful, failed out of sample, or rejected in sample"),
    ]
}

fn note_lines(view: Option<&Value>, width: usize) -> Vec<Line<'static>> {
    let Some(note) = view
        .map(|value| &value["note"])
        .filter(|note| !note.is_null())
    else {
        return vec![quiet("No note from Signals yet.")];
    };
    let body = text(note, &["text"]).unwrap_or_default();
    let first = body.lines().next().unwrap_or_default();
    let mut lines = Vec::new();
    for (index, line) in wrap(first, width.saturating_sub(5)).into_iter().enumerate() {
        let lead = if index == 0 {
            Span::styled(" Now ", Style::default().fg(SAGE))
        } else {
            Span::raw("     ")
        };
        lines.push(Line::from(vec![
            lead,
            Span::styled(line, Style::default().fg(PAPER)),
        ]));
    }
    lines
}

fn body_lines(app: &App, view: Option<&Value>, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];
    lines.extend(right_now(app));
    lines.push(Line::raw(""));
    lines.extend(funnel(view));
    lines.push(Line::raw(""));
    lines.extend(verdict_lines(view));
    lines.push(Line::raw(""));
    lines.extend([
        heading("Why not accepted · today"),
        quiet(NOT_YET),
        Line::raw(""),
    ]);
    lines.extend([
        heading("Accepted per day · last 30 days"),
        quiet(NOT_YET),
        Line::raw(""),
    ]);
    if let Some(reason) = view.and_then(|value| text(&value["threads"], &["unavailable"])) {
        lines.extend(
            wrap(reason, width)
                .into_iter()
                .map(|line| Line::styled(line, Style::default().fg(WARN))),
        );
    }
    lines.extend(note_lines(view, width));
    for extra in [app.failure.as_deref(), app.notice.as_deref()]
        .into_iter()
        .flatten()
    {
        lines.extend(
            wrap(extra, width)
                .into_iter()
                .map(|line| Line::styled(line, Style::default().fg(WARN))),
        );
    }
    lines
}

fn foot_line(view: Option<&Value>, width: u16) -> Line<'static> {
    let mut left = vec![Span::raw(" ")];
    for (key, label) in KEYS {
        left.push(Span::styled(
            key,
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ));
        left.push(Span::styled(
            if label.is_empty() {
                "   ".to_owned()
            } else {
                format!(" {label}   ")
            },
            Style::default().fg(MUTED),
        ));
    }
    let spent = view
        .and_then(|value| value["spent_today_usd"].as_f64())
        .unwrap_or(0.0);
    let (used, budget) = cores(view);
    let right = format!(
        "model ${spent:.2} today · CPU {} of {} cores ",
        shown(used),
        shown(budget)
    );
    spaced(
        left,
        vec![Span::styled(right, Style::default().fg(MUTED))],
        width,
    )
}
