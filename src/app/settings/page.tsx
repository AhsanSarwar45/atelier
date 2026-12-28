/**
 * The settings screen: one screen of sections, the open one named in the
 * address.
 *
 * `/settings?section=<id>` is pushed when a section is pressed, so Back steps
 * between sections and a link opens the one it names. No `section` at all is
 * the list on a phone and the first section on a wide screen (bw-2t1c.2).
 */
'use client';

import { Suspense, useCallback, useMemo } from 'react';

import dynamic from 'next/dynamic';
import { useRouter, useSearchParams } from 'next/navigation';

import { Bell, FileCode2, KeyRound, Gauge, GitBranch, Globe, HardDrive, Info, ListChecks, MemoryStick, Palette, Play, Puzzle, Search, SquareTerminal, Tag, Users, Eye } from 'lucide-react';

import { AgentFilesBrowser } from '@/components/agent-files-browser';
import { AboutSettings } from '@/components/settings/about-settings';
import { AppearanceSettings } from '@/components/settings/appearance-settings';
import { NotificationSettings } from '@/components/settings/notification-settings';
import { ProviderSection, providerSections } from '@/components/settings/provider-section';
import { RemoteAccessSettings } from '@/components/settings/remote-access-settings';
import { RootAccessSettings } from '@/components/settings/root-access-settings';
import { SettingsGroup } from '@/components/settings/section';
import { SettingsScreen, type SettingsSectionDef } from '@/components/settings/settings-screen';
import { SharedLibrary } from '@/components/settings/shared-library';
import { TagsSettings } from '@/components/settings/tags-settings';
import { TaskTypesSettings } from '@/components/settings/task-types-settings';
import { TasksSwitch } from '@/components/settings/tasks-switch';
import { WatcherPresetsSettings } from '@/components/settings/watcher-presets-settings';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { stepsOut } from '@/lib/address';
import { SignedOutMark, useStanding } from '@/workbench/account-standing';
import { AccountsSettings } from '@/workbench/accounts-settings';
import { useAccounts } from '@/workbench/agent-choice';
import { CommitMessageSettings } from '@/workbench/commit-message-settings';
import { GROUP_SECTION } from '@/workbench/controls/control-body';
import { DependenciesSettings } from '@/workbench/dependencies-settings';
import { LimitSettings } from '@/workbench/limit-settings';
import { MemorySettings } from '@/workbench/memory-settings';
import { NewChatSettings } from '@/workbench/new-chat-settings';
import { SYSTEM_PROFILE, type Provider } from '@/workbench/protocol';
import { providersThatCan, useProviderList, useProviders } from '@/workbench/providers';
import { SearchSettings } from '@/workbench/search-settings';
import { StorageSettings } from '@/workbench/storage-settings';
import { TerminalSettings } from '@/workbench/terminal-settings';

const SiftSettings = dynamic(() => import('@/sift/settings').then((m) => m.SiftSettings));

/** The sections above the providers' own. */
const BEFORE_PROVIDERS: SettingsSectionDef[] = [
  { id: 'appearance', label: 'Appearance', hint: 'Theme, type', icon: <Palette /> },
  { id: 'notifications', label: 'Notifications', hint: 'Alerts, devices', icon: <Bell /> },
  { id: 'accounts', label: 'Accounts', hint: 'Sign-ins', icon: <Users /> },
  { id: 'library', label: 'Agent guidance', hint: 'Instructions, skills, commands', icon: <FileCode2 /> },
];

const AFTER_PROVIDERS: SettingsSectionDef[] = [
  { id: 'files', label: 'Agent files', hint: 'Per account', icon: <FileCode2 /> },
  { id: 'search', label: 'Search', hint: 'AI search', icon: <Search /> },
  { id: 'git', label: 'Git', hint: 'Commit messages', icon: <GitBranch /> },
  { id: 'task-types', label: 'Tasks', hint: 'Use tasks, types', icon: <ListChecks /> },
  { id: 'watchers', label: 'Watchers', hint: 'Presets', icon: <Eye /> },
  { id: 'limits', label: 'Usage limits', hint: 'Resume, stop levels', icon: <Gauge /> },
  { id: 'sift', label: 'Sift', hint: 'YouTube, Bilibili', icon: <Play /> },
  { id: 'memory', label: 'Memory', hint: 'Chat limit', icon: <MemoryStick /> },
  { id: 'storage', label: 'Storage', hint: 'Usage, cleanup', icon: <HardDrive /> },
  { id: 'terminal', label: 'Terminal', hint: 'Shell', icon: <SquareTerminal /> },
  { id: 'remote', label: 'Remote access', hint: 'Network access', icon: <Globe /> },
  { id: 'root-access', label: 'Root access', hint: 'Passkeys', icon: <KeyRound /> },
  { id: 'dependencies', label: 'Dependencies', hint: 'Tools', icon: <Puzzle /> },
  { id: 'tags', label: 'Tags', hint: 'Projects', icon: <Tag /> },
  { id: 'about', label: 'About', hint: 'Version, updates', icon: <Info /> },
];

/** Whether one account in the list is signed out. */
function SignedOut({ provider, profileId }: { provider: Provider; profileId: string }) {
  return <SignedOutMark standing={useStanding(provider)?.[profileId]} />;
}

