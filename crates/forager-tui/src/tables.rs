use std::thread;

use ratatui::crossterm::event::KeyCode;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use serde_json::{Value, json};

use crate::view::{FAINT, GREY, LOSS, MUTED, PAPER, SAGE, SELECTED, WARN, spaced, text, wrap};
use crate::{App, Note, Panel, Wiring};

const GAP: usize = 2;
const NOT_LIVE: &str =
    "is not live, so there is nothing to stop: only a live experiment can be stopped.";
const NO_ID: &str = "Type /experiments stop and the id of a live experiment, such as E-1.";
const NO_VERB: &str = "Type /algorithms new, edit, trial or retire, then an algorithm's id.";
const NOTHING_WAITING: &str = "Nothing is waiting in the queue.";
const STALE: &str = "The last read failed, so what is shown may be out of date: ";
const PAUSED_HERE: &str = "paused by a person at the terminal";
const NO_PIPELINE_VERB: &str = "Type /pipelines pause, resume or run and a pipeline's id, or /pipelines cadence, an id and the minutes between checks.";
const NO_CADENCE: &str = "Type the minutes between checks, a whole number from 5 to 1,440, after /pipelines cadence and the id.";

/// What a table screen shows: its list, one row in full, the queue, the ladder, or a stop waiting for the person's yes.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    List,
    Inspect,
    Queue,
    Ladder,
    Confirm(String),
}

/// The chosen row, by its id, so a refresh that reorders the rows keeps the same one chosen.
#[derive(Default)]
pub(crate) struct Table {
    pub(crate) chosen: Option<String>,
    pub(crate) mode: Mode,
    pub(crate) from_views: bool,
}

struct Column {
    title: &'static str,
    key: &'static str,
    tone: &'static str,
    right: bool,
}

const fn column(title: &'static str, key: &'static str, tone: &'static str, right: bool) -> Column {
    Column {
        title,
        key,
        tone,
        right,
    }
}

const EXPERIMENTS: [Column; 6] = [
    column("Experiment", "experiment", "", false),
    column("Arm B changes", "change", "", false),
    column("Share", "share", "", true),
    column("Sample", "sample", "", false),
    column("Gain · 90%", "gain", "gain_tone", true),
    column("State", "state", "state_tone", false),
];

const ALGORITHMS: [Column; 7] = [
    column("Algorithm", "id", "", false),
    column("From", "from", "", false),
    column("Version", "version", "", true),
    column("State", "state", "state_tone", false),
    column("Search time", "share", "", true),
    column("Index", "index", "", true),
    column("Accepted", "accepted", "", true),
];

const PIPELINES: [Column; 6] = [
    column("Part", "id", "", false),
    column("What", "what", "", false),
    column("State", "state", "state_tone", false),
    column("Last", "last", "", false),
    column("Checks", "checks", "", false),
    column("Check every", "every", "", false),
];

const VIEWS_MODELS: [Column; 7] = [
    column("Model", "id", "", false),
    column("What it trades", "what", "", false),
    column("Open", "open", "", true),
    column("Ended · 30 d", "ended", "", true),
    column("Right way", "right", "", true),
    column("View score · 30 d", "score", "", false),
    column("Refit", "refit", "", true),
];

/// The Views screen's Models table, drawn like a table screen's list; a cell with no value reads "—".
pub(crate) fn views_models(listed: &[Value], at: usize, width: usize) -> Vec<Line<'static>> {
    table(&VIEWS_MODELS, listed, at, width)
}

pub(crate) const fn is_table(panel: Panel) -> bool {
    matches!(
        panel,
        Panel::Experiments | Panel::Algorithms | Panel::Pipelines
    )
}

fn columns(panel: Panel) -> &'static [Column] {
    match panel {
        Panel::Experiments => &EXPERIMENTS,
        Panel::Pipelines => &PIPELINES,
        _ => &ALGORITHMS,
    }
}

fn rows(view: &Value) -> &[Value] {
    view["rows"].as_array().map_or(&[], Vec::as_slice)
}

