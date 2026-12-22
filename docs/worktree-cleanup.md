# Worktree cleanup

Every worktree is a full checkout, often with its own build output. Aether can
remove the ones you no longer use, in **Settings > Worktrees**.

- **Remove unused worktrees** does it by itself: after 3, 7, 14 or 30 days
  unused. It looks every six hours while Aether is open. It is on **Never**
  until you pick a time.
- **Clean up unused…** does it now. It lists what it found and how much space
  that frees, and removes nothing until you confirm. It also offers worktrees
  that have no chat or only an archived one, however recent.

A worktree is only removed when all of this holds:

- Aether made it. Others can be removed one at a time in the list below.
- It is on a branch, with no uncommitted or untracked files.
- It isn't locked, and its folder isn't missing.
- No agent, terminal program or timer runs in it, and at most one chat uses it.
- That chat isn't open on screen or pinned, and has no draft or queued message.

The branch and its commits are always kept. Ignored files, such as build output
and `.env` files, are deleted with the folder. The chat stays too, and can be
continued in the project folder.
