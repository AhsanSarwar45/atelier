/**
 * Connectors: the services and MCP servers Atelier connects to itself, for the
 * agents of every provider (docs/designs/connectors.md). What the
 * `connectors.*` commands take and answer; `server/src/connectors/commands.rs`
 * is the other side.
 */
import type { McpServer, Provider } from '@/workbench/protocol';

/** The projects an account gets a connector in, by project id. `allBut` takes in projects added later; `only` does not. */
export type ConnectorProjects = { allBut: string[] } | { only: string[] };

export type ConnectorAccess = 'read' | 'write';

/** `none`: nothing to sign in to. */
export type ConnectorSignInKind = 'oauth' | 'key' | 'program' | 'none';

/** An account of a provider. `profileId` is `system` for the computer's own, and for a provider without accounts. */
export interface ConnectorAccount {
  provider: Provider;
  profileId: string;
}

/** An account a connector can be given to, as the lists show it. */
export interface ConnectorAccountChoice extends ConnectorAccount {
  /** "Work", or null for a provider without accounts, which goes by its own name. */
  name: string | null;
}

/** An account that has the connector. */
export interface ConnectorReach extends ConnectorAccount {
  projects: ConnectorProjects;
}

export interface ConnectorProject {
  id: string;
  name: string;
  path: string;
}

/** `signedOut`: it has to be signed in to again. `failed`: the last connection did not work, for the reason in `problem`. */
export type ConnectorState = 'connected' | 'signedOut' | 'failed';

/** One sign-in to a service, or one MCP server. */
export interface Connector {
  id: string;
  /** The service's id, or null for a custom server. */
  service: string | null;
  /** The service's or the server's name: "Slack". */
  name: string;
  /** Which sign-in it is: "Acme". Null when there is nothing to tell it by. */
  label: string | null;
  /** The person or the address signed in as: "you@acme.com". */
  address: string | null;
  /** What agents call it: "slack", "slack-studio". */
  agentName: string;
  /** An image address, usually `data:`. */
  icon: string | null;
  runs: 'remote' | 'computer';
  /** Its address or its command line. Null for a built-in one. */
  server: string | null;
  /** Atelier's own, such as Chrome DevTools. It cannot be disconnected. */
  builtIn: boolean;
  /** Null when it has no tools to limit (a built-in one). */
  access: ConnectorAccess | null;
  signIn: ConnectorSignInKind;
  state: ConnectorState;
  /** A sentence that says why it does not work now. */
  problem: string | null;
  /** The accounts that have it. An account that is not here does not. */
  accounts: ConnectorReach[];
  /** Whether an account added later gets it. */
  newAccounts: boolean;
}

/** One way to sign in to a service. */
export interface ServiceSignIn {
  kind: ConnectorSignInKind;
  /** OAuth with an app the user makes at the service first. */
  app?: {
    /** Where to make it. */
    page: string;
    /** The addresses to enter there as redirect URLs. */
    redirects: string[];
    needsSecret: boolean;
    /** Atelier already has the app's client ID, so it need not be asked again. */
    saved: boolean;
  };
  /** A token the user makes on `page`. */
  key?: { page: string | null; label: string };
  /** A program on this computer that is signed in already: "GitHub CLI". `ready` when it is. */
  program?: { name: string; ready: boolean };
}

/** A service from the list of connectors. */
export interface ConnectorService {
  id: string;
  name: string;
  description: string;
  /** Other words to find it by. */
  words: string[];
  icon: string | null;
  runs: 'remote' | 'computer';
  /** The usual way first. */
  signIn: ServiceSignIn[];
  /** The addresses and packages of the service's own servers, so that a pasted one offers the service. `urls` holds the address Atelier connects to as well. */
  own?: { urls?: string[]; packages?: string[] };
}

/** What `connectors.list` answers with, and every change to a connector. */
export interface ConnectorList {
  connectors: Connector[];
  services: ConnectorService[];
  /** Every account a connector can be given to. */
  accounts: ConnectorAccountChoice[];
  projects: ConnectorProject[];
  /** How many servers of the accounts can be imported. */
  importable: number;
}

