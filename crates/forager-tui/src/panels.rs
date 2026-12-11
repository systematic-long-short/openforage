use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph};
use serde_json::Value;

use crate::view::{
    CANVAS, FAINT, GREY, MUTED, PAPER, SAGE, WARN, heading, quiet, rejections, spaced, text,
    thousands, wrap,
};
use crate::{App, Panel};

const HELP: [(&str, &str); 21] = [
    ("tab · shift+tab", "next · previous agent"),
    ("ctrl+p", "the command palette: every command, by name"),
    ("ctrl+x b", "sidebar"),
    ("esc", "close · interrupt"),
    ("ctrl+c", "close the UI; the daemon keeps running"),
    ("/help", "these keys"),
    ("/playbook", "both playbooks and their history"),
    ("/threads", "the search threads"),
    ("/budget", "what each agent may spend and has spent"),
    ("/earnings", "USDC and FORAGE, earned and owed; r refreshes"),
    (
        "/experiments",
        "each miner's experiments, the queue and the decisions; x stops one (you only)",
    ),
    (
        "/algorithms",
        "the search algorithms: where each came from, its version and its state",
    ),
    (
        "/why <id>",
        "why a submission was not accepted, or what a reason means",
    ),
    (
        "/rules",
        "your AGENTS.md, rules and skills; r reads them again",
    ),
    (
        "/dashboard",
        "a one-time link that opens your dashboard in a browser",
    ),
    (
        "ctrl+\\",
        "the supervisor: what holds your keys and your limit",
    ),
    ("/settings", "what the first run and the settings set"),
    ("/models", "the model each agent uses"),
    ("/connect", "the providers this machine reaches"),
    (
        "/agents · ctrl+x l",
        "the agents, their models and what each is doing",
    ),
    ("/exit", "close the UI"),
];

pub(crate) fn draw(frame: &mut Frame<'_>, app: &App, panel: Panel) {
    let area = frame.area();
    frame.render_widget(Block::default().style(Style::default().bg(CANVAS)), area);
    let [top, body, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);
    let title = Line::from(vec![
        Span::styled(
            " ▍forager",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!(" — {}", shown_title(app, panel)),
            Style::default().fg(GREY),
        ),
    ]);
    frame.render_widget(Paragraph::new(title), top);
    let inner = Rect {
        x: body.x.saturating_add(1),
        width: body.width.saturating_sub(2),
        ..body
    };
    let lines = match (panel, app.panel_view.as_ref()) {
        (Panel::Help, _) => help(),
        (_, None) => waiting(app, usize::from(inner.width)),
        (Panel::Playbook, Some(view)) => playbook(view),
        (Panel::Threads, Some(view)) => threads(view),
        (Panel::Budget, Some(view)) => budget(view),
        (Panel::Settings, Some(view)) => settings(view),
        (Panel::Models, Some(view)) => models(view),
        (Panel::Connect, Some(view)) => connect(view),
        (Panel::Agents, Some(view)) => agents(view),
        (Panel::Earnings, Some(view)) => crate::earnings::lines(view, usize::from(inner.width)),
        (Panel::Why, Some(view)) => crate::why::lines(view, usize::from(inner.width)),
        (Panel::Rules, Some(view)) => crate::rules::lines(view, usize::from(inner.width)),
        (Panel::Supervisor, Some(view)) => {
            crate::supervisor_screen::lines(view, usize::from(inner.width))
        }
        (Panel::Export, Some(view)) => crate::export::lines(app, view),
        (Panel::Change, Some(view)) => {
            crate::change_screen::lines(app, view, usize::from(inner.width))
        }
        (Panel::Campaign, Some(view)) => {
            crate::campaign_screen::lines(app, view, usize::from(inner.width))
        }
        (Panel::Progress, Some(view)) => crate::progress_screen::lines(app, view),
        (Panel::ThreadInspect, Some(view)) => crate::thread_screen::lines(view),
        (Panel::Experiments | Panel::Algorithms | Panel::Pipelines, Some(view)) => {
            crate::tables::lines(app, panel, view, usize::from(inner.width))
        }
    };
    frame.render_widget(Paragraph::new(lines), inner);
    if crate::tables::is_table(panel) {
        frame.render_widget(
            Paragraph::new(spaced(
                crate::tables::footer(app, panel),
                vec![Span::styled(
                    format!("{} ", crate::tables::place(app, panel)),
                    Style::default().fg(FAINT),
                )],
                foot.width,
            )),
            foot,
        );
        return;
    }
    let left = footer_keys(panel);
    frame.render_widget(
        Paragraph::new(spaced(
            left,
            vec![Span::styled(
                format!("{} ", crate::tables::place(app, panel)),
                Style::default().fg(MUTED),
            )],
            foot.width,
        )),
        foot,
    );
}

