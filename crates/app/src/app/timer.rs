//! `/timer`: prompts Aether sends a chat on a schedule while the app is open.

use aether_core::{Message, PromptTimer, Update};
use chrono::{DateTime, Datelike, Days, Duration, Local, NaiveTime, TimeZone, Weekday};
use gpui_kit::component::WindowExt;
use gpui_kit::component::notification::Notification;
use gpui_kit::{Context, Window};

use super::race::race_title;
use super::{ChatApp, Queued};

const USAGE: &str = "Use `/timer every 30m <prompt>`, `/timer daily 09:00 <prompt>`, \
     `/timer weekdays 09:00 <prompt>` or `/timer at 14:30 <prompt>` (once). \
     `/timer` lists them and `/timer remove 1` removes one.";
/// The shortest repeat, so a slip of the finger can't drain a plan's quota.
const MIN_MINUTES: i64 = 5;

/// When a timer goes off, saved as its own command text ("every 30m").
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum When {
    Every(i64),
    Daily(NaiveTime),
    Weekdays(NaiveTime),
    At(NaiveTime),
}

impl When {
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let (kind, spec) = text.trim().split_once(char::is_whitespace).ok_or(USAGE)?;
        let spec = spec.trim();
        if kind == "every" {
            let (digits, unit) = spec.split_at(spec.trim_end_matches(char::is_alphabetic).len());
            let n: i64 = digits.parse().map_err(|_| USAGE)?;
            let minutes = match unit {
                "m" | "min" => Some(n),
                "h" => n.checked_mul(60),
                "d" => n.checked_mul(24 * 60),
                _ => return Err(USAGE.into()),
            };
            return match minutes {
                Some(m) if (MIN_MINUTES..=366 * 24 * 60).contains(&m) => Ok(Self::Every(m)),
                Some(m) if m < MIN_MINUTES => {
                    Err(format!("The shortest repeat is {MIN_MINUTES} minutes"))
                }
                _ => Err("The longest repeat is a year".into()),
            };
        }
        let time = NaiveTime::parse_from_str(spec, "%H:%M").map_err(|_| USAGE)?;
        match kind {
            "daily" => Ok(Self::Daily(time)),
            "weekdays" => Ok(Self::Weekdays(time)),
            "at" => Ok(Self::At(time)),
            _ => Err(USAGE.into()),
        }
    }

    /// The first time after `now`. A clock time daylight saving skips waits
    /// for the next day.
    pub(crate) fn next<Tz: TimeZone>(self, now: &DateTime<Tz>) -> Option<DateTime<Tz>> {
        let time = match self {
            Self::Every(minutes) => {
                return now.clone().checked_add_signed(Duration::minutes(minutes));
            }
            Self::Daily(time) | Self::Weekdays(time) | Self::At(time) => time,
        };
        (0..=8).find_map(|days| {
            let day = now.date_naive().checked_add_days(Days::new(days))?;
            if matches!(self, Self::Weekdays(_))
                && matches!(day.weekday(), Weekday::Sat | Weekday::Sun)
            {
                return None;
            }
            let at = now.timezone().from_local_datetime(&day.and_time(time)).earliest()?;
            (at > *now).then_some(at)
        })
    }
}

/// What follows `/timer`; `Some("")` when nothing does.
pub(crate) fn timer_rest(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix("/timer")?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

/// `every 30m <prompt>` as its schedule, that schedule's text and the prompt.
pub(crate) fn parse_timer(rest: &str) -> Result<(When, String, String), String> {
    let (kind, rest) = rest.split_once(char::is_whitespace).ok_or(USAGE)?;
    let (spec, prompt) = rest.trim_start().split_once(char::is_whitespace).ok_or(USAGE)?;
    let text = format!("{kind} {spec}");
    let when = When::parse(&text)?;
    match prompt.trim() {
        "" => Err(USAGE.into()),
        prompt => Ok((when, text, prompt.to_string())),
    }
}

/// Takes the timers due at `now` as (chat, prompt), moving each on to its next
/// time after `now`, so runs missed while Aether was closed fire once. Spent
/// and unreadable ones go.
pub(crate) fn take_due<Tz: TimeZone>(
    timers: &mut Vec<PromptTimer>,
    now: &DateTime<Tz>,
) -> Vec<(i64, String)> {
    let mut due = Vec::new();
    timers.retain_mut(|t| {
        if t.next_ms > now.timestamp_millis() {
            return true;
        }
        due.push((t.chat, t.prompt.clone()));
        match When::parse(&t.when) {
            Ok(When::At(_)) | Err(_) => false,
            Ok(when) => match when.next(now) {
                Some(next) => {
                    t.next_ms = next.timestamp_millis();
                    true
                }
                None => false,
            },
        }
    });
    due
}

fn next_text(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms).map_or(String::new(), |at| {
        at.with_timezone(&Local).format("%a %b %-d, %-I:%M %p").to_string()
    })
}

