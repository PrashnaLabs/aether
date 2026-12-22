use crate::agents_view::externally_locked;
use aether_agent::SavedChat;
use aether_core::{AccessMode, ChatDetail, Message, Provider, Role, Step, Update};
use aether_ui::{
    Block, ChatStatus, Reflow, ReplyView, TranscriptRow, opened_tools, row_splice, set_verbose_rows,
};
use gpui_kit::{App, Context, SharedString, Window};
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use super::{Chat, ChatApp, ChatViewMode, Page, chat_cwd};

mod checkpoint;
mod checks;
mod review;
pub(crate) use checks::{RunningChecks, checks_label};
mod commands;
mod create;
pub(super) use create::{limit_hit, reattach_wanted};
mod edit;
mod live;
mod manage;
pub(crate) use manage::Bulk;
mod send;
mod side;
pub(in crate::app) use send::missing_key;
pub(crate) use side::{BtwThread, btw_question, btw_rest};
mod turn;
mod write;
pub(crate) use write::{commit_prompt, pr_prompt, split_pr, unfenced};

fn default_access(provider: Provider) -> AccessMode {
    AccessMode::for_provider(provider).first().copied().unwrap_or_default()
}

pub(super) fn fit_access(provider: Provider, current: AccessMode) -> AccessMode {
    if AccessMode::for_provider(provider).contains(&current) {
        current
    } else {
        default_access(provider)
    }
}

/// The visible transcript, which seeds a fresh model session.
pub(super) fn history(messages: &[Message]) -> Vec<(Role, String)> {
    messages.iter().map(|m| (m.role, plain_text(m))).filter(|(_, text)| !text.is_empty()).collect()
}

fn plain_text(m: &Message) -> String {
    let mut text = m.text.clone();
    if !m.attachments.is_empty() {
        let names: Vec<&str> = m.attachments.iter().map(|a| a.name.as_str()).collect();
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("[attached: {}]", names.join(", ")));
    }
    text
}

pub(super) fn native_context_estimate(messages: &[Message], chat: i64, seen: usize) -> u64 {
    let messages = &messages[..seen.min(messages.len())];
    let text =
        handoff_history(messages, chat).iter().map(|item| item.text.len() as u64).sum::<u64>();
    messages
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.attachments)
        .fold(text, |total, attachment| {
            total.saturating_add(if aether_core::is_image(&attachment.mime) {
                8_192
            } else {
                4_096
            })
        })
}

pub(super) fn handoff_history(
    messages: &[Message],
    chat: i64,
) -> Vec<aether_agent::handoff::HistoricalMessage> {
    use aether_agent::handoff::HistoricalMessage;
    use aether_core::{PlanStatus, ToolDetail, ToolStatus};
    let mut out = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        let status = if m.role == Role::User {
            "completed"
        } else if m.failed {
            "failed"
        } else if m.ended_at_ms.is_none() {
            "running"
        } else if m
            .steps
            .iter()
            .any(|s| matches!(s, Step::Tool(t) if t.status == ToolStatus::Stopped))
        {
            "interrupted"
        } else {
            "completed"
        };
        let mut push = |role, kind, text: String, item: String| {
            out.push(HistoricalMessage {
                role,
                kind,
                text,
                chat,
                message: i,
                item,
                model: m.model.clone(),
                status: status.into(),
            })
        };
        if m.role == Role::User {
            push(Role::User, "user_message", plain_text(m), i.to_string());
            continue;
        }
        for (k, step) in m.steps.iter().enumerate() {
            if let Step::Tool(t) = step {
                let value = match &t.detail {
                    ToolDetail::Command { command, exit_code, output, .. } => Some((
                        "command_execution",
                        format!(
                            "Command: {command}\nExit code: {}\n{output}",
                            exit_code.map(|n| n.to_string()).unwrap_or_else(|| "unknown".into())
                        ),
                    )),
                    ToolDetail::Edit { path, .. } => {
                        Some(("file_change", format!("File change: {path}")))
                    }
                    ToolDetail::Plan { items } => Some((
                        "proposed_plan",
                        items
                            .iter()
                            .map(|item| {
                                let status = match item.status {
                                    PlanStatus::Pending => "pending",
                                    PlanStatus::Active => "active",
                                    PlanStatus::Done => "done",
                                    PlanStatus::Cancelled => "cancelled",
                                    PlanStatus::Unknown => "unknown",
                                };
                                format!("- [{status}] {}", item.text)
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    )),
                    _ => None,
                };
                if let Some((kind, text)) = value {
                    push(Role::Assistant, kind, text, format!("{i}.{k}"));
                }
            }
        }
        if !m.text.is_empty() {
            push(Role::Assistant, "assistant_message", m.text.clone(), i.to_string());
        }
        if let Some(error) = &m.error {
            push(Role::Assistant, "error", error.clone(), format!("{i}.error"));
        }
    }
    out
}

pub(super) fn handoff_selection(
    messages: &[Message],
    chat: i64,
    tool: bool,
) -> aether_agent::handoff::Selection {
    use aether_agent::handoff::{coverage, select_history, token_cap};
    let items = handoff_history(messages, chat);
    let first = items.first();
    let last = items.last();
    let note = coverage(
        chat,
        first.map_or(0, |m| m.message),
        last.map_or(0, |m| m.message),
        first.map(|m| m.item.as_str()),
        last.map(|m| m.item.as_str()),
        tool,
    );
    select_history(&items, &note, 0, token_cap())
}

fn one_line(s: &str, max: usize) -> String {
    let flat = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match flat.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &flat[..at]),
        None => flat,
    }
}

