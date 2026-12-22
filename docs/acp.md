# ACP agents

Aether can run any agent that speaks version 1 of the
[Agent Client Protocol](https://agentclientprotocol.com) over stdio.

1. Install the agent and sign in with its own command in a terminal.
2. In **Settings > Coding agents**, pick **ACP agent** and enter the whole
   command that starts it in ACP mode, for example `goose acp`. The agent's own
   docs name the command. Quote a path that has spaces.
3. Pick **ACP agent** in a chat's model selector.

To set up more than one agent, add the others as [accounts](accounts.md), each
with its own command. One is in use at a time. Changing it starts new sessions with the new
agent; a chat's earlier messages go to it in the first prompt.

## Access

The agent decides what it asks permission for, and Aether answers:

- **Ask** shows you every request.
- **Auto-edit** approves edits shown as a diff inside the chat's folder, except
  in `.git`, and asks about the rest.
- **Full** approves every request.

An agent that runs something without asking isn't stopped by any of these.

## What works

Text, thinking, tool calls, diffs, plans, approvals, stopping a turn, picking up
a session after a restart (when the agent can), context use, and cost in USD
when the agent reports it. A chat can lead others; the agent gets Aether's tools
as an MCP server.

**Default model** takes a model's id or name and works when the agent offers a
model option. Images are sent as file paths. A message sent during a reply waits
for it to end, as the protocol has no steering.
