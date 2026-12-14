//! After-turn checks: project scripts marked "After agent turns" run in the
//! chat's folder once a turn changed files, and their results land on the reply.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aether_core::{CheckRun, ProjectScript};
use gpui_kit::{Context, Window};

use crate::app::{ChatApp, chat_cwd, project_dir};

pub(crate) const CHECK_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// Bytes of a check's output kept: its end, where failures are reported.
const OUTPUT_TAIL: usize = 6 * 1024;
/// Lines of output a failure message to the agent carries.
const PROMPT_LINES: usize = 60;

/// A chat's checks in flight: which reply they're for, and their stop flag.
pub(crate) struct RunningChecks {
    pub reply_ix: usize,
    pub epoch: u64,
    cancel: Arc<AtomicBool>,
}

/// Keeps the last `cap` bytes of `kept` after appending `more`, cut at a char boundary.
fn keep_tail(kept: &mut Vec<u8>, more: &[u8], cap: usize) {
    kept.extend_from_slice(more);
    if kept.len() > cap {
        let mut cut = kept.len() - cap;
        while cut < kept.len() && (kept[cut] & 0xC0) == 0x80 {
            cut += 1;
        }
        kept.drain(..cut);
    }
}

/// Runs `script` through the shell in `cwd`, stdout and stderr together, and
/// keeps the end of what it printed. Stops it, and what it started, on `cancel`
/// or after `timeout`. Blocking: run it off the UI thread.
pub(crate) fn run_check(
    script: &ProjectScript,
    cwd: &Path,
    cancel: &AtomicBool,
    timeout: Duration,
) -> CheckRun {
    let started = Instant::now();
    let mut run = CheckRun {
        name: script.name.clone(),
        command: script.command.clone(),
        ..Default::default()
    };
    #[cfg(unix)]
    let mut cmd = {
        use std::os::unix::process::CommandExt;
        let mut cmd = aether_core::command("/bin/sh");
        cmd.arg("-c").arg(format!("exec 2>&1\n{}", script.command)).process_group(0);
        cmd
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut cmd = aether_core::command("cmd");
        cmd.arg("/C").arg(format!("{} 2>&1", script.command));
        cmd
    };
    cmd.current_dir(cwd)
        .env("PATH", aether_core::repaired_path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            run.output = format!("Couldn't start it in {}: {e}", cwd.display());
            return run;
        }
    };
    let tail = Arc::new(Mutex::new(Vec::new()));
    let reader = child.stdout.take().map(|mut out| {
        let tail = tail.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 {
                    break;
                }
                keep_tail(
                    &mut tail.lock().unwrap_or_else(|e| e.into_inner()),
                    &buf[..n],
                    OUTPUT_TAIL,
                );
            }
        })
    });
    let stopped = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                run.exit_code = status.code();
                run.passed = status.success();
                break None;
            }
            Ok(None) if cancel.load(Ordering::Relaxed) => {
                break Some("Stopped: a new turn started.");
            }
            Ok(None) if started.elapsed() >= timeout => {
                break Some("Stopped: it ran past the time limit.");
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(_) => break Some("Stopped: lost track of it."),
        }
    };
    if stopped.is_some() {
        aether_core::signal_process(child.id(), "TERM", true);
        let grace = Instant::now() + Duration::from_secs(2);
        while Instant::now() < grace && matches!(child.try_wait(), Ok(None)) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if matches!(child.try_wait(), Ok(None)) {
            aether_core::signal_process(child.id(), "KILL", true);
            let _ = child.kill();
        }
    }
    // a leftover grandchild can hold the pipe open; don't wait on it for long
    if let Some(reader) = reader {
        let until = Instant::now() + Duration::from_secs(1);
        while !reader.is_finished() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let kept = tail.lock().unwrap_or_else(|e| e.into_inner()).clone();
    run.output = String::from_utf8_lossy(&kept).trim_end().to_string();
    if let Some(why) = stopped {
        run.output = format!("{}\n{why}", run.output).trim_start().to_string();
    }
    run.ms = started.elapsed().as_millis() as u64;
    run
}

/// The first check that didn't pass.
pub(crate) fn first_failed(runs: &[CheckRun]) -> Option<&CheckRun> {
    runs.iter().find(|r| !r.passed)
}

/// The footer's words for a turn's checks.
pub(crate) fn checks_label(runs: &[CheckRun]) -> String {
    match first_failed(runs) {
        Some(run) => format!("Check failed: {}", run.name),
        None if runs.len() == 1 => "Check passed".into(),
        None => "Checks passed".into(),
    }
}