/// Last `max` chars of `s`, indented under its tool line.
pub(in crate::app) fn tail(s: &str, max: usize) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let n = s.chars().count();
    let cut: String = s.chars().skip(n.saturating_sub(max)).collect();
    let body = if n > max { format!("…{cut}") } else { cut };
    Some(body.lines().map(|l| format!("    {l}")).collect::<Vec<_>>().join("\n"))
}

/// One tool call as text for read_history; outputs keep their last `max` chars.
pub(in crate::app) fn tool_record(c: &aether_core::ToolCall, max: usize) -> Option<String> {
    use aether_core::{ToolDetail as D, ToolStatus};
    let (line, output) = match &c.detail {
        D::Command { command, output, exit_code, .. } => {
            let exit = exit_code.map(|e| format!(" → exit {e}")).unwrap_or_default();
            (format!("Ran `{}`{exit}", one_line(command, 500)), tail(output, max))
        }
        D::Read { path, range } => (
            format!("Read {path}{}", range.as_ref().map(|r| format!(" ({r})")).unwrap_or_default()),
            None,
        ),
        D::Edit { path, diff, added, removed } => {
            (format!("Edited {path} (+{added} −{removed})"), tail(diff, max))
        }
        D::Search { pattern, path, matches, output } => {
            let place = path.as_ref().map(|p| format!(" in {p}")).unwrap_or_default();
            let hits = matches.map(|m| format!(" → {m} matches")).unwrap_or_default();
            (format!("Searched `{}`{place}{hits}", one_line(pattern, 200)), tail(output, max))
        }
        D::Web { target, output } => {
            (format!("Fetched {}", one_line(target, 300)), tail(output, max))
        }
        D::Task { description, output, .. } => {
            (format!("Subagent: {}", one_line(description, 200)), tail(output, max))
        }
        D::Plan { .. } => return None,
        D::Other { name, output, .. } => (name.clone(), tail(output, max)),
        D::Plain(_) => (one_line(&c.title, 200), None),
    };
    let mut out = format!("- {line}");
    if c.status == ToolStatus::Failed {
        let why = c
            .error
            .as_deref()
            .and_then(|e| e.lines().next())
            .map(|e| format!(": {}", one_line(e, 200)))
            .unwrap_or_default();
        out.push_str(&format!(" (failed{why})"));
    }
    if let Some(body) = output {
        out.push_str(&format!("\n  output:\n{body}"));
    }
    Some(out)
}

/// Which rows of the message an update touched it may have resized; rows whose
/// block changed are remeasured regardless.
pub(in crate::app) enum Changed {
    Blocks,
    /// Text was appended; holds the reply's text length before.
    Text(usize),
    /// Thinking was appended; holds the reply's step count before.
    Thought(usize),
    Tool(String),
    All,
}

impl Changed {
    pub(in crate::app) fn of(update: &Update, reply: &Message) -> Self {
        match update {
            Update::Delta(_) => Self::Text(reply.text.len()),
            Update::Usage(_)
            | Update::Window(_)
            | Update::Count { .. }
            | Update::Cost(_)
            | Update::Model(_) => Self::Blocks,
            Update::Thinking(_) => Self::Thought(reply.steps.len()),
            Update::Tool(call) => Self::Tool(call.id.clone()),
            _ => Self::All,
        }
    }
}

