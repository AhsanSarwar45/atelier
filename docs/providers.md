# Providers

A provider is an agent Atelier can chat with. Atelier starts the program you
installed and signed in to, and talks to it over the
[Agent Client Protocol](https://agentclientprotocol.com) (ACP). It adds no
charge of its own. For DeepSeek and for local models Atelier brings the program
itself.

A provider has the name of its models: Claude, ChatGPT, Gemini and DeepSeek. That
is what you chat with, choose and sign in to. Its program has the name its maker
gives it: Claude Code, Codex CLI, Antigravity CLI and DeepSeek Harness. That is
what is installed and updated. A search or a command takes either name.

Everything Atelier knows about a provider is in one folder,
`server/src/provider_cli/<id>/`. The rest of the app asks that folder what the
provider can do. Where a provider cannot do something, the screen says why, in
the adapter's words.

| | Claude | ChatGPT | Gemini | DeepSeek | Local models |
|---|---|---|---|---|---|
| Program | Claude Code (`claude`) | Codex CLI (`codex`) | Antigravity CLI (`agy`) | DeepSeek Harness, downloaded by Atelier | none, Goose is included |
| Models | Anthropic | OpenAI | Gemini | DeepSeek | what your local server offers |
| Several accounts | yes | yes | yes | yes | no accounts |
| Usage limits and stop levels | yes | yes | yes | a balance paid in advance, no limits | no limits |
| What the usage was spent on | yes | no | yes | no | no limits |
| Settings pages | yes | yes | yes | no | no |
| Connectors | yes | yes | yes | yes | yes |
| MCP servers and plugins of its own | yes | yes | yes | MCP servers only | no |
| Adding a marketplace | yes | yes | if Google allows it for the account | no | no |
| Instruction files, skills, hooks | yes | yes | yes | instruction files and skills | no |
| Continue a chat begun in a terminal | yes | yes | yes | no | no |
| Send a message during a turn | yes | yes | yes | yes | no |
| Stop one subagent | yes | yes | yes | yes | no |
| What fills the context window | yes | no | yes | yes | no |
| Sign in to an MCP server of its own | yes | yes | yes | no | no |
| Leave out one of its own MCP servers in Atelier's chats only | yes | yes | no | yes | no |
| Commit messages, AI search, workers | yes | yes | yes | yes | chats only |
| Update from Settings → Updates | yes | yes | yes | updated with Atelier | updated with Atelier |

`POST /api/workbench/command` with `{"type": "providers.list"}` returns these
answers for the version you run. Each value in `can` is `true` or the reason
why not.

Connectors are the services and MCP servers that Atelier signs in to itself and
gives to the chats of every provider: Settings → Connectors. The "MCP servers of
its own" of a provider are those in its settings files and those that come with a
plugin or with its account. See [the connectors design](designs/connectors.md).

## Claude (`claude`)

- **Install:** Claude Code. Follow [its setup](https://docs.anthropic.com/en/docs/claude-code),
  then sign in from Settings → Accounts or with `claude auth login`.
- **Account folder:** `~/.claude`, or the folder in `CLAUDE_CONFIG_DIR`. Each
  account you add gets a folder of its own.
- **Program:** Atelier looks for `claude` on your `PATH` and in the usual
  install folders. `CLAUDE_PATH` names another file.
- **Conversations:** Claude Code deletes its old conversations by itself. Atelier
  has it keep them for the time that the account sets with **Keep transcripts
  for** in Settings, or for ten years if none is set. A project's settings file
  cannot shorten that.
- **Repository code:** Claude Code runs the hooks and MCP servers of a
  repository without asking when it is started over ACP. The Connectors page of
  the project lists those servers and turns them off.

## ChatGPT (`codex`)

- **Install:** Codex CLI. Follow [its setup](https://developers.openai.com/codex/cli),
  then sign in from Settings → Accounts or with `codex login`.
- **Account folder:** `~/.codex`, or the folder in `CODEX_HOME`.
- **Program:** `codex`, or the file in `CODEX_PATH`.
- **Repository code:** Codex CLI asks before it runs a repository's hooks. It
  starts a repository's MCP servers without asking when it is started over ACP.
  The Connectors page of the project lists those servers and turns them off.
- **Plugin suggestions:** Codex CLI has a plugin of its own that offers plugins
  and connectors for installation. Atelier turns it off in its chats, because
  nothing of what it offers is shown there. The agent offers them with
  `atelier plugin show` and `atelier connector show` instead.
- **Not available:** what the usage was spent on, and what fills the context
  window. Codex CLI does not report them.

## Gemini (`antigravity`)

Antigravity CLI is Google's program for Gemini. It runs on the usage limits of
your Google AI plan.

- **Install:** Antigravity CLI. On Linux and macOS run
  `curl -fsSL https://antigravity.google/cli/install.sh | bash`. On Windows run
  `irm https://antigravity.google/cli/install.ps1 | iex` in PowerShell. Then
  sign in from Settings → Accounts, or run `agy login`.
- **Models:** Gemini only. Antigravity CLI also offers models of other makers on
  some plans. Atelier leaves them out of every list, and leaves their usage
  limits out too.
- **Account folder:** `~/.gemini`. Each account you add gets a folder of its own.
  An account that you sign in to in Atelier keeps its login as a file in its
  folder. It does not need the system keyring, a desktop or a running keyring
  service. A login that you made in a terminal stays where `agy` put it. Before
  each start of an added account, Atelier checks who is signed in to its folder.
  If that is another Google account, the chat does not start and offers Sign in.
- **Signing in:** Google's page gives you a code. Select **Enter a sign-in code**
  and paste it. The code fits only the page that this sign-in opened. If
  Antigravity CLI then lists your plans, select one. The dialog shows **Signing
  in…** until Antigravity CLI answers. If the sign-in fails, the dialog shows its
  reason and the earlier login stays.
- **Program:** `agy`, or the file in `AGY_PATH`. It speaks ACP itself.
- **Permission modes:** the last one, which never asks, needs a restart of the
  agent. Atelier restarts it and continues the same chat.
- **Workflows:** a workflow run shows its phases, its agents and what each agent
  does now. What an agent runs is listed under the run. A run or one subagent can
  be stopped without stopping the turn.
- **AI credits:** **Use AI credits** in Settings lets Gemini use them after a
  limit is reached. The usage page shows how many are left.
- **Local server:** some answers only come from a server that `agy` runs on this
  computer: the usage limits with their saved resets, the credits, the sign-in to
  an MCP server and the marketplaces you add. Atelier starts one of its own for
  the question, in a temporary folder, and ends it afterwards. A server that you
  run yourself is left alone.
- **MCP servers of its own:** you sign in the same way as to an account: open the
  page and paste the code. `agy` keeps the sign-in by the address of the server, so it
  works in every project of the account. `agy` has no setting for one chat, so a
  server of its own stays on beside a connector for the same service, and the
  account's Connectors tab says so.
- **Repository code:** Antigravity CLI runs a repository's hooks and MCP servers
  without asking. Atelier asks you once for each repository before the first
  chat in it starts, and lists the files and commands. Worktrees of a repository
  you trust are trusted too.
- **Plugins:** from its maker's two marketplaces, a marketplace you add, a URL or
  a folder. Google decides which accounts may add a marketplace. Where it does not
  allow it, the plugin page says so.
- **Not available:** what a chat cost. Antigravity CLI does not report it.

## DeepSeek (`deepseek`)

DeepSeek chats run on
[DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness), DeepSeek's
own agent program. Its models are paid for in advance, from the balance of your
DeepSeek account.

- **Install:** nothing. The first DeepSeek chat or sign-in downloads the official
  program, about 100 MB. Atelier fixes its version and SHA-256 checksum, and
  refuses any other file. An interrupted download continues where it stopped. It
  runs on Linux, on macOS 14 or newer, and on Windows with an x86-64 processor.
- **Signing in:** with an API key from
  [platform.deepseek.com](https://platform.deepseek.com/api_keys), or with your
  DeepSeek account in the browser. An account folder can hold both. The API key
  is then the one used.
- **Account folder:** `~/.dsh`, or the folder in `DSH_HOME`. Each account you add
  gets a folder of its own. The sign-in is in its `.credentials.yaml`, which only
  your user can read. Commands of the agent run as your user, so they can read it
  too.
- **Program:** `ATELIER_ACP_DEEPSEEK_PATH` names another file to run instead of
  the downloaded one. `DEEPSEEK_BASE_URL`, also in the `.env` of the account
  folder, names another server for the models. An API key is then sent to that
  server only, so its balance is not shown and web searches go there too.
  `DEEPSEEK_SEARCH_BASE_URL` names another server for the searches alone.
- **Models:** the ones your account offers. The effort is off, low, high or max.
- **Permission modes:** Read only, Workspace write, Plan and Full access. In the
  first two, a command that needs more than the mode allows asks you. Full access
  never asks and has no sandbox. A command you always allow is kept for the
  account, and only for the same folder and the same access. For a command of a
  subagent, DeepSeek Harness never asks: it refuses what the mode does not allow.
- **MCP tools:** a tool of an MCP server you added asks you in every mode but Full
  access, also when a subagent calls it, because the server runs outside the
  sandbox. You can always allow one tool of one server.
- **Always allowed:** Settings → DeepSeek → Permissions lists the commands and tools
  you always allow, and you can add or remove one there. A command is written as
  `/folder: command`, a tool as `server/tool`.
- **Sandbox:** in every mode but Full access, commands run in a sandbox. In
  Workspace write they can write in the project and in the folders for temporary
  files, `/tmp` and `TMPDIR`. Linux needs bubblewrap (`bwrap`) for the sandbox.
  Without it, no command runs in these modes, and the chat says what to install.
  On Windows the sandbox works only for a project on drive C:. A project on
  another drive needs Full access.
- **Balance:** the usage page and the composer show the balance in place of usage
  limits, and the usage page links to where you top it up. When it is used up, the
  chat stops with the same link.
- **Images:** DeepSeek-V4-Pro cannot read images and refuses a message with one.
  Choose another model and send it again.
- **Retries:** when DeepSeek is busy or the connection is lost, a request is sent
  again up to 5 times. The chat shows each retry. Commit messages, summaries and
  chat names are retried too.
- **Context window:** DeepSeek Harness compacts a chat by itself at 727,040 of
  1,048,576 tokens. The rest is kept free for the answer.
- **Goals:** the agent can set itself a goal, and `/goal` sets one yourself. It
  then works on, one round after another, until the goal is met, blocked or 256
  rounds have passed. The chat says when a goal is set, paused and ended. Stop
  pauses it, `/goal resume` continues it and `/goal clear` removes it.
- **Commands left running:** a command that takes longer than its time limit, 60
  seconds unless the agent sets another, goes on in the background. Its row shows
  what it prints and its exit code.
- **Workflows:** a workflow run shows its phases and agents, and what each agent
  did. The chat waits until its workflow has ended.
- **Subagents:** you can write to one while it works. Its question closes when you
  stop it.
- **Stopping:** one workflow run, one subagent or one command left running can be
  stopped by itself. Stop and closing the chat end them all.
- **MCP servers:** add them as connectors. DeepSeek Harness cannot sign in to a
  server, and a connector is signed in by Atelier. Servers that an earlier
  version of Atelier added to the account still work, and Settings → Connectors →
  Import moves them. Subagents can use the servers of their chat. A chat waits up to 10
  seconds for its servers, then names the ones that are not connected yet. Their
  tools are added when they connect.
- **Environment variables:** DeepSeek Harness hides variables with `KEY`, `TOKEN`,
  `SECRET` or `PASSWORD` in the name from commands and MCP servers. Set a variable
  that an MCP server needs in the settings of that server.
- **Instruction files:** `AGENTS.md` in the account folder and in `~/.agents`,
  and `AGENTS.md`, `CLAUDE.md`, `AGENTS.local.md` and `CLAUDE.local.md` in a
  project. Skills are read from `skills` in the account folder, `~/.agents/skills`,
  and `.dsh/skills` and `.agents/skills` in a project. Type `/` in the composer to
  choose one.
- **Telemetry:** Atelier disables the telemetry and the session upload of
  DeepSeek Harness. The conversation itself goes to DeepSeek's servers, as it does
  with every provider's own models.
- **Repository code:** DeepSeek Harness runs no hooks or MCP servers of a
  repository.
- **Not available:** what a chat cost, plugins, and chats begun in DeepSeek
  Harness outside Atelier.

## Local models (`local`)

- **Set up:** run a server with an OpenAI-compatible or Ollama API, and add its
  address in Settings → Local models.
- **Program:** none to install. Atelier includes [Goose](https://block.github.io/goose/)
  and updates it.
- **MCP servers:** connectors only.
- **Not available:** accounts, usage limits, settings files, plugins, and chats
  begun outside Atelier.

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
   | `program.json` | the address, version and checksum of its program for each platform, when Atelier downloads it |

2. Add the folder to both halves of `server/src/provider_cli/adapters.rs`.
3. Answer every method of `trait CliAdapter`. The trait has no default bodies,
   so a missing answer does not compile. Where the provider cannot do something,
   answer `Support::No` with a sentence for the user.
4. Add the developer files the scripts read, in `scripts/providers/<id>/`:

   | File | Contents |
   |---|---|
   | `home.json` | the variable that moves its account folder, the one that names its program, and the login files a live test copies |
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
| `managed` | Which program does Atelier download for it, in which version, if any? |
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
| `connectors` | How is its agent told of the servers Atelier serves: in the ACP request, or in its `_meta`? |
| `mcp` | How are its own MCP servers listed, added, removed and signed in to? Which of them does an account bring to a chat, and how is one left out of a chat? |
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
