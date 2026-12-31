'use client';

import { projectsOf } from '@/components/settings/connectors/reach';
import { RepositoryServers } from '@/components/settings/connectors/repository-servers';
import { useConnectors } from '@/components/settings/connectors/use-connectors';
import { McpServersPanel } from '@/components/settings/mcp-servers-panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { useProject } from '@/hooks/use-project';
import { ConnectorRows } from '@/workbench/controls/connector-control';
import { SYSTEM_PROFILE, type Provider } from '@/workbench/protocol';

/**
 * The MCP server a chat's widget names: a server of the account's own, or the
 * connector that stands for it. `account` is the chat's account; a widget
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
  if (here) return connector;
  const instead = (by: string | null) => {
    const found = list?.connectors.find((c) => c.id === by);
    return found && list ? <ConnectorRows connectors={[found]} list={list} /> : connector || <p className="text-sm text-t-tertiary">Not found</p>;
  };
  return <McpServersPanel provider={provider} profileId={profileId} only={id} none={instead} />;
}

/** A server of a project's own files, or one of the account that is off there. */
export function ProjectServerControl({ provider, project: projectId, id, account }: { provider: Provider; project: string; id: string; account?: string }) {
  const { project, error, refetch } = useProject(projectId, { aside: true });
  if (error) return <ReadFailed what="Couldn’t load the project." why={error.message} onRetry={() => void refetch()} />;
  if (!project) return <Spinner label="Loading…" size="sm" />;
  return <RepositoryServers projectId={project.id} place={project.name} folder={project.localPath || project.path} only={{ provider, id, profileId: account }} />;
}
