/**
 * Every settings page, in the order the menu lists them: its group, its tabs
 * and the settings on each. The menu, the tabs, the settings search and the
 * redirects from old addresses all read this one list, so a setting moves by
 * moving its entry.
 *
 * A setting's `label` is the text on the page. The search opens the page and
 * scrolls to that text (`find` in the address), so the two must be the same;
 * tests/e2e/settings-search.spec.ts opens every entry.
 *
 * Provider pages are not listed here. They come from each provider's schema
 * (provider-section.tsx).
 */

import type { ReactNode } from 'react';

import { NEEDS_ACTION, UPDATES } from '@/workbench/notification-kinds';

export interface SettingEntry {
  label: string;
  /** Other words the search finds it by. */
  words?: string;
}

export interface SettingsTabDef {
  id: string;
  label: string;
  words?: string;
  settings?: readonly SettingEntry[];
}

export interface SettingsPageDef {
  id: string;
  label: string;
  /** Drawn before the name. Without one, the name's own icon is (setting-icons.ts). */
  icon?: ReactNode;
  /** The heading the menu puts above it. */
  group: string;
  words?: string;
  settings?: readonly SettingEntry[];
  tabs?: readonly SettingsTabDef[];
}

export const PROVIDERS_GROUP = 'Providers';

export const GUIDANCE_TABS: SettingsTabDef[] = [
  { id: 'instruction', label: 'Instructions', words: 'prompt rules' },
  { id: 'skill', label: 'Skills' },
  { id: 'command', label: 'Commands', words: 'slash prompts' },
  { id: 'output_style', label: 'Output styles', words: 'tone format' },
  { id: 'memory', label: 'Memories', words: 'remember facts' },
  { id: 'files', label: 'Files', words: 'agent files instruction configuration' },
];

const TASK_TABS: SettingsTabDef[] = [
  {
    id: 'general',
    label: 'General',
    settings: [
      { label: 'Use tasks', words: 'enable disable grids proposals' },
      { label: 'Require approval', words: 'ask before create' },
      { label: 'Require merge', words: 'target branch done' },
    ],
  },
  { id: 'types', label: 'Types', words: 'task types bug feature skills default items' },
];

const CONNECTORS: SettingsPageDef = {
  id: 'connectors',
  label: 'Connectors',
  group: 'Agents',
  words: 'connector mcp servers tools integrations services slack notion github gitlab google gmail calendar drive linear jira figma sign in import',
};

/** The app's pages above the providers' own. */
const APP_BEFORE: SettingsPageDef[] = [
  {
    id: 'general',
    label: 'General',
    group: 'App',
    settings: [
      { label: 'Theme', words: 'appearance dark light color' },
      { label: 'Font size', words: 'appearance text type zoom' },
      { label: 'Terminal', words: 'shell bash zsh fish' },
      { label: 'Project tags', words: 'labels color' },
    ],
  },
  {
    id: 'notifications',
    label: 'Notifications',
    group: 'App',
    words: 'alerts',
    settings: [
      ...[...NEEDS_ACTION, ...UPDATES].map(({ label, words }) => ({ label, words })),
      { label: 'Device notifications', words: 'push browser permission' },
      { label: 'Test notification', words: 'send push phone mobile' },
    ],
  },
  {
    id: 'android-app',
    label: 'Android app',
    group: 'App',
    words: 'switch server',
    settings: [{ label: 'Atelier for Android', words: 'phone mobile apk download install update version' }],
  },
  { id: 'accounts', label: 'Accounts', group: 'Agents', words: 'sign in login subscription api key profile default' },
  CONNECTORS,
  {
    id: 'default-agents',
    label: 'Default agents',
    group: 'Agents',
    words: 'provider account model effort',
    settings: [
      { label: 'New chats', words: 'default provider model effort permission mode' },
      { label: 'Workers', words: 'orchestrator provider account model effort' },
      { label: 'Chat search', words: 'ai search provider model time limit' },
      { label: 'Commit messages', words: 'git generate provider model' },
    ],
  },
  { id: 'library', label: 'Agent guidance', group: 'Agents', words: 'library', tabs: GUIDANCE_TABS },
];

