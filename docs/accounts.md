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

**Remove** deletes the account's folder only when Aether made it.

## When an account runs out

Antigravity, OpenRouter and DeepSeek move to the next account by themselves, and
so do Claude Code and Codex once you add a second account:

- A turn that fails on the usage limit goes to the first account in the list
  that hasn't run out, then to the default login. New sessions use it too.
- The turn is sent again. If the agent had already used tools, its reply stays
  and the agent is asked to carry on from there.
- An account that ran out is tried again after 15 minutes.
- When every account has run out, the turn ends with the error.

Sign in to an account before you rely on it: Aether can't tell that it isn't.
