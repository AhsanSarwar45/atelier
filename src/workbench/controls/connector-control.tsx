/**
 * What an agent shows for a service or an MCP server: its connectors, each with
 * the one thing it still needs before the chat has it, or the offer to connect
 * it. All of it is done here, with what the Connectors page does it with.
 */
'use client';

import { useContext, useMemo, useState, type ReactNode } from 'react';

import { Check, CircleUser, Folder, Plug, Plus, Power, RefreshCw, SquareTerminal } from 'lucide-react';

import { useAddConnector } from '@/components/settings/connectors/add-sheet';
import { Tile } from '@/components/settings/connectors/choice-card';
import type { Subject } from '@/components/settings/connectors/connect-sheet';
import { ConnectorSheet } from '@/components/settings/connectors/connector-sheet';
import { draftOf } from '@/components/settings/connectors/custom-form';
import { BuiltIn, ConnectorDot, ConnectorIcon, ConnectorLine, OpenRow, SignInAgain, canSignIn } from '@/components/settings/connectors/parts';
import { readPasted, serviceOf } from '@/components/settings/connectors/pasted';
import { ALL_PROJECTS, isIn, projectsOf, setAccount, setProject } from '@/components/settings/connectors/reach';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { changeConnectors, useConnectors } from '@/components/settings/connectors/use-connectors';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { ChatPlaceContext, type ChatPlace } from '@/workbench/chat-place';
import { connectorName, type Connector, type ConnectorList } from '@/workbench/connectors';
import { providerName, useProviders } from '@/workbench/providers';

/** The connectors a control is about, and what else can be connected for it. */
interface Named {
  connectors: Connector[];
  subject: Subject | null;
}

const lineOf = (server: { url?: string; command?: string; args?: string[] }) => server.url ?? [server.command, ...(server.args ?? [])].join(' ');
const plain = (server: string) => server.trim().replace(/\/$/, '');

/** `id` is a connector's or a service's, or the address or the command of a server. */
export function namedBy(id: string, list: ConnectorList): Named {
  const connector = list.connectors.find((c) => c.id === id);
  if (connector) return { connectors: [connector], subject: null };
  const server = readPasted(id)[0];
  const service = list.services.find((s) => s.id === id) ?? (server && serviceOf(server, list.services));
  if (service) {
    const connectors = list.connectors.filter((c) => c.service === service.id);
    return { connectors, subject: connectors.some((c) => c.builtIn) ? null : { service } };
  }
  if (!server) return { connectors: [], subject: null };
  const same = (c: Connector) => c.service === null && c.server !== null && plain(c.server) === plain(lineOf(server));
  return { connectors: list.connectors.filter(same), subject: { custom: draftOf(server) } };
}

export function ConnectorControl({ id }: { id: string }) {
  const { list, error, reload } = useConnectors();
  const { connectors, subject } = useMemo(() => (list ? namedBy(id, list) : { connectors: [], subject: null }), [id, list]);
  if (!list) return error === null ? <Spinner label="Loading…" size="sm" /> : <ReadFailed what="Couldn’t load the connectors." why={error} onRetry={reload} />;
  return <ConnectorRows connectors={connectors} subject={subject} list={list} />;
}

export function ConnectorRows({ connectors, subject = null, list }: { connectors: Connector[]; subject?: Subject | null; list: ConnectorList }) {
  const [opened, setOpened] = useState<string | null>(null);
  const { add, sheet } = useAddConnector(list, { from: 'app' }, setOpened);
  const { signIn, dialog } = useSignInAgain(list.services);
  const place = useContext(ChatPlaceContext);
  const service = subject && 'service' in subject ? subject.service : null;

  if (connectors.length === 0 && !subject) return <p className="text-sm text-t-tertiary">Not found</p>;
  return (
    <Panel inset="none" className="divide-y divide-border/40 overflow-hidden" data-testid="connector-control">
      {connectors.map((c) => (
        <Row key={c.id} connector={c} list={list} place={place} onOpen={() => setOpened(c.id)} onSignIn={() => signIn(c)} />
      ))}
      {connectors.length === 0 && subject && <Offer subject={subject} onConnect={() => add(subject)} />}
      {connectors.length > 0 && service && (
        <Button variant="ghost" size="sm" className="w-full justify-start rounded-none px-3 text-t-tertiary max-md:min-h-11" aria-label={`Connect another ${service.name}`} onClick={() => add({ service })} data-testid="connector-control-another">
          <Plus /> Connect another
        </Button>
      )}
      <ConnectorSheet id={opened} onClose={() => setOpened(null)} />
      {sheet}
      {dialog}
    </Panel>
  );
}