fn tone(name: Option<&str>) -> Option<Color> {
    match name {
        Some("good") => Some(SAGE),
        Some("warn") => Some(WARN),
        Some("bad") => Some(LOSS),
        Some("faint") => Some(FAINT),
        _ => None,
    }
}

fn chosen(app: &App) -> usize {
    let listed = app.panel_view.as_ref().map_or(&[][..], rows);
    app.table
        .chosen
        .as_deref()
        .and_then(|id| listed.iter().position(|row| text(row, &["id"]) == Some(id)))
        .unwrap_or(0)
}

fn said(words: &str, width: usize, color: Color) -> Vec<Line<'static>> {
    wrap(words, width.saturating_sub(2))
        .into_iter()
        .map(|line| Line::styled(format!(" {line}"), Style::default().fg(color)))
        .collect()
}

fn single(words: &str, width: usize, color: Color) -> Line<'static> {
    Line::styled(
        format!(" {}", clipped(words, width.saturating_sub(2))),
        Style::default().fg(color),
    )
}

fn head(title: &str) -> Line<'static> {
    Line::styled(
        format!(" {}", title.to_uppercase()),
        Style::default().fg(FAINT),
    )
}

/// The body of a table screen at the panel's inner width.
pub(crate) fn lines(app: &App, panel: Panel, view: &Value, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw(""), summary(view, width), Line::raw("")];
    match app.table.mode {
        Mode::Inspect => lines.extend(inspect(panel, view, chosen(app), width)),
        Mode::Queue => lines.extend(queue(view, width)),
        Mode::Ladder => lines.extend(ladder(view, width)),
        Mode::List | Mode::Confirm(_) => lines.extend(listing(panel, view, chosen(app), width)),
    }
    if let Some(notice) = app.notice.as_deref() {
        lines.push(Line::raw(""));
        lines.extend(said(notice, width, WARN));
    }
    if let Some(failure) = app.failure.as_deref() {
        lines.push(Line::raw(""));
        lines.extend(said(&format!("{STALE}{failure}"), width, WARN));
    }
    lines
}

fn listing(panel: Panel, view: &Value, at: usize, width: usize) -> Vec<Line<'static>> {
    let listed = rows(view);
    let mut lines = match text(view, &["empty"]) {
        Some(empty) => said(empty, width, MUTED),
        None => table(columns(panel), listed, at, width),
    };
    if panel == Panel::Experiments {
        if let Some(row) = listed.get(at) {
            lines.push(Line::raw(""));
            lines.extend(detail(&row["detail"], width));
        }
        if let Some(waiting) = text(view, &["queue"]) {
            lines.push(Line::raw(""));
            lines.push(single(waiting, width, MUTED));
        }
    } else if let Some(trial) = view.get("trial").filter(|trial| !trial.is_null()) {
        lines.push(Line::raw(""));
        lines.push(head(text(trial, &["title"]).unwrap_or_default()));
        lines.extend(said(
            text(trial, &["line"]).unwrap_or_default(),
            width,
            GREY,
        ));
    }
    for (key, color) in [("rule", MUTED), ("note", WARN), ("unread", FAINT)] {
        if let Some(note) = text(view, &[key]) {
            lines.push(Line::raw(""));
            lines.extend(said(note, width, color));
        }
    }
    lines
}

fn cell(row: &Value, key: &str) -> String {
    text(row, &[key]).unwrap_or("—").to_owned()
}

fn fit(columns: &[Column], listed: &[Value], width: usize) -> Vec<usize> {
    let mut widths: Vec<usize> = columns
        .iter()
        .map(|column| {
            listed
                .iter()
                .map(|row| cell(row, column.key).chars().count())
                .chain([column.title.chars().count()])
                .max()
                .unwrap_or(0)
        })
        .collect();
    let used = widths.iter().sum::<usize>() + GAP * columns.len().saturating_sub(1) + 1;
    let Some(widest) = (0..widths.len()).max_by_key(|index| widths[*index]) else {
        return widths;
    };
    if used > width {
        widths[widest] = widths[widest].saturating_sub(used - width).max(8);
        return widths;
    }
    let spare = width.saturating_sub(used + GAP);
    let content: usize = widths.iter().sum::<usize>().max(1);
    let shares: Vec<usize> = widths.iter().map(|wide| spare * wide / content).collect();
    let left = spare.saturating_sub(shares.iter().sum());
    for (index, share) in shares.into_iter().enumerate() {
        widths[index] += share + if index == widest { left } else { 0 };
    }
    widths
}

