use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use serde_json::Value;

use crate::view::{GREY, MUTED, PAPER, WARN, heading, quiet, text, wrap};

const FORAGE_NOTE: &str = "FORAGE: Discretionary quarterly bonus. Not guaranteed.";
const SHOWN_ENTRIES: usize = 8;
const LABEL: usize = 26;

pub(crate) fn lines(view: &Value, width: usize) -> Vec<Line<'static>> {
    let owed = text(view, &["owed", "display"]);
    let mut lines = vec![Line::raw(""), wallet_line(view), Line::raw("")];
    let paid = text(view, &["payouts", "paid_on_chain_usdc"]);
    lines.push(amount_line(
        "USDC earned · lifetime",
        paid.unwrap_or("—"),
        if paid.is_some() { "paid on chain" } else { "" },
    ));
    lines.push(amount_line("USDC owed", owed.unwrap_or("—"), &source(view)));
    lines.push(Line::raw(""));
    lines.push(amount_line(
        "FORAGE earned · lifetime",
        text(view, &["forage", "earned", "display"]).unwrap_or("—"),
        "",
    ));
    lines.push(amount_line("FORAGE owed", "—", ""));
    lines.push(quiet(FORAGE_NOTE));
    lines.push(Line::raw(""));
    lines.extend(said(
        text(view, &["forage", "reason"]).unwrap_or_default(),
        width,
        MUTED,
    ));
    lines.push(Line::raw(""));
    if owed.is_some() {
        lines.extend(entries(view));
        lines.push(Line::raw(""));
    }
    lines.extend(paid_days(&view["payouts"]));
    if let Some(error) = text(view, &["error"]) {
        let lead = if owed.is_some() {
            "The central ledger did not answer, so this is the last answer kept: "
        } else {
            "The earnings ledger is unavailable: "
        };
        lines.push(Line::raw(""));
        lines.extend(said(&format!("{lead}{error}"), width, WARN));
    }
    lines
}

fn wallet_line(view: &Value) -> Line<'static> {
    let wallet =
        text(view, &["walletAddress"]).map_or_else(|| "no wallet answered".to_owned(), short);
    let at = text(view, &["sourceAsOfUtc"]).map_or_else(String::new, |at| {
        format!(
            "   as of {} UTC",
            at.get(..16).unwrap_or(at).replace('T', " ")
        )
    });
    Line::from(vec![
        Span::styled(
            format!(" {wallet} · Arbitrum One"),
            Style::default().fg(GREY),
        ),
        Span::styled(at, Style::default().fg(MUTED)),
    ])
}

fn short(wallet: &str) -> String {
    let head: String = wallet.chars().take(6).collect();
    let tail: String = wallet
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head}…{tail}")
}

fn amount_line(label: &str, amount: &str, note: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!(" {label:<LABEL$}"), Style::default().fg(GREY)),
        Span::styled(
            format!("{amount:>12}"),
            Style::default().fg(PAPER).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            if note.is_empty() {
                String::new()
            } else {
                format!("   {note}")
            },
            Style::default().fg(MUTED),
        ),
    ])
}

fn source(view: &Value) -> String {
    if text(view, &["owed", "display"]).is_none() {
        return String::new();
    }
    let freshness = text(view, &["freshnessState"]).unwrap_or("freshness not reported");
    if view["fromCache"].as_bool() != Some(true) {
        return format!("central ledger · {freshness}");
    }
    let minutes = view["ageSeconds"].as_f64().map_or_else(
        || "an unknown time".to_owned(),
        |age| format!("{} min", age_minutes(age)),
    );
    let stale = if view["stale"].as_bool() == Some(true) {
        " · stale"
    } else {
        ""
    };
    format!("kept answer, {minutes} old · {freshness}{stale}")
}

fn age_minutes(seconds: f64) -> String {
    format!("{:.0}", (seconds / 60.0).max(0.0))
}

fn entries(view: &Value) -> Vec<Line<'static>> {
    let records = view["records"].as_array().map_or(&[][..], Vec::as_slice);
    let mut lines = vec![heading(&format!("Ledger entries · {}", records.len()))];
    if records.is_empty() {
        lines.push(quiet("No earnings recorded for this wallet yet."));
    }
    for record in records.iter().take(SHOWN_ENTRIES) {
        let amount = text(record, &["amount", "display"]).unwrap_or("—");
        let currency = text(record, &["amount", "currency"]).unwrap_or("USDC");
        let on = text(record, &["occurredAtUtc"]).map_or_else(String::new, |at| {
            format!(" · {}", at.get(..10).unwrap_or(at))
        });
        let signal = text(record, &["signalId"])
            .or_else(|| text(record, &["strategyId"]))
            .map_or_else(String::new, |id| {
                format!(" · {}", id.get(..4).unwrap_or(id))
            });
        lines.push(Line::styled(
            format!(" {amount} {currency}{on}{signal}"),
            Style::default().fg(PAPER),
        ));
    }
    if records.len() > SHOWN_ENTRIES {
        lines.push(quiet(&format!(
            "and {} more: forager earnings --json",
            records.len() - SHOWN_ENTRIES
        )));
    }
    lines
}

fn paid_days(payouts: &Value) -> Vec<Line<'static>> {
    let mut lines = vec![heading("Paid per day · last 30 days")];
    let found = payouts["payouts"].as_array().map_or(&[][..], Vec::as_slice);
    if found.is_empty() {
        lines.push(quiet(
            text(payouts, &["reason"]).unwrap_or("No payout yet. Payouts go out once a day."),
        ));
        return lines;
    }
    for payout in found.iter().take(SHOWN_ENTRIES) {
        let day = text(payout, &["occurredAtUtc"]).map_or("—", |at| at.get(..10).unwrap_or(at));
        let tx = text(payout, &["txHash"]).map_or_else(String::new, |tx| {
            format!(
                " · tx {}…{}",
                tx.get(..6).unwrap_or(tx),
                tx.get(tx.len().saturating_sub(4)..).unwrap_or("")
            )
        });
        lines.push(Line::styled(
            format!(
                " {day}  {} USDC{tx}",
                text(payout, &["amountUsdc"]).unwrap_or("—")
            ),
            Style::default().fg(PAPER),
        ));
    }
    lines
}

fn said(words: &str, width: usize, colour: ratatui::style::Color) -> Vec<Line<'static>> {
    wrap(words, width.saturating_sub(2))
        .into_iter()
        .map(|line| Line::styled(format!(" {line}"), Style::default().fg(colour)))
        .collect()
}
