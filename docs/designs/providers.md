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

Antigravity differs in one way. Its program keeps one sign-in in the system
keyring, whichever folder it is given. For an account you add, Atelier writes
the marker file that makes the program treat the keyring as unavailable. It then
keeps the sign-in in that account's own folder. The marker is not documented by
its maker, so Atelier does not trust it: before every start it asks the program
who is signed in, and refuses to start if that is another person.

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