fn clipped(words: &str, width: usize) -> String {
    if words.chars().count() <= width {
        return words.to_owned();
    }
    let kept: String = words.chars().take(width.saturating_sub(1)).collect();
    format!("{kept}…")
}

fn padded(words: &str, width: usize, right: bool) -> String {
    let shown = clipped(words, width);
    if right {
        format!("{shown:>width$}")
    } else {
        format!("{shown:<width$}")
    }
}

fn table(columns: &[Column], listed: &[Value], at: usize, width: usize) -> Vec<Line<'static>> {
    let widths = fit(columns, listed, width);
    let mut header = vec![Span::raw(" ")];
    for (column, wide) in columns.iter().zip(&widths) {
        header.push(Span::styled(
            padded(&column.title.to_uppercase(), *wide, column.right),
            Style::default().fg(FAINT),
        ));
        header.push(Span::raw(" ".repeat(GAP)));
    }
    let mut lines = vec![Line::from(header)];
    let mut group = None;
    for (index, row) in listed.iter().enumerate() {
        if let Some(name) = text(row, &["group"]).filter(|name| Some(*name) != group) {
            lines.push(Line::styled(format!(" {name}"), Style::default().fg(MUTED)));
            group = Some(name);
        }
        let picked = index == at;
        let mut spans = vec![if picked {
            Span::styled("▎", Style::default().fg(SAGE).bg(SELECTED))
        } else {
            Span::raw(" ")
        }];
        for (column, wide) in columns.iter().zip(&widths) {
            let toned = if column.tone.is_empty() {
                None
            } else {
                tone(text(row, &[column.tone]))
            };
            let style = if picked {
                Style::default().fg(PAPER).bg(SELECTED)
            } else {
                Style::default().fg(toned.unwrap_or(GREY))
            };
            spans.push(Span::styled(
                padded(&cell(row, column.key), *wide, column.right),
                style,
            ));
            spans.push(Span::styled(" ".repeat(GAP), style));
        }
        if picked {
            let used: usize = spans.iter().map(Span::width).sum();
            spans.push(Span::styled(
                " ".repeat(width.saturating_sub(used)),
                Style::default().bg(SELECTED),
            ));
        }
        lines.push(Line::from(spans));
    }
    lines
}

fn fact(label: &str, words: &str, color: Color, width: usize) -> Vec<Line<'static>> {
    let used = label.chars().count() + words.chars().count() + 3;
    if used <= width {
        return vec![spaced(
            vec![Span::styled(format!(" {label}"), Style::default().fg(GREY))],
            vec![Span::styled(
                format!("{words} "),
                Style::default().fg(color),
            )],
            u16::try_from(width).unwrap_or(u16::MAX),
        )];
    }
    let mut lines = vec![Line::styled(format!(" {label}"), Style::default().fg(GREY))];
    lines.extend(
        wrap(words, width.saturating_sub(4))
            .into_iter()
            .map(|line| Line::styled(format!("   {line}"), Style::default().fg(color))),
    );
    lines
}

fn facts(listed: &Value, width: usize) -> Vec<Line<'static>> {
    listed
        .as_array()
        .map_or_else(Default::default, |items| {
            items
                .iter()
                .flat_map(|item| {
                    fact(
                        text(item, &["label"]).unwrap_or_default(),
                        text(item, &["text"]).unwrap_or("—"),
                        tone(text(item, &["tone"])).unwrap_or(PAPER),
                        width,
                    )
                })
                .collect()
        })
}

fn detail(shown: &Value, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![head(text(shown, &["title"]).unwrap_or_default())];
    lines.extend(facts(&shown["facts"], width));
    lines
}

