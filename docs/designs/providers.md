# One adapter for each provider

What a provider can do, and how to add one, is in [providers.md](../providers.md).
This page says why the code is built this way.

## The problem

Claude Code and Codex CLI were named all over the app. Today's check, run on the
code from before, finds 2,422 places in 184 files. Screens chose a sentence by comparing the provider's id. Routes ran
one program for one id and the other program for everything else. A third
provider would have been taken for one of the two in most of those places. A
script looked for this in one file only.

## The rule

Everything Atelier knows about a provider is in
`server/src/provider_cli/<id>/`. Shared code asks the adapter. No other file
names a provider, compares with one, or counts them.

Three things hold the rule in place:

- **The compiler.** `trait CliAdapter` has no default bodies. A new question
  must be answered in every adapter before anything builds. The adapters'
  modules are private, so shared code cannot call into one.
- **A check.** `scripts/check-provider-names.py` reads each adapter's
  `terms.txt` and fails when shared code uses one of those words. It also fails
  on what a word search misses: quoted text compared with a value named
  `provider`, a `match` arm on an id, an index into the list, and a default body
  in a capability. The commit hook and CI run it.
- **Made-up providers.** Tests add two providers that only the tests know. One
  can do everything and one can do almost nothing. The whole app must work with
  both. This finds what a word search cannot: an assumption that every provider
  has accounts, a program or a usage limit.

## Two names

A provider has the name of its model family, and its program has the name its
maker gives it. `About` holds both, and each text uses the one it is about.

| Name | Used for | Examples |
|---|---|---|
| `name` | who the user chats with, chooses, signs in to and sees the usage of; the provider's settings pages, search and notices | Claude, ChatGPT, Gemini, DeepSeek |
| `cli_name` | the program: installing, updating and storage, a program that is missing or does not respond, and what it does with a repository | Claude Code, Codex CLI, Antigravity CLI, DeepSeek Harness |

Rows, accounts, links and folders store the `id`, so a name can change without
touching them. A search and `--provider` take the id, either name or an alias.
The check fails when an adapter writes "Codex" or "Antigravity" alone, because
that is neither name.

## Asking the adapter

A capability is a `Support`: `Yes` with the trait that does it, or `No` with a
sentence for the user. There is no third answer. A screen shows that sentence in
place of the control, so a missing feature is always explained and never looks
broken.

Providers keep their settings in files that the user also edits. One function,
`provider_settings::rewrite`, makes every change to them. It takes one change at
a time, keeps a backup, follows a link and keeps the file's permissions.

The screens hold no list of providers. `providers.list` tells them the name,
icon, colour, modes and capabilities of each one. A provider that is stored in a
chat but is no longer in the app keeps its own name in that chat. It is never
shown as another provider, and nothing falls back to a first one.

## Reading an agent

Each agent sends more than the Agent Client Protocol (ACP) defines, and each
does it in its own way. A `Reader` belongs to one chat. It turns what its agent
says into one set of facts: a command left running, a subagent and what it used,
a checklist, a plan, a usage limit. The normalizer stores those facts and knows
no agent.

Rows written by older versions keep the words of the provider that wrote them.
The adapter's `stored` brings them to today's form when they are read. The rows
themselves are not rewritten.

## Accounts

An account is a folder. The adapter says how a command is pointed at that
folder, which can be a variable or a flag. One function builds every command, so
no feature can start a program on the wrong account.

Antigravity can keep a login in the system keyring, which is one place for all
folders, or in the folder. A marker file in the folder tells it to do the
second. Atelier writes the marker for every sign-in it runs, so a login made in
Atelier needs no keyring and belongs to one account. The program deletes a
marker that is an hour or two old, so Atelier dates it years ahead. The maker
does not document the marker, so Atelier does not trust it for an account you
add: before every start it asks the program who is signed in, and refuses to
start if that is another person.

**A sign-in belongs to the server.** It runs the program's own login command. A
page that is loaded again gets the running sign-in back, because a code fits only
the link of the program that printed it. The exit code decides whether it
worked. An adapter can prepare the folder first. What it prepared is taken back
when nobody signed in, so the earlier login still works.

**A signed-out account is a state, not an error.** A new chat opens with the Sign
in card, keeps what the user writes, and starts after the sign-in. An adapter
says in a `Refusal` whether a start failed for want of a login.

**Usage is read rarely.** One reading serves every caller for five minutes. After
a failure the wait doubles up to 30 minutes, for every provider. An account that
is signed out is read again after 30 minutes, when the user opens Plan usage, or
after a sign-in. An adapter must not use a command that can open a browser.

## The past of a chat

Atelier keeps every message of a chat in its own database. The provider also
keeps the conversation, and the agent remembers only what is in there. A provider
can delete it. The agent then starts a new conversation, and Atelier gives it the
end of the chat with the user's next message, and the command that prints the
rest. A notice in the chat records it.

Claude Code deletes conversations by age when it starts, in every project of the
account. Any project's settings file can shorten the time, and
`~/.claude/settings.json` is such a file for a chat in the home folder. Atelier
therefore sets the time on the command line, which comes before those files. It
is the account's own value, or ten years.

A transcript can also be in a form that this version of Atelier cannot read. The
adapter says so, and the chat is then read through the agent.

## A repository's own commands

A repository can hold hooks and MCP servers, which are commands that an agent
runs. An adapter says in `project_code` whether its agent runs them without
asking. If it does, Atelier asks first, once for each repository, and lists the
files and the commands. The answer is kept in Atelier's own database, because
Antigravity ignores its own record when it runs over ACP.

Only Antigravity is asked about. Claude Code and Codex CLI also run some of
these without asking when they run over ACP. Asking for them too would change
how every chat in use today starts, so their adapters give that as their answer.

## Decisions about Antigravity

- **Gemini models only.** Antigravity also offers other makers' models on some
  plans. The adapter leaves them out of the model lists, the settings and the
  usage limits. A conversation begun in a terminal with such a model goes on
  with the default Gemini model.
- **Antigravity CLI, not Gemini CLI.** Google moved the AI Pro and Ultra plans
  from Gemini CLI to Antigravity CLI on 18 June 2026.
- **Its own ACP server.** `agy acp` speaks the protocol, so Atelier ships no
  program for it.
- **Never asking needs a restart.** The mode that skips every permission is a
  flag of the program. Atelier restarts the agent and loads the same chat.
- **A turn that failed.** The program reports a failed turn as a finished one.
  The adapter takes it for a failure only when the answer has no usage figures
  and its last message opens with the program's warning sign. A good answer may
  open with that sign, but it always has usage figures.
- **A workflow is read from its files.** Over ACP the program says only that a
  workflow began and ended, and what its agents call. The phases, the agents and
  their results are in the log of the run, and each agent has a transcript. The
  adapter reads both while the run is open. Deleting a chat names these agents
  too, because the program deletes only the subagents by itself.
- **A chat open in a terminal can be waiting.** The program notes in its list of
  conversations when one waits for an answer. The chat then says that it waits,
  and not that it works.
- **The sign-in can ask for a plan.** The program lists the plans on its terminal
  and waits for a number. A `SignIn` says how such a question is read, and the
  dialog shows the answers as buttons.
- **Short AI requests leave nothing behind.** Each run of the program leaves a
  conversation in the account. The adapter deletes it after the answer.

## What Antigravity cannot do

These are answered with `No` and a sentence, because the program offers no way:
stopping one subagent, the cost of a turn, what the usage was spent on, what
fills the context window, using a reset of a usage limit, and signing in to an
MCP server outside its own terminal.
