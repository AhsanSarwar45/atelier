/**
 * One provider's settings section: the account it is about, then the pages
 * for that account — its defaults, its permissions, its MCP servers, its
 * plugins. Its files are under Agent files.
 *
 * The same pages are drawn inside a project's settings with the project as the
 * scope; there the account picker is the project's own, so this component
 * takes the scope and draws only what changes with it (bw-2t1c.4, .5).
 */
'use client';

import type { ReactNode } from 'react';

import { AccountPicker, useProfiles } from '@/components/settings/account-picker';
import { CopyToAccounts } from '@/components/settings/copy-to-accounts';
import { ExtensionsPanel } from '@/components/settings/extensions-panel';
import { McpServersPanel } from '@/components/settings/mcp-servers-panel';
import { pagesFor, type Provider } from '@/components/settings/provider-schema';
import type { Scope } from '@/components/settings/provider-settings-api';
import { ProviderSettingsPanel } from '@/components/settings/provider-settings-panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { SYSTEM_PROFILE } from '@/workbench/protocol';
import { providerName } from '@/workbench/provider-icon';

export interface ProviderTabDef {
  id: string;
  label: string;
}

/**
 * The pages every provider has, in reading order. Codex plugins belong to an
 * account, so a project's Codex pages have none.
 */
export function providerTabs(provider: Provider, where: 'account' | 'project' = 'account'): ProviderTabDef[] {
  return [
    ...pagesFor(provider).map((p) => ({ id: p.id, label: p.label })),
    { id: 'mcp', label: 'MCP servers' },
    ...(provider === 'claude' || where === 'account' ? [{ id: 'plugins', label: 'Plugins' }] : []),
  ];
}

export function ProviderTabs({
  provider,
  tab,
  onOpen,
  children,
  tabs = providerTabs(provider),
}: {
  provider: Provider;
  tab: string;
  onOpen: (tab: string) => void;
  children?: ReactNode;
  /** A narrower set of tabs than the provider's full list. */
  tabs?: ProviderTabDef[];
}) {
  return (
    <Tabs value={tab} onValueChange={onOpen}>
      {/* A phone has no room for four tabs side by side, so there it is one
          full-width picker naming the open page (bw-ocyd.2). */}
      <div className="flex flex-col gap-1 sm:hidden">
        <span className="text-xs font-medium text-t-tertiary">Page</span>
        <Select value={tab} onValueChange={onOpen}>
          <SelectTrigger className="w-full" aria-label="Page" data-testid={`provider-page-${provider}`}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {tabs.map((t) => (
              <SelectItem key={t.id} value={t.id} data-testid={`provider-page-${t.id}`}>
                {t.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <TabsList className="hidden sm:inline-flex sm:h-9 sm:w-auto" data-testid={`provider-tabs-${provider}`}>
        {tabs.map((t) => (
          <TabsTrigger key={t.id} value={t.id} data-testid={`provider-tab-${t.id}`}>
            {t.label}
          </TabsTrigger>
        ))}
      </TabsList>
      <div className="mt-4">{children}</div>
    </Tabs>
  );
}

/**
 * The account-scoped section on the settings screen.
 *
 * `pages` draws the tabs that are not plain settings pages (MCP, extensions,
 * files), given the chosen scope, so those screens live next to their own
 * server commands rather than here.
 */
export function ProviderSection({
  provider,
  account,
  tab,
  onAccount,
  onTab,
  item,
  onItem,
  pages,
}: {
  provider: Provider;
  account: string | null;
  tab: string;
  onAccount: (profileId: string) => void;
  /** Opens a tab, and on it the page of one item, when one is named. */
  onTab: (tab: string, item?: string) => void;
  /** The plugin or server whose page is open on the current tab. */
  item?: string | null;
  onItem?: (item: string | null) => void;
  pages?: (scope: Scope, tab: string) => ReactNode;
}) {
  const { profiles, unread } = useProfiles(provider);
  const scope: Scope = { kind: 'account', profileId: account ?? undefined };
  const known = providerTabs(provider).some((t) => t.id === tab) ? tab : providerTabs(provider)[0].id;
  const isPage = pagesFor(provider).some((p) => p.id === known);
  return (
    <div className="space-y-4" data-testid={`provider-section-${provider}`}>
      <div className="flex flex-col gap-1">
        <span className="text-xs font-medium text-t-tertiary">Account</span>
        {unread ? (
          <ReadFailed what={`Couldn’t load ${providerName(provider)} accounts.`} why={unread} />
        ) : profiles ? (
          <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
            <AccountPicker provider={provider} profiles={profiles} value={account} onChange={onAccount} />
            <CopyToAccounts provider={provider} from={account ?? SYSTEM_PROFILE} profiles={profiles} page={known} />
          </div>
        ) : (
          <span className="text-sm text-t-tertiary">Loading accounts…</span>
        )}
      </div>
      <ProviderTabs provider={provider} tab={known} onOpen={(t) => onTab(t)}>
        {isPage ? (
          <ProviderSettingsPanel provider={provider} scope={scope} page={known} layer="user" />
        ) : known === 'mcp' ? (
          <McpServersPanel provider={provider} scope={scope} item={item} onItem={onItem} onPlugin={(p) => onTab('plugins', p)} />
        ) : known === 'plugins' ? (
          <ExtensionsPanel provider={provider} scope={scope} item={item} onItem={onItem} onServer={(s) => onTab('mcp', s)} />
        ) : (
          pages?.(scope, known)
        )}
      </ProviderTabs>
    </div>
  );
}