fn inspect(panel: Panel, view: &Value, at: usize, width: usize) -> Vec<Line<'static>> {
    let Some(row) = rows(view).get(at) else {
        return said(text(view, &["empty"]).unwrap_or_default(), width, MUTED);
    };
    if panel == Panel::Experiments {
        let mut lines = vec![head(text(row, &["detail", "title"]).unwrap_or_default())];
        lines.extend(facts(&row["detail"]["full"], width));
        return lines;
    }
    let mut lines = vec![head(text(row, &["id"]).unwrap_or_default())];
    lines.extend(facts(&row["detail"], width));
    lines
}

fn queue(view: &Value, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![head("Queue, best first")];
    let waiting = view["waiting"].as_array().map_or(&[][..], Vec::as_slice);
    if waiting.is_empty() {
        lines.extend(said(NOTHING_WAITING, width, MUTED));
    }
    for item in waiting {
        let words = format!(
            "{} · {}, {} · expected {}",
            text(item, &["miner"]).unwrap_or("—"),
            text(item, &["entry"]).unwrap_or("—"),
            text(item, &["title"]).unwrap_or("—"),
            text(item, &["expected"]).unwrap_or("—"),
        );
        lines.extend(said(&words, width, GREY));
    }
    lines
}

/// The summary line: the view's coloured parts when it sends them, else its one summary text.
fn summary(view: &Value, width: usize) -> Line<'static> {
    let Some(parts) = view["summary_spans"].as_array() else {
        return single(text(view, &["summary"]).unwrap_or_default(), width, MUTED);
    };
    let mut spans = vec![Span::raw(" ")];
    spans.extend(parts.iter().map(|part| {
        Span::styled(
            text(part, &["text"]).unwrap_or_default().to_owned(),
            Style::default().fg(tone(text(part, &["tone"])).unwrap_or(MUTED)),
        )
    }));
    Line::from(spans)
}

fn ladder(view: &Value, width: usize) -> Vec<Line<'static>> {
    let mut lines = vec![head("The ladder")];
    lines.extend(facts(&view["ladder"], width));
    if let Some(rule) = text(view, &["rule"]) {
        lines.push(Line::raw(""));
        lines.extend(said(rule, width, MUTED));
    }
    lines
}

/// The right side of a table screen's footer: the views pipelines' own line when the read sent one, else the place.
pub(crate) fn place(app: &App, panel: Panel) -> String {
    match app
        .panel_view
        .as_ref()
        .and_then(|view| text(view, &["foot"]))
    {
        Some(line) if matches!(panel, Panel::Pipelines | Panel::Change | Panel::Campaign) => {
            line.to_owned()
        }
        _ => panel.place().to_owned(),
    }
}

/// The table screen a slash form with a verb opens: /experiments, /algorithms or /pipelines.
pub(crate) fn slash_panel(typed: &str) -> Option<Panel> {
    [
        ("/experiments ", Panel::Experiments),
        ("/algorithms ", Panel::Algorithms),
        ("/pipelines ", Panel::Pipelines),
    ]
    .into_iter()
    .find(|(prefix, _)| typed.starts_with(prefix))
    .map(|(_, panel)| panel)
}

fn pipeline_key(app: &mut App, wiring: &Wiring, letter: char) {
    match letter {
        'l' => app.table.mode = Mode::Ladder,
        'r' => {
            if let Some(id) = chosen_id(app) {
                act(app, wiring, "pipeline.run", json!({"id": id}));
            }
        }
        'c' => {
            let id = chosen_id(app).unwrap_or_default();
            app.input = format!("/pipelines cadence {id} ");
        }
        _ => pause_or_resume(app, wiring),
    }
}

fn pause_or_resume(app: &mut App, wiring: &Wiring) {
    let Some(row) = app
        .panel_view
        .as_ref()
        .and_then(|view| rows(view).get(chosen(app)))
    else {
        return;
    };
    let id = text(row, &["id"]).unwrap_or("—").to_owned();
    let args = if text(row, &["state"]) == Some("paused") {
        json!({"id": id, "state": "running"})
    } else {
        json!({"id": id, "state": "paused", "reason": PAUSED_HERE})
    };
    act(app, wiring, "pipeline.set", args);
}