fn footer_keys(panel: Panel) -> Vec<Span<'static>> {
    let mut left = vec![Span::raw(" ")];
    if matches!(panel, Panel::Earnings | Panel::Rules) {
        left.push(Span::styled(
            "r",
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ));
        left.push(Span::styled(
            if panel == Panel::Rules {
                " reload   "
            } else {
                " refresh   "
            },
            Style::default().fg(MUTED),
        ));
    }
    if panel == Panel::Change {
        change_keys(&mut left);
    }
    if panel == Panel::Campaign {
        crate::campaign_screen::keys(&mut left);
    }
    left.push(Span::styled(
        "esc",
        Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
    ));
    let leave = if panel == Panel::Campaign {
        " back"
    } else {
        " close"
    };
    left.push(Span::styled(leave, Style::default().fg(MUTED)));
    left
}

fn shown_title(app: &App, panel: Panel) -> String {
    if panel == Panel::Campaign {
        crate::campaign_screen::title(app)
    } else if panel == Panel::Progress {
        crate::progress_screen::title(app)
    } else {
        panel.title().to_owned()
    }
}

fn change_keys(left: &mut Vec<Span<'static>>) {
    let key = Style::default().fg(PAPER).add_modifier(Modifier::BOLD);
    left.push(Span::styled("←→", key));
    left.push(Span::styled(
        " another change   ",
        Style::default().fg(MUTED),
    ));
    left.push(Span::styled("/experiments", key));
    left.push(Span::raw("   "));
}

fn waiting(app: &App, width: usize) -> Vec<Line<'static>> {
    let Some(failure) = app.failure.as_deref() else {
        return vec![Line::raw(""), quiet("reading…")];
    };
    let mut lines = vec![Line::raw("")];
    lines.extend(
        wrap(failure, width.saturating_sub(2))
            .into_iter()
            .map(|line| Line::styled(format!(" {line}"), Style::default().fg(WARN))),
    );
    lines
}

fn help() -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw(""), heading("Keys and commands in this build")];
    for (key, what) in HELP {
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {key:<20}"),
                Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
            ),
            Span::styled(what, Style::default().fg(GREY)),
        ]));
    }
    lines.push(Line::raw(""));
    lines.push(quiet(
        "Any other key or slash command says when it is not in this build.",
    ));
    lines
}