/** Something that is not connected yet. */
function Offer({ subject, onConnect }: { subject: Subject; onConnect: () => void }) {
  const service = 'service' in subject ? subject.service : null;
  const custom = 'custom' in subject ? subject.custom : null;
  const name = service?.name ?? custom?.name ?? '';
  const line = service?.description ?? (custom && (custom.how === 'address' ? custom.url : `${custom.command} ${custom.args}`));
  return (
    <div className="flex min-h-14 items-center gap-3 px-3 py-2.5" data-testid="connector-control-offer">
      {service ? <ConnectorIcon icon={service.icon} /> : <Tile icon={SquareTerminal} />}
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm font-medium text-t-primary">{name}</p>
        <p className="line-clamp-2 break-words text-xs text-t-muted">{line}</p>
      </div>
      <Button size="sm" className="shrink-0 max-md:min-h-11" aria-label={`Connect ${name}`} onClick={onConnect} data-testid="connector-control-connect">
        <Plug /> Connect
      </Button>
    </div>
  );
}

/** Why the chat does not have it, and the change that gives it to the chat. */
function missing(connector: Connector, list: ConnectorList, place: ChatPlace | null, accountTitle: (account: ChatPlace) => string) {
  if (!place) return null;
  const { id } = connector;
  const { projectId, ...account } = place;
  const failed = 'Couldn’t turn the connector on. Try again.';
  const its = projectsOf(connector.accounts, account);
  if (!its) {
    return {
      Icon: CircleUser,
      text: `Not on ${accountTitle(place)}`,
      turnOn: () => changeConnectors({ type: 'connectors.set-account', id, ...account, projects: ALL_PROJECTS }, failed, (l) => setAccount(l, id, account, ALL_PROJECTS)),
    };
  }
  const project = list.projects.find((p) => p.id === projectId);
  if (!project || isIn(its, project.id)) return null;
  return {
    Icon: Folder,
    text: `Not in ${project.name}`,
    turnOn: () => changeConnectors({ type: 'connectors.set-project', id, projectId: project.id, on: true, ...account }, failed, (l) => setProject(l, id, project.id, true, account)),
  };
}

function Row({ connector, list, place, onOpen, onSignIn }: { connector: Connector; list: ConnectorList; place: ChatPlace | null; onOpen: () => void; onSignIn: () => void }) {
  const [checking, setChecking] = useState(false);
  const providers = useProviders();
  const { id, state } = connector;
  const name = connectorName(connector);
  const lacks = missing(connector, list, place, (account) => {
    const known = list.accounts.find((a) => a.provider === account.provider && a.profileId === account.profileId);
    return [providerName(providers, account.provider), known?.name].filter(Boolean).join(' · ');
  });

  const check = async () => {
    setChecking(true);
    await changeConnectors({ type: 'connectors.refresh', id }, 'Couldn’t check the connector. Try again.');
    setChecking(false);
  };

  let action: ReactNode;
  if (state === 'signedOut' && canSignIn(connector)) action = <SignInAgain name={name} onClick={onSignIn} />;
  else if (state !== 'connected') {
    action = (
      <Button variant="outline" size="sm" className="relative shrink-0 max-md:min-h-11" loading={checking} aria-label={`Check ${name} again`} onClick={() => void check()} data-testid={`connector-control-check-${id}`}>
        {!checking && <RefreshCw />} Check again
      </Button>
    );
  } else if (lacks) {
    action = (
      <Button size="sm" className="relative shrink-0 max-md:min-h-11" aria-label={`Turn on ${name}`} onClick={() => void lacks.turnOn()} data-testid={`connector-control-on-${id}`}>
        <Power /> Turn on
      </Button>
    );
  } else {
    action = (
      <span className="flex shrink-0 items-center gap-1.5 text-sm text-t-tertiary" data-testid={`connector-control-ready-${id}`}>
        <Check className="size-4 text-success" aria-hidden="true" />
        <span className="max-md:sr-only">Connected</span>
      </span>
    );
  }

  return (
    <OpenRow label={`Open ${name}`} onOpen={onOpen} action={action} data-testid={`connector-control-${id}`}>
      <ConnectorIcon icon={connector.icon} />
      <div className="min-w-0 flex-1">
        <p className="flex min-w-0 items-center gap-2">
          <span className="truncate text-sm font-medium text-t-primary">{name}</span>
          {state !== 'connected' && <ConnectorDot state={state} className="max-md:hidden" />}
          {connector.builtIn && <BuiltIn />}
        </p>
        {lacks && state === 'connected' ? (
          <p className="flex min-w-0 items-center gap-1 text-xs text-t-muted">
            <lacks.Icon className="size-3 shrink-0" aria-hidden="true" />
            <span className="truncate">{lacks.text}</span>
          </p>
        ) : (
          <ConnectorLine connector={connector} className="text-xs" />
        )}
      </div>
    </OpenRow>
  );
}
