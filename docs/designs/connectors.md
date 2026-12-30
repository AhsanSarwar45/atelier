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
- Removing access, and Read only, apply at once in open chats. A connector that
  was added arrives after the current turn.

Things Atelier does not own stay visible where they apply, with where they come
from: on an account's Connectors tab under "Only on this account" (the
provider's settings files, claude.ai, a plugin), and on a project's page under
"From the repository" (`.mcp.json`, `.codex/config.toml`,
`.agents/mcp_config.json`).

### One service, two copies

If an account already has the service of its own when Atelier's connector
reaches it, the account's copy is switched off in Atelier's chats and says
"Replaced by Slack · Acme". The provider's files are not edited, so its
terminals keep the copy. The user can switch the copy on again. It does not
come back by itself when Atelier's connector is removed. A provider that cannot
leave a server out of one chat (Antigravity) keeps its copy on, and it says so.

## How it works

`server/src/connectors/`:

| File | What it holds |
|---|---|
| `definitions/*.json`, `*.svg` | One service each. A new connector is a new file here. |
| `definitions.rs` | Reads them, and a folder named by `ATELIER_CONNECTOR_DEFINITIONS`. |
| `store.rs` | `<data>/connectors/connectors.json`, and one 0600 file per sign-in in `secrets/`. |
| `reach.rs` | Which account and project a connector reaches. |
| `net.rs` | The HTTP client: no link-local addresses, plain HTTP only to this network. |
| `oauth.rs` | Discovery, client registration, PKCE, refresh, revocation. |
| `upstream.rs` | A connection to a remote MCP server, or to one Atelier starts. |
| `gateway.rs` | The MCP endpoint the agents call, one address per connector. |
| `own.rs` | A provider's own servers: which are off in Atelier's chats, and import. |
| `chat.rs` | What one chat is given, and what it is not and why. |
| `commands.rs` | The `connectors.*` commands. |

Every chat gets one token when its agent starts. An agent reaches a connector at
`/api/connectors/mcp/<id>` with that token, and the gateway checks the
connector's accounts and projects on every request. A chat never holds a token
of the service. The token ends with the agent.

A signed-out connector answers a tool call with an error result that says so. It
never answers 401, because an agent would then start a sign-in of its own.

`tools/list` is answered from a saved copy, so a chat starts at the same speed
with a slow service. The copy is refreshed in the background.

An MCP server that runs on this computer goes the same way. Atelier starts it
for a chat on its first tool call and ends it with the chat's agent.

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

with `acme.svg` beside it. `signIn` lists the ways to sign in, the usual one
first:

- `oauth`: the service's own page. `scopes` asks for those only. With `app`, the
  service does not take a new client by itself: the user makes an app there
  (`page`) and enters its client ID, and its secret if `clientSecret` is true.
  Services with the same `app.shared` use the same app.
- `key`: a token the user makes on `page`, sent in `header` after `prefix`.
- `program`: a command that prints a token, asked each time (`gh auth token`).
- `none`.

`who` says how to name the sign-in: JSON pointers into the token answer
(`from: "token"`) or into the answer of an address (`url`). `readTools` names
tools that only read, for a service that does not mark them. `own.urls`,
`own.packages` and `own.names` recognise an account's own copy.

## Limits

- It works in Atelier's chats, not in a provider's terminal.
- The agents run as the same user as Atelier. The scope of a connector stops
  mistakes, not an agent that goes looking for the files of the sign-ins.