fn cell(value: &Value) -> String {
    match value {
        Value::Null => "—".to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn table(header: &[(&str, usize)], rows: &[Vec<String>]) -> Vec<Line<'static>> {
    let mut lines = vec![Line::from(
        header
            .iter()
            .map(|(name, width)| {
                Span::styled(format!(" {name:<width$}"), Style::default().fg(MUTED))
            })
            .collect::<Vec<_>>(),
    )];
    for row in rows {
        lines.push(Line::from(
            row.iter()
                .zip(header)
                .map(|(value, (_, width))| {
                    let shown: String = value.chars().take(*width).collect();
                    Span::styled(format!(" {shown:<width$}"), Style::default().fg(PAPER))
                })
                .collect::<Vec<_>>(),
        ));
    }
    lines
}

fn effect(entry: &Value) -> String {
    let experiment = &entry["experiment"];
    let Some(id) = experiment["id"].as_str() else {
        return "—".to_owned();
    };
    experiment["effect"]["delta"].as_f64().map_or_else(
        || id.to_owned(),
        |delta| format!("{id} {:+.1}%", delta * 100.0),
    )
}

fn book(name: &str, book: &Value) -> Vec<Line<'static>> {
    let when = text(book, &["updated_at"]).unwrap_or("—").to_owned();
    let mut lines = vec![Line::from(vec![
        Span::styled(
            format!(" {name} playbook "),
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("v{} ", cell(&book["version"])),
            Style::default().fg(SAGE),
        ),
        Span::styled(
            format!("updated {when} · {} entries", cell(&book["entry_count"])),
            Style::default().fg(MUTED),
        ),
    ])];
    let rows: Vec<Vec<String>> = book["entries"]
        .as_array()
        .map_or_else(Default::default, |entries| {
            entries
                .iter()
                .map(|entry| {
                    vec![
                        cell(&entry["id"]),
                        cell(&entry["kind"]),
                        cell(&entry["title"]),
                        effect(entry),
                        cell(&entry["long_run"]["state"]),
                    ]
                })
                .collect()
        });
    if rows.is_empty() {
        lines.push(quiet(
            "no entries yet: a change joins only after it wins an experiment",
        ));
    } else {
        lines.extend(table(
            &[
                ("Entry", 8),
                ("Kind", 7),
                ("What", 52),
                ("Experiment", 12),
                ("Later", 10),
            ],
            &rows,
        ));
    }
    lines
}

fn history(view: &Value) -> Vec<Line<'static>> {
    let mut lines = vec![heading("History")];
    for (miner, label) in [("signals", "Signals"), ("views", "Views")] {
        for row in view[miner]["history"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .take(4)
        {
            let entry = row["entry"]
                .as_str()
                .map_or_else(Default::default, |id| format!(" · {id}"));
            lines.push(Line::styled(
                format!(
                    " {}  {label} v{} · {}{entry}",
                    cell(&row["at"]),
                    cell(&row["version"]),
                    cell(&row["action"])
                ),
                Style::default().fg(GREY),
            ));
        }
    }
    lines
}

fn playbook(view: &Value) -> Vec<Line<'static>> {
    let starter = &view["signals"]["starter"];
    let mut lines = vec![
        Line::raw(""),
        Line::from(vec![
            Span::styled(
                " Playbooks ",
                Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(
                    "one for each miner · local only · starter v{} from release {}",
                    cell(&starter["version"]),
                    cell(&starter["release"])
                ),
                Style::default().fg(MUTED),
            ),
        ]),
        Line::raw(""),
    ];
    lines.extend(book("Signals", &view["signals"]));
    lines.push(Line::raw(""));
    lines.extend(book("Views", &view["views"]));
    lines.push(Line::raw(""));
    lines.extend(history(view));
    lines.push(Line::raw(""));
    lines.push(quiet(
        "diff and rollback: forager playbook diff and forager playbook rollback (you only)",
    ));
    lines
}

fn threads(view: &Value) -> Vec<Line<'static>> {
    if let Some(reason) = text(view, &["unavailable"]) {
        return vec![
            Line::raw(""),
            Line::styled(format!(" {reason}"), Style::default().fg(WARN)),
        ];
    }
    let listed = view["threads"].as_array().cloned().unwrap_or_default();
    let reason = rejections(&view["daily_rejections"]);
    let mut lines = vec![
        Line::raw(""),
        Line::styled(
            format!(
                " {} threads · CPU {} cores used · daily rejections: {reason}",
                listed.len(),
                cell(&view["cpu_cores_used"])
            ),
            Style::default().fg(GREY),
        ),
        Line::raw(""),
    ];
    if listed.is_empty() {
        lines.push(quiet("no search thread is running"));
        return lines;
    }
    let rows: Vec<Vec<String>> = listed
        .iter()
        .map(|thread| {
            vec![
                format!("t-{}", cell(&thread["id"])),
                cell(&thread["template"]),
                cell(&thread["state"]),
                cell(&thread["tried"]),
                cell(&thread["passed_local_checks"]),
                cell(&thread["sent"]),
                cell(&thread["accepted"]),
            ]
        })
        .collect();
    lines.extend(table(
        &[
            ("Thread", 7),
            ("Algorithm", 16),
            ("State", 9),
            ("Simulated", 14),
            ("Passed", 10),
            ("Sent", 6),
            ("Accepted", 9),
        ],
        &rows,
    ));
    lines.push(Line::raw(""));
    lines.push(quiet("the Signals agent steers the threads"));
    lines
}

