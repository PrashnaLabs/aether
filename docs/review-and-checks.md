# Reviewing agent work

Tools for checking what an agent changed before you build on it. They work in
agent chats (Claude Code, Codex, OpenCode, Pi, Antigravity) inside a git
project.

## Undo a turn

Aether snapshots the project's files when an agent turn starts and ends. The
reply's footer then has an **Undo** button (also **Undo changes** in its
**…** menu). Undo puts back the files that turn changed, deletes files it
created, and rewinds the chat to your message, which returns to the composer
so you can edit and resend it.

Files you changed yourself after the turn are left alone, and Undo says which
ones it skipped. Snapshots are plain git objects with no refs, so after git
prunes them (two weeks by default) an old turn can no longer be undone.

## Checks after a turn

A project script can run as a check after every agent turn that changes files.
Open the workspace menu's **Scripts**, add or edit a script, and tick **Run
after each agent turn that changes files, as a check**.

Checks run one after another in the chat's folder, for up to 15 minutes each.
The reply's footer shows **Checking…**, then **Checks passed** or **Check
failed: <name>**. Clicking a failed check puts its output (the last 60 lines)
in your message to the agent. A new turn stops checks that are still running.
A linked board card gets a note with the result.

## Review queue

A reply that changed files waits for review until you open its diff, undo it,
or send the chat another message. The status bar shows **N to review**; click
it, or use **Review next change** (Cmd+Shift+R, Ctrl+Shift+R on Linux, or the
command palette), to open the oldest waiting change.

## Comment on a diff line

Hover a line in a reply's diff and click its comment button. The line, with
its file and line number, is quoted above the composer. Comment on several
lines and they stack into one quote; type what you want changed and send it to
the agent.

## Second opinion

**Second opinion** at the top of a reply's diff asks another installed agent
to review the change: Codex for Claude Code chats, otherwise Claude Code, then
OpenCode, Antigravity and Pi. The reviewer runs read-only in the chat's folder
and gets your request and the diff (up to 60 KB). Its review streams into the
**By the way** panel; **Send to agent** puts it in your message to the chat's
own agent.

## Race

`/race <task>` sends one task to the chat's agent and up to two other ready
agents at once. Each works in its own new worktree, and their chats open side
by side. A board card **Race: <task>**, labelled `race`, tracks them: each
racer's row shows its changes, spend and checks.

When you have a winner, click **Keep this one**. The others stop, the card is
labelled `kept`, and each other racer's row offers **Remove worktree**.

## Agent setup

On first run with no agent CLI ready, the start screen lists each CLI's state
and the command that installs it. Install one, sign in to it once in a
terminal, then click **Recheck**. **Done** hides the card. The palette's
**Check agent setup** shows it again.

## GitHub

These use the GitHub CLI (`gh`), signed in.

- **Import issues** on a project's board adds its open issues (up to 30) as
  Todo cards titled `#<number> <title>` and labelled `gh:<number>`. Issues
  already on the board are skipped.
- A card whose chat works on a branch with a pull request shows it under
  **Pull request**, with its checks. **Send failures to agent** opens the chat
  and puts the end of the failing run's log in your message.
- **Fix until green**, next to it, and **Remote > Fix PR checks until green** in
  the Workspace panel keep going without you. When checks fail, the chat's agent
  gets the log and is asked to fix it and push; Aether then waits for the new
  checks. It works with the chat's access mode, so **Ask** still asks you. It
  stops when checks pass or are cancelled, the pull request closes, the agent
  pushes nothing for 5 minutes, or after 5 fixes. It also stops when you click
  it again or quit Aether.
- **Remote > Create pull request** in the Workspace panel opens a form with a
  title, a description and a draft switch. **Write with AI** has the chat's
  agent draft both from the branch's commits and diff, for you to edit.
  **Create** pushes unpushed commits first, then opens the pull request.
  Without `gh`, the row opens GitHub's compare page instead.
- **Send PR comments to agent**, in the same menu and on the card, puts the
  reviews, comments and unresolved threads of the branch's pull request in your
  message. Nothing is sent until you send it.

The sparkles button beside **Commit** has the chat's agent write the commit
message, from the staged changes if there are any, else from all of them. It
only fills an empty box. Drafting runs the agent read-only, outside the chat,
and uses its normal quota.

## Pick an element in the browser

The pointer button in the browser panel's toolbar picks an element for the
agent. Hover to outline one and click it: its page address, selector, text,
HTML and main styles go into your message, and the page never sees the click.
Esc, or the button again, cancels. Read what was added before sending; the page
wrote it.

## Spend and export

A board card shows what its linked chats spent. **Save chat as Markdown...**
and **Copy chat as Markdown** in the command palette include each reply's tool
calls with the end of their output, each reply's cost, and the chat's total.
