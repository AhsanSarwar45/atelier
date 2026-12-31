/**
 * The one list of settings pages: old addresses still open the right place,
 * the search finds a setting by its name or other words, every link the
 * program and the pages hand out names a page and tab that exist, and every
 * name has an icon.
 */
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import { describe, expect, it } from 'vitest';

import { settingIcon } from '@/components/settings/setting-icons';
import { appPages, movedAddress, openTab, projectPages, searchSettings, settingsHref, type SettingsPageDef } from '@/components/settings/settings-map';
import { relatedLinks } from '@/components/settings/settings-related';
import { LISTED_CONTROLS } from '@/workbench/controls.generated';

const SRC = join(__dirname, '..', '..', '..');
const provider: SettingsPageDef = { id: 'made-up', label: 'Made Up', group: 'Providers', tabs: [{ id: 'defaults', label: 'Defaults' }, { id: 'connectors', label: 'Connectors' }, { id: 'plugins', label: 'Plugins' }] };
const PAGES = { app: appPages([provider]), project: projectPages([provider]) };
const KEYS = { app: ['section', 'tab'], project: ['settings', 'ptab'] } as const;

const moved = (scope: 'app' | 'project', query: string) => movedAddress(scope, new URLSearchParams(query))?.toString() ?? null;

/** What is wrong with a settings address, or null. */
function wrong(href: string): string | null {
  const url = new URL(href, 'http://app');
  const scope = url.pathname === '/project' ? 'project' : 'app';
  if (movedAddress(scope, url.searchParams)) return `${href} is an old address`;
  const [page, tab] = KEYS[scope].map((key) => url.searchParams.get(key));
  const found = PAGES[scope].find((p) => p.id === page);
  if (!found) return `${href} names no page`;
  if (tab && !found.tabs?.some((t) => t.id === tab)) return `${href} names no tab of ${page}`;
  const find = url.searchParams.get('find');
  const settings = [...(found.settings ?? []), ...(found.tabs ?? []).filter((t) => t.id === openTab(found, tab ?? null)).flatMap((t) => t.settings ?? [])];
  return find && !settings.some((s) => s.label === find) ? `${href} names no setting` : null;
}

describe('an old settings address', () => {
  it.each([
    ['app', 'section=appearance', 'section=general&find=Theme'],
    ['app', 'section=tags', 'section=general&find=Project+tags'],
    ['app', 'section=search', 'section=default-agents&find=Chat+search'],
    ['app', 'section=git', 'section=default-agents&find=Commit+messages'],
    ['app', 'section=memory', 'section=storage&tab=memory'],
    ['app', 'section=remote', 'section=access&tab=remote'],
    ['app', 'section=root-access', 'section=access&tab=root'],
    ['app', 'section=dependencies', 'section=updates&find=Provider+CLIs'],
    ['app', 'section=about', 'section=updates&find=Latest+release'],
    ['app', 'section=made-up&account=work&tab=mcp&item=linear', 'section=made-up&account=work&tab=connectors&item=linear'],
    ['app', 'group=memory', 'section=storage&tab=memory'],
    ['app', 'section=files&account=work', 'section=library&account=work&tab=files'],
    ['app', 'section=library&guidance=skill', 'section=library&tab=skill'],
    ['project', 'id=p1&settings=chat-names', 'id=p1&settings=project&find=Chat+names'],
    ['project', 'id=p1&settings=files', 'id=p1&settings=library&ptab=files'],
    ['project', 'id=p1&settings=instructions', 'id=p1&settings=library'],
    ['project', 'id=p1&settings=made-up&ptab=mcp&pitem=linear', 'id=p1&settings=connectors'],
  ] as const)('of the %s, %s, is now %s', (scope, before, after) => {
    expect(moved(scope, before)).toBe(after);
    expect(moved(scope, after)).toBeNull();
  });

  it('is left alone when it is current', () => {
    expect(moved('app', 'section=storage&tab=cleanup&project=p1')).toBeNull();
    expect(moved('project', 'id=p1&tab=tasks')).toBeNull();
  });
});

describe('the settings search', () => {
  const first = (query: string) => searchSettings(PAGES.app, query)[0];

  it('finds a setting by its name, on its page and tab', () => {
    expect(first('require merge')).toMatchObject({ page: 'task-types', tab: 'general', find: 'Require merge', trail: ['Tasks', 'General'] });
  });

  it('finds it by other words, in any order', () => {
    expect(first('dark')).toMatchObject({ find: 'Theme' });
    expect(first('password sudo')).toMatchObject({ page: 'access', tab: 'root' });
  });

  it.each(['android', 'apk', 'install phone', 'switch server'])('finds the Android app’s page by “%s”', (query) => {
    expect(first(query)).toMatchObject({ page: 'android-app' });
  });

  it.each(['mcp', 'mcp servers', 'slack'])('finds the connectors by “%s”', (query) => {
    expect(first(query)).toMatchObject({ page: 'connectors' });
  });

  it('puts names that start with the query first', () => {
    expect(first('default')).toMatchObject({ page: 'default-agents' });
  });

  it('finds nothing for no words, or words no setting has', () => {
    expect(searchSettings(PAGES.app, '  ')).toEqual([]);
    expect(searchSettings(PAGES.app, 'merge zebra')).toEqual([]);
  });
});

