/**
 * The settings screen: its pages, with the open one in the address.
 *
 * `/settings?section=<page>&tab=<tab>` is pushed when a page or tab is
 * pressed, so Back steps between them and a link opens the one it names. No
 * `section` at all is the menu on a phone and the first page on a wide screen
 * (bw-2t1c.2). `find` scrolls to one setting, `connector` opens the sheet of
 * one connector, and `project` is the project the settings were opened from,
 * which its pages link back to. The pages are listed in settings-map.ts, which
 * also redirects the addresses of older versions.
 */
'use client';

import { Suspense, useCallback, useEffect, useMemo, type ReactNode } from 'react';

import dynamic from 'next/dynamic';
import { useRouter, useSearchParams } from 'next/navigation';

import { AgentFilesBrowser } from '@/components/agent-files-browser';
import { AboutSettings } from '@/components/settings/about-settings';
import { AndroidAppSettings } from '@/components/settings/android-app-settings';
import { AppearanceSettings } from '@/components/settings/appearance-settings';
import { ConnectorsPage } from '@/components/settings/connectors/connectors-page';
import { NotificationSettings } from '@/components/settings/notification-settings';
import { PageTabs } from '@/components/settings/page-tabs';
import { useProviderSchemas } from '@/components/settings/provider-schema';
import { ProviderSection, providerSections } from '@/components/settings/provider-section';
import { RemoteAccessSettings } from '@/components/settings/remote-access-settings';
import { RootAccessSettings } from '@/components/settings/root-access-settings';
import { appPages, movedAddress, openTab } from '@/components/settings/settings-map';
import { relatedLinks } from '@/components/settings/settings-related';
import { SettingsScreen } from '@/components/settings/settings-screen';
import { SharedLibrary, type Category } from '@/components/settings/shared-library';
import { TagsSettings } from '@/components/settings/tags-settings';
import { TaskTypesSettings } from '@/components/settings/task-types-settings';
import { TasksSwitch } from '@/components/settings/tasks-switch';
import { confirmClose, confirmLeave } from '@/components/settings/unsaved-changes';
import { WatcherPresetsSettings } from '@/components/settings/watcher-presets-settings';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { stepsOut } from '@/lib/address';
import { SignedOutMark, useStanding } from '@/workbench/account-standing';
import { AccountsSettings } from '@/workbench/accounts-settings';
import { useAccounts } from '@/workbench/agent-choice';
import { CommitMessageSettings } from '@/workbench/commit-message-settings';
import { DependenciesSettings } from '@/workbench/dependencies-settings';
import { LimitSettings } from '@/workbench/limit-settings';
import { MemorySettings } from '@/workbench/memory-settings';
import { NewChatSettings } from '@/workbench/new-chat-settings';
import { SYSTEM_PROFILE, type Provider } from '@/workbench/protocol';
import { providerInfo, providersThatCan, useProviderList, useProviders } from '@/workbench/providers';
import { SearchSettings } from '@/workbench/search-settings';
import { StorageSettings } from '@/workbench/storage-settings';
import { TerminalSettings } from '@/workbench/terminal-settings';

