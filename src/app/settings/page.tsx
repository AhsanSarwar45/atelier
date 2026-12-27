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

import { Bell, FileCode2, KeyRound, Gauge, GitBranch, Globe, HardDrive, Info, ListChecks, MemoryStick, MonitorPlay, Palette, Puzzle, Search, SquareTerminal, Tag, Users, Eye } from 'lucide-react';

import { AgentFilesBrowser } from '@/components/agent-files-browser';
import { AboutSettings } from '@/components/settings/about-settings';
import { useProfiles } from '@/components/settings/account-picker';
import { AppearanceSettings } from '@/components/settings/appearance-settings';
import { NotificationSettings } from '@/components/settings/notification-settings';
import { ProviderSection } from '@/components/settings/provider-section';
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
import { CommitMessageSettings } from '@/workbench/commit-message-settings';
import { GROUP_SECTION } from '@/workbench/controls/control-body';
import { DependenciesSettings } from '@/workbench/dependencies-settings';
import { LimitSettings } from '@/workbench/limit-settings';
import { MemorySettings } from '@/workbench/memory-settings';
import { NewChatSettings } from '@/workbench/new-chat-settings';
import { SYSTEM_PROFILE } from '@/workbench/protocol';
import { ProviderIcon, providerName } from '@/workbench/provider-icon';
import { SearchSettings } from '@/workbench/search-settings';
import { StorageSettings } from '@/workbench/storage-settings';
import { TerminalSettings } from '@/workbench/terminal-settings';

const SiftSettings = dynamic(() => import('@/sift/settings').then((m) => m.SiftSettings));

const SECTIONS: SettingsSectionDef[] = [
  { id: 'appearance', label: 'Appearance', hint: 'Theme, type', icon: <Palette /> },
  { id: 'notifications', label: 'Notifications', hint: 'Alerts, devices', icon: <Bell /> },
  { id: 'accounts', label: 'Accounts', hint: 'Sign-ins', icon: <Users /> },
  { id: 'library', label: 'Agent guidance', hint: 'Instructions, skills, commands', icon: <FileCode2 /> },
  { id: 'claude', label: 'Claude Code', hint: 'Per account', icon: <ProviderIcon provider="claude" /> },
  { id: 'codex', label: 'Codex', hint: 'Per account', icon: <ProviderIcon provider="codex" /> },
  { id: 'files', label: 'Agent files', hint: 'Per account', icon: <FileCode2 /> },
  { id: 'search', label: 'Search', hint: 'AI search', icon: <Search /> },
  { id: 'git', label: 'Git', hint: 'Commit messages', icon: <GitBranch /> },
  { id: 'task-types', label: 'Tasks', hint: 'Use tasks, types', icon: <ListChecks /> },
  { id: 'watchers', label: 'Watchers', hint: 'Presets', icon: <Eye /> },
  { id: 'limits', label: 'Usage limits', hint: 'Resume, stop levels', icon: <Gauge /> },
  { id: 'sift', label: 'Sift', hint: 'YouTube, Bilibili', icon: <MonitorPlay /> },
  { id: 'memory', label: 'Memory', hint: 'Chat limit', icon: <MemoryStick /> },
  { id: 'storage', label: 'Storage', hint: 'Usage, cleanup', icon: <HardDrive /> },
  { id: 'terminal', label: 'Terminal', hint: 'Shell', icon: <SquareTerminal /> },
  { id: 'remote', label: 'Remote access', hint: 'Network access', icon: <Globe /> },
  { id: 'root-access', label: 'Root access', hint: 'Passkeys', icon: <KeyRound /> },
  { id: 'dependencies', label: 'Dependencies', hint: 'Tools', icon: <Puzzle /> },
  { id: 'tags', label: 'Tags', hint: 'Projects', icon: <Tag /> },
  { id: 'about', label: 'About', hint: 'Version, updates', icon: <Info /> },
];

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

  const known = SECTIONS.some((s) => s.id === section) ? section : null;
  const account = params.get('account');
  const tab = params.get('tab') ?? 'defaults';
  const claude = useProfiles('claude');
  const codex = useProfiles('codex');
  /** Every account of either provider, for the files section: the system one once, then each named one. */
  const accounts = useMemo(
    () => [
      { id: SYSTEM_PROFILE, label: 'System', provider: undefined },
      ...(claude.profiles ?? []).filter((p) => !p.system).map((p) => ({ id: p.id, label: `${providerName('claude')} · ${p.name}`, provider: 'claude' as const })),
      ...(codex.profiles ?? []).filter((p) => !p.system).map((p) => ({ id: p.id, label: `${providerName('codex')} · ${p.name}`, provider: 'codex' as const })),
    ],
    [claude.profiles, codex.profiles],
  );
  const claudeStanding = useStanding('claude', known === 'files');
  const codexStanding = useStanding('codex', known === 'files');
  const filesAccount = accounts.find((a) => a.id === (account ?? SYSTEM_PROFILE)) ?? accounts[0];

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
      sections={SECTIONS}
      section={known}
      onOpen={open}
      wide={known === 'library'}
      fill={known === 'files'}
    >
      {(known ?? 'appearance') === 'appearance' && <AppearanceSettings />}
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
      {(known === 'claude' || known === 'codex') && (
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
        <div className="flex h-full flex-col">
          <div className="flex items-center gap-3 px-4 py-2">
            <span className="text-xs font-medium text-t-tertiary">Account</span>
            <Select value={filesAccount.id} onValueChange={(id) => set('account', id === SYSTEM_PROFILE ? null : id)}>
              <SelectTrigger className="w-64" aria-label="Account" data-testid="files-account">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {accounts.map((a) => (
                  <SelectItem key={a.id} value={a.id}>
                    <span className="flex items-center gap-2">
                      {a.label}
                      <SignedOutMark standing={(a.provider === 'claude' ? claudeStanding : a.provider === 'codex' ? codexStanding : null)?.[a.id]} />
                    </span>
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <AgentFilesBrowser profileId={filesAccount.id === SYSTEM_PROFILE ? null : filesAccount.id} provider={filesAccount.provider} />
        </div>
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