/** The app's pages below the providers' own. */
const APP_AFTER: SettingsPageDef[] = [
  { id: 'task-types', label: 'Tasks', group: 'Work', tabs: TASK_TABS },
  { id: 'watchers', label: 'Watchers', group: 'Work', words: 'presets judge workers stop limits' },
  {
    id: 'sift',
    label: 'Sift',
    group: 'Work',
    words: 'youtube bilibili rutube videos',
    tabs: [
      {
        id: 'general',
        label: 'General',
        settings: [
          { label: 'Enable Sift', words: 'disable delete data' },
          { label: 'Search interval', words: 'minutes hours' },
          { label: 'Languages you understand', words: 'translate' },
          { label: 'Translate in the background' },
          { label: 'Skip segments', words: 'sponsor intro outro' },
          { label: 'Notify about high scores', words: 'notifications alerts score maximum per day' },
        ],
      },
      { id: 'accounts', label: 'Accounts', words: 'youtube bilibili sign in cookies' },
      {
        id: 'ai',
        label: 'AI',
        words: 'provider model effort',
        settings: [
          { label: 'Scoring', words: 'provider account model' },
          { label: 'Sorting', words: 'provider account model' },
          { label: 'Translation', words: 'provider account model' },
          { label: 'Pause scoring' },
          { label: 'Daily limit', words: 'videos' },
          { label: 'Weekly usage limit', words: 'quota percent' },
        ],
      },
      { id: 'points', label: 'Points', words: 'criteria weights score' },
    ],
  },
  {
    id: 'limits',
    label: 'Usage limits',
    group: 'System',
    words: 'quota',
    settings: [
      { label: 'Resume automatically', words: 'reset continue' },
      { label: 'Stop at a usage level', words: 'percent weekly five hour' },
    ],
  },
  {
    id: 'storage',
    label: 'Storage',
    group: 'System',
    words: 'disk space',
    tabs: [
      { id: 'usage', label: 'Usage', words: 'chats size age', settings: [{ label: 'Largest chats' }] },
      {
        id: 'cleanup',
        label: 'Cleanup',
        words: 'delete archive old worktrees archived chats restore',
        settings: [
          { label: 'Cleanup rules', words: 'automatic delete archive worktrees' },
          { label: 'Unused images and files', words: 'delete free up space' },
          { label: 'Chat database', words: 'compact free up space' },
        ],
      },
      { id: 'memory', label: 'Memory limit', words: 'ram', settings: [{ label: 'Chat memory limit', words: 'ram gb restart' }] },
    ],
  },
  {
    id: 'access',
    label: 'Access',
    group: 'System',
    tabs: [
      { id: 'remote', label: 'Remote access', words: 'tailscale network phone address port' },
      { id: 'root', label: 'Root access', words: 'sudo password', settings: [{ label: 'Root access', words: 'sudo password passkeys' }] },
    ],
  },
  {
    id: 'updates',
    label: 'Updates',
    group: 'System',
    words: 'about version release dependencies',
    settings: [
      { label: 'Latest release', words: 'atelier version update' },
      { label: 'Provider CLIs', words: 'path version dependencies install' },
      { label: 'Other tools', words: 'path version dependencies install git gh' },
    ],
  },
];

/** A project's pages above the providers' own. */
const PROJECT_BEFORE: SettingsPageDef[] = [
  {
    id: 'project',
    label: 'General',
    group: 'Project',
    settings: [
      { label: 'Name', words: 'rename project' },
      { label: 'Folder', words: 'path directory' },
      { label: 'Summary', words: 'description' },
      { label: 'Settings location', words: 'repository computer storage manifest' },
      { label: 'Chat names', words: 'template rename title' },
      { label: 'Archive', words: 'hide' },
      { label: 'Delete', words: 'remove' },
    ],
  },
  { id: 'library', label: 'Agent guidance', group: 'Agents', words: 'library', tabs: GUIDANCE_TABS },
  { ...CONNECTORS, words: `${CONNECTORS.words} repository` },
];

/** A project's pages below the providers' own. */
const PROJECT_AFTER: SettingsPageDef[] = [
  { id: 'task-types', label: 'Tasks', group: 'Work', tabs: TASK_TABS },
  { id: 'watchers', label: 'Watchers', group: 'Work', words: 'presets judge workers stop limits' },
  { id: 'workflows', label: 'Workflows', group: 'Work', words: 'triggers stages runs automation' },
  { id: 'topics', label: 'Topics', group: 'Work', words: 'ledgers' },
];

export const appPages = (providers: readonly SettingsPageDef[] = []): SettingsPageDef[] => [...APP_BEFORE, ...providers, ...APP_AFTER];
export const projectPages = (providers: readonly SettingsPageDef[] = []): SettingsPageDef[] => [...PROJECT_BEFORE, ...providers, ...PROJECT_AFTER];

/** A place in the settings: a page, a tab on it, and the text to scroll to. */
export interface SettingsPlace {
  page: string;
  tab?: string;
  find?: string;
}

/** Where the pages of older versions are now. */
const APP_MOVED: Record<string, SettingsPlace> = {
  appearance: { page: 'general', find: 'Theme' },
  terminal: { page: 'general', find: 'Terminal' },
  tags: { page: 'general', find: 'Project tags' },
  search: { page: 'default-agents', find: 'Chat search' },
  git: { page: 'default-agents', find: 'Commit messages' },
  files: { page: 'library', tab: 'files' },
  memory: { page: 'storage', tab: 'memory' },
  remote: { page: 'access', tab: 'remote' },
  'root-access': { page: 'access', tab: 'root' },
  dependencies: { page: 'updates', find: 'Provider CLIs' },
  about: { page: 'updates', find: 'Latest release' },
};

const PROJECT_MOVED: Record<string, SettingsPlace> = {
  'chat-names': { page: 'project', find: 'Chat names' },
  files: { page: 'library', tab: 'files' },
  instructions: { page: 'library' },
  // The retired board's settings; their summary is on the General page.
  workflow: { page: 'project' },
  review: { page: 'project' },
};

