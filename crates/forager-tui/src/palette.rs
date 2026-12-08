use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

use crate::view::{GREY, MUTED, PAPER, SAGE, SURFACE, spaced};
use crate::{Agent, Panel};

#[derive(Clone, Copy)]
pub(crate) enum Act {
    Go(Agent),
    Open(Panel),
    Type(&'static str),
    Slash(&'static str),
    Leave,
}

pub(crate) struct Item {
    pub(crate) group: &'static str,
    pub(crate) label: &'static str,
    pub(crate) hint: &'static str,
    pub(crate) act: Act,
}

const fn item(group: &'static str, label: &'static str, hint: &'static str, act: Act) -> Item {
    Item {
        group,
        label,
        hint,
        act,
    }
}

pub(crate) const ITEMS: [Item; 26] = [
    item("Agents", "Go to Lead", "tab", Act::Go(Agent::Lead)),
    item("Agents", "Go to Signals", "", Act::Go(Agent::Signals)),
    item("Agents", "Go to Views", "", Act::Go(Agent::Views)),
    item(
        "Agents",
        "Agents tree",
        "ctrl+x l",
        Act::Open(Panel::Agents),
    ),
    item(
        "Threads",
        "Show search threads",
        "/threads",
        Act::Open(Panel::Threads),
    ),
    item(
        "Threads",
        "Inspect one thread…",
        "/threads inspect <id>",
        Act::Type("/threads inspect "),
    ),
    item(
        "Algorithms",
        "Show search algorithms",
        "/algorithms",
        Act::Open(Panel::Algorithms),
    ),
    item(
        "Pipelines",
        "Show the views pipelines",
        "/pipelines",
        Act::Open(Panel::Pipelines),
    ),
    item(
        "Experiments",
        "Show experiments",
        "/experiments",
        Act::Open(Panel::Experiments),
    ),
    item(
        "Experiments",
        "Research campaigns",
        "/campaign",
        Act::Open(Panel::Campaign),
    ),
    item(
        "Earnings",
        "Show earnings",
        "/earnings",
        Act::Open(Panel::Earnings),
    ),
    item(
        "Progress",
        "Signals progress",
        "/progress",
        Act::Open(Panel::Progress),
    ),
    item("Progress", "Views progress", "", Act::Go(Agent::Views)),
    item(
        "Playbook",
        "Show both playbooks",
        "/playbook",
        Act::Open(Panel::Playbook),
    ),
    item(
        "Playbook",
        "Latest Signals change, in full",
        "/playbook diff",
        Act::Slash("/playbook diff"),
    ),
    item(
        "Models",
        "Models per agent",
        "/models",
        Act::Open(Panel::Models),
    ),
    item(
        "Models",
        "Connect a provider",
        "/connect",
        Act::Open(Panel::Connect),
    ),
    item(
        "Wallet",
        "Open your dashboard",
        "/dashboard",
        Act::Slash("/dashboard"),
    ),
    item(
        "Wallet",
        "Export the wallet key",
        "/wallet export",
        Act::Open(Panel::Export),
    ),
    item(
        "Settings",
        "Settings",
        "/settings",
        Act::Open(Panel::Settings),
    ),
    item("Settings", "Budget", "/budget", Act::Open(Panel::Budget)),
    item(
        "Rules",
        "Your rules and skills",
        "/rules",
        Act::Open(Panel::Rules),
    ),
    item("Help", "Help and keys", "/help", Act::Open(Panel::Help)),
    item(
        "Help",
        "Why was a submission not accepted?",
        "/why <id>",
        Act::Type("/why "),
    ),
    item(
        "Supervisor",
        "Open the supervisor",
        "ctrl+\\",
        Act::Open(Panel::Supervisor),
    ),
    item("Exit", "Close the terminal UI", "/exit", Act::Leave),
];
const GROUPS: &str = "groups: Miners · Threads · Algorithms · Pipelines · Experiments · Earnings · Playbook · Models · Wallet · Settings · Rules · Help";

pub(crate) fn found(query: &str) -> Vec<&'static Item> {
    let wanted = query.to_lowercase();
    ITEMS
        .iter()
        .filter(|item| {
            [item.group, item.label, item.hint]
                .iter()
                .any(|said| said.to_lowercase().contains(&wanted))
        })
        .collect()
}

pub(crate) fn draw(frame: &mut Frame<'_>, query: &str, chosen: usize) {
    let area = frame.area();
    let width = area.width.saturating_sub(8).min(110);
    let listed = found(query);
    let height = u16::try_from(listed.len())
        .unwrap_or(u16::MAX)
        .saturating_add(5)
        .min(area.height.saturating_sub(2));
    let place = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + 1,
        width,
        height,
    };
    frame.render_widget(Clear, place);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(MUTED))
        .style(Style::default().bg(SURFACE));
    let inner = block.inner(place);
    frame.render_widget(block, place);
    let mut lines = vec![Line::from(vec![
        Span::styled(" › ", Style::default().fg(SAGE)),
        Span::styled(query.to_owned(), Style::default().fg(PAPER)),
        Span::styled("▍", Style::default().fg(SAGE)),
    ])];
    lines.push(Line::raw(""));
    if listed.is_empty() {
        lines.push(Line::styled(
            " Nothing matches.",
            Style::default().fg(MUTED),
        ));
    }
    let room = usize::from(inner.height).saturating_sub(3);
    let skip = chosen.saturating_sub(room.saturating_sub(1));
    for (index, item) in listed.iter().enumerate().skip(skip).take(room) {
        lines.push(row(item, index == chosen, inner.width));
    }
    let foot = spaced(
        vec![Span::styled(
            " ↑↓ choose   enter run   esc close",
            Style::default().fg(MUTED),
        )],
        vec![Span::styled(
            format!("{GROUPS} "),
            Style::default().fg(MUTED),
        )],
        inner.width,
    );
    while lines.len() + 1 < usize::from(inner.height) {
        lines.push(Line::raw(""));
    }
    lines.push(foot);
    frame.render_widget(Paragraph::new(lines), inner);
}

fn row(item: &Item, chosen: bool, width: u16) -> Line<'static> {
    let mut label = Style::default().fg(PAPER);
    if chosen {
        label = label.add_modifier(Modifier::REVERSED);
    }
    spaced(
        vec![
            Span::styled(format!(" {:<13}", item.group), Style::default().fg(GREY)),
            Span::styled(format!(" {} ", item.label), label),
        ],
        vec![Span::styled(
            format!("{} ", item.hint),
            Style::default().fg(MUTED),
        )],
        width,
    )
}