describe('links to the settings', () => {
  const links = LISTED_CONTROLS.map(({ id, link }) => [id, link.replace('{provider}', 'made-up').replace(/[?&]\w+=\{\w+\}/g, (part) => (part.startsWith('?') ? '?x=1' : ''))] as const);

  it('from the program name pages, tabs and settings that exist', () => {
    const settings = links.filter(([, link]) => link.startsWith('/settings') || link.includes('settings='));
    expect(settings.length).toBeGreaterThan(30);
    // A `setting` control names a group, which the page turns into a place.
    expect(settings.filter(([id]) => id !== 'setting').map(([, link]) => wrong(link)).filter(Boolean)).toEqual([]);
  });

  it('from the program reach every page', () => {
    const reached = (scope: 'app' | 'project') =>
      new Set(links.filter(([, link]) => link.startsWith('/project') === (scope === 'project')).map(([, link]) => new URL(link, 'http://app').searchParams.get(KEYS[scope][0])));
    // A project's provider pages are reached through the project-section of each running provider.
    for (const scope of ['app', 'project'] as const) {
      expect(PAGES[scope].map((p) => p.id).filter((id) => !reached(scope).has(id)), scope).toEqual([]);
    }
  });

  it('between related pages name pages, tabs and settings that exist, and have icons', () => {
    const all = (['app', 'project'] as const).flatMap((scope) =>
      PAGES[scope].flatMap((page) =>
        (page.tabs ?? [{ id: '' }]).flatMap((tab) => relatedLinks({ scope, page: page.id, tab: tab.id, project: 'p1', provider: page.group === 'Providers' ? { can: { updates: true, projectSettings: true } } : undefined })),
      ),
    );
    expect(all.map(({ href }) => wrong(href)).filter(Boolean)).toEqual([]);
    expect(all.filter(({ label, icon }) => !settingIcon(icon ?? label)).map(({ label }) => label)).toEqual([]);
  });

  it('go from a project’s page to the app’s page of the same name, and back', () => {
    const open = { page: 'watchers', tab: '', project: 'p1' };
    expect(relatedLinks({ scope: 'project', ...open })[0]).toMatchObject({ label: 'All projects', href: '/settings?project=p1&section=watchers' });
    expect(relatedLinks({ scope: 'app', ...open })[0]).toMatchObject({ label: 'This project', href: '/project?id=p1&settings=watchers' });
    expect(relatedLinks({ scope: 'app', ...open, project: null }).map((l) => l.label)).not.toContain('This project');
  });

  it('leave out what a provider does not have', () => {
    const links = (can: { updates: true | string; projectSettings: true | string }) =>
      relatedLinks({ scope: 'app', page: 'made-up', tab: 'defaults', project: 'p1', provider: { can } }).map((l) => l.label);
    expect(links({ updates: true, projectSettings: true })).toEqual(['This project', 'Accounts', 'Output styles', 'Updates']);
    expect(links({ updates: 'It has none.', projectSettings: 'It has none.' })).toEqual(['Accounts', 'Output styles']);
  });

  it('are built with the setting to scroll to', () => {
    expect(settingsHref('app', { page: 'general', find: 'Project tags' })).toBe('/settings?section=general&find=Project+tags');
  });
});

describe('icons', () => {
  it('are on every page, tab and setting the search lists', () => {
    const names = [...PAGES.app, ...PAGES.project]
      .filter((page) => page !== provider)
      .flatMap((page) => [page.label, ...(page.settings ?? []).map((s) => s.label), ...(page.tabs ?? []).flatMap((t) => [t.label, ...(t.settings ?? []).map((s) => s.label)])]);
    expect([...new Set(names)].filter((name) => !settingIcon(name))).toEqual([]);
  });

  it('are on every field of the agent picker', () => {
    expect(['Provider', 'Account', 'Model', 'Effort'].filter((name) => !settingIcon(name))).toEqual([]);
  });

  it('are on every group and row the pages draw', () => {
    const files = ['components/settings', 'workbench', 'sift', 'components'].flatMap((dir) =>
      readdirSync(join(SRC, dir)).filter((name) => name.endsWith('.tsx')).map((name) => join(SRC, dir, name)));
    const drawn = files.flatMap((file) =>
      [...readFileSync(file, 'utf8').matchAll(/<(SettingsGroup|SettingRow|ToggleRow)\b(?:[^>"{}]|"[^"]*"|\{[^{}]*\})*?\b(?:title|label)="([^"]+)"[^>]*/g)]
        .map(([tag, kind, name]) => ({ has: Boolean(settingIcon(name)) || /\bicon=/.test(tag), what: `${file.slice(SRC.length + 1)}: ${kind} ${name}` })));
    expect(drawn.length).toBeGreaterThan(50);
    expect(drawn.filter(({ has }) => !has).map(({ what }) => what)).toEqual([]);
  });

  it('are on every setting of every provider', () => {
    const root = join(SRC, '..', 'server/src/provider_cli');
    const schemas = readdirSync(root, { withFileTypes: true }).filter((d) => d.isDirectory()).map((d) => join(root, d.name, 'settings.json'));
    const names = schemas.flatMap((file) => {
      let schema: { pages: { label: string; groups: { title: string; settings: { label: string }[] }[] }[] };
      try {
        schema = JSON.parse(readFileSync(file, 'utf8'));
      } catch {
        return []; // A provider without settings.
      }
      return schema.pages.flatMap((page) => [page.label, ...page.groups.flatMap((group) => [group.title, ...group.settings.map((s) => s.label)])]);
    });
    expect(names.length).toBeGreaterThan(50);
    expect([...new Set(names)].filter((name) => name && !settingIcon(name))).toEqual([]);
  });
});
