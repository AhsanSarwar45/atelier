/**
 * Every provider the server runs, as the server describes it.
 *
 * A provider is known here only by its row of `providers.list`: its name, its
 * icon and colour, its permission modes, and what it can do. A screen asks the
 * row. No screen may name a provider, so a provider added to the server shows
 * up everywhere without a change to the screens
 * (scripts/check-provider-names.py refuses one that does).
 *
 * This file only keeps the list. `providers.ts` reads it from the server.
 */
import type { ModelChoice, Provider } from '@/workbench/protocol';
import type { RanKind } from '@/workbench/tool-call-summary';

/** What a provider may be able to do. The server answers every one of them. */
export type Ability =
  | 'accounts'
  | 'severalAccounts'
  | 'usage'
  | 'usageLimits'
  | 'usageBreakdown'
  | 'usageReset'
  | 'defaults'
  | 'settings'
  | 'projectSettings'
  | 'mcp'
  | 'mcpSignIn'
  | 'plugins'
  | 'marketplaces'
  | 'agentFiles'
  | 'importChats'
  | 'openInTerminal'
  | 'steer'
  | 'stopSubagent'
  | 'contextBreakdown'
  | 'alwaysAllow'
  | 'shortRuns'
  | 'updates';

export interface ModeInfo {
  id: string;
  label: string;
  /** How often the agent asks before it does something. */
  asks: 'always' | 'some' | 'never' | 'not-known';
}

export interface ProviderInfo {
  provider: Provider;
  name: string;
  /** The name of its program, as its maker writes it: what is installed, updated and missing. */
  cliName: string;
  available: boolean;
  path: string | null;
  availabilityReason?: string | null;
  installUrl: string;
  /** The text of an `svg` in one colour. */
  icon: string;
  /** The hue of its colour, in degrees. */
  hue: number;
  /** What the badge of a chat says: the provider, or the model that answers. */
  badge: 'name' | 'model';
  /** Whether a chat has to have a model before its agent can start. */
  modelToStart: boolean;
  /** Other words a search or a link may call it by. */
  aliases: string[];
  /** The mode of a chat nobody chose one for. */
  startMode: string;
  modes: ModeInfo[];
  /** `true`, or the sentence that says why not. */
  can: Record<Ability, true | string>;
  models: ModelChoice[];
}

/** Who made a model, which is not who runs it. */
export interface ModelMaker {
  id: string;
  name: string;
  icon: string;
  /** The words a model id of this maker starts with. */
  starts: string[];
  /** How its ids are written as names. Without it a model keeps the name it was announced with. */
  naming?: {
    /** The first word, when it says who made the model and not which it is. */
    drop?: string | null;
    /** Words not written as an ordinary word. */
    words?: Record<string, string>;
    /** Words that say which kind of model it is, the most telling first. */
    kinds: string[];
  } | null;
}

/** A provider's own program, for the sentence about a command that ran it. */
export interface ProviderProgram {
  /** The word a command starts with. */
  program: string;
  name: string;
  kind: RanKind;
  /** The first whose words are all in the command says what it did. `{1}` is its second word. */
  says: { with: string[]; said: string; kind?: RanKind }[];
}

export interface ProviderList {
  providers: ProviderInfo[];
  makers: ModelMaker[];
  programs: ProviderProgram[];
  /** Whether the server has answered yet, and whether its last answer came. */
  read: 'loading' | 'ready' | 'failed';
}

const EMPTY: ProviderList = { providers: [], makers: [], programs: [], read: 'loading' };

let list = EMPTY;
let answeredAt = 0;
const listeners = new Set<() => void>();

export function providerList(): ProviderList {
  return list;
}

/** What a page is built with, before a browser has asked. */
export function emptyProviderList(): ProviderList {
  return EMPTY;
}

export function setProviderList(next: Partial<ProviderList>): void {
  if (next.read === 'ready') answeredAt = Date.now();
  const changed = { ...list, ...next };
  // The same answer again must not draw every icon again.
  if (JSON.stringify(changed) === JSON.stringify(list)) return;
  list = changed;
  listeners.forEach((listener) => listener());
}

/** Milliseconds since the server last answered. */
export function providerListAge(): number {
  return Date.now() - answeredAt;
}

/** Calls `listener` when the list changes, and returns what stops it. */
export function onProviderList(listener: () => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

export function providerListIsShown(): boolean {
  return listeners.size > 0;
}

export function providerInfo(providers: ProviderInfo[], provider: Provider | null | undefined): ProviderInfo | undefined {
  return provider ? providers.find((entry) => entry.provider === provider) : undefined;
}

/** Nothing until the list is read. A provider the server no longer runs keeps the id its rows were stored with. */
export function providerName(providers: ProviderInfo[], provider: Provider | null | undefined): string {
  if (!provider) return '';
  return providerInfo(providers, provider)?.name ?? (providers === EMPTY.providers ? '' : provider);
}

export function providerCan(providers: ProviderInfo[], provider: Provider | null | undefined, ability: Ability): boolean {
  return providerInfo(providers, provider)?.can[ability] === true;
}

/** The provider's own sentence about what it cannot do. */
export function whyProviderCannot(providers: ProviderInfo[], provider: Provider | null | undefined, ability: Ability): string | null {
  const answer = providerInfo(providers, provider)?.can[ability];
  return typeof answer === 'string' ? answer : null;
}

export function providersThatCan(providers: ProviderInfo[], ability: Ability): ProviderInfo[] {
  return providers.filter((entry) => entry.can[ability] === true);
}

/** Availability is a server fact; no caller may infer it from a CLI or model name. */
export function providerIsAvailable(providers: ProviderInfo[], provider: Provider | null | undefined): boolean {
  return providerInfo(providers, provider)?.available === true;
}

export function firstAvailableProvider(providers: ProviderInfo[]): Provider | null {
  return providers.find((entry) => entry.available)?.provider ?? null;
}

/**
 * Why a provider cannot be started, in one line the user can act on.
 *
 * "Install it: <url>" is the wrong sentence for a provider that is installed
 * and only not running, and it sends the user to a download page for software
 * they already have. When the server said what is missing, that is what is
 * shown; the install line is for a provider that has no reason (bw-u6cl.9).
 */
export function whyUnavailable(provider: Pick<ProviderInfo, 'cliName' | 'installUrl' | 'availabilityReason'>): string {
  return provider.availabilityReason ?? `Install ${provider.cliName}: ${provider.installUrl}`;
}