fn pipelines_slash(app: &mut App, rest: &str, wiring: &Wiring) {
    let words: Vec<&str> = rest.split_whitespace().collect();
    match words.as_slice() {
        ["pause", id] => {
            let args = json!({"id": id, "state": "paused", "reason": PAUSED_HERE});
            act(app, wiring, "pipeline.set", args);
        }
        ["resume", id] => {
            act(
                app,
                wiring,
                "pipeline.set",
                json!({"id": id, "state": "running"}),
            );
        }
        ["cadence", id, minutes] => cadence(app, wiring, id, minutes),
        ["run", id] => act(app, wiring, "pipeline.run", json!({"id": id})),
        ["ladder"] => app.table.mode = Mode::Ladder,
        _ => app.notice = Some(NO_PIPELINE_VERB.to_owned()),
    }
}

fn cadence(app: &mut App, wiring: &Wiring, id: &str, minutes: &str) {
    match minutes.parse::<u64>() {
        Ok(minutes) => {
            let args = json!({"id": id, "cadence_minutes": minutes});
            act(app, wiring, "pipeline.set", args);
        }
        Err(_) => app.notice = Some(NO_CADENCE.to_owned()),
    }
}

/// The left side of a table screen's footer in its present mode: the typed text, the design's keys, or the stop waiting for a yes.
pub(crate) fn footer(app: &App, panel: Panel) -> Vec<Span<'static>> {
    if !app.input.is_empty() {
        return vec![
            Span::styled(" › ", Style::default().fg(SAGE)),
            Span::styled(format!("{}▍", app.input), Style::default().fg(PAPER)),
        ];
    }
    let keys: &[(&str, &str)] = match (&app.table.mode, panel) {
        (Mode::Confirm(_), _) => &[("enter", "confirm"), ("esc", "cancel")],
        (Mode::Inspect | Mode::Queue | Mode::Ladder, _) => &[("esc", "back")],
        (Mode::List, Panel::Pipelines) => &[
            ("enter", "inspect"),
            ("r", "run now"),
            ("p", "pause"),
            ("c", "cadence"),
            ("l", "ladder"),
        ],
        (Mode::List, Panel::Experiments) => &[
            ("enter", "inspect"),
            ("x", "stop (you only)"),
            ("q", "queue"),
        ],
        (Mode::List, _) => &[
            ("enter", "inspect"),
            ("n", "new from…"),
            ("e", "edit"),
            ("t", "trial"),
            ("x", "retire"),
        ],
    };
    let mut spans = vec![Span::raw(" ")];
    if let Mode::Confirm(id) = &app.table.mode {
        spans.push(Span::styled(
            format!("stop {id} and revert it?   "),
            Style::default().fg(WARN),
        ));
    }
    for (key, words) in keys {
        spans.push(Span::styled((*key).to_owned(), Style::default().fg(MUTED)));
        spans.push(Span::styled(
            format!(" {words}   "),
            Style::default().fg(FAINT),
        ));
    }
    spans
}

