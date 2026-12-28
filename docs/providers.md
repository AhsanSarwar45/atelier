# Providers

A provider is an agent Atelier can chat with. Atelier starts the program you
installed and signed in to, and talks to it over the
[Agent Client Protocol](https://agentclientprotocol.com) (ACP). It needs no API
key and adds no charge of its own.

Everything Atelier knows about a provider is in one folder,
`server/src/provider_cli/<id>/`. The rest of the app asks that folder what the
provider can do. Where a provider cannot do something, the screen says why, in
the adapter's words.

| | Claude Code | Codex CLI | Antigravity CLI | Local models |
|---|---|---|---|---|
| Program | `claude` | `codex` | `agy` | none, Goose is included |
| Models | Anthropic | OpenAI | Gemini | what your local server offers |
| Several accounts | yes | yes | yes | no accounts |
| Usage limits and stop levels | yes | yes | yes | no limits |
| Settings pages | yes | yes | yes | no |
| MCP servers and plugins | yes | yes | yes | no |
| Adding a marketplace | yes | yes | no, it has two of its own | no |
| Instruction files, skills, hooks | yes | yes | yes | no |
| Continue a chat begun in a terminal | yes | yes | yes | no |
| Send a message during a turn | yes | yes | yes | no |
| Stop one subagent | yes | yes | no | no |
| What fills the context window | yes | no | no | no |
| Sign in to an MCP server | yes | yes | in its terminal | no |
| Commit messages, AI search, workers | yes | yes | yes | chats only |
| Update from Settings → Dependencies | yes | yes | yes | updated with Atelier |

`POST /api/workbench/command` with `{"type": "providers.list"}` returns these
answers for the version you run. Each value in `can` is `true` or the reason
why not.

## Claude Code (`claude`)

- **Install:** follow [Claude Code's setup](https://docs.anthropic.com/en/docs/claude-code),
  then sign in from Settings → Accounts or with `claude auth login`.
- **Account folder:** `~/.claude`, or the folder in `CLAUDE_CONFIG_DIR`. Each
  account you add gets a folder of its own.
- **Program:** Atelier looks for `claude` on your `PATH` and in the usual
  install folders. `CLAUDE_PATH` names another file.
- **Repository code:** Claude Code runs the hooks and MCP servers of a
  repository without asking when it is started over ACP.

## Codex CLI (`codex`)

- **Install:** follow [Codex CLI's setup](https://developers.openai.com/codex/cli),
  then sign in from Settings → Accounts or with `codex login`.
- **Account folder:** `~/.codex`, or the folder in `CODEX_HOME`.
- **Program:** `codex`, or the file in `CODEX_PATH`.
- **Repository code:** Codex asks before it runs a repository's hooks. It starts
  a repository's MCP servers without asking when it is started over ACP.
- **Not available:** what the usage was spent on, and what fills the context
  window. Codex does not report them.

## Antigravity CLI (`antigravity`)

Antigravity is Google's agent. It runs on the usage limits of your Google AI
plan.

- **Install:** on Linux and macOS run
  `curl -fsSL https://antigravity.google/cli/install.sh | bash`. On Windows run
  `irm https://antigravity.google/cli/install.ps1 | iex` in PowerShell. Then
  sign in from Settings → Accounts, or run `agy login`.
- **Models:** Gemini only. Antigravity also offers models of other makers on
  some plans. Atelier leaves them out of every list, and leaves their usage
  limits out too.
- **Account folder:** `~/.gemini`. Antigravity keeps one sign-in in the system
  keyring, so Atelier gives each account you add its own folder and keeps the
  keyring out of it. Before each start Atelier checks who is signed in to that
  folder. If that is another Google account, the chat does not start and offers
  Sign in. The keyring is there only while you are logged in to the desktop. An
  account you add works without it.
- **Locked keyring:** on a computer that logs you in without a password, the
  system keyring is locked until you enter its password. When you start a chat,
  sign in again or sign out, Atelier asks for that password and waits up to two
  minutes. The chat says **Unlock the system keyring** meanwhile. You can stop
  it, and messages you send are queued. If the keyring stays locked, the
  messages stay in the queue. Send another one to be asked again. This needs
  `secret-tool`, from the package `libsecret` or `libsecret-tools`. Until the
  keyring is unlocked, the Accounts page says
  that the keyring is locked, and Atelier starts nothing in the background that
  needs the login. When another chat, a workflow or the end of a usage limit
  wakes a chat, the chat waits for the keyring but does not ask for the
  password. Send it a message to be asked. If the repository's hooks or MCP
  servers change during the wait, Atelier asks about them before the agent
  starts. A first sign-in made while the keyring is locked needs no password,
  and is saved in Antigravity's own folder. Antigravity uses that one whenever
  the keyring is locked, so sign out before you change to another Google
  account. Signing out removes both, so it asks for the password too.
- **Signing in:** Google's page gives you a code. Select **Enter a sign-in code**
  and paste it. If Antigravity then lists your plans, select one.
- **Program:** `agy`, or the file in `AGY_PATH`. It speaks ACP itself.
- **Permission modes:** the last one, which never asks, needs a restart of the
  agent. Atelier restarts it and continues the same chat.
- **Workflows:** a workflow run shows its phases, its agents and what each agent
  does now. What an agent runs is listed under the run.
- **AI credits:** the usage page shows how many are left when your plan has them.
  **Use AI credits** in Settings lets Antigravity use them after a limit is
  reached.
- **Repository code:** Antigravity runs a repository's hooks and MCP servers
  without asking. Atelier asks you once for each repository before the first
  chat in it starts, and lists the files and commands. Worktrees of a repository
  you trust are trusted too.
- **Plugins:** from its maker's two marketplaces, a URL or a folder. It takes no
  other marketplace.
- **Not available:** stopping one subagent, cost, what the usage was spent on,
  what fills the context window, a reset of a usage limit, and signing in to an
  MCP server. Use `/mcp` in Antigravity's terminal for that.

## Local models (`local`)

- **Set up:** run a server with an OpenAI-compatible or Ollama API, and add its
  address in Settings → Local models.
- **Program:** none to install. Atelier includes [Goose](https://block.github.io/goose/)
  and updates it.
- **Not available:** accounts, usage limits, settings files, MCP servers of its
  own, plugins, and chats begun outside Atelier.

## Adding a provider

You write one folder and one line. No screen, route or script changes, and no
other file may name the provider.

1. Make the folder `server/src/provider_cli/<id>/`:

   | File | Contents |
   |---|---|
   | `mod.rs` | the adapter, an `impl CliAdapter` |
   | `terms.txt` | the words only this adapter may use, one on each line: its id, its program, its names |
   | `icon.svg` | its icon in one colour, with `currentColor` |
   | `settings.json` | the pages of its settings, when it has a settings file |

2. Add the folder to both halves of `server/src/provider_cli/adapters.rs`.
3. Answer every method of `trait CliAdapter`. The trait has no default bodies,
   so a missing answer does not compile. Where the provider cannot do something,
   answer `Support::No` with a sentence for the user.
4. Add the developer files the scripts read, in `scripts/providers/<id>/`:

   | File | Contents |
   |---|---|
   | `home.json` | the variable that moves its account folder, and the login files a live test copies |
   | `adapter/` | the source and patches of the ACP program Atelier ships for it, when its own program does not speak ACP |
   | `fresh-machine.json` | the fake program and the test `scripts/fresh-machine.sh` runs |

5. Add a section to this file, and the name to the two lists in the README.
6. Run `scripts/check-provider-names.py`. It fails when shared code
   names a provider, compares with one, or counts the list. The commit hook and
   CI run it too.

What the methods answer:

| Method | Question |
|---|---|
| `about` | What is it called, what program does it use, and what is its icon and colour? |
| `availability` | Can a chat start on this computer now, and if not, why? |
| `modes` | Which permission modes does it have, and how often does each one ask? |
| `models` | Must a chat name a model before it starts, which models are shown, and how is a model switched? |
| `controls` | Can a turn be steered, can a subagent be stopped, can a permission be given for always? |
| `guidance` | How does Atelier's own guidance reach its agent? |
| `bundled` | Which program does Atelier ship that speaks ACP for it, if any? |
| `launch` | How is its agent started for a chat? |
| `reader` | What does its agent say beyond ACP? |
| `after_turn` | What can only be found out by asking once a turn is over, such as when a limit resets? |
| `stored` | How is an item that an older version of Atelier saved written now? |
| `releases` | What is the newest version, and how is it updated? |
| `accounts` | Where does an account live, how is a command pointed at it, how does a person sign in and out, and who is signed in? |
| `apis` | Which other addresses can its agent use instead of an account? |
| `usage` | What are its usage windows, and how full is each? |
| `defaults` | Which model, effort and mode does a new chat get? |
| `settings` | Which settings files does it read, in which order, and what is on their pages? |
| `mcp` | How are its MCP servers listed, added, removed and signed in to? |
| `plugins` | How are its plugins listed, installed and removed? |
| `agent_files` | Where does it read instructions, skills, commands and hooks? |
| `project_code` | Which commands of a repository does its agent run without asking? Atelier asks about them first. |
| `records` | Where does it keep its chats, and how are they read? |
| `terminal_chats` | Which chats are open in a terminal, and what is each one doing? |
| `maintenance` | What maintenance do its files need, and what does a deleted chat leave behind? |
| `one_shot` | How does it answer one prompt with no chat, and how is the conversation of such a run removed? |

The tests in `server/tests/it/made_up_provider.rs` add two made-up providers
that only the tests know, and use the whole app with them. If a new provider
needs a change in shared code, the shared code is what is wrong: extend the
trait, and answer the new question in every adapter.