const SiftSettings = dynamic(() => import('@/sift/settings').then((m) => m.SiftSettings));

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
        <Select value={chosen.id} onValueChange={(id) => confirmClose(() => onAccount(id === SYSTEM_PROFILE ? null : id))}>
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
  const moved = useMemo(() => movedAddress('app', params), [params]);
  const here = moved ?? params;
  useEffect(() => {
    if (moved) router.replace(`/settings?${moved}`);
  }, [router, moved]);

  /** Changes some parts of the address, keeping the rest; pushed so Back undoes it. */
  const patch = useCallback(
    (changes: Record<string, string | null | undefined>) => {
      const next = new URLSearchParams(here.toString());
      next.delete('find');
      for (const [key, value] of Object.entries(changes)) {
        if (value) next.set(key, value);
        else next.delete(key);
      }
      const q = next.toString();
      router.push(q ? `/settings?${q}` : '/settings');
    },
    [router, here],
  );
  // What a page was looking at is that page's, not the next one's.
  const go = (section: string | null, tab?: string, find?: string) => patch({ section, tab, find, account: null, item: null, connector: null });
  const goTab = (tab: string) => confirmLeave(() => patch({ tab, item: null, connector: null }));

  const { providers, read } = useProviderList();
  const schemas = useProviderSchemas(providers);
  const ofProviders = useMemo(() => providerSections(providers, schemas), [providers, schemas]);
  const pages = useMemo(() => appPages(ofProviders), [ofProviders]);

  const section = here.get('section');
  const page = pages.find((p) => p.id === (section ?? pages[0].id));
  const known = page?.id;
  const provider = ofProviders.some((p) => p.id === known) ? known : undefined;
  const tab = openTab(page, here.get('tab'));
  const account = here.get('account');
  const item = here.get('item');
  const onItem = (next: string | null) => patch({ item: next });
  const connector = here.get('connector');
  const onConnector = (next: string | null) => patch({ connector: next });

  const tabbed = (contents: Record<string, ReactNode>) => (
    <PageTabs name={known ?? ''} tab={tab} onOpen={goTab} tabs={page?.tabs ?? []}>
      {contents[tab]}
    </PageTabs>
  );

  return (
    <SettingsScreen
      title="Settings"
      backHref="/"
      // Every page and tab pushed an entry; the arrow steps over all of
      // them to the page the user opened settings from.
      backSteps={() => stepsOut((url) => url.pathname !== '/settings' && !url.pathname.startsWith('/settings/'), 1)}
      sections={pages}
      section={section}
      tab={tab}
      find={here.get('find')}
      waiting={Boolean(section) && !page && read !== 'ready'}
      onOpen={(id) => go(id)}
      onHit={(hit) => go(hit.page, hit.tab, hit.find)}
      wide={known === 'library'}
      related={page ? relatedLinks({ scope: 'app', page: page.id, tab, project: here.get('project'), provider: providerInfo(providers, provider) }) : []}
    >
      {known === 'general' && (
        <>
          <AppearanceSettings />
          <TerminalSettings />
          <TagsSettings />
        </>
      )}
      {known === 'notifications' && <NotificationSettings />}
      {known === 'android-app' && <AndroidAppSettings />}
      {known === 'accounts' && <AccountsSettings />}
      {known === 'connectors' && <ConnectorsPage connector={connector} onConnector={onConnector} />}
      {known === 'default-agents' && (
        <>
          <NewChatSettings />
          <SearchSettings />
          <CommitMessageSettings />
        </>
      )}
      {known === 'library' && (
        <SharedLibrary
          category={tab as Category}
          onCategory={(next) => patch({ tab: next, item: null, account: null })}
          files={<AccountFiles account={account} onAccount={(id) => patch({ account: id })} />}
        />
      )}
      {provider && (
        <ProviderSection
          provider={provider}
          account={account}
          tab={here.get('tab')}
          onAccount={(id) => confirmLeave(() => patch({ account: id, item: null, connector: null }))}
          onTab={(id, open) => confirmLeave(() => patch({ tab: id, item: open, connector: null }))}
          item={item}
          onItem={onItem}
          connector={connector}
          onConnector={onConnector}
        />
      )}
      {known === 'task-types' && tabbed({ general: <TasksSwitch />, types: <TaskTypesSettings /> })}
      {known === 'watchers' && <WatcherPresetsSettings item={item} onItem={onItem} />}
      {known === 'sift' && <SiftSettings tab={tab} onTab={goTab} />}
      {known === 'limits' && <LimitSettings />}
      {known === 'storage' &&
        tabbed({ usage: <StorageSettings tab="usage" />, cleanup: <StorageSettings tab="cleanup" />, memory: <MemorySettings /> })}
      {known === 'access' && tabbed({ remote: <RemoteAccessSettings />, root: <RootAccessSettings /> })}
      {known === 'updates' && (
        <>
          <AboutSettings />
          <DependenciesSettings />
        </>
      )}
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
