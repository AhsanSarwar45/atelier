# Connectors

A connector is a service or an MCP server that Atelier connects to itself and
serves to the agents of every provider. The user signs in once, in Atelier.

## What the user sees

- **Connector** is the only word for it. "MCP server" appears on the "Custom
  MCP server" choice, and a settings search for "MCP" finds the page.
- One connector is one sign-in. A service can have several ("Slack · Acme",
  "Slack · Studio").
- Each connector has a list of accounts, and each of those accounts has its own
  list of projects. This is one setting. The app's Connectors page, an account's
  Connectors tab and a project's Connectors page all read and change it. There
  are no app values with project overrides.
- "New accounts" and "New projects" are rows of those lists: whether an account
  or a project added later gets the connector.
- **Access** is "Read only" or "Read and write", for the whole connector. A new
  sign-in to a service starts read only. A custom or an imported server starts
  read and write: many do not say which of their tools only read.
- A second sign-in with the same name gets a number ("Notion · Studio 2"). Agents
  see each as a server of its own (`notion`, `notion-studio`,
  `notion-studio-2`). A name the user did not type follows the sign-in: signing
  in as somebody else renames it.
- Removing access, and Read only, apply at once in open chats. A connector that
  was added arrives after the current turn.
- Disconnecting deletes the tokens here and asks the service to revoke them. It
  does not ask while another connector uses the same app at the service: some
  services then end that sign-in too.
- A phone shows one plain list: an icon, the name, one line under it and one
  control per row.

Things Atelier does not own stay visible where they apply, with where they come
from: on an account's Connectors tab under "Only on this account" (the
provider's settings files, claude.ai, a plugin), and on a project's page under
"From the repository" (`.mcp.json`, `.codex/config.toml`,
`.agents/mcp_config.json`). A repository's servers that a provider starts
without asking are shown as on. The user can turn them off there, for every
account of the provider. Each account signs in to them for itself, on the
server's page. An account's own server that the provider's settings keep out of
one project is on that project's page under "Off in this project", and can be
turned on there. Otherwise an own server is switched for the whole account.

An account's own server can be made a connector (**Use in other accounts**), except one
of a plugin or of claude.ai.

### One service, two copies

One rule, for every provider: where a connector of Atelier's reaches an account
and has been connected, the provider's own server for the same service is not used and not
listed in Atelier's settings. The same goes for a server in a repository's file
and a connector that reaches that project.

- It is computed each time, never saved. Once the connector is removed or turned
  off for the account, the provider's copy is used and listed again.
- Every agent is told to use Atelier's connectors and never its own server for
  the same service (`agent.rs`). Where a provider can leave one server out of one
  chat (`Mcp::leave_out`), Atelier also does that.
- A provider's files are not edited, so its terminals keep the copy.

## How it works

`server/src/connectors/`:

| File | What it holds |
|---|---|
| `definitions/*.json`, `*.svg` | One service each. A new connector is a new file here. |
| `definitions.rs` | Reads them, and a folder named by `ATELIER_CONNECTOR_DEFINITIONS`. |
| `store.rs` | `<data>/connectors/connectors.json`, and one 0600 file per sign-in in `secrets/`. |
| `reach.rs` | Which account and project a connector reaches. |
| `net.rs` | The HTTP client: no link-local addresses, plain HTTP only to this network, and only for a server that is on it. |
| `oauth.rs` | Discovery, client registration, PKCE, refresh, revocation. |
| `upstream.rs` | A connection to a remote MCP server, or to one Atelier starts. |
| `gateway.rs` | The MCP endpoint the agents call, one address per connector. |
| `sign_in.rs` | Connecting, and signing in again. A sign-in in progress is kept in memory. |
| `credentials.rs` | What signs each request in, and the renewal of tokens. |
| `own.rs` | A provider's own servers: which are off in Atelier's chats, which a connector is used in place of, and import. |
| `chat.rs` | What one chat is given, and what it is not and why. |
| `agent.rs` | What an agent is told about connectors, and what it means with a name. |
| `waiting.rs` | The chats that wait for something the user was shown. |
| `commands.rs` | The `connectors.*` commands. |

`server/src/routes/workbench/connectors.rs` brings the open chats onto a change.
`server/src/workbench/connector_cli.rs` is `atelier connector`, `atelier plugin`
and `atelier mcp`. The screens are in `src/components/settings/connectors/`, and
their contract with the server is `src/workbench/connectors.ts`.

