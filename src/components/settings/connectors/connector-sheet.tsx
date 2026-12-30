/**
 * One connector: the accounts and projects that have it, what it may do, its
 * tools, and signing out of it. The app page, an account's tab, a project's
 * page and a link in a chat all open this one sheet. Every change applies at
 * once.
 */
'use client';

import { useCallback, useEffect, useRef, useState } from 'react';

import { LogOut, Pencil, RefreshCw, Trash2, Unplug, Wrench } from 'lucide-react';

import { AccessControl, SheetHeading } from '@/components/settings/connectors/access-control';
import { AccountChip, BuiltIn, ConnectorDot, ConnectorLine, SignInAgain, canSignIn } from '@/components/settings/connectors/parts';
import { accountKey, changeConnector, projectsOf, setAccount } from '@/components/settings/connectors/reach';
import { ReachEditor } from '@/components/settings/connectors/reach-editor';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { changeConnectors, signOut, useConnectors } from '@/components/settings/connectors/use-connectors';
import { ItemDialog, ItemPage, Link } from '@/components/settings/item-page';
import { useMcpDetail } from '@/components/settings/mcp-page';
import { Button } from '@/components/ui/button';
import { ConfirmDialog } from '@/components/ui/confirm-dialog';
import { EmptyState } from '@/components/ui/empty-state';
import { Input } from '@/components/ui/input';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { connectorName, type Connector, type ConnectorAccess, type ConnectorDetail, type ConnectorList, type ConnectorTool } from '@/workbench/connectors';
import { sendCommand } from '@/workbench/use-session';

const TOOLS_SHOWN = 8;

/** The sheet of the connector `id` names, or nothing without one. */
export function ConnectorSheet({ id, onClose }: { id: string | null; onClose: () => void }) {
  const { list, error, reload } = useConnectors();
  // What it shows stays there while it closes.
  const [last, setLast] = useState(id);
  if (id !== null && id !== last) setLast(id);
  const connector = list?.connectors.find((c) => c.id === last);
  return (
    <ItemDialog open={id !== null} onClose={onClose} title={connector ? connectorName(connector) : 'Connector'} testId="connector-dialog">
      {list && connector ? (
        <Page key={connector.id} connector={connector} list={list} onClose={onClose} />
      ) : list ? (
        <EmptyState icon={<Unplug />} title="Connector not found" />
      ) : error ? (
        <ReadFailed what="Couldn’t load the connector." why={error} onRetry={reload} className="mr-8" />
      ) : (
        <Spinner label="Loading…" className="mx-auto my-12" />
      )}
    </ItemDialog>
  );
}

