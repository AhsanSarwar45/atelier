/** Which accounts and projects a connector reaches, and the words for it. */
import { describe, expect, it } from 'vitest';

import { firstReach, groupByService, isIn, projectsSummary, reachChips, reachSummary, sameProjects, setProject, withNewProjects, withProject } from '@/components/settings/connectors/reach';
import type { Connector, ConnectorAccountChoice, ConnectorList, ConnectorReach } from '@/workbench/connectors';

const PROJECTS = ['Website', 'Side project', 'App', 'Docs'].map((name) => ({ id: name.toLowerCase().replace(' ', '-'), name, path: `/${name}` }));
const WORK: ConnectorAccountChoice = { provider: 'one', profileId: 'work', name: 'Work' };
const HOME: ConnectorAccountChoice = { provider: 'two', profileId: 'home', name: 'Home' };
const reach = (account: ConnectorAccountChoice, projects: ConnectorReach['projects']): ConnectorReach => ({ provider: account.provider, profileId: account.profileId, projects });

describe('the words for a list of projects', () => {
  it.each([
    [{ allBut: [] }, 'All projects'],
    [{ allBut: ['side-project'] }, 'All except Side project'],
    [{ allBut: ['side-project', 'website'] }, 'All except Website, Side project'],
    [{ allBut: ['side-project', 'website', 'app'] }, 'All except 3'],
    [{ allBut: ['gone'] }, 'All projects'],
    [{ only: [] }, 'No projects'],
    [{ only: ['gone'] }, 'No projects'],
    [{ only: ['side-project', 'website'] }, 'Website, Side project'],
    [{ only: ['side-project', 'website', 'app'] }, '3 projects'],
    [{ only: ['side-project', 'website', 'app', 'docs'] }, 'All current projects'],
  ])('of %j are %s', (projects, words) => {
    expect(projectsSummary(projects, PROJECTS)).toBe(words);
  });
});

describe('ticking a project', () => {
  it('takes it out of the list of the ones left out, and puts it back', () => {
    const without = withProject({ allBut: [] }, 'app', false);
    expect(without).toEqual({ allBut: ['app'] });
    expect(withProject(without, 'app', true)).toEqual({ allBut: [] });
  });

  it('adds it to the ones chosen', () => {
    expect(withProject({ only: ['app'] }, 'docs', true)).toEqual({ only: ['app', 'docs'] });
  });

  it.each([{ allBut: ['app'] }, { only: ['app', 'docs'] }])('stays as it is when New projects changes: %j', (projects) => {
    const other = withNewProjects(projects, !('allBut' in projects), PROJECTS);
    expect('allBut' in other).toBe(!('allBut' in projects));
    expect(PROJECTS.map((p) => isIn(other, p.id))).toEqual(PROJECTS.map((p) => isIn(projects, p.id)));
  });
});

describe('the chips of a connector', () => {
  it('say All accounts when every account has it in the same projects', () => {
    expect(reachChips([reach(WORK, { allBut: [] }), reach(HOME, { allBut: ['gone'] })], [WORK, HOME], PROJECTS)).toMatchObject({ everyAccount: true, projects: 'All projects' });
  });

  it('name the accounts, and one list of projects, when some have it', () => {
    const chips = reachChips([reach(HOME, { only: ['app'] })], [WORK, HOME], PROJECTS);
    expect(chips).toEqual({ everyAccount: false, accounts: [{ account: HOME, projects: null }], projects: 'App' });
  });

  it('name only the accounts that are limited when every account has it', () => {
    const chips = reachChips([reach(WORK, { allBut: [] }), reach(HOME, { only: ['app'] })], [WORK, HOME], PROJECTS);
    expect(chips).toEqual({ everyAccount: true, accounts: [{ account: HOME, projects: 'App' }], projects: null });
  });

  it('name each account when all of them are limited in their own way', () => {
    const chips = reachChips([reach(WORK, { only: ['docs'] }), reach(HOME, { only: ['app'] })], [WORK, HOME], PROJECTS);
    expect(chips).toEqual({ everyAccount: false, accounts: [{ account: WORK, projects: 'Docs' }, { account: HOME, projects: 'App' }], projects: null });
  });

  it('are empty when no account has it', () => {
    expect(reachChips([], [WORK], PROJECTS)).toEqual({ everyAccount: false, accounts: [], projects: null });
  });
});

it.each<[string, ConnectorReach[], string | null]>([
  ['nothing when it reaches everything', [reach(WORK, { allBut: [] }), reach(HOME, { allBut: [] })], null],
  ['how many accounts have it', [reach(HOME, { allBut: [] })], '1 account'],
  ['how many projects it is in', [reach(WORK, { only: ['app', 'docs'] }), reach(HOME, { only: ['app', 'docs'] })], '2 projects'],
  ['that the accounts are limited in their own way', [reach(WORK, { allBut: [] }), reach(HOME, { only: ['app'] })], 'Some projects'],
  ['that no account has it', [], 'No accounts'],
])('a phone says %s', (_, reaches, words) => {
  expect(reachSummary(reaches, [WORK, HOME], PROJECTS)).toBe(words);
});

it('all the projects there are now is not the same as the ones added later too', () => {
  expect(sameProjects({ allBut: [] }, { only: PROJECTS.map((p) => p.id) }, PROJECTS)).toBe(false);
});

it('the sign-ins of one service are one group, and a custom server is its own', () => {
  const connector = (id: string, service: string | null) => ({ id, service, name: id, icon: null }) as Connector;
  expect(groupByService([connector('a', 'slack'), connector('b', null), connector('c', 'slack')]).map((g) => g.connectors.map((c) => c.id))).toEqual([['a', 'c'], ['b']]);
});

describe('one project of a connector', () => {
  const list = (accounts: ConnectorReach[]) => ({ connectors: [{ id: 'c', accounts }], accounts: [WORK, HOME], projects: PROJECTS }) as unknown as ConnectorList;
  const after = (accounts: ConnectorReach[], on: boolean, only?: ConnectorAccountChoice) => setProject(list(accounts), 'c', 'app', on, only).connectors[0]!.accounts;

  it('changes for every account that has the connector', () => {
    expect(after([reach(WORK, { allBut: [] })], false)).toEqual([reach(WORK, { allBut: ['app'] })]);
  });

  it('goes to every account when none has it, in that project alone', () => {
    expect(after([], true)).toEqual([reach(WORK, { only: ['app'] }), reach(HOME, { only: ['app'] })]);
  });

  it('changes for one account, and gives it to an account without it in that project alone', () => {
    const both = [reach(WORK, { allBut: [] }), reach(HOME, { allBut: [] })];
    expect(after(both, false, HOME)).toEqual([both[0], reach(HOME, { allBut: ['app'] })]);
    expect(after([both[0]!], true, HOME)).toEqual([both[0], reach(HOME, { only: ['app'] })]);
  });
});

it('a connector added from a project starts in that project alone, and one added on an account on that account alone', () => {
  expect(firstReach({ from: 'app' }, [WORK, HOME])).toEqual({ accounts: [reach(WORK, { allBut: [] }), reach(HOME, { allBut: [] })], newAccounts: true });
  expect(firstReach({ from: 'project', projectId: 'app' }, [WORK, HOME])).toEqual({ accounts: [reach(WORK, { only: ['app'] }), reach(HOME, { only: ['app'] })], newAccounts: false });
  expect(firstReach({ from: 'account', account: HOME }, [WORK, HOME])).toEqual({ accounts: [reach(HOME, { allBut: [] })], newAccounts: false });
});