/** The place of each group a `setting` control names (server/src/workbench/controls.rs SETTING_GROUPS). */
export const GROUP_PLACE: Record<string, SettingsPlace> = {
  'new-chat': { page: 'default-agents', find: 'New chats' },
  search: { page: 'default-agents', find: 'Chat search' },
  'commit-message': { page: 'default-agents', find: 'Commit messages' },
  memory: { page: 'storage', tab: 'memory' },
  update: { page: 'updates', find: 'Latest release' },
  limits: { page: 'limits' },
};

/** The parameters that name a place, on the app's settings and on a project's. */
const KEYS = {
  app: { page: 'section', tab: 'tab', moved: APP_MOVED },
  project: { page: 'settings', tab: 'ptab', moved: PROJECT_MOVED },
} as const;

/** The parameters an old address should have now, or null for a current address. */
export function movedAddress(scope: keyof typeof KEYS, params: URLSearchParams): URLSearchParams | null {
  const { page, tab, moved } = KEYS[scope];
  const next = new URLSearchParams(params);
  const put = (place: SettingsPlace) => {
    next.set(page, place.page);
    if (place.tab) next.set(tab, place.tab);
    if (place.find) next.set('find', place.find);
  };
  const old = moved[params.get(page) ?? ''];
  if (old) put(old);
  const guidance = params.get('guidance');
  if (guidance !== null) {
    next.delete('guidance');
    if (next.get(page) === 'library' && !next.has(tab)) next.set(tab, guidance);
  }
  // A provider's MCP servers: an account's are on its Connectors tab, a project's on the page for every provider.
  if (next.get(tab) === 'mcp') {
    if (scope === 'app') next.set('tab', 'connectors');
    else {
      put({ page: 'connectors' });
      next.delete(tab);
      next.delete('pitem');
    }
  }
  if (scope === 'app') {
    const group = GROUP_PLACE[params.get('group') ?? ''];
    if (group && !params.has(page)) put(group);
    next.delete('group');
  }
  return next.toString() === params.toString() ? null : next;
}

/** `here` with some of its parts changed; an empty one is dropped, and so is the setting it was opened at. */
export function changedAddress(here: URLSearchParams, changes: Record<string, string | null | undefined>): URLSearchParams {
  const next = new URLSearchParams(here);
  next.delete('find');
  for (const [key, value] of Object.entries(changes)) {
    if (value) next.set(key, value);
    else next.delete(key);
  }
  return next;
}

/** The address of a place. `project` is the open project, which the app's settings link back to. */
export function settingsHref(scope: keyof typeof KEYS, place: SettingsPlace, project: string | null = null): string {
  const { page, tab } = KEYS[scope];
  const params = new URLSearchParams();
  if (project) params.set(scope === 'project' ? 'id' : 'project', project);
  params.set(page, place.page);
  if (place.tab) params.set(tab, place.tab);
  if (place.find) params.set('find', place.find);
  return `${scope === 'project' ? '/project' : '/settings'}?${params}`;
}

/** The open tab: the one the address names, or the page's first. */
export function openTab(page: SettingsPageDef | undefined, tab: string | null): string {
  const tabs = page?.tabs ?? [];
  return tabs.find((t) => t.id === tab)?.id ?? tabs[0]?.id ?? '';
}

export interface SettingsHit extends SettingsPlace {
  label: string;
  /** The page's own icon, when the result is a page that has one. */
  icon?: ReactNode;
  /** Page and tab names, for the line under the result. */
  trail: string[];
}

const words = (text: string) => text.toLowerCase().split(/\s+/).filter(Boolean);

/**
 * The settings whose name, page or other words contain every word of the
 * query. A match in the name comes before one in the other words.
 */
export function searchSettings(pages: readonly SettingsPageDef[], query: string): SettingsHit[] {
  const wanted = words(query);
  if (!wanted.length) return [];
  const phrase = wanted.join(' ');
  const hits: { hit: SettingsHit; rank: number }[] = [];
  const add = (hit: SettingsHit, extra: string | undefined) => {
    const label = hit.label.toLowerCase();
    const all = [label, extra ?? '', ...hit.trail].join(' ').toLowerCase();
    if (!wanted.every((w) => all.includes(w))) return;
    const rank = label.startsWith(phrase) ? 0 : label.includes(phrase) ? 1 : wanted.every((w) => label.includes(w)) ? 2 : wanted.every((w) => `${label} ${extra ?? ''}`.toLowerCase().includes(w)) ? 3 : 4;
    hits.push({ hit, rank });
  };
  for (const page of pages) {
    add({ page: page.id, label: page.label, icon: page.icon, trail: [page.group] }, page.words);
    for (const s of page.settings ?? []) add({ page: page.id, find: s.label, label: s.label, trail: [page.label] }, s.words);
    for (const tab of page.tabs ?? []) {
      add({ page: page.id, tab: tab.id, label: tab.label, trail: [page.label] }, tab.words);
      for (const s of tab.settings ?? []) {
        add({ page: page.id, tab: tab.id, find: s.label, label: s.label, trail: [page.label, tab.label] }, s.words);
      }
    }
  }
  return hits.sort((a, b) => a.rank - b.rank).map(({ hit }) => hit);
}