/** An MCP server the user describes. `url`, or `command` with `args`. */
export interface CustomServer {
  name: string;
  url?: string;
  headers?: Record<string, string>;
  command?: string;
  args?: string[];
  env?: Record<string, string>;
}

/** What `connectors.connect` and `connectors.sign-in` answer with. */
export interface ConnectorSignInStarted {
  /** The connector's id, or that of the sign-in that will become one. */
  id: string;
  /** The page to sign in at. Without it, the connector is ready. */
  url?: string;
}

/** What `connectors.sign-in.status` answers with. */
export interface ConnectorSignInStatus {
  state: 'waiting' | 'done' | 'failed';
  /** For `done`: the connector. */
  id?: string;
  error?: string;
}

export interface ConnectorTool {
  name: string;
  title: string | null;
  description: string | null;
  /** Whether it only reads. */
  reads: boolean;
  /** Whether agents can call it, with the access as it is. */
  allowed: boolean;
}

/** What `connectors.detail` answers with. */
export interface ConnectorDetail {
  id: string;
  tools: ConnectorTool[];
  /** When the tools were read, in ms since the epoch. */
  toolsAt: number | null;
  url: string | null;
  command: string | null;
  args: string[];
  /** For the README, as `mcp.detail` takes it. */
  repository: string | null;
}

/** A copy of a server, on one account. */
export interface ImportCopy extends ConnectorAccount {
  name: string | null;
  source: string;
  id: string;
}

/** A server found on the accounts. One row for every copy of it. */
export interface ImportRow {
  key: string;
  name: string;
  icon: string | null;
  service: string | null;
  runs: 'remote' | 'computer';
  /** It has to be signed in to once in Atelier after the import. */
  needsSignIn: boolean;
  copies: ImportCopy[];
}

/** A server of the account's own, beside what `mcp.list` says about it. */
export interface OwnServer {
  /** Whether Atelier's chats on this account use it. */
  on: boolean;
  /** Whether Atelier can switch it for its chats alone. */
  switchable: boolean;
  /** The connector used in its place. */
  replacedBy: { id: string; name: string } | null;
  /** Whether it can be imported as it is. */
  importable: boolean;
  /** Of the service it is for, when Atelier knows it. */
  icon: string | null;
}

/** An account that reads a server's definition in a project, and its own sign-in there. */
export interface RepositoryServerAccount {
  profileId: string;
  name: string | null;
  auth: NonNullable<McpServer['auth']> | null;
  actions: ('signIn' | 'signOut')[];
}

/** A server a file of the repository defines, for the provider that reads the file. */
export interface RepositoryServer {
  provider: Provider;
  source: string;
  id: string;
  name: string;
  icon: string | null;
  /**
   * It is not the repository's: an account brings it to its other projects,
   * and the provider's settings keep it out of this one. One row an account.
   */
  ofAccount: boolean;
  /** The file, relative to the project: ".mcp.json". For one of an account, where it has it from. */
  file: string;
  runs: 'remote' | 'computer';
  transport: McpServer['transport'];
  url: string | null;
  command: string | null;
  args: string[];
  on: boolean;
  switchable: boolean;
  /** The connector used in its place. */
  replacedBy: { id: string; name: string } | null;
  /** The accounts that read it here. */
  accounts: RepositoryServerAccount[];
}

/** A server in a chat, or one that is not. */
export interface ChatConnector {
  /** The connector, or null for a server that is not Atelier's. */
  id: string | null;
  /** That server's id, the place that defines it, and whether the project's page has it. */
  server: string | null;
  source: string | null;
  ofProject: boolean;
  name: string;
  /** What the chat's agent calls it. */
  agentName: string;
  icon: string | null;
  state: ConnectorState;
  /** Null for a server that is not Atelier's. */
  access: ConnectorAccess | null;
  /** It arrives after the turn that is running. */
  pending: boolean;
  /** For one that is not in the chat: every reason, as a short label. */
  reasons: { kind: 'account' | 'project' | 'replaced' | 'off'; text: string }[];
}

/** What `connectors.chat` answers with. */
export interface ChatConnectors {
  has: ChatConnector[];
  hasNot: ChatConnector[];
}

