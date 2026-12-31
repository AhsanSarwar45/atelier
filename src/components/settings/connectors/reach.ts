/**
 * Which accounts and projects a connector reaches: the changes the lists make
 * to it, and the words that say it. Every Connectors screen uses these, so an
 * account page and a project page cannot say different things about one setting.
 */
import type {
  Connector,
  ConnectorAccount,
  ConnectorAccountChoice,
  ConnectorList,
  ConnectorProject,
  ConnectorProjects,
  ConnectorReach,
} from '@/workbench/connectors';

export const ALL_PROJECTS: ConnectorProjects = { allBut: [] };
export const EVERY_PROJECT = 'All projects';

export function accountKey({ provider, profileId }: ConnectorAccount): string {
  return `${provider}:${profileId}`;
}

export function sameAccount(a: ConnectorAccount, b: ConnectorAccount): boolean {
  return a.provider === b.provider && a.profileId === b.profileId;
}

/** The projects the account has the connector in, or null when it does not have it. */
export function projectsOf(reach: ConnectorReach[], account: ConnectorAccount): ConnectorProjects | null {
  return reach.find((r) => sameAccount(r, account))?.projects ?? null;
}

export function takesNewProjects(projects: ConnectorProjects): projects is { allBut: string[] } {
  return 'allBut' in projects;
}

export function isIn(projects: ConnectorProjects | null, projectId: string): boolean {
  if (!projects) return false;
  return takesNewProjects(projects) ? !projects.allBut.includes(projectId) : projects.only.includes(projectId);
}

export function withProject(projects: ConnectorProjects, projectId: string, on: boolean): ConnectorProjects {
  const change = (ids: string[], add: boolean) => (add ? [...ids.filter((id) => id !== projectId), projectId] : ids.filter((id) => id !== projectId));
  return takesNewProjects(projects) ? { allBut: change(projects.allBut, !on) } : { only: change(projects.only, on) };
}

/** Projects added later are taken in or not. The ones there are now stay as they are. */
export function withNewProjects(projects: ConnectorProjects, on: boolean, all: ConnectorProject[]): ConnectorProjects {
  if (takesNewProjects(projects) === on) return projects;
  const ids = (ticked: boolean) => all.filter((p) => isIn(projects, p.id) === ticked).map((p) => p.id);
  return on ? { allBut: ids(false) } : { only: ids(true) };
}

/** "All projects", "All except Website", "Website, Side project", "3 projects". A project that is gone is not mentioned. */
export function projectsSummary(projects: ConnectorProjects, all: ConnectorProject[]): string {
  const named = (ids: string[]) => all.filter((p) => ids.includes(p.id)).map((p) => p.name);
  if (takesNewProjects(projects)) {
    const out = named(projects.allBut);
    if (out.length === 0) return EVERY_PROJECT;
    return `All except ${out.length <= 2 ? out.join(', ') : out.length}`;
  }
  const names = named(projects.only);
  if (names.length === 0) return 'No projects';
  if (names.length === all.length) return 'All current projects';
  return names.length <= 2 ? names.join(', ') : `${names.length} projects`;
}

/** Whether two choices mean the same for every project, there now or added later. */
export function sameProjects(a: ConnectorProjects, b: ConnectorProjects, all: ConnectorProject[]): boolean {
  return takesNewProjects(a) === takesNewProjects(b) && all.every((p) => isIn(a, p.id) === isIn(b, p.id));
}

export interface ReachChips {
  /** Every account has it. */
  everyAccount: boolean;
  /** The accounts to name. `projects` is what an account is limited to when they differ, and null for all projects. */
  accounts: { account: ConnectorAccountChoice; projects: string | null }[];
  /** Where every account that has it has it. Null when they differ. */
  projects: string | null;
}

/** What a row says about a connector's reach. Accounts that differ are named with what they are limited to. */
export function reachChips(reach: ConnectorReach[], accounts: ConnectorAccountChoice[], projects: ConnectorProject[]): ReachChips {
  const has = accounts.flatMap((account) => {
    const its = projectsOf(reach, account);
    return its ? [{ account, its }] : [];
  });
  const first = has[0]?.its;
  const same = has.every(({ its }) => sameProjects(its, first!, projects));
  const named = has.map(({ account, its }) => ({ account, projects: same || sameProjects(its, ALL_PROJECTS, projects) ? null : projectsSummary(its, projects) }));
  const limited = named.filter((one) => one.projects !== null);
  const everyAccount = has.length > 0 && has.length === accounts.length && (same || limited.length < named.length);
  return { everyAccount, accounts: everyAccount ? limited : named, projects: first && same ? projectsSummary(first, projects) : null };
}

