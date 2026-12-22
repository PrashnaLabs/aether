<p align="center">
  <img src="crates/app/assets/app-icons/256.png" width="96" height="96" alt="Aether icon">
</p>

<h1 align="center">Aether</h1>

<p align="center">
  <strong>Aether runs Claude Code, Codex, OpenCode, Pi, and Antigravity side by side in one native desktop app, through the CLIs you already have signed in.</strong><br>
  <a href="https://aether.prashnalabs.com">Website</a> ·
  <a href="https://aether.prashnalabs.com/docs/quickstart/">Quickstart</a> ·
  <a href="https://aether.prashnalabs.com/docs/">Docs</a>
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License"></a>
  <a href="https://github.com/PrashnaLabs/aether/actions/workflows/build.yml"><img src="https://github.com/PrashnaLabs/aether/actions/workflows/build.yml/badge.svg" alt="Build"></a>
</p>

<p align="center">
  <img src="docs/assets/demo.gif" width="900" alt="Claude Code and OpenCode working side by side in Aether on the same project, sped up 4x">
</p>

## Install

On macOS or x86_64 Linux, one command downloads the latest release, checks its
SHA-256, and installs it:

```sh
curl -fsSL https://aether.prashnalabs.com/install.sh | sh
```

The download is about 30 MB. On macOS the app goes into `/Applications` and
opens without the unsigned-app warning. Debian and Ubuntu get the `.deb`
through `apt-get`; other distributions get it under `/usr/local`.
[Read the script](https://aether.prashnalabs.com/install.sh) before you run it
if you like. Run it again to update.

On Windows 10 or 11, download the ZIP from the
[latest release](https://github.com/PrashnaLabs/aether/releases), extract it,
and run `aether.exe`. The build is unsigned, so SmartScreen warns you once:
click **More info**, then **Run anyway**.

Aether drives agent CLIs but does not install them. Install at least one
(`claude`, `codex`, `opencode`, `pi`, or `agy`) and sign in to it first.

The [install guide](https://aether.prashnalabs.com/docs/install/) covers the
DMG, `.deb`, and tarball downloads, checksums, and first-launch warnings.

## Your first session

1. Open a project folder from the sidebar or the command palette (`Cmd+K` on
   macOS, `Ctrl+K` elsewhere).
2. Press `Cmd+N` (`Ctrl+N`) for a new chat, pick a provider and model in the
   composer, and send a prompt.
3. Choose **Split right** from the pane header and start a second agent beside
   the first.

The [quickstart](https://aether.prashnalabs.com/docs/quickstart/) goes on to
worktrees, steering a running agent, and reviewing its changes.

## Features

- **Every agent in one place.** Chat with Claude Code, Codex, OpenCode, Pi, and
  Antigravity through their own CLIs, with any other agent that speaks the
  [Agent Client Protocol](docs/acp.md), with any OpenRouter or DeepSeek model
  directly, or with models on your own machine through Ollama, LM Studio, or
  any OpenAI-compatible server. The [local agent](docs/local-agent.md) edits
  files and runs commands with those too, and every provider can have
  [several accounts](docs/accounts.md).
  Tool approvals, questions, plans, and subagents show up in one transcript.
- **Side by side.** Split, float, or detach sessions into their own windows.
  Layouts, drafts, and window positions come back after a restart.
- **Orchestration.** Turn a chat into a lead that spawns, messages, and stops
  child agents through Aether's built-in MCP server.
- **Organization.** Run a project like a small company: a CEO lead routes
  work to persistent heads (Engineering, Product, Security, ...), each with its
  own model, and heads hire cheap workers under rules you set. Off by default;
  see [docs/organization.md](docs/organization.md).
- **Git and worktrees.** Review changes, switch branches, and give each chat
  its own worktree. [Unused worktrees](docs/worktree-cleanup.md) can be removed
  by hand or on a schedule.
- **Review agent work.** Undo a turn's file changes, run checks after each
  turn, comment on diff lines, get a second opinion from another agent, and
  race one task across several agents. The agent can write the commit message
  and the pull request, and take its review comments back. See
  [docs/review-and-checks.md](docs/review-and-checks.md).
- **Terminals and files.** Split terminals, a file explorer and editor with
  syntax highlighting, quick open, an image viewer, and a browser panel where
  you can pick a page element for the agent.
- **Timers.** `/timer weekdays 09:00 <prompt>` sends a chat a prompt on a
  schedule while Aether is open.
- **Usage at a glance.** Token and cost history across providers.
- **The rest of your desk.** Notes, a watch list for running agents, on-device
  dictation, a command palette, and Touch Bar support.

Aether runs on macOS 12+ (Apple Silicon and Intel), Windows 10 and 11
(x86_64), and Linux (glibc, Vulkan; x86_64 downloads, aarch64 from source).
It is written in Rust on [GPUI](https://www.gpui.rs).

## Documentation

The [docs site](https://aether.prashnalabs.com/docs/) covers each feature:

- [Session layouts](https://aether.prashnalabs.com/docs/workspace/session-layouts/)
  and [chat layouts](https://aether.prashnalabs.com/docs/workspace/chat-layouts/)
- [Git and worktrees](https://aether.prashnalabs.com/docs/workspace/git-and-worktrees/)
- [Orchestration](https://aether.prashnalabs.com/docs/agents/orchestration/)
  and [organization](https://aether.prashnalabs.com/docs/agents/organization/)
- [Dictation](https://aether.prashnalabs.com/docs/workspace/dictation/),
  [notes](https://aether.prashnalabs.com/docs/workspace/notes/), and
  [notifications, the image viewer, and the Touch Bar](https://aether.prashnalabs.com/docs/workspace/more-tools/)
- [Keyboard shortcuts](https://aether.prashnalabs.com/docs/reference/shortcuts/),
  [configuration](https://aether.prashnalabs.com/docs/reference/configuration/),
  and [troubleshooting](https://aether.prashnalabs.com/docs/reference/troubleshooting/)

## Build from source

```sh
git clone https://github.com/PrashnaLabs/aether.git
cd aether
cargo run --locked -p aether
```

You need [Rust through rustup](https://rustup.rs/) and a few native libraries.
[CONTRIBUTING.md](CONTRIBUTING.md) lists them and covers tests, installers, and
macOS signing.

## Credits

The app ships a few third-party assets, each under its own license:

- [Iconoir](https://iconoir.com) icons, MIT
- [Remix Icon](https://remixicon.com) icons, Remix Icon License v1.0
- [Solar](https://www.figma.com/community/file/1166831539721848736) icons by 480 Design, CC BY 4.0
- [Lucide](https://lucide.dev) icons as the fallback set, ISC, bundled by the
  `gpui-kit-assets` crate
- English spelling data from [LibreOffice dictionaries](https://github.com/LibreOffice/dictionaries)

Each icon pack folder in `crates/app/assets/icon-packs/` holds its license
file. `crates/app/assets/icons/SOURCES.md` lists sources and changes.

Aether's design draws on two open-source coding-agent apps, studied as
references for agent wiring, transcript rendering, git, and terminal UX:

- [Waku](https://github.com/egoist/waku), GPL-3.0. Design reference only, no
  Waku code is included.
- [T3 Code](https://github.com/pingdotgg/t3code), MIT

Claude, Codex, OpenCode, Pi, Antigravity, OpenRouter, and DeepSeek are trademarks of
their respective owners. Their logos appear only to identify each provider.
They are not covered by Aether's license, and Aether is not affiliated with
or endorsed by them.

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) to get
started, and follow the [Code of Conduct](CODE_OF_CONDUCT.md).

## Security

Report vulnerabilities privately as described in [SECURITY.md](SECURITY.md),
not in public issues.

## License

Aether is released under the [MIT License](LICENSE). Bundled third-party
assets keep their own licenses, listed under [Credits](#credits).

## Built by Prashna Labs

Aether is made by [Prashna Labs](https://prashnalabs.com/?utm_source=aether&utm_medium=readme),
an AI company in Kathmandu, Nepal. We also make
[DurbarAI](https://durbarai.prashnalabs.com/?utm_source=aether&utm_medium=readme),
a self-hosted runtime for running AI agents in production, with approvals and
an audit log.