function Page({ connector, list, onClose }: { connector: Connector; list: ConnectorList; onClose: () => void }) {
  const { id, access } = connector;
  const name = connectorName(connector);
  const { detail, readDetail } = useDetail(id);
  const readme = useMcpDetail(detail?.repository);
  const { signIn, dialog } = useSignInAgain(list.services, readDetail);
  const [checking, setChecking] = useState(false);

  const setAccess = (next: ConnectorAccess) =>
    void changeConnectors({ type: 'connectors.set-access', id, access: next }, 'Couldn’t change the access. Try again.', (l) => changeConnector(l, id, (c) => ({ ...c, access: next }))).then(readDetail);
  const checkAgain = async () => {
    setChecking(true);
    await changeConnectors({ type: 'connectors.refresh', id }, 'Couldn’t check the connector. Try again.');
    readDetail();
    setChecking(false);
  };

  const nothingAllowed = access === 'read' && detail !== null && detail.tools.length > 0 && detail.tools.every((tool) => !tool.reads);

  return (
    <ItemPage
      kind="server"
      icon={connector.icon ?? undefined}
      title={name}
      beside={!connector.builtIn && <Rename connector={connector} />}
      byline={
        <span className="flex min-w-0 items-center gap-2">
          <ConnectorDot state={connector.state} />
          <ConnectorLine connector={connector} className="min-w-0" />
        </span>
      }
      badges={connector.builtIn && <BuiltIn />}
      actions={
        connector.state === 'signedOut' ? (
          <SignInAgain name={name} onClick={() => signIn(connector)} />
        ) : connector.state === 'failed' ? (
          <Button variant="outline" size="sm" loading={checking} onClick={() => void checkAgain()} data-testid="connector-check">
            {!checking && <RefreshCw />} Check again
          </Button>
        ) : undefined
      }
      facts={[
        { label: 'Name', value: <span className="font-mono text-xs">{connector.agentName}</span> },
        { label: 'Address', value: detail?.url && <code className="break-all font-mono text-xs">{detail.url}</code> },
        { label: 'Command', value: detail?.command && <code className="break-all font-mono text-xs">{[detail.command, ...detail.args].join(' ')}</code> },
        { label: 'Source', value: detail?.repository && <Link href={detail.repository} /> },
      ]}
      readme={readme?.readme}
      readmeLoading={!!detail?.repository && !readme}
      wide={false}
      testId="connector-page"
    >
      <div className="space-y-6">
        <ReachEditor
          reach={connector.accounts}
          newAccounts={connector.newAccounts}
          accounts={list.accounts}
          projects={list.projects}
          onAccount={(account, projects) =>
            void changeConnectors(
              { type: 'connectors.set-account', id, provider: account.provider, profileId: account.profileId, projects },
              'Couldn’t change the accounts. Try again.',
              (l) => setAccount(l, id, account, projects),
            )
          }
          onNewAccounts={(on) =>
            void changeConnectors({ type: 'connectors.set-new-accounts', id, on }, 'Couldn’t change the accounts. Try again.', (l) => changeConnector(l, id, (c) => ({ ...c, newAccounts: on })))
          }
        />
        {access && <AccessControl value={access} onChange={setAccess} note={nothingAllowed ? 'None of its tools are marked as read-only.' : null} />}
        <Leave connector={connector} list={list} onClose={onClose} />
        <Tools tools={detail?.tools ?? null} read={detail?.toolsAt != null} access={access} checking={checking} onCheck={connector.state === 'signedOut' ? undefined : () => void checkAgain()} />
      </div>
      {dialog}
    </ItemPage>
  );
}

/** What only the sheet shows. It is read again after a change to what agents may call. */
function useDetail(id: string) {
  const [detail, setDetail] = useState<ConnectorDetail | null>(null);
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    let live = true;
    sendCommand<ConnectorDetail>({ type: 'connectors.detail', id })
      .then((d) => live && setDetail(d))
      // The sheet works without it. What was read before stays.
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [id, asked]);
  const readDetail = useCallback(() => setAsked((n) => n + 1), []);
  return { detail, readDetail };
}

/** Which sign-in it is: the "Acme" of "Slack · Acme". */
function Rename({ connector }: { connector: Connector }) {
  const [draft, setDraft] = useState<string | null>(null);
  /** A field that goes away can still say that it lost the focus. */
  const over = useRef(false);
  const label = connector.label ?? '';
  const edit = () => {
    over.current = false;
    setDraft(label);
  };
  const close = () => {
    over.current = true;
    setDraft(null);
  };
  const save = () => {
    if (over.current) return;
    const next = draft?.trim() ?? label;
    close();
    if (next === label) return;
    void changeConnectors({ type: 'connectors.rename', id: connector.id, label: next }, 'Couldn’t rename the connector. Try again.', (l) =>
      changeConnector(l, connector.id, (c) => ({ ...c, label: next || null })),
    );
  };
  if (draft === null) {
    return (
      <Tooltip label="Rename">
        <Button variant="dim" mode="icon" size="sm" aria-label={`Rename ${connectorName(connector)}`} onClick={edit} data-testid="connector-rename">
          <Pencil />
        </Button>
      </Tooltip>
    );
  }
  return (
    <Input
      autoFocus
      size="sm"
      value={draft}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={save}
      onKeyDown={(e) => {
        if (e.key === 'Enter') save();
        if (e.key === 'Escape') close();
      }}
      data-own-escape
      aria-label="Name of this sign-in"
      placeholder="Name"
      className="ml-1 w-36"
      data-testid="connector-label"
    />
  );
}