/** The same in numbers, for a phone's row. Null when it reaches everything. */
export function reachSummary(reach: ConnectorReach[], accounts: ConnectorAccountChoice[], projects: ConnectorProject[]): string | null {
  const having = accounts.filter((account) => projectsOf(reach, account));
  if (having.length === 0) return 'No accounts';
  const chips = reachChips(reach, accounts, projects);
  const words = having.length === accounts.length ? [] : [counted(having.length, 'account')];
  if (chips.projects === null) words.push('Some projects');
  else if (chips.projects !== EVERY_PROJECT) {
    const its = projectsOf(reach, having[0]);
    words.push(counted(projects.filter((p) => isIn(its, p.id)).length, 'project'));
  }
  return words.join(' · ') || null;
}

/** "1 account", "3 accounts". */
export function counted(count: number, thing: string): string {
  return `${count} ${thing}${count === 1 ? '' : 's'}`;
}

/** Whether a project has the connector: on at least one account. */
export function reachesProject(connector: Connector, projectId: string, accounts: ConnectorAccountChoice[]): boolean {
  return accounts.some((account) => isIn(projectsOf(connector.accounts, account), projectId));
}

export interface ConnectorGroup {
  key: string;
  /** The service's id, for "Connect another". */
  service: string | null;
  name: string;
  icon: string | null;
  connectors: Connector[];
}

/** One group per service. A custom server is a group of its own. */
export function groupByService(connectors: Connector[]): ConnectorGroup[] {
  const groups = new Map<string, ConnectorGroup>();
  for (const connector of connectors) {
    const key = connector.service ?? connector.id;
    const group = groups.get(key);
    if (group) group.connectors.push(connector);
    else groups.set(key, { key, service: connector.service, name: connector.name, icon: connector.icon, connectors: [connector] });
  }
  return [...groups.values()];
}

/* What a change will make of the list, drawn before the server has answered. */

function withReach(connector: Connector, account: ConnectorAccount, projects: ConnectorProjects | null): Connector {
  const { provider, profileId } = account;
  if (!projects) return { ...connector, accounts: connector.accounts.filter((r) => !sameAccount(r, account)) };
  const has = connector.accounts.some((r) => sameAccount(r, account));
  return {
    ...connector,
    accounts: has
      ? connector.accounts.map((r) => (sameAccount(r, account) ? { ...r, projects } : r))
      : [...connector.accounts, { provider, profileId, projects }],
  };
}

export function changeConnector(list: ConnectorList, id: string, change: (connector: Connector) => Connector): ConnectorList {
  return { ...list, connectors: list.connectors.map((c) => (c.id === id ? change(c) : c)) };
}

export function setAccount(list: ConnectorList, id: string, account: ConnectorAccount, projects: ConnectorProjects | null): ConnectorList {
  return changeConnector(list, id, (connector) => withReach(connector, account, projects));
}

/**
 * One project, for one account or for every account that has the connector.
 * An account that does not have it gets it in that project alone, and so does
 * every account when none has it.
 */
export function setProject(list: ConnectorList, id: string, projectId: string, on: boolean, only?: ConnectorAccount): ConnectorList {
  return changeConnector(list, id, (connector) => {
    const having = list.accounts.filter((account) => projectsOf(connector.accounts, account));
    const these = only ? [only] : having.length === 0 && on ? list.accounts : having;
    return these.reduce((changed, account) => {
      const its = projectsOf(changed.accounts, account);
      if (!its && !on) return changed;
      return withReach(changed, account, its ? withProject(its, projectId, on) : { only: [projectId] });
    }, connector);
  });
}

/** Where a connector is being added from: what is ticked before anything is chosen. */
export type AddScope = { from: 'app' } | { from: 'account'; account: ConnectorAccount } | { from: 'project'; projectId: string };

export function firstReach(scope: AddScope, accounts: ConnectorAccountChoice[]): { accounts: ConnectorReach[]; newAccounts: boolean } {
  const give = ({ provider, profileId }: ConnectorAccount, projects: ConnectorProjects) => ({ provider, profileId, projects });
  // An account added later gets every project, which is more than the one place this was added from.
  if (scope.from === 'account') return { accounts: [give(scope.account, ALL_PROJECTS)], newAccounts: false };
  if (scope.from === 'project') return { accounts: accounts.map((account) => give(account, { only: [scope.projectId] })), newAccounts: false };
  return { accounts: accounts.map((account) => give(account, ALL_PROJECTS)), newAccounts: true };
}
