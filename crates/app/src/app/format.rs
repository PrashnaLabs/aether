use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use aether_core::{Message, Role};

use super::Chat;

/// `path` with the `home` folder shortened to `~`.
pub(crate) fn display_path(path: &str, home: &std::path::Path) -> String {
    match std::path::Path::new(path).strip_prefix(home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.into(),
    }
}

/// Dollars for one reply from its token counts and model, when priced.
pub(super) fn message_cost(message: &Message, prices: &HashMap<String, (f64, f64)>) -> Option<f64> {
    let (prompt_price, completion_price) = prices.get(message.model.as_deref()?)?;
    Some(
        message.prompt_tokens as f64 * prompt_price
            + message.completion_tokens as f64 * completion_price,
    )
}

/// Micros spent on one reply: reported, else estimated from token prices (flagged true).
pub(super) fn reply_spend(message: &Message, prices: &HashMap<String, (f64, f64)>) -> (u64, bool) {
    match message.cost_micros {
        0 => (message_cost(message, prices).map_or(0, |c| (c * 1e6) as u64), true),
        micros => (micros, false),
    }
}

/// Dollars spent across a chat, rounded to cents.
pub(crate) fn chat_spend(chat: &Chat, prices: &HashMap<String, (f64, f64)>) -> f64 {
    let micros: u64 = chat.messages.iter().map(|m| reply_spend(m, prices).0).sum();
    (micros as f64 / 1e4).round() / 100.
}

/// Formats dollars compactly: $0.0234, $1.5.
pub(super) fn format_cost(cost: f64) -> String {
    if cost <= 0. {
        return "$0".into();
    }
    let text = format!("{cost:.4}");
    format!("${}", text.trim_end_matches('0').trim_end_matches('.'))
}

/// Full token counts with thousands separators: 2,604.
pub(crate) fn format_full(n: u64) -> String {
    let digits: Vec<char> = n.to_string().chars().rev().collect();
    let mut out = String::new();
    for (i, c) in digits.iter().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(*c);
    }
    out.chars().rev().collect()
}

/// Local clock time like 2:11 PM.
pub(crate) fn format_time(ms: i64) -> Option<String> {
    let text = chrono::DateTime::from_timestamp_millis(ms)
        .filter(|_| ms > 0)?
        .with_timezone(&chrono::Local)
        .format("%I:%M %p")
        .to_string();
    Some(text.strip_prefix('0').unwrap_or(&text).to_string())
}

/// A reply's cost in cents; `estimated` marks a price-table guess.
pub(crate) fn cost_text(micros: u64, estimated: bool) -> Option<String> {
    let text = match micros {
        0 => return None,
        1..10_000 => "<$0.01".to_string(),
        _ => format!("${:.2}", micros as f64 / 1e6),
    };
    Some(if estimated { format!("≈{text}") } else { text })
}

/// The chat as Markdown: title plus each turn's text. Empty drafts are skipped.
/// Tool output kept per call in an export.
const EXPORT_TOOL_TAIL: usize = 400;

/// The chat as Markdown: each turn, an agent's tool calls, each reply's cost and the total.
pub(crate) fn chat_markdown(chat: &Chat, prices: &HashMap<String, (f64, f64)>) -> String {
    let mut md = format!("# {}\n", chat.title);
    let agent = if chat.provider.is_api() { "Aether" } else { chat.provider.label() };
    let total: u64 = chat.messages.iter().map(|m| reply_spend(m, prices).0).sum();
    if let Some(total) = cost_text(total, false) {
        md.push_str(&format!("\nSpend: {total}\n"));
    }
    for m in &chat.messages {
        let tools: Vec<String> = m
            .steps
            .iter()
            .filter_map(|s| match s {
                aether_core::Step::Tool(call) => super::chat::tool_record(call, EXPORT_TOOL_TAIL),
                _ => None,
            })
            .collect();
        if m.text.trim().is_empty() && tools.is_empty() {
            continue;
        }
        match m.role {
            Role::User => md.push_str("\n## You\n\n"),
            Role::Assistant => md.push_str(&format!("\n## {agent}\n\n")),
        }
        if !tools.is_empty() {
            md.push_str(&tools.join("\n"));
            md.push_str("\n\n");
        }
        if !m.text.trim().is_empty() {
            md.push_str(m.text.trim());
            md.push('\n');
        }
        let (micros, estimated) = reply_spend(m, prices);
        if let Some(cost) = cost_text(micros, estimated).filter(|_| m.role == Role::Assistant) {
            md.push_str(&format!("\n_Cost: {cost}_\n"));
        }
    }
    md
}

/// Dollars spent across `chats`, as text; `None` when nothing was.
pub(crate) fn spend_text<'a>(
    chats: impl IntoIterator<Item = &'a Chat>,
    prices: &HashMap<String, (f64, f64)>,
) -> Option<String> {
    let spent: f64 = chats.into_iter().map(|c| chat_spend(c, prices)).sum();
    (spent > 0.).then(|| format_cost(spent))
}

/// A save-dialog name derived from the title; falls back to `chat.md`.
pub(super) fn export_filename(title: &str) -> String {
    let stem: String = title
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-' || *c == '_')
        .take(40)
        .collect();
    let stem = stem.trim();
    if stem.is_empty() { "chat.md".into() } else { format!("{stem}.md") }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
#[path = "../../tests/unit/app/format.rs"]
mod tests;
