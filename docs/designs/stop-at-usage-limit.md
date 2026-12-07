# Stopping an account's chats at a usage level

Some accounts have paid extra usage past their plan. Once a plan window is
full, the provider keeps answering and bills the extra usage. Other accounts
the user wants to keep a share of. This feature lets the user set a stop level
for each account. When the account's usage reaches it, every chat on the
account stops, so usage past that level is never spent by accident.

## The setting

Settings > Usage limits has a **Stop at a usage level** group with one block
per account, Claude and Codex. Each block has:

- A switch. Every account is off by default. Turning one on sets its level
  to 100%, the plan's own limit.
- A slider for the level, from 10% to 100% in steps of 1. It saves once it
  rests, not on every step of a drag.
- The account's live usage windows, each bar with a marker at the level. A
  bar turns amber within 10 points of the level and red at it.
- A status: "Stops at N%", "Near N%" within 10 points, or "Stopped".

The server stores the levels as a JSON object of `provider/profile` keys to a
percent, under `workbench.limits.stop-at`. `GET`/`PUT /api/settings/limits`
carries them as `stopAt`. The answer also has `stopped`, the accounts stopped
right now, which is never saved. A save that sends only `autoResume` keeps the
levels. A malformed key or a level outside 10–100 is refused with 400.

## When an account counts as at its level

An account is at its level when any of its usage windows reads the level or
more: the session window, the week, or a per-model week. A missing figure or an
unreadable account never counts.

## What is stopped

- Every live chat on the account, workers included. Its provider process is
  closed, which ends its subagents, and programs it left running are killed.
- Each stopped chat gets the notice "Stopped: usage at N%".
- A one-shot side call already running on the account is ended.

## What is refused while the account is stopped

Each refusal names the account and its level. `WorkbenchRegistry::execute`
refuses messages, resumes and starts of an existing chat, and
`commit_message::ask_once` refuses the side calls. Queued messages are still
kept, and are sent once the chat runs again.

- Messages to a chat on the account, which would otherwise start it again.
- Starting the agent of any chat on the account, workers and workflow steps
  included, and auto-resume.
- One-shot side calls on the account: watchers, the ledger scribe and commit
  messages.

## New chats on a stopped account

A new chat can still be made on a stopped account. The server creates its row
without starting the provider (`SessionFactory::create_held`), and the chat
gets the notice "Stopped: usage at N%". A brief it was started with waits in
its queue. The chat stays open and listed while the stop holds. Its first
message after the stop lifts starts the agent as a new provider session.

## What the chat shows

The live stream sends a `usage-stop` frame with every stopped account and its
level: once on connect and again whenever an account stops or its stop lifts.
A chat on a stopped account shows a banner above the message box with the
level and a link to Settings > Usage limits. Send is disabled, and what is
typed stays in the box.

## When it lifts

The stop lifts when a later reading shows every window under the level, when
the user raises the level past the reading, or when the user turns the account
off. Nothing restarts on its own: the user sends the next message.

## Readings

The server reads usage for the accounts with a level every 30 seconds, whether
or not a page is open. A Claude reading is normally reused for 5 minutes. For
an account within 10 points of its level, it is reused for at most 60 seconds,
so less usage can be spent past the level before the stop. The settings screen
reads which accounts are stopped every 30 seconds while it is open.
