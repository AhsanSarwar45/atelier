/**
 * The page of a server of an account's own: what it is for, how it runs,
 * whether it is signed in, where its source lives and its README
 * (bw-moh1k.2).
 */
'use client';

import { useEffect, useState, type ReactNode } from 'react';

import { ItemPage, Link, type Fact } from '@/components/settings/item-page';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import type { McpDetail, McpServer } from '@/workbench/protocol';
import { sendCommand } from '@/workbench/use-session';

/** What a page says about a server. */
export interface McpInfo {
  name: string;
  title?: string;
  description?: string;
  icon?: string;
  repository?: string;
  transport: string;
  /** The command line, or the address it is reached at. */
  runs?: string;
  /** Where it comes from: Account, Project, or the plugin it is bundled with. */
  from?: ReactNode;
  /** The plugin it comes with, which the page links to. */
  plugin?: string;
  auth?: McpServer['auth'];
  approval?: McpServer['approval'];
  /** Whether chats have it, where its switch does not say. */
  standing?: Fact;
  /** The names of the variables it is given; never their values. */
  variables?: { name: string; description?: string }[];
}

export function infoOfServer(s: McpServer): McpInfo {
  const vars = Object.keys(s.env ?? {}).map((n) => ({ name: n }));
  return {
    name: s.name,
    title: s.title,
    description: s.description,
    icon: s.icon,
    repository: s.repository,
    transport: s.transport,
    runs: s.via ? undefined : s.command ? [s.command, ...(s.args ?? [])].join(' ') : s.url,
    from: s.from,
    plugin: s.plugin,
    auth: s.auth,
    approval: s.approval,
    variables: vars,
  };
}

export const AUTH: Record<NonNullable<McpServer['auth']>, string> = {
  signedIn: 'Signed in',
  notSignedIn: 'Not signed in',
  expired: 'Sign-in expired',
};

/** Whether a remote server is signed in, as a badge. Nothing for a server without a sign-in. */
export function McpAuthBadge({ server }: { server: Pick<McpServer, 'id' | 'auth' | 'notLoaded'> }) {
  if (!server.auth || server.notLoaded) return null;
  return (
    <Badge variant={server.auth === 'signedIn' ? 'success' : 'warning'} size="sm" data-testid={`mcp-auth-${server.id}`}>
      {AUTH[server.auth]}
    </Badge>
  );
}

/** A server's README, read out of its repository. Null while it is read. */
export function useMcpDetail(repository: string | null | undefined): McpDetail | null {
  const [detail, setDetail] = useState<McpDetail | null>(null);
  useEffect(() => {
    let live = true;
    setDetail(null);
    if (!repository) return;
    sendCommand<McpDetail>({ type: 'mcp.detail', repository })
      .then((d) => live && setDetail(d))
      .catch((e: unknown) => live && setDetail({ unread: e instanceof Error ? e.message : String(e) }));
    return () => {
      live = false;
    };
  }, [repository]);
  return detail;
}

export function McpPage({
  info,
  actions,
  onPlugin,
  children,
}: {
  info: McpInfo;
  actions?: ReactNode;
  children?: ReactNode;
  /** Opens the plugin this server comes with. */
  onPlugin?: (plugin: string) => void;
}) {
  const repository = info.repository;
  const detail = useMcpDetail(repository);

  const facts: Fact[] = [
    { label: 'Name', value: <span className="font-mono text-xs">{info.name}</span> },
    { label: 'From', value: info.from },
    {
      label: 'Plugin',
      value:
        info.plugin &&
        (onPlugin ? (
          <Button mode="link" size="inherit" className="text-info underline-offset-4 hover:underline" onClick={() => onPlugin(info.plugin!)} data-testid="mcp-page-plugin">
            {info.plugin.split('@')[0]}
          </Button>
        ) : (
          info.plugin.split('@')[0]
        )),
    },
    { label: 'Transport', value: info.transport },
    { label: 'Runs', value: info.runs && <code className="break-all font-mono text-xs">{info.runs}</code> },
    { label: 'Sign-in', value: info.auth && AUTH[info.auth] },
    ...(info.standing ? [info.standing] : []),
    { label: 'Source', value: repository && <Link href={repository} /> },
  ];

  return (
    <ItemPage
      kind="server"
      icon={info.icon}
      title={info.title || info.name}
      badges={
        <>
          <Badge variant="outline" size="sm">
            {info.transport === 'stdio' ? 'Local' : 'Remote'}
          </Badge>
          {info.auth && (
            <Badge variant={info.auth === 'signedIn' ? 'success' : 'warning'} size="sm">
              {AUTH[info.auth]}
            </Badge>
          )}
          {info.approval === 'pending' && (
            <Badge variant="warning" size="sm">
              Not yet approved
            </Badge>
          )}
        </>
      }
      actions={actions}
      description={info.description}
      readme={detail?.readme}
      readmeLoading={!!repository && !detail}
      facts={facts}
      groups={info.variables && info.variables.length > 0 ? [{ label: 'Variables', parts: info.variables }] : []}
      wide={false}
      testId="mcp-page"
    >
      {children}
    </ItemPage>
  );
}