Every chat gets one token when its agent starts. An agent reaches a connector at
`/api/connectors/mcp/<id>` with that token, and the gateway checks the
connector's accounts and projects on every request. A chat never holds a token
of the service. The token ends with the agent.

A start of a sign-in carries a name that the screen makes for it (`attempt`).
Closing the screen cancels that start by its name, also before the service has
answered. What was cancelled leaves no connector, no token and no program
behind, and does not touch another start for the same connector. A service's
answer is used only for the server it is about: metadata that names another
server as the protected resource is not used.

A signed-out connector answers a tool call with an error result that says so. It
never answers 401, because an agent would then start a sign-in of its own.

`tools/list` is answered from a saved copy, so a chat starts at the same speed
with a slow service. The copy is refreshed in the background, for a program on
this computer at most once a day unless a chat has it running.

An MCP server that runs on this computer goes the same way. Atelier starts it
for a chat on its first tool call and ends it with the chat's agent.

A provider's adapter says three things: how its agent is told of the servers
Atelier serves (`connectors`), which servers an account or a project
brings to a chat (`Mcp::brought`), and how some of them are left out of one chat
(`Mcp::leave_out`).

A window learns of a change from the app's change feed: `connectors`, and
`plugins` with the provider.

## In the chat

An agent never sends the user to a settings page or a terminal. It shows the
control, and the user connects, signs in, turns on or installs there:

| Command | What it shows |
|---|---|
| `atelier connector list [WORDS]` | To the agent: what this chat has, what needs the user first and why, and what can be connected. |
| `atelier connector show NAME` | A connector or an MCP server, by its name, its address or its command. |
| `atelier connector import NAME` | The import of a provider's own server, to use it in other accounts. |
| `atelier connector add`, `atelier mcp add` | The connection of a custom server. Neither writes to a provider's files. |
| `atelier plugin list`, `find WORDS` | To the agent: the plugins that are installed, or can be. |
| `atelier plugin show ID` | A plugin. |
| `atelier app show CONTROL` | Any other setting, or a whole settings page. |

After `connector show` or `plugin show` the agent ends its turn. When what was
missing is there, Atelier tells the chat, and the agent carries on. The wait is
kept in a file, because the user can take longer than Atelier runs.

Only a connector, an MCP server and a plugin have a control of their own
(`src/workbench/controls/`). Every other control is the settings page that its
link opens, drawn by the page's own code (`settings-page.tsx`). A new page needs
no work to be drawn in a chat. It needs one line in
`server/src/workbench/controls.rs` so that agents find it, and a test fails when
that line is missing. "Open in settings" is under every control.

## A definition

```json
{
  "id": "acme",
  "name": "Acme",
  "description": "Read and update Acme records",
  "words": ["crm"],
  "server": { "url": "https://mcp.acme.com/mcp" },
  "signIn": [{ "kind": "oauth" }],
  "own": { "names": ["acme"], "packages": ["@acme/mcp"] }
}
```

with `acme.svg` beside it. Without an icon the first letter of the name is
shown. The icons come from Simple Icons (CC0). `signIn` lists the ways to sign in, the usual one
first:

- `oauth`: the service's own page. `scopes` asks for those only.
  `authorizeParams` are added to its address, and `pkce: false` is for a service
  that refuses PKCE. With `app`, the service does not take a new client by
  itself: the user makes an app there (`page`) and enters its client ID, and its
  secret if `clientSecret` is true. `app.redirects` are the redirect URLs to
  enter there, when the exact one does not work. Services with the same
  `app.shared` use the same app.
- `key`: a token the user makes on `page`, sent in `header` after `prefix`:
  `Authorization` and `Bearer ` unless the file says otherwise.
- `program`: a command that prints a token, asked each time (`gh auth token`).
- `none`.

`who` says how to name the sign-in: JSON pointers into the token answer
(`from: "token"`) or into the answer of an address (`url`). `readTools` names
tools that only read, for a service that does not mark them. `own.urls`,
`own.packages` and `own.names` recognise an account's own copy.

## Limits

- It works in Atelier's chats, not in a provider's terminal.
- No screen adds a server to the files of a provider or a repository.
- The agents run as the same user as Atelier. The scope of a connector stops
  mistakes, not an agent that goes looking for the files of the sign-ins.
