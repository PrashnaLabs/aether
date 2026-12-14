# Review, race and onboarding

Date: 2026-12-13. Research: the "parallel agents" survey in this session
(review, not compute, is the bottleneck past 3–4 agents; rivals ship diff
comments, best-of-N, checkpoints, CI and issue import). The user asked for
Tiers 1–3 and went AFK; defaults below were decided by the lead.

Goal: "Run five agents; review like one." Eight features, each its own branch,
merged locally into `main` when tests, clippy and QA pass.

## 1. Turn checkpoints and Undo

- At the start of every agent turn in a git folder, Aether snapshots the
  working tree as a git **tree** object: copy the folder's index to a temp
  file, `git add -A` and `git write-tree` against it (`GIT_INDEX_FILE`). The
  real index, HEAD and files are never touched. At the end of the turn it
  takes a second snapshot. Both tree ids live on the reply
  (`Message.checkpoint = { before, after }`).
- The snapshot runs off the UI thread while the agent starts. Agents make a
  model call before their first edit, so the race is in practice lost by the
  agent; if it isn't, Undo leaves that early edit in place, never someone
  else's work.
- No refs: unreachable objects survive git's prune expiry (two weeks by
  default). Undo after a `git gc --prune=now` says the checkpoint is gone.
- **Undo** (turn footer, finished turns with a checkpoint): restores only the
  files the turn changed (`diff before after`). A file changed again since the
  turn ended (`diff after now`) is skipped and listed. Restoring writes files
  through a temp index (`read-tree before` + `checkout-index`); files the turn
  created are deleted. Undoing the last turn also rewinds the chat to before
  its message and puts the message back in the composer.
- Errors: no repo, git missing, timeout (20 s): no checkpoint, no Undo button.

## 2. Checks after a turn

- A project script gets a second flag, **After agent turns** (beside "On new
  worktree"). After a turn that changed files ends without failing or being
  stopped, Aether runs each such script in the chat's folder, off the UI
  thread, capturing exit code and the last 6 KB of output (15 min timeout).
- Results are saved on the reply (`Message.checks`) and shown in the turn
  footer: "Checks passed" or "Check failed: <name>". A running check shows
  "Checking…". A new turn in the chat cancels running checks.
- Clicking a failed check fills the composer with the failure and its output
  tail, ready to send. A linked board card gets a note with the result.

## 3. Review to agent

- Each diff line (reply diff panel and changes card) gets a hover "Comment"
  button. It appends a quote of that line (`path:line` and the code) to the
  composer and focuses it; the user types the comment under it. Several
  quotes batch into one message. The composer is the comment box: no new
  inputs, works while the agent runs (the message queues).
- Review queue: a reply that changed files is **to review**
  (`Message.reviewed = Some(false)`) until its diff is opened, the turn is
  undone, or the user sends another message in that chat. Old replies stay
  `None`. The status bar shows "N to review"; it and the command **Review
  next change** (Cmd/Ctrl+Shift+R) open the oldest one's diff.

## 4. Second opinion

- **Second opinion** in the reply diff header and the command palette. It
  sends the turn's diff (git checkpoint diff when present, else the edit
  diffs; capped at 60 KB) with the user's request to a different installed
  CLI agent (Codex for a Claude chat, else Claude, then OpenCode,
  Antigravity, Pi), read-only, in the same folder, in a throwaway session.
- The answer streams into the chat's "By the way" panel as its own turn. A
  **Send to agent** button fills the composer with the findings.

## 5. Race

- `/race <task>` in an agent chat's composer (an Aether command like `/btw`).
  It needs a git project on a branch. Contestants: the chat's agent plus up
  to two other ready CLI agents (`race_agents` in settings.json overrides the
  pick). Each gets a new chat in its own new worktree with the same prompt,
  opened side by side.
- A board card "Race: <task>" (label `race`) links every contestant. In the
  card's detail each contestant shows status, time, cost, `+/-` lines against
  the base and its checks. **Keep this one** stops the others and asks to
  remove their worktrees (the existing remove flow); the card moves to Review.

## 6. First-run setup

- Until dismissed (`setup_seen`), and whenever no CLI agent is ready, the
  start screen shows a Setup card: each CLI agent with Ready / Not installed /
  needs attention, a copyable install command, and Recheck. **Done** hides
  it. The palette command **Check agent setup** shows it again.

## 7. GitHub issues and CI

- Board header **Import issues** (project picked, `gh` signed in, GitHub
  remote): imports up to 30 open issues as Backlog cards titled `#123 Title`,
  label `gh:123` (skipped when a card has it), body = URL + issue text.
- A board card whose agent chat has a worktree branch shows that branch's
  pull request and its checks (`gh pr view --json`). Failed checks offer
  **Send failures to agent**, which fills that chat's composer with the
  failed check names and the `gh run view --log-failed` tail.

## 8. Spend and export

- Board card detail shows **Spend**: the cost of every linked chat.
- **Export chat as Markdown…** (palette and chat menu) writes the transcript:
  messages, tool calls as one-line records, costs, to a file the user picks.

## Out of scope

Phone companion, scheduled agents, cloud machines, auto-merge of a race
winner (the git panel and PR flow already do this).

## Testing

Each feature leaves unit tests on its pure parts (snapshot/undo against a
scratch repo, check runner, quote text, reviewer pick, race contestants, issue
parsing, export text) plus `make test`, clippy and a headless or isolated UI
look at new surfaces.
