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

The sign-in of your own account stays in the system keyring, which can be
locked. Antigravity waits five seconds for the password. Then it writes the same
marker, dated now, and is signed out for an hour. So Atelier never starts it
while the keyring is locked:

- The check is in the one place every start passes through, `point_at_system`.
  It reads the keyring's state, which shows no prompt.
- An adapter whose sign-in is in such a keyring says so in `Accounts::keyring`.
  `Keyring::login` answers whether the login can be used now: `Ready`, `Locked`,
  or `Gone` when no keyring runs because the user logged out of the desktop.
- A login in the folder is enough to start the program, but not to sign out.
  With a locked keyring `agy logout` removes the one in the folder, leaves the
  other and fails. So the adapter is told what the login is for, to read or to
  remove it.
- Only what the user starts asks for the password: a chat, a message, a sign-in
  and a sign-out. All else is refused with the reason. Otherwise a password
  prompt would appear each time a page is opened.
- A chat waits for the password the way it waits for an answer about its
  repository, with the stand-in driver of the next section. So it can be
  stopped, closed and written to meanwhile. The wait can take hours, so the
  repository is looked at again after it.
- The user may be away when Atelier or another chat starts a chat or sends it a
  message. Such commands have a `from`. The chat then waits without a prompt and
  without a time limit, also while the keyring is gone, and goes on once the
  login can be read. It asks for the password when the user sends it a message.
  A `from` with `byUser` stands for something the user did just now, such as an
  answer to a proposal, and asks.
- The wait can end just as a message arrives. Whoever sent it learns that no
  agent read it (`Unanswered::Unread`), and one more agent is started for it. A
  message that started the wait itself is kept in the queue when the wait fails.
- The state of the keyring is looked up each time. Taken from a few seconds ago,
  it could say that a keyring runs which has just ended, and the next question
  would start another one with nothing in it.
- A running agent has its login already. A reload that nobody asked for, for
  example after guidance changed, is put off until the login can be read.
- The program asks for the password even where nobody signed in. Atelier then
  writes the marker itself, dated now, and the program does not ask. A sign-in
  made then is saved in the folder, where the program also finds it later.
- A marker dated now is removed before the first start with an unlocked keyring.
  The date tells it from the one that is dated years ahead.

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