fn dollars(value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| "—".to_owned(), |amount| format!("${amount:.2}"))
}

fn budget(view: &Value) -> Vec<Line<'static>> {
    let caps = &view["status"]["budget"]["agents"];
    let spent = &view["spend"]["by_agent"];
    let rows: Vec<Vec<String>> = [("lead", "Lead"), ("signals", "Signals"), ("views", "Views")]
        .iter()
        .map(|(agent, label)| {
            vec![
                (*label).to_owned(),
                dollars(&caps[*agent]),
                dollars(&spent[*agent]),
                "—".to_owned(),
                "—".to_owned(),
            ]
        })
        .collect();
    let mut lines = vec![Line::raw("")];
    lines.extend(table(
        &[
            ("Agent", 9),
            ("Cap per day", 12),
            ("Spent today", 12),
            ("Result · 7 d", 13),
            ("Per $1 of model", 15),
        ],
        &rows,
    ));
    lines.push(Line::raw(""));
    lines.push(Line::styled(
        format!(
            " Owner cap: {} a day. Raising it needs you at the keyboard.",
            dollars(&view["status"]["budget"]["owner_cap_usd"])
        ),
        Style::default().fg(GREY),
    ));
    lines.push(Line::styled(
        " Spending from what it earned: off.",
        Style::default().fg(GREY),
    ));
    lines.push(quiet(
        "results per agent, and spending from earnings, are not in this build",
    ));
    lines
}

fn amount(value: &Value) -> String {
    value
        .as_f64()
        .map_or_else(|| "—".to_owned(), |number| format!("${number:.2}"))
}

fn share(total: &Value, part: &Value) -> String {
    match (total.as_f64(), part.as_f64()) {
        (Some(all), Some(percent)) => format!("{:.0}", all * percent / 100.0),
        _ => "—".to_owned(),
    }
}

fn mining(view: &Value) -> String {
    let chosen: Vec<&str> = view["miners"]
        .as_array()
        .map_or_else(Default::default, |list| list.iter().filter_map(Value::as_str).collect());
    let mark = |name: &str| if chosen.contains(&name) { "[x]" } else { "[ ]" };
    format!("{} Signals   {} Views", mark("signals"), mark("views"))
}