/// One line per check for the tooltip: name, result and time.
pub(crate) fn checks_detail(runs: &[CheckRun]) -> String {
    runs.iter()
        .map(|r| {
            let result = match (r.passed, r.exit_code) {
                (true, _) => "passed".to_string(),
                (false, Some(code)) => format!("failed, exit {code}"),
                (false, None) => "didn't finish".to_string(),
            };
            format!("{}: {result} in {}", r.name, aether_ui::short_ms(r.ms))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The message that asks the agent to fix a failed check.
pub(crate) fn failure_prompt(run: &CheckRun) -> String {
    let exit = run.exit_code.map(|c| format!(" with exit code {c}")).unwrap_or_default();
    let lines: Vec<&str> = run.output.lines().collect();
    let tail = lines[lines.len().saturating_sub(PROMPT_LINES)..].join("\n");
    format!(
        "The check `{}` (`{}`) failed{exit} after your last change. Find the cause, fix it, \
         then run the check again.\n\nIts output ends with:\n```\n{tail}\n```",
        run.name, run.command
    )
}

impl ChatApp {
    /// The after-turn scripts of chat `ix`'s project.
    fn after_turn_scripts(&self, ix: usize) -> Vec<ProjectScript> {
        let project = project_dir(&self.chats[ix], &self.settings.workspace_root);
        let key = crate::open_in::project_key(&project);
        let scripts = self.settings.project_scripts.get(&key).map_or(&[][..], Vec::as_slice);
        scripts.iter().filter(|s| s.after_turn).cloned().collect()
    }

    /// Whether reply `reply_ix` of chat `id` has checks running.
    pub(in crate::app) fn checks_running(&self, id: i64, epoch: u64, reply_ix: usize) -> bool {
        self.checks.get(&id).is_some_and(|r| r.reply_ix == reply_ix && r.epoch == epoch)
    }

    /// Stops chat `id`'s checks; their results are dropped.
    pub(in crate::app) fn cancel_checks(&mut self, id: i64) {
        if let Some(running) = self.checks.remove(&id) {
            running.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Runs the project's after-turn checks for reply `reply_ix` of chat `ix`, once:
    /// only after a turn that ended without failing or being stopped.
    pub(in crate::app) fn start_checks(
        &mut self,
        ix: usize,
        reply_ix: usize,
        cx: &mut Context<Self>,
    ) {
        let chat = &self.chats[ix];
        let Some(reply) = chat.messages.get(reply_ix) else { return };
        let last = reply_ix + 1 == chat.messages.len();
        if !self.is_agent_chat(chat)
            || reply.ended_at_ms.is_none()
            || reply.failed
            || (last && chat.stopped)
            || !reply.checks.is_empty()
            || self.checks_running(chat.id, chat.epoch, reply_ix)
        {
            return;
        }
        let scripts = self.after_turn_scripts(ix);
        if scripts.is_empty() {
            return;
        }
        let (id, epoch) = (chat.id, chat.epoch);
        let cwd: PathBuf = chat_cwd(chat, &self.settings.workspace_root);
        self.cancel_checks(id);
        let cancel = Arc::new(AtomicBool::new(false));
        self.checks.insert(id, RunningChecks { reply_ix, epoch, cancel: cancel.clone() });
        self.sync_chat_rows(ix, Some(reply_ix), cx);
        cx.spawn(async move |this, cx| {
            let flag = cancel.clone();
            let runs = cx
                .background_executor()
                .spawn(async move {
                    let mut runs = Vec::new();
                    for script in &scripts {
                        if flag.load(Ordering::Relaxed) {
                            break;
                        }
                        runs.push(run_check(script, &cwd, &flag, CHECK_TIMEOUT));
                    }
                    runs
                })
                .await;
            this.update(cx, |this, cx| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                this.checks_done(id, epoch, reply_ix, runs, cx)
            })
            .ok();
        })
        .detach();
    }

    fn checks_done(
        &mut self,
        id: i64,
        epoch: u64,
        reply_ix: usize,
        runs: Vec<CheckRun>,
        cx: &mut Context<Self>,
    ) {
        if self.checks_running(id, epoch, reply_ix) {
            self.checks.remove(&id);
        }
        let Some(ix) = self.chat_ix(id).filter(|&ix| self.chats[ix].epoch == epoch) else {
            return;
        };
        let Some(reply) = self.chats[ix].messages.get_mut(reply_ix) else { return };
        let note = match first_failed(&runs) {
            Some(run) => format!("{}\n\n{}", checks_label(&runs), failure_prompt(run)),
            None => format!("{}\n{}", checks_label(&runs), checks_detail(&runs)),
        };
        reply.checks = runs;
        self.persist(ix);
        self.board_note_linked(id, format!("agent {id}"), note);
        self.sync_chat_rows(ix, Some(reply_ix), cx);
        cx.notify();
    }

    /// Puts a failed check's report in the composer, ready to send to the agent.
    pub(in crate::app) fn ask_to_fix_check(
        &mut self,
        msg: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chat = &self.chats[self.active];
        let Some(run) = chat.messages.get(msg).and_then(|m| first_failed(&m.checks)) else {
            return;
        };
        let text = failure_prompt(run);
        self.add_to_composer(&text, window, cx);
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/app/chat/checks.rs"]
mod tests;