/** `origin` is the page's own address (`window.location.origin`): the sign-in comes back to it. */
interface SignInFields {
  signIn?: ConnectorSignInKind;
  clientId?: string;
  clientSecret?: string;
  key?: string;
  origin: string;
  /** A name of its own for this try, so that it can be cancelled before it is answered. */
  attempt?: string;
}

export type ConnectorCommand =
  /** → ConnectorList */
  | { type: 'connectors.list' }
  /** → ConnectorDetail */
  | { type: 'connectors.detail'; id: string }
  /**
   * → ConnectorSignInStarted. `service`, or `custom`. A service's `access`
   * is `read` unless it says otherwise.
   */
  | ({
      type: 'connectors.connect';
      service?: string;
      custom?: CustomServer;
      label?: string;
      access: ConnectorAccess;
      accounts: ConnectorReach[];
      newAccounts: boolean;
    } & SignInFields)
  /** → ConnectorSignInStarted. Signs an existing connector in again. */
  | ({ type: 'connectors.sign-in'; id: string } & SignInFields)
  /** → ConnectorSignInStatus. `id` as the start answered it. */
  | { type: 'connectors.sign-in.status'; id: string }
  /** → { ok: true }. For a browser on another device: the address the sign-in ended on. */
  | { type: 'connectors.sign-in.paste'; id: string; address: string }
  /** By the name it was started with, or as the start answered it. */
  | { type: 'connectors.sign-in.cancel'; attempt: string }
  | { type: 'connectors.sign-in.cancel'; id: string }
  /** The rest of the changes → ConnectorList */
  | { type: 'connectors.sign-out'; id: string }
  | { type: 'connectors.disconnect'; id: string }
  /** Connect again and read its tools again. */
  | { type: 'connectors.refresh'; id: string }
  | { type: 'connectors.rename'; id: string; label: string }
  | { type: 'connectors.set-access'; id: string; access: ConnectorAccess }
  /** `projects: null` takes it from the account. */
  | { type: 'connectors.set-account'; id: string; provider: Provider; profileId: string; projects: ConnectorProjects | null }
  /** One project, for one account, or for every account that has the connector when none is named. */
  | { type: 'connectors.set-project'; id: string; projectId: string; on: boolean; provider?: Provider; profileId?: string }
  | { type: 'connectors.set-new-accounts'; id: string; on: boolean }
  /** → { rows: ImportRow[] } */
  | { type: 'connectors.import.list' }
  /** → ConnectorList. The rows' keys. */
  | { type: 'connectors.import'; keys: string[] }
  /** → { servers: Record<`${source}/${id}`, OwnServer> }, for the servers `mcp.list` lists for the account. */
  | { type: 'connectors.own'; provider: Provider; profileId: string }
  /** → { ok: true }. In Atelier's chats alone. */
  | { type: 'connectors.own.switch'; provider: Provider; profileId: string; source: string; id: string; on: boolean }
  /** → { servers: RepositoryServer[] } */
  | { type: 'connectors.repository'; projectId: string }
  | { type: 'connectors.repository.switch'; projectId: string; provider: Provider; source: string; id: string; on: boolean }
  /** → ChatConnectors */
  | { type: 'connectors.chat'; sessionId: string }
  /** Agent-facing connector lookups and sign-in waits (`server/src/connectors/commands.rs`). */
  | ({ type: 'connectors.told'; words?: string } & ConnectorPlace)
  | ({ type: 'connectors.find'; name: string } & ConnectorPlace)
  | { type: 'connectors.wait'; sessionId: string; control: string; params: Record<string, unknown> };

/** Either a chat id or an account (and optional project) for connector lookups. */
export type ConnectorPlace =
  | { sessionId: string }
  | { provider: Provider; profileId: string; projectId?: string };

/** "Slack · Acme", or "Codegraph". */
export function connectorName(connector: Pick<Connector, 'name' | 'label'>): string {
  return connector.label ? `${connector.name} · ${connector.label}` : connector.name;
}

/** Its sheet in Settings. */
export function connectorHref(id: string): string {
  return `/settings?section=connectors&connector=${encodeURIComponent(id)}`;
}