fn setting_rows(view: &Value) -> Vec<(&'static str, String, &'static str)> {
    let budget = &view["budget"];
    let hardware = &view["hardware"];
    let agents = &view["agents"];
    let updates = &view["updates"];
    vec![
        ("Mining", mining(view), "miners"),
        (
            "Model spend",
            format!(
                "up to {} a day · Lead {} · Signals {} · Views {} · the day starts {} UTC · from earnings: off",
                amount(&budget["owner_cap_usd"]),
                amount(&budget["lead"]),
                amount(&budget["signals"]),
                amount(&budget["views"]),
                cell(&budget["day_starts_at"])
            ),
            "budget.owner_cap_usd, you only",
        ),
        (
            "CPU",
            format!(
                "{} of {} cores · Signals {}",
                cell(&hardware["cpu_cores"]),
                cell(&hardware["cpu_cores_total"]),
                share(&hardware["cpu_cores"], &hardware["split"]["signals"])
            ),
            "hardware.cpu_cores",
        ),
        (
            "Memory",
            format!(
                "{} of {} GB",
                cell(&hardware["memory_gb"]),
                cell(&hardware["memory_gb_total"])
            ),
            "hardware.memory_gb",
        ),
        (
            "Agents",
            format!(
                "{} model calls at once each · a turn or a cell stops after {} min · a digest of {} entries",
                cell(&agents["llm_parallel"]),
                cell(&agents["turn_timeout_min"]),
                cell(&view["playbook"]["digest_max_entries"])
            ),
            "the agent tunes these",
        ),
        (
            "Self-editing",
            cell(&view["self_edit"]),
            "needs the sandbox",
        ),
        (
            "Sharing",
            format!(
                "contributor stats to OpenForage: {}",
                if view["sharing"]["on"].as_bool() == Some(false) {
                    "off (opted out)"
                } else {
                    "on (default)"
                }
            ),
            "sharing=on|off",
        ),
        (
            "Providers",
            format!(
                "allow {} · deny {}",
                list(&view["providers"]["allow"]),
                list(&view["providers"]["deny"])
            ),
            "forager connect",
        ),
        (
            "Updates",
            format!(
                "Forager Agent {} · library openforage {}, {}",
                cell(&updates["forager_version"]),
                cell(&updates["library_version"]),
                cell(&updates["library_mode"])
            ),
            "updates.library_mode",
        ),
        (
            "Folders",
            format!(
                "{} · {}",
                cell(&view["folders"]["agent"]),
                cell(&view["folders"]["library"])
            ),
            "—",
        ),
    ]
}

fn list(value: &Value) -> String {
    let items: Vec<String> = value
        .as_array()
        .map_or_else(Default::default, |items| items.iter().map(cell).collect());
    match items.as_slice() {
        [] => "none".to_owned(),
        [only] if only == "*" => "all".to_owned(),
        _ => items.join(", "),
    }
}

pub(crate) fn settings(view: &Value) -> Vec<Line<'static>> {
    let mut lines = vec![Line::raw("")];
    for (name, value, hint) in setting_rows(view) {
        lines.push(Line::from(vec![
            Span::styled(format!(" {name:<14}"), Style::default().fg(GREY)),
            Span::styled(value, Style::default().fg(PAPER)),
        ]));
        lines.push(Line::styled(
            format!(" {:<14}{hint}", ""),
            Style::default().fg(MUTED),
        ));
    }
    lines.push(Line::raw(""));
    lines.push(quiet(
        "change a setting with forager settings set <key>=<value>: a person only, not an MCP tool",
    ));
    lines
}

fn unavailable(view: &Value) -> Option<Vec<Line<'static>>> {
    text(view, &["unavailable"]).map(|reason| {
        vec![
            Line::raw(""),
            Line::styled(format!(" {reason}"), Style::default().fg(WARN)),
        ]
    })
}

pub(crate) fn models(view: &Value) -> Vec<Line<'static>> {
    if let Some(lines) = unavailable(view) {
        return lines;
    }
    let rows: Vec<Vec<String>> = [("lead", "Lead"), ("signals", "Signals"), ("views", "Views")]
        .iter()
        .map(|(agent, label)| {
            vec![
                (*label).to_owned(),
                view["models"][*agent]
                    .as_str()
                    .unwrap_or("none: no provider is connected")
                    .to_owned(),
            ]
        })
        .collect();
    let mut lines = vec![Line::raw(""), heading("Each agent's model")];
    lines.extend(table(&[("Agent", 9), ("Model", 60)], &rows));
    lines.push(Line::raw(""));
    lines.push(quiet("an agent without its own model uses the newest priced model of the first connected provider"));
    lines.push(quiet(
        "set one with forager settings set models.<agent>=<provider>/<model>",
    ));
    lines
}

