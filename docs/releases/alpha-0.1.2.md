Aether alpha-0.1.2 is the third alpha. Dictation now types while you speak, two new providers run in Aether's own agent loop (DeepSeek and local models through Ollama, LM Studio or any OpenAI-compatible server), and a shortcut jumps to the next chat waiting on you.

## Highlights

### Dictation that keeps up with you
- Words appear in the message box as you speak and are rewritten in place as they firm up. **Done** swaps them for the final text, usually within a third of a second.
- Each phrase is transcribed when you pause, so stopping only waits for the last few words.
- More accurate: the speech model moves from `base.en` to `small.en`, and the project and chat names are passed as hints so names like "Aether" come out right.
- Typing in the message box ends dictation, and **Cancel** takes the live words back out.
- It still runs on your device. The first use after updating offers a one-time 181 MB download, which replaces the old 141 MB model.

### DeepSeek
- A built-in API provider that runs in Aether's own agent loop, with Aether's tools, approvals, skills and lead mode.
- Add a key under **Settings > Model > DeepSeek API key**, or set `DEEPSEEK_API_KEY`. The key is kept in the system keychain.
- Models: DeepSeek V4 Flash (the default) and V4 Pro. The reasoning setting turns DeepSeek thinking on.

### Local models
- Chat with models running on your own machine: Ollama, LM Studio, llama.cpp's server, vLLM or anything that speaks OpenAI chat completions. No API key.
- **Settings > Direct Chat > Local models** takes a server URL (empty means Ollama at `http://localhost:11434/v1`) and a **Connect** button that lists what the server offers.
- Starting Ollama after Aether is picked up on the next send.

### Chats
- **Cmd+Shift+J** (Ctrl+Shift+J on Linux and Windows) jumps to the next chat waiting on an approval, a question or a plan. Also in the command menu and the View menu.
- Agent replies are set for reading at length: shorter lines, more space between paragraphs and gentler headings.
- Clicking a file in a reply opens it in the right panel, expanding the panel if needed.
- MCP sign-in and startup notices from Claude Code no longer fill the transcript. The context panel still lists each server's state.

### Workspace
- The sidebar has a switcher for Projects, Direct chats, Archive and, while agents run outside Aether, Outside. It replaces the bottom bar icons.
- CPU, memory, the clock and Hacker News in the bottom bar start off. **Settings > Bottom Bar** turns them on.
- Pull requests opened from the Git panel start with a title and description drafted from the branch's commits.
- The terminal draws output as soon as it arrives, not on a 24 ms timer, so typing feels immediate.
- Notes and the file explorer have proper empty states.

### Fixes
- Antigravity is found when its installer put `agy` in `~/.gemini/bin`.
- Removing a worktree checks again, at the moment you confirm, that no chat is running in it.

## Downloads

| Platform | File |
|---|---|
| macOS, Apple Silicon | `Aether-0.1.2-alpha-macos-aarch64.dmg` |
| macOS, Intel | `Aether-0.1.2-alpha-macos-x86_64.dmg` |
| Linux x86_64, Debian/Ubuntu | `Aether-0.1.2-alpha-linux-x86_64.deb` |
| Linux x86_64, other distros | `Aether-0.1.2-alpha-linux-x86_64.tar.gz` |
| Windows x86_64 | `Aether-0.1.2-alpha-windows-x86_64.zip` |

Each file has a `.sha256` next to it. Check a download with `shasum -a 256 -c <file>.sha256`.

**This is an alpha.** Expect rough edges. The macOS build is not notarized. If macOS blocks it, run `xattr -dr com.apple.quarantine /Applications/Aether.app` after installing. On Windows, SmartScreen may warn about an unsigned app.

Install the agent CLIs you want to use (Claude Code, Codex and others) separately. Settings files from alpha-0.1.1 load unchanged.
