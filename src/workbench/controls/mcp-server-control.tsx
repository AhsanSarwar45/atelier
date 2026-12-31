'use client';

import { projectsOf } from '@/components/settings/connectors/reach';
import { useConnectors } from '@/components/settings/connectors/use-connectors';
import { McpServersPanel } from '@/components/settings/mcp-servers-panel';
import { Spinner } from '@/components/ui/spinner';
import { ConnectorRows } from '@/workbench/controls/connector-control';
import { SYSTEM_PROFILE, type Provider } from '@/workbench/protocol';

/**
 * The MCP server a chat's widget names: a server of the account's own, or the
 * connector that took its place. `account` is the chat's account; a widget
 * from before it was named reads the default one.
 */
export function McpServerControl({ provider, id, account }: { provider: Provider; id: string; account?: string }) {
  const { list, error } = useConnectors();
  if (!list && error === null) return <Spinner label="Loading…" size="sm" />;
  const profileId = account ?? SYSTEM_PROFILE;
  const named = list?.connectors.find((c) => c.id === id) ?? list?.connectors.find((c) => c.agentName === id);
  const connector = named && list && <ConnectorRows connectors={[named]} list={list} />;
  // A connector this account does not have leaves its name to a server of the account's own.
  const here = named && (named.id === id || projectsOf(named.accounts, { provider, profileId }) !== null);
  return here ? connector : <McpServersPanel provider={provider} profileId={profileId} only={id} none={connector || <p className="text-sm text-t-tertiary">Not found</p>} />;
}