pub(crate) fn connect(view: &Value) -> Vec<Line<'static>> {
    if let Some(lines) = unavailable(view) {
        return lines;
    }
    let found: Vec<String> = view["environment"]
        .as_array()
        .map_or_else(Default::default, |names| names.iter().map(cell).collect());
    let rows: Vec<Vec<String>> = view["connected"]
        .as_array()
        .map_or_else(Default::default, |providers| {
            providers
                .iter()
                .map(|provider| {
                    let how = if found.contains(&cell(&provider["id"])) {
                        "key in the environment"
                    } else {
                        "key in ~/.forager/auth"
                    };
                    vec![
                        cell(&provider["name"]),
                        how.to_owned(),
                        format!("{} models", cell(&provider["models"])),
                        "✓ connected".to_owned(),
                    ]
                })
                .collect()
        });
    let mut lines = vec![Line::raw("")];
    if rows.is_empty() {
        lines.push(quiet("no provider is connected yet"));
    } else {
        lines.extend(table(
            &[
                ("Provider", 18),
                ("How", 24),
                ("Models", 12),
                ("Status", 14),
            ],
            &rows,
        ));
    }
    lines.push(Line::raw(""));
    lines.push(quiet("connect another with forager connect <provider>: it checks a pasted key before it keeps it, owner-only"));
    lines
}

fn age(started_ms: Option<i64>) -> String {
    let Some(started) = started_ms else {
        return String::new();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    let minutes = now.saturating_sub(started) / 60_000;
    format!(" {} h {} m", minutes / 60, minutes % 60)
}

fn wake_text(view: &Value) -> String {
    let daemon = &view["status"]["daemon"];
    let every = daemon["heartbeat_min"]
        .as_u64()
        .map_or_else(String::new, |minutes| {
            format!("heartbeat every {minutes} min")
        });
    let last = &daemon["wakes"]["signals"];
    let exit = last["exit"]
        .as_i64()
        .map_or_else(String::new, |code| format!(" · last wake exit {code}"));
    format!("{every}{exit}")
}

fn tokens(view: &Value, agent: &str) -> String {
    format!(
        "{} tokens",
        thousands(
            view["spend"]["tokens_by_agent"][agent]
                .as_u64()
                .unwrap_or(0)
        )
    )
}

pub(crate) fn agents(view: &Value) -> Vec<Line<'static>> {
    let running = view["status"]["daemon"]["running"].as_bool() == Some(true);
    let header = format!(
        " daemon {}{} · budget {} of {}",
        if running { "running" } else { "not running" },
        if running {
            age(view["daemon_started_at_ms"].as_i64())
        } else {
            String::new()
        },
        amount(&view["spend"]["spent_today_usd"]),
        amount(&view["status"]["budget"]["cap_usd"]),
    );
    let signals = text(&view["status"]["miners"]["signals"], &["state"])
        .unwrap_or("off")
        .to_owned();
    let model = |agent: &str| view["models"][agent].as_str().unwrap_or("auto").to_owned();
    let rows = [
        (
            "● ",
            "lead",
            "Lead",
            model("lead"),
            "attached".to_owned(),
            tokens(view, "lead"),
        ),
        (
            "├─ ● ",
            "signals",
            "Signals",
            model("signals"),
            format!("background, {signals}"),
            format!("{} · {}", wake_text(view), tokens(view, "signals")),
        ),
        (
            "└─ ○ ",
            "views",
            "Views",
            "—".to_owned(),
            "coming soon".to_owned(),
            String::new(),
        ),
    ];
    let mut lines = vec![
        Line::raw(""),
        Line::styled(header, Style::default().fg(GREY)),
        Line::raw(""),
    ];
    for (branch, id, name, chosen, role, doing) in rows {
        lines.push(Line::from(vec![
            Span::styled(
                format!(" {branch}"),
                Style::default().fg(if id == "views" { MUTED } else { SAGE }),
            ),
            Span::styled(
                format!(
                    "{id:<width$}",
                    width = 14usize.saturating_sub(branch.chars().count())
                ),
                Style::default().fg(PAPER),
            ),
            Span::styled(format!("{name:<9}"), Style::default().fg(GREY)),
            Span::styled(format!("{chosen:<40}"), Style::default().fg(GREY)),
            Span::styled(format!("{role:<22}"), Style::default().fg(MUTED)),
            Span::styled(doing, Style::default().fg(MUTED)),
        ]));
    }
    lines
}
