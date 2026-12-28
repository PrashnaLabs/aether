use std::collections::HashMap;

use aether_agent::SavedCard;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Col {
    Backlog,
    Todo,
    Doing,
    Review,
    Done,
}

impl Col {
    pub(crate) const ALL: [Col; 5] = [Col::Backlog, Col::Todo, Col::Doing, Col::Review, Col::Done];

    pub(crate) fn key(self) -> &'static str {
        match self {
            Col::Backlog => "backlog",
            Col::Todo => "todo",
            Col::Doing => "doing",
            Col::Review => "review",
            Col::Done => "done",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Col::Backlog => "Backlog",
            Col::Todo => "Todo",
            Col::Doing => "Doing",
            Col::Review => "Review",
            Col::Done => "Done",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Col> {
        let s = s.trim().to_lowercase();
        Col::ALL.into_iter().find(|c| c.key() == s)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BoardCard {
    pub id: i64,
    pub title: String,
    pub body: String,
    pub col: Col,
    pub position: f64,
    /// Linked chats, oldest first.
    pub chats: Vec<i64>,
    pub project: String,
    pub updated_at: i64,
    pub by_agent: bool,
    pub labels: Vec<String>,
    /// Open cards this one waits on; ids leave when their card is done or deleted.
    pub blocked_by: Vec<i64>,
    pub notes: Vec<Note>,
    /// "lead <chat id>" or "agent <chat id>" for agent-made cards; empty for the user's and older cards.
    pub author: String,
}

/// A dated remark on a card; `by` is "user", "lead <chat id>" or "agent <chat id>".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Note {
    pub at: i64,
    pub by: String,
    pub text: String,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Meta {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    chats: Vec<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    labels: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    blocked_by: Vec<i64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    notes: Vec<Note>,
    #[serde(skip_serializing_if = "String::is_empty")]
    author: String,
}

impl BoardCard {
    pub(crate) fn linked(&self, chat: i64) -> bool {
        self.chats.contains(&chat)
    }
}

impl From<SavedCard> for BoardCard {
    fn from(c: SavedCard) -> Self {
        let meta: Meta = serde_json::from_str(&c.meta).unwrap_or_default();
        let chats = if meta.chats.is_empty() { c.chat.into_iter().collect() } else { meta.chats };
        BoardCard {
            id: c.id,
            title: c.title,
            body: c.body,
            col: Col::parse(&c.col).unwrap_or(Col::Todo),
            position: c.position,
            chats,
            project: c.project,
            updated_at: c.updated_at,
            by_agent: c.by_agent,
            labels: meta.labels,
            blocked_by: meta.blocked_by,
            notes: meta.notes,
            author: meta.author,
        }
    }
}

impl From<&BoardCard> for SavedCard {
    fn from(c: &BoardCard) -> Self {
        SavedCard {
            id: c.id,
            title: c.title.clone(),
            body: c.body.clone(),
            col: c.col.key().to_string(),
            position: c.position,
            chat: c.chats.first().copied(),
            project: c.project.clone(),
            updated_at: c.updated_at,
            by_agent: c.by_agent,
            meta: if c.chats.len() < 2
                && c.labels.is_empty()
                && c.blocked_by.is_empty()
                && c.notes.is_empty()
                && c.author.is_empty()
            {
                String::new()
            } else {
                serde_json::to_string(&Meta {
                    chats: c.chats.clone(),
                    labels: c.labels.clone(),
                    blocked_by: c.blocked_by.clone(),
                    notes: c.notes.clone(),
                    author: c.author.clone(),
                })
                .unwrap_or_default()
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Turn {
    Started,
    Finished { failed: bool },
}

pub(crate) fn auto_move(col: Col, turn: Turn) -> Option<Col> {
    match (col, turn) {
        (Col::Backlog | Col::Todo, Turn::Started) => Some(Col::Doing),
        (Col::Doing, Turn::Finished { failed: false }) => Some(Col::Review),
        _ => None,
    }
}

/// Legacy cards used millisecond timestamps as ids; new ones count up past the short ones.
const LEGACY_ID: i64 = 1_000_000_000;

/// `floor`: the highest id ever handed out, so a deleted card's id isn't reused.
pub(crate) fn next_id(cards: &[BoardCard], floor: i64) -> i64 {
    cards.iter().map(|c| c.id).filter(|&id| id < LEGACY_ID).fold(floor, i64::max) + 1
}

/// Files worktree-folder cards under their project (`homes`: worktree -> project) and gives
/// timestamp ids short ones, oldest first. `Some(retired ids)` when anything changed.
pub(crate) fn tidy(
    cards: &mut [BoardCard],
    homes: &HashMap<String, String>,
    floor: i64,
) -> Option<Vec<i64>> {
    let mut changed = false;
    for card in cards.iter_mut() {
        if let Some(home) = homes.get(&card.project) {
            card.project.clone_from(home);
            changed = true;
        }
    }
    let mut legacy: Vec<usize> = (0..cards.len()).filter(|&i| cards[i].id >= LEGACY_ID).collect();
    legacy.sort_by_key(|&i| cards[i].id);
    let mut retired = Vec::new();
    for i in legacy {
        retired.push(cards[i].id);
        cards[i].id = next_id(cards, floor);
    }
    (changed || !retired.is_empty()).then_some(retired)
}

pub(crate) fn position_between(prev: Option<f64>, next: Option<f64>) -> f64 {
    match (prev, next) {
        (Some(p), Some(n)) => (p + n) / 2.0,
        (Some(p), None) => p + 1.0,
        (None, Some(n)) => n - 1.0,
        (None, None) => 1.0,
    }
}

pub(crate) fn list_line(card: &BoardCard) -> String {
    let mut s = format!("#{} [{}] {}", card.id, card.col.key(), card.title);
    let ids = |v: &[i64], hash: &str| {
        v.iter().map(|id| format!("{hash}{id}")).collect::<Vec<_>>().join(", ")
    };
    match card.chats.as_slice() {
        [] => {}
        [chat] => s.push_str(&format!(" (agent {chat})")),
        chats => s.push_str(&format!(" (agents {})", ids(chats, ""))),
    }
    if !card.labels.is_empty() {
        s.push_str(&format!(" {{{}}}", card.labels.join(", ")));
    }
    if !card.blocked_by.is_empty() {
        s.push_str(&format!(" blocked by {}", ids(&card.blocked_by, "#")));
    }
    if !card.notes.is_empty() {
        s.push_str(&format!(" · {} note(s)", card.notes.len()));
    }
    s
}

pub(crate) fn lead_move(card: &mut BoardCard, to: &str) -> Result<String, String> {
    let col = Col::parse(to).ok_or_else(|| {
        format!(r#"unknown column "{}"; use backlog, todo, doing or review"#, to.trim())
    })?;
    if col == Col::Done {
        return Err("only a human can move a card to done".into());
    }
    let from = card.col;
    card.col = col;
    Ok(format!("Moved #{} {} -> {}: {}", card.id, from.key(), col.key(), card.title))
}

/// `labels`: trimmed, lowercase, deduplicated; `None` when absent.
pub(crate) fn parse_labels(v: &serde_json::Value) -> Result<Option<Vec<String>>, String> {
    let Some(items) = v.as_array() else {
        return if v.is_null() {
            Ok(None)
        } else {
            Err(r#""labels" must be a list of strings"#.into())
        };
    };
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let label = item.as_str().ok_or(r#""labels" must be a list of strings"#)?;
        let label = label.trim().to_lowercase();
        if !label.is_empty() && !out.contains(&label) {
            out.push(label);
        }
    }
    Ok(Some(out))
}

/// `blocked_by`: card ids; `None` when absent.
pub(crate) fn parse_ids(v: &serde_json::Value, key: &str) -> Result<Option<Vec<i64>>, String> {
    let Some(items) = v.as_array() else {
        return if v.is_null() {
            Ok(None)
        } else {
            Err(format!(r#""{key}" must be a list of card ids"#))
        };
    };
    let mut out = Vec::new();
    for item in items {
        let id = item
            .as_i64()
            .or_else(|| item.as_str()?.trim().trim_start_matches('#').parse().ok())
            .ok_or_else(|| format!(r#""{key}" must be a list of card ids"#))?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    Ok(Some(out))
}

/// Applies an update_card call; checks every field before changing any.
/// `by` and `now` stamp a `note`; callers check that `chat` and `blocked_by` ids exist.
pub(crate) fn lead_update(
    card: &mut BoardCard,
    args: &serde_json::Value,
    by: &str,
    now: i64,
) -> Result<String, String> {
    let text = |k: &str| args[k].as_str().map(str::trim);
    let title = text("title");
    if title == Some("") {
        return Err("title can't be empty".into());
    }
    let col = match text("col").filter(|s| !s.is_empty()) {
        None => None,
        Some(s) => match Col::parse(s) {
            Some(Col::Done) => return Err("only a human can move a card to done".into()),
            Some(c) => Some(c),
            None => {
                return Err(format!(r#"unknown column "{s}"; use backlog, todo, doing or review"#));
            }
        },
    };
    let (body, append) = (text("body"), text("append").filter(|s| !s.is_empty()));
    let note = text("note").filter(|s| !s.is_empty());
    let chat = args["chat"].as_i64();
    let labels = parse_labels(&args["labels"])?;
    let blocked_by = parse_ids(&args["blocked_by"], "blocked_by")?;
    if blocked_by.as_ref().is_some_and(|ids| ids.contains(&card.id)) {
        return Err("a card can't block itself".into());
    }
    if title.is_none()
        && col.is_none()
        && body.is_none()
        && append.is_none()
        && note.is_none()
        && chat.is_none()
        && labels.is_none()
        && blocked_by.is_none()
        && args["before"].is_null()
    {
        return Err(
            "nothing to change; pass title, body, append, note, col, before, chat, labels or blocked_by"
                .into(),
        );
    }
    let mut changed: Vec<String> = Vec::new();
    if let Some(t) = title {
        card.title = t.to_string();
        changed.push("title".into());
    }
    if let Some(b) = body {
        card.body = b.to_string();
        changed.push("description".into());
    }
    if let Some(a) = append {
        card.body = if card.body.trim().is_empty() {
            a.to_string()
        } else {
            format!("{}\n\n{a}", card.body.trim_end())
        };
        if !changed.iter().any(|c| c == "description") {
            changed.push("description".into());
        }
    }
    if let Some(c) = col {
        card.col = c;
        changed.push("column".into());
    }
    if !args["before"].is_null() {
        changed.push("position".into());
    }
    if let Some(id) = chat {
        if !card.linked(id) {
            card.chats.push(id);
        }
        changed.push("chat".into());
    }
    if let Some(l) = labels {
        card.labels = l;
        let shown = if card.labels.is_empty() { "none".into() } else { card.labels.join(", ") };
        changed.push(format!("labels: {shown}"));
    }
    if let Some(b) = blocked_by {
        card.blocked_by = b;
        changed.push("blockers".into());
    }
    if let Some(n) = note {
        card.notes.push(Note { at: now, by: by.to_string(), text: n.to_string() });
        changed.push("note".into());
    }
    Ok(format!("Updated #{} {} ({}): {}", card.id, card.col.key(), changed.join(", "), card.title))
}

fn sorted(cards: &[BoardCard], col: Col, skip: i64) -> Vec<&BoardCard> {
    let mut v: Vec<_> = cards.iter().filter(|c| c.col == col && c.id != skip).collect();
    v.sort_by(|a, b| a.position.total_cmp(&b.position));
    v
}

pub(crate) fn slot(cards: &[BoardCard], moved: i64, col: Col, before: Option<i64>) -> f64 {
    let list = sorted(cards, col, moved);
    let at = before.and_then(|b| list.iter().position(|c| c.id == b));
    match at {
        Some(i) => {
            position_between(i.checked_sub(1).map(|p| list[p].position), Some(list[i].position))
        }
        None => position_between(list.last().map(|c| c.position), None),
    }
}

/// One line per card in column order; cards outside `home` name their project folder.
pub(crate) fn card_lines(cards: &[BoardCard], bodies: bool, home: &str) -> String {
    let lines: Vec<String> = Col::ALL
        .into_iter()
        .flat_map(|c| sorted(cards, c, -1))
        .map(|card| {
            let mut s = list_line(card);
            if card.project != home {
                let dir = std::path::Path::new(&card.project);
                let name =
                    dir.file_name().map_or(card.project.clone(), |n| n.to_string_lossy().into());
                s.push_str(&format!(" [project {name}]"));
            }
            if bodies {
                for line in card.body.trim().lines() {
                    s.push_str("\n    ");
                    s.push_str(line);
                }
            }
            s
        })
        .collect();
    if lines.is_empty() { "No matching cards.".into() } else { lines.join("\n") }
}

/// Every search word is in the title or body (any case), and the author matches `by`.
pub(crate) fn shown(card: &BoardCard, query: &str, by: Option<bool>) -> bool {
    let text = format!("{}\n{}", card.title, card.body).to_lowercase();
    by.is_none_or(|agent| card.by_agent == agent)
        && query.to_lowercase().split_whitespace().all(|w| text.contains(w))
}

/// First `max` lines of `body`, with "…" when more follow.
pub(crate) fn preview(body: &str, max: usize) -> String {
    let lines: Vec<&str> = body.trim().lines().collect();
    let mut text = lines.iter().take(max).copied().collect::<Vec<_>>().join("\n");
    if lines.len() > max {
        text.push('…');
    }
    text
}

#[cfg(test)]
#[path = "../../tests/unit/board/model.rs"]
mod tests;