/** The files of one account: the system one of every provider together, then each named account's own. */
function AccountFiles({ account, onAccount }: { account: string | null; onAccount: (profileId: string | null) => void }) {
  const providers = useProviders();
  const listed = useAccounts();
  const accounts: { id: string; label: string; provider?: Provider }[] = [
    { id: SYSTEM_PROFILE, label: 'System' },
    ...providersThatCan(providers, 'accounts').flatMap(({ provider, name }) =>
      (listed[provider] ?? []).filter((p) => !p.system).map((p) => ({ id: p.id, label: `${name} · ${p.name}`, provider })),
    ),
  ];
  const chosen = accounts.find((a) => a.id === (account ?? SYSTEM_PROFILE)) ?? accounts[0];
  return (
    <div className="flex h-full flex-col">
      <div className="flex items-center gap-3 px-4 py-2">
        <span className="text-xs font-medium text-t-tertiary">Account</span>
        <Select value={chosen.id} onValueChange={(id) => onAccount(id === SYSTEM_PROFILE ? null : id)}>
          <SelectTrigger className="w-64" aria-label="Account" data-testid="files-account">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {accounts.map((a) => (
              <SelectItem key={a.id} value={a.id}>
                <span className="flex items-center gap-2">
                  {a.label}
                  {a.provider && <SignedOut provider={a.provider} profileId={a.id} />}
                </span>
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <AgentFilesBrowser profileId={chosen.id === SYSTEM_PROFILE ? null : chosen.id} provider={chosen.provider} />
    </div>
  );
}

function Settings() {
  const router = useRouter();
  const params = useSearchParams();
  // A setting control links to its group; the group's section shows it.
  const section = params.get('section') ?? GROUP_SECTION[params.get('group') ?? ''] ?? null;

  const open = useCallback(
    (id: string | null) => {
      const next = new URLSearchParams(params.toString());
      if (id) next.set('section', id);
      else next.delete('section');
      // What a section was looking at is that section's, not the next one's.
      next.delete('account');
      next.delete('tab');
      next.delete('item');
      next.delete('group');
      const q = next.toString();
      router.push(q ? `/settings?${q}` : '/settings');
    },
    [router, params],
  );

  const { providers, read } = useProviderList();
  const ofProviders = useMemo(() => providerSections(providers, 'Per account'), [providers]);
  const sections = [...BEFORE_PROVIDERS, ...ofProviders, ...AFTER_PROVIDERS];
  const known = sections.some((s) => s.id === section) ? section : null;
  const account = params.get('account');
  const tab = params.get('tab') ?? 'defaults';

  /** Changes some parts of the address, keeping the rest; pushed so Back undoes it. */
  const patch = useCallback(
    (changes: Record<string, string | null>) => {
      const next = new URLSearchParams(params.toString());
      for (const [key, value] of Object.entries(changes)) {
        if (value) next.set(key, value);
        else next.delete(key);
      }
      router.push(`/settings?${next.toString()}`);
    },
    [router, params],
  );
  const set = useCallback((key: string, value: string | null) => patch({ [key]: value }), [patch]);

  return (
    <SettingsScreen
      title="Settings"
      backHref="/"
      // Every section and tab pushed an entry; the arrow steps over all of
      // them to the page the user opened settings from.
      backSteps={() => stepsOut((url) => url.pathname !== '/settings' && !url.pathname.startsWith('/settings/'), 1)}
      sections={sections}
      section={known}
      waiting={Boolean(section) && !known && read !== 'ready'}
      onOpen={open}
      wide={known === 'library'}
      fill={known === 'files'}
    >
      {(known ?? sections[0].id) === 'appearance' && <AppearanceSettings />}
      {known === 'notifications' && <NotificationSettings />}
      {known === 'library' && <SharedLibrary />}
      {known === 'task-types' && <><TasksSwitch /><TaskTypesSettings /></>}
      {known === 'watchers' && <WatcherPresetsSettings item={params.get('item')} onItem={(item) => set('item', item)} />}
      {known === 'accounts' && (
        <SettingsGroup>
          <div className="p-3">
            <AccountsSettings />
          </div>
        </SettingsGroup>
      )}
      {known === 'accounts' && <NewChatSettings />}
      {known && ofProviders.some((s) => s.id === known) && (
        <ProviderSection
          provider={known}
          account={account}
          tab={tab}
          onAccount={(id) => patch({ account: id, item: null })}
          onTab={(id, item) => patch({ tab: id, item: item ?? null })}
          item={params.get('item')}
          onItem={(item) => set('item', item)}
        />
      )}
      {known === 'files' && (
        <AccountFiles account={account} onAccount={(id) => set('account', id)} />
      )}
      {known === 'search' && <SearchSettings />}
      {known === 'git' && <CommitMessageSettings />}
      {known === 'limits' && <LimitSettings />}
      {known === 'sift' && <SiftSettings />}
      {known === 'memory' && <MemorySettings />}
      {known === 'storage' && <StorageSettings />}
      {known === 'terminal' && (
        <SettingsGroup>
          <div className="p-3">
            <TerminalSettings />
          </div>
        </SettingsGroup>
      )}
      {known === 'remote' && (
        <RemoteAccessSettings />
      )}
      {known === 'root-access' && <RootAccessSettings />}
      {known === 'about' && <AboutSettings />}
      {known === 'dependencies' && (
        <SettingsGroup>
          <div className="p-3">
            <DependenciesSettings />
          </div>
        </SettingsGroup>
      )}
      {known === 'tags' && <TagsSettings />}
    </SettingsScreen>
  );
}

export default function SettingsPage() {
  return (
    <Suspense fallback={null}>
      <Settings />
    </Suspense>
  );
}