/** Signing out, and taking the connector away from every account. */
function Leave({ connector, list, onClose }: { connector: Connector; list: ConnectorList; onClose: () => void }) {
  const name = connectorName(connector);
  const { id } = connector;
  const signsOut = canSignIn(connector) && connector.state !== 'signedOut';
  if (connector.builtIn && !signsOut) return null;
  const losing = list.accounts.filter((account) => projectsOf(connector.accounts, account));

  const disconnect = () => {
    onClose();
    void changeConnectors({ type: 'connectors.disconnect', id }, `Couldn’t disconnect ${name}. Try again.`, (l) => ({ ...l, connectors: l.connectors.filter((c) => c.id !== id) }));
  };

  return (
    <div className="flex flex-wrap gap-2">
      {signsOut && (
        <Button variant="outline" onClick={() => void signOut(connector)} data-testid="connector-sign-out">
          <LogOut /> Sign out
        </Button>
      )}
      {!connector.builtIn && (
        <ConfirmDialog
          trigger={
            <Button variant="outline" className="text-danger hover:text-danger" data-testid="connector-disconnect">
              <Trash2 className="text-danger" /> Disconnect
            </Button>
          }
          title={`Disconnect ${name}?`}
          description={losing.length > 0 ? 'These accounts lose it:' : 'No account uses it.'}
          action="Disconnect"
          onConfirm={disconnect}
          testIds={{ dialog: 'connector-disconnect-confirm', action: 'connector-disconnect-yes' }}
        >
          {losing.length > 0 && (
            <div className="flex flex-wrap gap-1.5">
              {losing.map((account) => (
                <AccountChip key={accountKey(account)} account={account} />
              ))}
            </div>
          )}
        </ConfirmDialog>
      )}
    </div>
  );
}

function Tools({ tools, read, access, checking, onCheck }: { tools: ConnectorTool[] | null; read: boolean; access: ConnectorAccess | null; checking: boolean; onCheck?: () => void }) {
  const [all, setAll] = useState(false);
  if (!tools) return null;
  // Never read: there is nothing to say about its tools yet.
  if (tools.length === 0 && !read) return null;
  const shown = all ? tools : tools.slice(0, TOOLS_SHOWN);
  return (
    <section className="space-y-2" data-testid="connector-tools">
      <div className="flex min-h-8 items-center gap-2">
        <SheetHeading icon={Wrench}>Tools</SheetHeading>
        <span className="text-sm text-t-muted">{tools.length}</span>
        {onCheck && (
          <Tooltip label="Read the tools again">
            <Button variant="dim" mode="icon" size="sm" aria-label="Read the tools again" loading={checking} onClick={onCheck}>
              {!checking && <RefreshCw />}
            </Button>
          </Tooltip>
        )}
      </div>
      {tools.length === 0 ? (
        <p className="text-sm text-t-muted">No tools</p>
      ) : (
        <ul className="divide-y divide-border/40 rounded-md border border-border/60">
          {shown.map((tool) => (
            <Tool key={tool.name} tool={tool} allowed={access === 'read' ? tool.reads : tool.allowed} />
          ))}
        </ul>
      )}
      {tools.length > TOOLS_SHOWN && (
        <Button variant="ghost" size="sm" onClick={() => setAll((now) => !now)}>
          {all ? 'Show fewer' : `Show all ${tools.length}`}
        </Button>
      )}
    </section>
  );
}

function Tool({ tool, allowed }: { tool: ConnectorTool; allowed: boolean }) {
  return (
    <li className={cn('flex items-center gap-3 px-3 py-2', !allowed && 'opacity-50')} data-allowed={allowed}>
      <div className="min-w-0 flex-1">
        <p className="truncate text-sm text-t-primary" title={tool.name}>
          {tool.title ?? tool.name}
          {!allowed && <span className="sr-only"> (off)</span>}
        </p>
        {tool.description && <p className="line-clamp-1 text-xs text-t-muted">{tool.description}</p>}
      </div>
      {!tool.reads && (
        <Tooltip label="Makes changes">
          <span className="flex shrink-0 text-t-muted" data-testid="connector-tool-writes">
            <Pencil className="size-3.5" aria-hidden="true" />
            <span className="sr-only">Makes changes</span>
          </span>
        </Tooltip>
      )}
    </li>
  );
}