/// Handles a key on a table screen; false when the key is not this screen's, so the caller handles it.
pub(crate) fn key(app: &mut App, code: KeyCode, wiring: &Wiring) -> bool {
    let Some(panel) = app.panel.filter(|panel| is_table(*panel)) else {
        return false;
    };
    let count = app.panel_view.as_ref().map_or(0, |view| rows(view).len());
    let at = chosen(app);
    match (app.table.mode.clone(), code) {
        (Mode::List | Mode::Confirm(_), KeyCode::Up) => pick(app, at.saturating_sub(1)),
        (Mode::List | Mode::Confirm(_), KeyCode::Down) => {
            pick(app, (at + 1).min(count.saturating_sub(1)));
        }
        (Mode::List, KeyCode::Enter) if count > 0 => {
            app.table.mode = Mode::Inspect;
        }
        (Mode::Confirm(id), KeyCode::Enter) => {
            app.table.mode = Mode::List;
            stop(app, wiring, &id);
        }
        (Mode::Inspect, KeyCode::Esc) if app.table.from_views => return false,
        (Mode::Inspect | Mode::Queue | Mode::Ladder | Mode::Confirm(_), KeyCode::Esc)
        | (Mode::Confirm(_), _) => {
            app.table.mode = Mode::List;
        }
        (Mode::List, KeyCode::Char('q')) if panel == Panel::Experiments => {
            app.table.mode = Mode::Queue;
        }
        (Mode::List, KeyCode::Char('x')) if panel == Panel::Experiments => ask_stop(app),
        (Mode::List, KeyCode::Char(letter @ ('n' | 'e' | 't' | 'x')))
            if panel == Panel::Algorithms =>
        {
            let id = chosen_id(app);
            act(app, wiring, verb(letter), json!({"id": id}));
        }
        (Mode::List, KeyCode::Char(letter @ ('r' | 'p' | 'c' | 'l')))
            if panel == Panel::Pipelines =>
        {
            pipeline_key(app, wiring, letter);
        }
        _ => return false,
    }
    true
}

fn pick(app: &mut App, at: usize) {
    app.table.mode = Mode::List;
    app.table.chosen = app
        .panel_view
        .as_ref()
        .and_then(|view| rows(view).get(at))
        .and_then(|row| text(row, &["id"]))
        .map(ToOwned::to_owned);
}

fn chosen_id(app: &App) -> Option<String> {
    app.panel_view
        .as_ref()
        .and_then(|view| rows(view).get(chosen(app)))
        .and_then(|row| text(row, &["id"]))
        .map(ToOwned::to_owned)
}

fn ask_stop(app: &mut App) {
    let Some(row) = app
        .panel_view
        .as_ref()
        .and_then(|view| rows(view).get(chosen(app)))
    else {
        return;
    };
    let id = text(row, &["id"]).unwrap_or("—").to_owned();
    if row["live"].as_bool() == Some(true) {
        app.notice = None;
        app.table.mode = Mode::Confirm(id);
    } else {
        app.notice = Some(format!("{id} {NOT_LIVE}"));
    }
}

const fn verb(letter: char) -> &'static str {
    match letter {
        'n' => "algorithm.create",
        'e' => "algorithm.edit",
        't' => "algorithm.trial",
        _ => "algorithm.retire",
    }
}

fn stop(app: &mut App, wiring: &Wiring, id: &str) {
    let args = json!({"id": id, "decision": "revert", "reason": forager_types::STOP_REASON});
    act(app, wiring, "experiment.decide", args);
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
    let every = value["cadence_minutes"].as_u64();
    match (text(value, &["id"]), text(value, &["state"]), every) {
        (Some(id), Some(state), Some(every)) => {
            format!("{id} is now {state}, checked every {every} minutes.")
        }
        (Some(id), Some(state), None) => format!("{id} is now {state}."),
        _ => format!("{name} answered: {value}"),
    }
}

/// The slash forms of the table keys: /experiments stop <id>, /algorithms <verb> <id> and /pipelines <verb> <id>; true when the text was one of them.
pub(crate) fn slash(app: &mut App, typed: &str, wiring: &Wiring) -> bool {
    if let Some(rest) = typed.strip_prefix("/pipelines ") {
        pipelines_slash(app, rest, wiring);
        return true;
    }
    if let Some(rest) = typed.strip_prefix("/experiments stop") {
        let id = rest.trim();
        if id.is_empty() {
            app.notice = Some(NO_ID.to_owned());
        } else {
            stop(app, wiring, id);
        }
        return true;
    }
    let Some(rest) = typed.strip_prefix("/algorithms ") else {
        return false;
    };
    let mut words = rest.split_whitespace();
    let name = match words.next() {
        Some("new") => "algorithm.create",
        Some("edit") => "algorithm.edit",
        Some("trial") => "algorithm.trial",
        Some("retire") => "algorithm.retire",
        _ => {
            app.notice = Some(NO_VERB.to_owned());
            return true;
        }
    };
    act(app, wiring, name, json!({"id": words.next()}));
    true
}
