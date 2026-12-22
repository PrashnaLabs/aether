# Local agent

The local agent codes with a model on your own machine. It runs on any
OpenAI-compatible server, such as Ollama, LM Studio, llama.cpp or vLLM, and
needs no other CLI.

1. Start the server with a model that can call tools, such as a Qwen Coder one.
2. Give the model a context of 32k tokens or more. Ollama's default is smaller,
   and a model that loses the start of the conversation forgets its tools.
3. Pick **Local agent** in a chat's model selector.

It uses the server set in **Settings > Direct Chat**, Ollama's address by
default. Add others as [accounts](accounts.md) in **Settings > Coding agents**.
**Local** in the selector is a different thing: a plain chat without tools.

## Tools and access

It can read, list and search files, edit and write them, and run shell commands
in the chat's folder.

- **Ask** asks before every edit and command.
- **Read only** has no edits or commands.
- **Auto-edit** edits files in the folder, except in `.git`, and asks about
  commands.
- **Full** never asks.

Outside **Full**, reading a file outside the folder asks first, or is refused in
**Read only**. An allowed command can do what you can, unless the
[command sandbox](command-sandbox.md) is on.

## Limits

A turn stops after 60 model calls, and a command after 10 minutes. Old tool
output is dropped from long conversations. Images are sent as file paths, which
the model can't open. The local agent can be a lead's child, but can't lead.
