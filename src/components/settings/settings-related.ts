/**
 * The other settings pages that affect the same thing as the open one, as the
 * links under its heading. A project's page links to the app's page of the
 * same name, and that page links back while the address still names the
 * project it was opened from (`project`).
 */
import type { RelatedLink } from '@/components/settings/related-links';
import { settingsHref, type SettingsPlace } from '@/components/settings/settings-map';
import type { ProviderInfo } from '@/workbench/providers';

interface Related extends SettingsPlace {
  label: string;
  /** The page whose icon it has, when the label is not its name. */
  icon?: string;
}

const DEFAULT_AGENTS: Related = { page: 'default-agents', label: 'Default agents' };
const CONNECTORS: Related = { page: 'connectors', label: 'Connectors' };
const USAGE_LIMITS: Related = { page: 'limits', label: 'Usage limits' };
const SIFT_AI: Related = { page: 'sift', tab: 'ai', label: 'Sift AI', icon: 'Sift' };
const WATCHERS: Related = { page: 'watchers', label: 'Watchers' };
const SKILLS: Related = { page: 'library', tab: 'skill', label: 'Skills' };
const ANDROID_APP: Related = { page: 'android-app', label: 'Android app' };
const TASK_TYPES: Related = { page: 'task-types', tab: 'types', label: 'Task types' };

/** By page, or by `page/tab`. */
const APP: Record<string, Related[]> = {
  notifications: [ANDROID_APP, { page: 'sift', tab: 'general', find: 'Notify about high scores', label: 'Sift notifications', icon: 'Sift' }],
  'android-app': [{ page: 'notifications', label: 'Notifications' }, { page: 'access', tab: 'remote', label: 'Remote access', icon: 'Access' }],
  accounts: [DEFAULT_AGENTS, CONNECTORS, USAGE_LIMITS],
  connectors: [{ page: 'accounts', label: 'Accounts' }],
  'default-agents': [{ page: 'accounts', label: 'Accounts' }, SIFT_AI],
  'library/skill': [TASK_TYPES],
  'task-types/types': [SKILLS],
  watchers: [USAGE_LIMITS],
  'sift/general': [{ page: 'notifications', label: 'Notifications' }],
  'sift/ai': [USAGE_LIMITS, DEFAULT_AGENTS],
  limits: [SIFT_AI, WATCHERS],
  'access/remote': [ANDROID_APP],
  updates: [{ page: 'accounts', label: 'Accounts' }],
};
const PROVIDER: Related[] = [{ page: 'accounts', label: 'Accounts' }, { page: 'library', tab: 'output_style', label: 'Output styles' }];
const PROVIDER_UPDATES: Related = { page: 'updates', find: 'Provider CLIs', label: 'Updates' };

const PROJECT: Record<string, Related[]> = {
  'library/skill': [TASK_TYPES],
  'task-types/types': [SKILLS],
};
/** App pages a project's page leads to, besides the one of the same name. */
const PROJECT_TO_APP: Record<string, Related[]> = {
  watchers: [USAGE_LIMITS],
  workflows: [{ page: 'storage', tab: 'cleanup', label: 'Storage cleanup', icon: 'Storage' }],
};
/** Project pages an app page leads back to, besides the one of the same name. */
const APP_TO_PROJECT: Record<string, Related[]> = {
  'storage/cleanup': [{ page: 'workflows', label: 'Workflows' }],
};
/** The pages both settings have, besides the providers'. */
const SHARED = ['library', 'connectors', 'task-types', 'watchers'];

const at = (table: Record<string, Related[]>, page: string, tab: string) => table[`${page}/${tab}`] ?? table[page] ?? [];

export function relatedLinks({
  scope,
  page,
  tab,
  project,
  provider,
}: {
  scope: 'app' | 'project';
  page: string;
  tab: string;
  /** The open project, or the one the app's settings were opened from. */
  project: string | null;
  /** The provider, when the page is one's. */
  provider?: { can: Partial<ProviderInfo['can']> };
}): RelatedLink[] {
  const link = (to: 'app' | 'project') => ({ label, icon, ...place }: Related): RelatedLink => ({ label, icon, href: settingsHref(to, place, project) });
  const same = provider ? provider.can.projectSettings === true : SHARED.includes(page);
  if (scope === 'project') {
    return [
      ...(same ? [{ label: 'All projects', icon: 'General', href: settingsHref('app', { page, tab }, project) }] : []),
      ...at(PROJECT, page, tab).map(link('project')),
      ...at(PROJECT_TO_APP, page, tab).map(link('app')),
    ];
  }
  return [
    // A project has one Connectors page, not a tab for each provider.
    ...(same && project ? [{ label: 'This project', icon: 'Folder', href: settingsHref('project', provider && tab === 'connectors' ? { page: tab } : { page, tab }, project) }] : []),
    ...(provider ? [...PROVIDER, ...(provider.can.updates === true ? [PROVIDER_UPDATES] : [])] : at(APP, page, tab)).map(link('app')),
    ...(project ? at(APP_TO_PROJECT, page, tab).map(link('project')) : []),
  ];
}
