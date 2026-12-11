use forager_app_core::{PaletteItem, filter_palette};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

use crate::view::{GREY, MUTED, PAPER, SAGE, SURFACE, spaced};

pub(crate) use forager_app_core::PaletteAct as Act;

const GROUPS: &str = "groups: Miners · Threads · Algorithms · Pipelines · Experiments · Earnings · Playbook · Models · Wallet · Settings · Rules · Help";

pub(crate) fn found(query: &str) -> Vec<&'static PaletteItem> {
    filter_palette(query)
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
        .border_style(Style::default().fg(SAGE))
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

fn row(item: &PaletteItem, chosen: bool, width: u16) -> Line<'static> {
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
