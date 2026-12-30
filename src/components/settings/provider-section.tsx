/**
 * One provider's settings section: the account it is about, then the pages
 * for that account — its defaults, its permissions, its connectors, its
 * plugins. Its files are on the Files tab of Agent guidance.
 *
 * The same pages are drawn inside a project's settings with the project as the
 * scope; there the account picker is the project's own, so this component
 * takes the scope and draws only what changes with it (bw-2t1c.4, .5).
 */
'use client';

import { AccountPicker, useProfiles } from '@/components/settings/account-picker';
import { AccountConnectors } from '@/components/settings/connectors/account-connectors';
import { CopyToAccounts } from '@/components/settings/copy-to-accounts';
import { ExtensionsPanel } from '@/components/settings/extensions-panel';
import { McpServersPanel } from '@/components/settings/mcp-servers-panel';
import { PageTabs } from '@/components/settings/page-tabs';
import { useProviderSchema, type ProviderSchema, type ScopeKind } from '@/components/settings/provider-schema';
import type { Scope } from '@/components/settings/provider-settings-api';
import { ProviderSettingsPanel } from '@/components/settings/provider-settings-panel';
import { PROVIDERS_GROUP, type SettingsPageDef, type SettingsTabDef } from '@/components/settings/settings-map';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { SYSTEM_PROFILE, type Provider } from '@/workbench/protocol';
import { ProviderIcon } from '@/workbench/provider-icon';
import { providersThatCan, useProvider, useProviderName, type ProviderInfo } from '@/workbench/providers';

/** A page of the settings menu for each provider that has something to set there. */
export function providerSections(
  providers: ProviderInfo[],
  schemas: ReadonlyMap<Provider, ProviderSchema>,
  where: ScopeKind = 'account',
): SettingsPageDef[] {
  return providersThatCan(providers, where === 'project' ? 'projectSettings' : 'settings').map((info) => {
    const { provider, name, cliName } = info;
    const schema = schemas.get(provider);
    return {
      id: provider,
      label: name,
      group: PROVIDERS_GROUP,
      words: cliName,
      icon: <ProviderIcon provider={provider} />,
      tabs: schema && providerTabs(info, schema, where),
    };
  });
}

/** What a provider has to set in one scope, in reading order: a tab each. */
export function providerTabs(provider: ProviderInfo | undefined, schema: ProviderSchema, where: ScopeKind = 'account'): SettingsTabDef[] {
  const pages = schema.pages
    .map(({ id, label, groups }) => ({
      id,
      label,
      settings: groups.flatMap((group) =>
        group.settings
          .filter((def) => !def.scopes || def.scopes.includes(where))
          .map((def) => ({ label: def.label, words: `${group.title} ${def.key} ${def.description}` })),
      ),
    }))
    .filter((page) => page.settings.length > 0);
  return [
    // A provider without a settings file for a project has nothing to write its pages to.
    ...(schema.writes[where].length ? pages : []),
    // A project's connectors are on one page for every provider.
    ...(where === 'account' ? [{ id: 'connectors', label: 'Connectors', words: 'mcp servers tools integrations' }] : []),
    ...(provider?.can.plugins === true ? [{ id: 'plugins', label: 'Plugins', words: 'extensions marketplace' }] : []),
  ];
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
  connector,
  onConnector,
}: {
  provider: Provider;
  account: string | null;
  /** The tab the address names. */
  tab: string | null;
  onAccount: (profileId: string) => void;
  /** Opens a tab, and on it the page of one item, when one is named. */
  onTab: (tab: string, item?: string) => void;
  /** The plugin or server whose page is open on the current tab. */
  item?: string | null;
  onItem?: (item: string | null) => void;
  /** The connector whose sheet is open. */
  connector: string | null;
  onConnector: (id: string | null) => void;
}) {
  const info = useProvider(provider);
  const name = useProviderName(provider);
  const { profiles, unread } = useProfiles(provider);
  const { schema, unread: noSchema, retry } = useProviderSchema(provider);
  const scope: Scope = { kind: 'account', profileId: account ?? undefined };
  const profileId = account ?? SYSTEM_PROFILE;
  const tabs = schema ? providerTabs(info, schema) : [];
  const known = (tabs.find((t) => t.id === tab) ?? tabs[0])?.id;
  return (
    <div className="space-y-4" data-testid={`provider-section-${provider}`}>
      <div className="flex flex-col gap-1">
        <span className="text-xs font-medium text-t-tertiary">Account</span>
        {unread ? (
          <ReadFailed what={`Couldn’t load ${name} accounts.`} why={unread} />
        ) : profiles ? (
          <div className="flex flex-col gap-2 sm:flex-row sm:items-center">
            <AccountPicker provider={provider} profiles={profiles} value={account} onChange={onAccount} />
            {schema && <CopyToAccounts provider={provider} schema={schema} from={profileId} profiles={profiles} page={known} />}
          </div>
        ) : (
          <span className="text-sm text-t-tertiary">Loading accounts…</span>
        )}
      </div>
      <SchemaState schema={schema} unread={noSchema} onRetry={retry} />
      {schema && known && (
        <PageTabs kind="provider" name={provider} tab={known} onOpen={(t) => onTab(t)} tabs={tabs}>
          {known === 'connectors' ? (
            <>
              <AccountConnectors account={{ provider, profileId }} connector={connector} onConnector={onConnector} />
              {info?.can.mcp === true && (
                <McpServersPanel
                  key={`${provider} ${profileId}`}
                  provider={provider}
                  profileId={profileId}
                  item={item}
                  onItem={onItem}
                  onPlugin={tabs.some((t) => t.id === 'plugins') ? (p) => onTab('plugins', p) : undefined}
                />
              )}
            </>
          ) : known === 'plugins' ? (
            <ExtensionsPanel provider={provider} scope={scope} item={item} onItem={onItem} onServer={info?.can.mcp === true ? (s) => onTab('connectors', s) : undefined} />
          ) : (
            <ProviderSettingsPanel provider={provider} schema={schema} scope={scope} page={known} layer={schema.writes.account[0].layer} />
          )}
        </PageTabs>
      )}
    </div>
  );
}
