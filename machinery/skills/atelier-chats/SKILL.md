---
name: atelier-chats
description: Read before listing, reading, renaming or moving this project's chats, moving this chat to another worktree, or seeing and messaging the other chats working in this project.
---

# Atelier chats

| Do | Run |
|---|---|
| List this project's chats | `atelier chat list [--all]` |
| Read a whole chat | `atelier chat read ID` |
| Rename a chat | `atelier chat rename ID TITLE` |
| Move this chat to a worktree | `atelier chat move NAME\|PATH` |
| Move this chat to a new worktree | `atelier chat move --new BRANCH [--name NAME]` |
| See the other active chats | `atelier tool chat who [--all]` |
| Message another chat | `atelier tool chat send ID [--urgent \| --queue] [--reply-to MSG] [--text TEXT \| --message FILE]` |

- `list` shows each chat's ID, state, provider and title for the project of the
  folder the command runs in; `--all` lists every project's chats.
- Read another chat only when the task needs what was said there.
- Rename a chat only when the user asks.
- `chat move` moves the chat it runs in, when the current turn ends. End
  your reply after running it. The app then moves the chat and tells you
  where it works, and you continue there. `NAME` is a worktree's folder name
  or branch, as `atelier worktree list` shows them.
- `--new BRANCH` makes a worktree on a new branch, beside the project's other
  worktrees, and names it after the branch unless `--name` is given.
- Uncommitted changes stay in the folder the chat left. Commit them, or copy
  the files you need, before moving.
- Move only when the user asks, or when a task is to be done in a worktree.

## Working with other chats

- `who` lists this project's other chats that are active: ID, state,
  provider, title, folder, and the files each edited in the last 30 minutes.
  `--all` adds stopped chats and chats idle for more than two hours.
- `send` reaches any chat, in any project. The text comes from `--text`,
  `--message FILE`, the words after the ID, or standard input.
- A message to a chat in a turn goes in after its current tool call. Use
  `--urgent` only when it must stop now, and `--queue` to wait for the turn
  to end.
- A message arrives as `<atelier_chat_message>` with the sender's ID and a
  message ID. Answer with `--reply-to` that ID. Do not answer a message that
  needs no answer, so two chats do not ping-pong.
- One chat can send another at most 10 messages in 10 minutes.
- When another active chat edits a file you edited, Atelier tells you: in
  the same folder, read the file again before you edit it; in another
  worktree, it is a possible merge conflict. Notes never interrupt a turn.
