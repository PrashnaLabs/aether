# Accounts

Every provider can have more than one account. Add them in **Settings > Coding
agents**, under the agent, and choose **Use** on the one that starts new
sessions. The status bar's usage card switches between them too.

| Provider | What an account is |
| --- | --- |
| Claude Code, Codex, OpenCode, Pi | A folder of its own, holding that login, its settings and its history |
| Antigravity | A Google login; the next one takes over when one runs out of quota |
| ACP agent | Another command, so two agents can be set up side by side |
| Local agent | Another model server |
| OpenRouter, DeepSeek | Another API key, in **Settings > Direct Chat** |

**Sign in** runs the CLI's own sign-in for that account in Aether's terminal.
In Pi, type `/login` once it opens. On Windows there is no **Sign in** button:
run the CLI in a terminal with its variable set to the folder shown under the
account.

| CLI | Variable |
| --- | --- |
| Claude Code | `CLAUDE_CONFIG_DIR` |
| Codex | `CODEX_HOME` |
| OpenCode | `XDG_DATA_HOME` |
| Pi | `PI_CODING_AGENT_DIR` |

A new account starts empty: settings, MCP servers and skills of the default
login aren't copied to it. Switching starts a new session, and a chat's earlier
messages go to it in the first prompt.

An OpenCode chat on an account runs its own `opencode serve`, as the shared
background service only knows the default login. Plan usage isn't shown for
OpenCode accounts.

**Remove** deletes the account's folder only when Aether made it. Only
Antigravity, OpenRouter and DeepSeek move to the next account by themselves.
