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
import { useProviderSchema, type ProviderSchema, type ScopeKind } from '@/components/settings/provider-schema';
import type { Scope } from '@/components/settings/provider-settings-api';
import { ProviderSettingsPanel } from '@/components/settings/provider-settings-panel';
import type { SettingsSectionDef } from '@/components/settings/settings-screen';
import { ReadFailed } from '@/components/ui/read-failed';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Spinner } from '@/components/ui/spinner';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { SYSTEM_PROFILE, type Provider } from '@/workbench/protocol';
import { ProviderIcon } from '@/workbench/provider-icon';
import { providersThatCan, useProvider, useProviderName, type ProviderInfo } from '@/workbench/providers';

export interface ProviderTabDef {
  id: string;
  label: string;
}

/** A section of a settings screen for each provider whose settings Atelier can show. */
export function providerSections(providers: ProviderInfo[], hint: string): SettingsSectionDef[] {
  return providersThatCan(providers, 'settings').map(({ provider, name, cliName, settingsName }) => ({
    id: provider,
    label: settingsName ?? cliName ?? name,
    hint,
    icon: <ProviderIcon provider={provider} />,
  }));
}

/** What a provider has to set in one scope, in reading order: a tab each. */
export function providerTabs(provider: ProviderInfo | undefined, schema: ProviderSchema, where: ScopeKind = 'account'): ProviderTabDef[] {
  return [
    // A provider without a settings file for a project has nothing to write its pages to.
    ...(schema.writes[where].length ? schema.pages.map((p) => ({ id: p.id, label: p.label })) : []),
    ...(provider?.can.mcp === true ? [{ id: 'mcp', label: 'MCP servers' }] : []),
    ...(provider?.can.plugins === true ? [{ id: 'plugins', label: 'Plugins' }] : []),
  ];
}

export function ProviderTabs({
  provider,
  tab,
  onOpen,
  children,
  tabs,
}: {
  provider: Provider;
  tab: string;
  onOpen: (tab: string) => void;
  children?: ReactNode;
  tabs: ProviderTabDef[];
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

/** What stands in place of a provider's pages until its adapter has said what they are. */
export function SchemaState({ schema, unread, onRetry }: { schema: ProviderSchema | null; unread: string | null; onRetry: () => void }) {
  if (schema) return null;
  if (unread) return <ReadFailed what="Couldn’t load settings." why={unread} onRetry={onRetry} />;
  return (
    <p className="flex items-center gap-2 p-3 text-sm text-t-tertiary">
      <Spinner /> Loading…
    </p>
  );
}

/** The account-scoped section on the settings screen. */
export function ProviderSection({
  provider,
  account,
  tab,
  onAccount,
  onTab,
  item,
  onItem,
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
}) {
  const info = useProvider(provider);
  const name = useProviderName(provider);
  const { profiles, unread } = useProfiles(provider);
  const { schema, unread: noSchema, retry } = useProviderSchema(provider);
  const scope: Scope = { kind: 'account', profileId: account ?? undefined };
  const tabs = schema ? providerTabs(info, schema) : [];
  const known = tabs.some((t) => t.id === tab) ? tab : tabs[0]?.id;
  return (
    <div className="space-y-4" data-testid={`provider-section-${provider}`}>
      <div className="flex flex-col gap-1">
        <span className="text-xs font-medium text-t-tertiary">Account</span>
        {unread ? (
          <ReadFailed what={`Couldn’t load ${name} accounts.`} why={unread} />
        ) : profiles ? (
          <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
            <AccountPicker provider={provider} profiles={profiles} value={account} onChange={onAccount} />
            {schema && <CopyToAccounts provider={provider} schema={schema} from={account ?? SYSTEM_PROFILE} profiles={profiles} page={known} />}
          </div>
        ) : (
          <span className="text-sm text-t-tertiary">Loading accounts…</span>
        )}
      </div>
      <SchemaState schema={schema} unread={noSchema} onRetry={retry} />
      {schema && known && (
        <ProviderTabs provider={provider} tab={known} onOpen={(t) => onTab(t)} tabs={tabs}>
          {known === 'mcp' ? (
            <McpServersPanel provider={provider} scope={scope} item={item} onItem={onItem} onPlugin={tabs.some((t) => t.id === 'plugins') ? (p) => onTab('plugins', p) : undefined} />
          ) : known === 'plugins' ? (
            <ExtensionsPanel provider={provider} scope={scope} item={item} onItem={onItem} onServer={tabs.some((t) => t.id === 'mcp') ? (s) => onTab('mcp', s) : undefined} />
          ) : (
            <ProviderSettingsPanel provider={provider} schema={schema} scope={scope} page={known} layer={schema.writes.account[0].layer} />
          )}
        </ProviderTabs>
      )}
    </div>
  );
}