impl ChatApp {
    /// Runs `/timer <rest>` in the active chat; false keeps the typed text.
    pub(in crate::app) fn timer_command(
        &mut self,
        rest: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let done = match rest.split_once(char::is_whitespace) {
            _ if rest.is_empty() || rest == "list" => Ok(self.timer_list()),
            Some(("remove", n)) => self.remove_timer(n.trim(), cx),
            _ => self.add_timer(rest, cx),
        };
        match done {
            Ok(text) => {
                let ix = self.active;
                if self.chats[ix].busy() {
                    // a message now would land in the middle of the reply
                    let note = Notification::info(text.replace("**", ""));
                    window.push_notification(note, cx);
                    return true;
                }
                let mut message = Message::assistant();
                message.apply(Update::Delta(text));
                message.finish();
                self.chats[ix].messages.push(message);
                self.persist(ix);
                self.append_rows(ix, None, cx);
                cx.notify();
                true
            }
            Err(e) => {
                window.push_notification(Notification::error(e), cx);
                false
            }
        }
    }

    fn timer_list(&self) -> String {
        if self.settings.timers.is_empty() {
            return format!("No timers. {USAGE}");
        }
        let rows = self.settings.timers.iter().enumerate().map(|(i, t)| {
            let chat = self
                .chat_ix(t.chat)
                .map_or("a deleted chat".into(), |ix| format!("“{}”", self.chats[ix].title));
            format!(
                "{}. **{}** in {chat}, next {}: {}",
                i + 1,
                t.when,
                next_text(t.next_ms),
                race_title(&t.prompt)
            )
        });
        let rows: Vec<String> = rows.collect();
        format!("{}\n\nThey run while Aether is open.", rows.join("\n"))
    }

    fn remove_timer(&mut self, n: &str, cx: &mut Context<Self>) -> Result<String, String> {
        let at = n.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
        let at = at
            .filter(|&at| at < self.settings.timers.len())
            .ok_or_else(|| format!("There's no timer {n}. `/timer` lists them."))?;
        let when = self.settings.timers[at].when.clone();
        self.update_settings(cx, |s| {
            s.timers.remove(at);
        });
        Ok(format!("Removed the timer **{when}**."))
    }

    fn add_timer(&mut self, rest: &str, cx: &mut Context<Self>) -> Result<String, String> {
        let (when, text, prompt) = parse_timer(rest)?;
        let next = when.next(&Local::now()).ok_or("That time never comes")?;
        let chat = &mut self.chats[self.active];
        if chat.messages.is_empty()
            && (chat.new_worktree.is_some() || chat.new_worktree_existing.is_some())
        {
            return Err("Send this chat's first message, so its worktree exists".into());
        }
        if chat.messages.is_empty() && chat.title == "New chat" {
            chat.title = race_title(&prompt).into();
        }
        let timer =
            PromptTimer { chat: chat.id, when: text, prompt, next_ms: next.timestamp_millis() };
        let note = format!(
            "Timer set: **{}**, next {}. It sends this chat your prompt with the access this chat \
             has, while Aether is open. `/timer` lists timers.",
            timer.when,
            next_text(timer.next_ms)
        );
        self.update_settings(cx, |s| s.timers.push(timer));
        Ok(note)
    }

    /// Whether chat `ix` takes messages: no other program has it, and its worktree is there.
    pub(crate) fn can_send_to(&self, ix: usize) -> bool {
        !self.locked(ix) && self.worktree_blocks_send(ix).is_none()
    }

    /// Sends `prompt` for the user, without moving what they're reading.
    pub(crate) fn send_unasked(
        &mut self,
        ix: usize,
        prompt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let follow = self.follows(ix, cx);
        self.submit_as(ix, prompt, vec![], follow, window, cx);
    }

    /// Sends every due prompt to its chat, or queues it behind a running reply.
    pub(in crate::app) fn run_timers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Local::now();
        if !self.settings.timers.iter().any(|t| t.next_ms <= now.timestamp_millis()) {
            return;
        }
        let mut due = Vec::new();
        self.update_settings(cx, |s| due = take_due(&mut s.timers, &now));
        for (chat, prompt) in due {
            let Some(ix) = self.chat_ix(chat).filter(|&ix| !self.chats[ix].archived) else {
                continue;
            };
            if !self.can_send_to(ix) {
                let title = &self.chats[ix].title;
                let note = format!("Skipped a timer: “{title}” can't take messages now");
                window.push_notification(Notification::warning(note), cx);
                continue;
            }
            let chat = &mut self.chats[ix];
            if chat.busy() || !chat.queue.is_empty() {
                // a slow reply shouldn't pile up copies of the same prompt
                if !chat.queue.iter().any(|q| q.text == prompt) {
                    chat.queue.push(Queued {
                        text: prompt,
                        attachments: vec![],
                        delivering: false,
                        from_children: false,
                        deliveries: vec![],
                    });
                    self.persist(ix);
                }
                continue;
            }
            self.send_unasked(ix, prompt, window, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/timer.rs"]
mod tests;
