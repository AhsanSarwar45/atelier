# Chats working as a team

Task #89.

## The problem

Chats acted as separate workers. Only an orchestrator could message its own
workers, so the user relayed messages between chats manually. Nothing told a chat that
another chat had just edited a file it was working on.

## What a chat can do

| Command | What it does |
|---|---|
| `atelier tool chat who [--all]` | Lists this project's other active chats: ID, title, state, provider, folder, and the files each edited in the last 30 minutes. `--all` adds the chats that are stopped or idle for more than two hours. |
| `atelier tool chat send ID [--urgent \| --queue] [--reply-to MSG] [--text T \| --message FILE \| WORDS]` | Sends chat `ID` a message. Any chat, in any project. |

`who` covers the caller's project only. `send` reaches any chat.

## Messages

- A message goes through `tell_chat` (`server/src/routes/workbench/tell.rs`),
  the path worker messages, worker reports and watcher warnings already take.
  It works the same on every provider.
- A message to a chat in a turn goes in after its current tool call.
  `--urgent` interrupts the turn, as the user's Send now does. `--queue`
  waits for the turn to end. Every sender (chats, workers, watchers and
  Atelier itself) gets the same default.
- The receiver gets a short line (`Message from chat "TITLE"`) and an
  `<atelier_chat_message>` block with the sender's ID, a message ID, the text,
  and the command to reply with. `--reply-to` names the message answered.
- The transcript draws it as the standard automated-message row, with the
  `chat` mark.
- Flood limit: one chat may send one other chat at most 10 messages in 10
  minutes. Two agents cannot ping-pong forever.
- A message to an unknown chat, to the sender itself, or with no words is
  refused.

## Edit notes

The server already stores every tool event. `team::observe` reads them from
the stream `workers::watch` already subscribes to, so the index costs no new
subscriber, table or write.

- A finished edit (`acpKind` edit, delete or move, `ok`) is recorded in
  memory by project and by path relative to the chat's folder. Edits older
  than 30 minutes are dropped; each chat keeps at most 50.
- **Same folder.** When chat B edits a file chat A edited in the last 30
  minutes, A is told to read it again, and B is told A edited it before. The
  pair is told again only after A edits the file again, so a run of edits by
  one chat gives one note.
- **Another worktree of the project.** The pair is told once per file, as a
  possible merge conflict. Their copies differ, so they are not told to read
  it again.
- **Team change.** A chat's first edit in a folder tells the other active
  chats in that folder that it works there now.
- Never about a chat's own edits. Never to or about a chat that stopped or
  failed. History replayed into a chat is ignored.

### How a note arrives

A note must never interrupt a turn, and must never start one.

- A chat in a turn: the note is steered into the running turn
  (`WorkbenchRegistry::note`), and the agent reads it at its next step. It is
  drawn as an automated row with the `team` mark.
- A chat between turns: the note is queued in memory and sent with the chat's
  next message, in an `<atelier_team_notes>` block. Waking a chat for a note
  would start a turn nobody asked for. At most 8 notes are queued per chat.

## Guidance

The built-in Atelier instructions (`machinery/skills/atelier/SKILL.md`) have
a Team section, so every chat knows it works in a team: run `who` before
shared work, ask the chat that owns something rather than the user, tell
affected chats about changes to shared interfaces, schemas and config, answer
messages, and read a file again after an edit note.

## Identity

A chat is named by `ATELIER_CHAT_SESSION_ID`, as for `atelier tool worker`.
The server does not verify it. Every Atelier endpoint is open to local
processes of the same user, `/api/workbench/command` already sends prompts to
any chat, and a same-user process can read another chat's environment, so a
per-chat token would not stop anything that can reach the server. The flood
limit is what keeps agents from misusing `send`.
