# Command sandbox

**Settings > Coding agents > Command sandbox** limits the shell commands of
Claude Code and the local agent. It is off by default. A change restarts a
chat's session with its next message.

| Choice | Commands can write in | Network |
| --- | --- | --- |
| Off | Anywhere you can | Yes |
| Chat's folder | The chat's folder, temporary folders, and the repository's `.git` | Yes; Claude Code can ask before it reaches a new host |
| Chat's folder, no network | The same | No, except hosts your Claude Code settings allow |

- **Claude Code** uses its own sandbox, turned on for sessions Aether starts.
  Claude Code can't rerun a blocked command outside it. Its own list of
  writable folders applies.
- **Local agent** uses `sandbox-exec` on macOS and bubblewrap on Linux. Its edits
  also stay in the folder, and out of `.git`, in every access mode.
- **Codex** has its own sandbox in every access mode but **Full**, which this
  setting doesn't change.
- **OpenCode, Pi, Antigravity and ACP agents** aren't sandboxed.

On Linux, install `bubblewrap`; Claude Code also needs `socat`. Without a working
sandbox, Claude Code doesn't start and the local agent refuses to run commands.
That is always so on Windows, so leave the setting off there.

## What to expect

- Git hooks and `.git/config` can't be changed, as Git would run them outside the
  sandbox. `git push -u` can't save the upstream branch for the same reason.
- Package managers that keep a cache in your home folder, such as npm and Cargo,
  can fail to install something new.

The sandbox stops accidents. It isn't a wall against hostile code: commands can
still read your files, and with a network they can send them somewhere.