/// Whether `block` shows the tool row `id`.
fn shows_tool(steps: &[Step], block: &Block, id: &str) -> bool {
    let is = |i: &usize| matches!(steps.get(*i), Some(Step::Tool(c)) if c.id == id);
    match block {
        Block::Tool(i) => is(i),
        Block::Subagent { step, children } => is(step) || children.iter().any(is),
        Block::Reads(reads) => reads.iter().any(is),
        Block::Activity { steps: children, .. } | Block::Worked(children) => {
            children.iter().any(|b| shows_tool(steps, b, id))
        }
        _ => false,
    }
}

/// Remeasures transcript row `row` when its content's height may have changed.
pub(in crate::app) fn row_reflow(view: &crate::app::SessionHandle, row: usize) -> Option<Reflow> {
    let view = view.downgrade();
    Some(Rc::new(move |cx: &mut App| {
        view.update(cx, |this, cx| this.remeasure_row(row, cx)).ok();
    }))
}

pub(super) fn merge_missing(missing: &mut HashSet<PathBuf>, checked: Vec<(bool, PathBuf)>) {
    for (exists, path) in checked {
        if exists {
            missing.remove(&path);
        } else {
            missing.insert(path);
        }
    }
}

#[cfg(test)]
pub(super) fn stash_draft(chats: &mut [Chat], owner: Option<i64>, text: String) -> bool {
    match chats.iter_mut().find(|c| Some(c.id) == owner) {
        Some(chat) => {
            chat.draft = text;
            true
        }
        None => false,
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum SentCopy {
    Composer,
    Draft,
}

pub(super) fn sent_copy(
    owns_composer: bool,
    composer: &str,
    draft: &str,
    text: &str,
) -> Option<SentCopy> {
    match owns_composer {
        true if composer.trim() == text => Some(SentCopy::Composer),
        false if draft.trim() == text => Some(SentCopy::Draft),
        _ => None,
    }
}

impl ChatApp {
    pub(crate) fn is_agent_chat(&self, chat: &Chat) -> bool {
        chat.is_agent() && self.folder_of(chat).is_some()
    }

    /// Stats attachment paths off-thread; all chats after restore, else the active one.
    pub(in crate::app) fn refresh_missing_attachments(
        &mut self,
        all: bool,
        cx: &mut Context<Self>,
    ) {
        let chats = if all { &self.chats[..] } else { &self.chats[self.active..=self.active] };
        let paths: Vec<PathBuf> = chats
            .iter()
            .flat_map(|c| &c.messages)
            .flat_map(|m| &m.attachments)
            .map(|a| a.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let checked = cx
                .background_executor()
                .spawn(async move { paths.into_iter().map(|p| (p.exists(), p)).collect() })
                .await;
            this.update(cx, |this, cx| {
                merge_missing(&mut this.missing_attachments, checked);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Opens the next chat, after the active one, that waits on you (an approval,
    /// question or plan). Does nothing when none does.
    pub(crate) fn select_next_waiting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = super::now_ms();
        let waiting: Vec<bool> =
            self.chats.iter().map(|c| !c.archived && c.status(now).is_waiting()).collect();
        if let Some(ix) = next_waiting(&waiting, self.active) {
            self.select(ix, window, cx);
        }
    }

    pub fn select(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.chats[ix].id;
        self.chats[ix].unseen = ChatStatus::Idle;
        cx.notify();
        if !self.workspace.splitting {
            if let Some(pane) = self.workspace.model.pane_for(id) {
                self.workspace.model.focus(pane);
                if let Some(host) = self.workspace.model.window_of(pane).filter(|host| *host != 0) {
                    if let Some(handle) = self.workspace.windows.get(&host).copied() {
                        let _ = handle.update(cx, |_, window, _| window.activate_window());
                    }
                    return;
                }
            } else {
                let focused = self.workspace.model.windows.get(&0).and_then(|w| w.focused);
                if let Some(pane) = focused {
                    self.workspace.model.panes.insert(pane, id);
                    self.workspace.views.remove(&pane);
                } else {
                    self.workspace.model.open(id, 0);
                }
            }
        }
        self.active = ix;
        self.activate_session_ui(id, window, cx);
        self.draft_owner = Some(id);
        if self.chat_org(ix).is_none() {
            self.sidebar_view = self
                .sidebar_view
                .off_org(Page::Chat, self.org.back.1)
                .after_select(self.chats[ix].is_agent(), self.locked(ix));
        }

        self.copied = None;
        self.selection_bar = None;
        self.open_error = None;
        self.attach_error = None;
        self.chats[ix].unseen = ChatStatus::Idle;
        // a TUI-owned session must not get our rules or turns; restore runs before any scan
        if create::reattach_wanted(&self.chats[ix]) && !self.locked(ix) {
            let (settings, session) = self.cli_request(ix);
            self.agent.attach(&settings, &session, create::restored_background(&self.chats[ix]));
        }
        if !self.chats[ix].messages.is_empty() {
            self.unhide_project(ix);
        }
        if let Some(folder) = self.chats[ix].folder(&self.settings.workspace_root) {
            self.refresh_branches(Some(folder), cx);
        }
        // Opening an archived chat restores it.
        if std::mem::replace(&mut self.chats[ix].archived, false) {
            self.persist(ix);
        }
        self.open_page(Page::Chat, cx);
        let host = self.host_of(window);
        self.set_side_tab(host, crate::side_panel::SideTab::Agent);
        self.chats[ix].view = ChatViewMode::Chat;
        if self.folder_of(&self.chats[ix]).is_none() {
            self.active_terminal_tab = aether_terminal::TerminalTab::Global;
        } else if matches!(self.active_terminal_tab, aether_terminal::TerminalTab::Project(_)) {
            self.active_terminal_tab = aether_terminal::TerminalTab::Project(self.chats[ix].id);
        }
        if self.workspace_shown() {
            self.open_workspace_panel(cx);
        } else {
            self.workspace_pop.dismiss();
        }
        for selector in [&self.selector, &self.default_model] {
            selector.update(cx, |s, cx| s.dismiss(cx));
        }
        self.worktree_menu.update(cx, |s, cx| s.dismiss(cx));
        for menu in [
            &self.access_menu,
            &self.project_menu,
            &self.headline_project_menu,
            &self.project_open_menu,
        ] {
            menu.update(cx, |s, cx| s.dismiss(cx));
        }
        self.sync_rows(None, cx);
        self.composer.update(cx, |s, cx| s.focus(window, cx));
        self.sync_selector(cx);
        self.sync_placeholder(window, cx);
        self.load_bases(cx);
        self.refresh_git(false, cx);
        self.refresh_missing_attachments(false, cx);
        if self.chats[ix].view == ChatViewMode::Explorer && self.is_agent_chat(&self.chats[ix]) {
            self.check_explorer_disk(&self.active_project_folder(), window, cx);
        }
        cx.notify();
    }

    /// Opens the chat and scrolls to the matching message.
    pub(crate) fn jump_to_message(
        &mut self,
        ix: usize,
        message: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(ix, window, cx);
        if let Some(row) = self.rows.iter().position(|r| r.message == message) {
            self.scroller.update(cx, |s, cx| {
                s.scroll_to_item(row, cx);
            });
        }
    }

    /// The active chat's rows for messages `from..`, as they should be now.
    fn build_rows(&self, from: usize, cx: &mut App) -> Vec<TranscriptRow> {
        let chat = &self.chats[self.active];
        let opened = opened_tools(cx, &chat.session);
        let kept: Vec<_> = (from..chat.messages.len())
            .map(|message| {
                let opened = &opened;
                let collapsed = chat.open_steps.get(&message) == Some(&false);
                move |id: &str| {
                    !collapsed
                        && (opened.contains(id) || opened.contains(&format!("{message}-{id}")))
                }
            })
            .collect();
        let last = chat.messages.len().checked_sub(1);
        let (busy, agent) = (chat.cancel.is_some(), self.is_agent_chat(chat));
        let detail = self.settings.chat_detail;
        set_verbose_rows(cx, detail == ChatDetail::Verbose);
        let view = |ix: usize| ReplyView {
            live: busy && Some(from + ix) == last,
            open: chat
                .open_steps
                .get(&(from + ix))
                .copied()
                .unwrap_or(detail == ChatDetail::Verbose),
            stopped: chat.stopped && Some(from + ix) == last,
            agent,
            show_hooks: self.settings.show_hooks,
            show_thinking: detail != ChatDetail::Compact,
            kept: &kept[ix],
        };
        let label = |from: &aether_core::SentWith, to: &aether_core::SentWith| {
            let models = self.probes.get(&chat.provider).map_or(&[][..], |probe| &probe.models);
            aether_ui::model_switch_label(
                from,
                to,
                &|model| {
                    if chat.provider == Provider::OpenRouter {
                        self.models
                            .iter()
                            .find(|m| m.id.as_ref() == model)
                            .map_or_else(|| model.to_string(), |m| m.name.to_string())
                    } else {
                        super::sidebar::model_label(models, model)
                    }
                },
                &|_| None,
            )
        };
        let mut rows =
            aether_ui::transcript_rows_with(&chat.messages, from, &|ix| view(ix - from), &label);
        // Live status is attached to the composer, outside the scrolling transcript.
        rows.retain(|row| row.block != Block::Live);
        rows
    }

    /// Rebuilds the active chat's rows from message `touched` on (all of them for
    /// `None`), splices the list to match, and remeasures every row of `touched`.
    pub(crate) fn sync_rows(&mut self, touched: Option<usize>, cx: &mut Context<Self>) {
        self.sync(touched.map(|m| (m, Changed::All)), cx);
    }

    /// Brings the rows up to date in place when the live reply only grew its last text
    /// run or an open thought, returning the rows to remeasure. `None` when the update
    /// may change the row structure, so the caller rebuilds.
    fn extend_tail(&mut self, m: usize, changed: &Changed) -> Option<Vec<Range<usize>>> {
        let chat = &self.chats[self.active];
        let reply = chat.messages.get(m)?;
        match *changed {
            Changed::Thought(steps) => (reply.steps.len() == steps).then(Vec::new),
            Changed::Text(old) => {
                let partial = reply.text.get(..old)?.rsplit('\n').next()?;
                let line = partial.trim_start_matches(' ');
                // a fence could open on the unfinished line, moving earlier splits
                let fence =
                    line.starts_with(['`', '~']) || (line.is_empty() && !partial.is_empty());
                let last = self.rows.len().checked_sub(1)?;
                let row = &mut self.rows[last];
                let Block::Text(range) = &mut row.block else { return None };
                if fence
                    || chat.cancel.is_none()
                    || m + 1 != chat.messages.len()
                    || row.message != m
                    || range.end != old
                    || range.start >= old
                    || reply.step_positions.iter().any(|&p| p > old)
                    || reply.requests.iter().any(|r| r.at > old)
                {
                    return None;
                }
                range.end = reply.text.len();
                Some((range.end > old).then_some(last..last + 1).into_iter().collect())
            }
            _ => None,
        }
    }

    /// `sync_rows`, remeasuring only the rows of `touched` that `changed` may resize.
    /// Rows keep their place while they grow, so a reader scrolled into one stays put.
    pub(in crate::app) fn sync(
        &mut self,
        touched: Option<(usize, Changed)>,
        cx: &mut Context<Self>,
    ) {
        // from the previous last message on, which appended messages change
        let last = self.rows.last().map_or(0, |r| r.message);
        let from = touched.as_ref().map_or(0, |(m, _)| (*m).min(last));
        let at = self.rows.partition_point(|r| r.message < from);
        let (splices, mut resized) =
            match touched.as_ref().and_then(|(m, changed)| self.extend_tail(*m, changed)) {
                Some(resized) => (Vec::new(), resized),
                None => {
                    let rows = self.build_rows(from, cx);
                    let (splices, changed) = row_splice(&self.rows[at..], &rows);
                    self.rows.truncate(at);
                    self.rows.extend(rows);
                    (splices, changed.into_iter().map(|r| at + r..at + r + 1).collect())
                }
            };
        if let Some((m, changed)) = touched {
            let start = self.rows.partition_point(|r| r.message < m);
            let end = self.rows.partition_point(|r| r.message <= m);
            let steps = self.chats[self.active].messages.get(m).map_or(&[][..], |m| &m.steps);
            let one = |r: usize| r..r + 1;
            match changed {
                Changed::Blocks | Changed::Text(_) => {}
                Changed::Thought(_) => resized.extend(
                    (start..end)
                        .rev()
                        .find(|&r| {
                            matches!(
                                &self.rows[r].block,
                                Block::Thought(_)
                                    | Block::Activity {
                                        kind: aether_ui::ActivityKind::Thinking,
                                        ..
                                    }
                            )
                        })
                        .map(one),
                ),
                Changed::Tool(id) => resized.extend(
                    (start..end).filter(|&r| shows_tool(steps, &self.rows[r].block, &id)).map(one),
                ),
                Changed::All => resized.push(start..end),
            }
        }
        self.scroller.update(cx, |s, cx| {
            // last first, so earlier ranges still index the old list
            for (range, count) in splices.into_iter().rev() {
                s.splice(at + range.start..at + range.end, count, cx);
            }
            for rows in resized {
                s.remeasure_items(rows, cx);
            }
        });
    }

    pub(in crate::app) fn sync_chat(
        &mut self,
        ix: usize,
        touched: Option<(usize, Changed)>,
        cx: &mut Context<Self>,
    ) {
        if ix == self.active {
            self.sync(touched, cx);
        } else if let Some(id) = self.chats.get(ix).map(|c| c.id)
            && self.session_views.contains_key(&id)
        {
            self.in_session(id, cx, |this, cx| this.sync(touched, cx));
        }
    }

    pub(crate) fn sync_chat_rows(
        &mut self,
        ix: usize,
        touched: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.sync_chat(ix, touched.map(|m| (m, Changed::All)), cx);
    }

    /// Rebuilds the active chat's rows and starts the list over.
    pub(in crate::app) fn reset_rows(&mut self, cx: &mut Context<Self>) {
        self.rows = self.build_rows(0, cx);
        let count = self.rows.len();
        self.scroller.update(cx, |s, cx| s.reset(count, cx));
    }

    /// New messages at the end of chat `ix`: list them and follow the tail.
    pub(in crate::app) fn append_rows(
        &mut self,
        ix: usize,
        touched: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if ix == self.active {
            self.sync_rows(touched, cx);
            self.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
        } else if let Some(id) = self.chats.get(ix).map(|c| c.id)
            && self.session_views.contains_key(&id)
        {
            self.in_session(id, cx, |this, cx| {
                this.sync_rows(touched, cx);
                this.scroller.update(cx, |s, cx| s.scroll_to_end(cx));
            });
        }
    }

    pub(crate) fn remeasure_row(&mut self, row: usize, cx: &mut Context<Self>) {
        self.scroller.update(cx, |s, cx| {
            s.remeasure_items(row..row + 1, cx);
        });
    }

    /// Folder an agent chat's paths are shown relative to and its inline code links into.
    pub(crate) fn transcript_cwd(&self) -> Option<SharedString> {
        let chat = &self.chats[self.active];
        chat.is_agent().then(|| {
            chat_cwd(chat, &self.settings.workspace_root).to_string_lossy().into_owned().into()
        })
    }

    pub(crate) fn persist(&self, ix: usize) {
        if let Some(store) = &self.store {
            let chat = &self.chats[ix];
            store.save(SavedChat {
                id: chat.id,
                title: chat.title.to_string(),
                messages: chat.messages.clone(),
                pinned: chat.pinned,
                archived: chat.archived,
                provider: chat.provider,
                provider_model: chat.provider_model.clone(),
                cli_session: chat.cli_session.clone(),
                fork_from: chat.fork_from.clone(),
                rollback_to: chat.rollback_to.clone(),
                agent_sessions: chat.agent_sessions.clone(),
                handoff_seen: chat.handoff_seen.clone(),
                access: chat.access,
                effort: chat.effort.clone(),
                cwd: chat.cwd.clone(),
                project: chat.project.clone(),
                worktree_path: chat.worktree_path.clone(),
                worktree_branch: chat.worktree_branch.clone(),
                parent: chat.parent,
                lead: chat.lead,
                lead_seen: chat.lead_seen,
                handoff_from: chat.handoff_from,
                pending_queue: chat
                    .queue
                    .iter()
                    .filter(|q| !q.from_children)
                    .map(|q| aether_agent::SavedQueued {
                        text: q.text.clone(),
                        attachments: q.attachments.clone(),
                    })
                    .collect(),
                pending_deliveries: chat
                    .queue
                    .iter()
                    .flat_map(|q| {
                        q.deliveries.iter().map(|d| aether_agent::SavedDelivery {
                            child: d.child,
                            reply_ix: d.reply_ix,
                            text: d.text.clone(),
                        })
                    })
                    .collect(),
            });
        }
    }

    pub(super) fn locked(&self, ix: usize) -> bool {
        let chat = &self.chats[ix];
        externally_locked(chat.external_pid, &chat.cli_session, &self.external).is_some()
    }

    pub(super) fn next_session_id(&mut self) -> String {
        self.sessions_made += 1;
        format!("chat-{}", self.sessions_made)
    }
}

/// First index after `active` whose flag is set, wrapping around; `active`
/// itself only when it's the only one.
pub(crate) fn next_waiting(waiting: &[bool], active: usize) -> Option<usize> {
    let n = waiting.len();
    (1..=n).map(|step| (active + step) % n).find(|&ix| waiting[ix])
}

#[cfg(test)]
#[path = "../../../tests/unit/app/chat/mod.rs"]
mod tests;
