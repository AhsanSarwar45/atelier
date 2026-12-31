/**
 * Settings › Connectors: every service and MCP server Atelier is connected to,
 * with who has it. A row opens the sheet it is changed in.
 */
'use client';

import { useState } from 'react';

import { Download, Plug, Plus } from 'lucide-react';

import { useAddConnector } from '@/components/settings/connectors/add-sheet';
import { ConnectorSheet } from '@/components/settings/connectors/connector-sheet';
import { ImportSheet } from '@/components/settings/connectors/import-sheet';
import { AccessMark, BuiltIn, ConnectorDot, ConnectorIcon, ConnectorLine, OpenRow, ReachChips, SignInAgain, canSignIn } from '@/components/settings/connectors/parts';
import { groupByService, reachSummary, type ConnectorGroup } from '@/components/settings/connectors/reach';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { useConnectors } from '@/components/settings/connectors/use-connectors';
import { PageActions } from '@/components/settings/page-actions';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { Panel } from '@/components/ui/panel';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { usePhoneScreen } from '@/lib/screen-width';
import { connectorName, type Connector, type ConnectorList } from '@/workbench/connectors';

/** `connector` is the one whose sheet is open, as the address names it. */
export function ConnectorsPage({ connector, onConnector }: { connector: string | null; onConnector: (id: string | null) => void }) {
  const { list, error, reload } = useConnectors();
  const { add, sheet } = useAddConnector(list, { from: 'app' }, onConnector);
  const { signIn, dialog } = useSignInAgain(list?.services ?? []);
  const [importing, setImporting] = useState(false);
  const phone = usePhoneScreen();

  const addButton = (
    <Button disabled={!list} onClick={() => add()} data-testid="connector-add-button">
      <Plus /> Add connector
    </Button>
  );

  return (
    <div data-testid="connectors-page">
      <PageActions>
        {list && list.importable > 0 && (
          <Button variant="outline" onClick={() => setImporting(true)} data-testid="connector-import-button">
            <Download /> Import {list.importable}
          </Button>
        )}
        {list?.connectors.length !== 0 && addButton}
      </PageActions>
      {list ? (
        list.connectors.length === 0 ? (
          <EmptyState icon={<Plug />} title="Services and tools your agents can use">
            {addButton}
          </EmptyState>
        ) : phone ? (
          // One plain list: each row says its service, so a heading over it would say it twice.
          <Panel inset="none" className="divide-y divide-border/40 overflow-hidden">
            {list.connectors.map((c) => (
              <ConnectorRow key={c.id} alone connector={c} list={list} onOpen={onConnector} onSignIn={signIn} />
            ))}
          </Panel>
        ) : (
          <div className="space-y-4">
            {groupByService(list.connectors).map((group) => {
              const service = list.services.find((s) => s.id === group.service);
              const builtIn = group.connectors.every((c) => c.builtIn);
              return (
                <Panel key={group.key} asChild inset="none" className="divide-y divide-border/40 overflow-hidden">
                  <section aria-label={group.name} data-testid={`connector-group-${group.key}`}>
                    {service && !builtIn ? (
                      <>
                        <GroupHeading group={group} onAnother={() => add({ service })} />
                        {group.connectors.map((c) => (
                          <ConnectorRow key={c.id} connector={c} list={list} onOpen={onConnector} onSignIn={signIn} />
                        ))}
                      </>
                    ) : (
                      group.connectors.map((c) => <ConnectorRow key={c.id} alone connector={c} list={list} onOpen={onConnector} onSignIn={signIn} />)
                    )}
                  </section>
                </Panel>
              );
            })}
          </div>
        )
      ) : error !== null ? (
        <ReadFailed what="Couldn’t load the connectors." why={error} onRetry={reload} />
      ) : (
        <Spinner label="Loading…" className="mx-auto my-12" />
      )}
      <ConnectorSheet id={connector} onClose={() => onConnector(null)} />
      {list && <ImportSheet open={importing} list={list} onClose={() => setImporting(false)} />}
      {sheet}
      {dialog}
    </div>
  );
}

function GroupHeading({ group, onAnother }: { group: ConnectorGroup; onAnother: () => void }) {
  return (
    <div className="flex items-center gap-3 px-3 py-2">
      <ConnectorIcon icon={group.icon} />
      <h3 className="min-w-0 flex-1 truncate text-sm font-semibold text-t-primary">{group.name}</h3>
      <Button variant="ghost" size="sm" className="shrink-0 text-t-tertiary max-md:min-h-11" aria-label={`Connect another ${group.name}`} onClick={onAnother} data-testid={`connector-another-${group.key}`}>
        <Plus /> Connect another
      </Button>
    </div>
  );
}

/** One sign-in. `alone` for one with no heading above it, which carries its own icon and name. */
function ConnectorRow({
  connector,
  alone = false,
  list,
  onOpen,
  onSignIn,
}: {
  connector: Connector;
  alone?: boolean;
  list: ConnectorList;
  onOpen: (id: string) => void;
  onSignIn: (connector: Connector) => void;
}) {
  const { id, label, address, state, access } = connector;
  const name = connectorName(connector);
  const title = alone ? name : label ?? address ?? connector.name;
  const reach = reachSummary(connector.accounts, list.accounts, list.projects);
  return (
    <OpenRow
      label={`Open ${name}`}
      onOpen={() => onOpen(id)}
      action={state === 'signedOut' && canSignIn(connector) ? <SignInAgain name={name} onClick={() => onSignIn(connector)} /> : undefined}
      data-testid={`connector-${id}`}
    >
      {alone ? <ConnectorIcon icon={connector.icon} /> : <ConnectorDot state={state} />}
      <div className="min-w-0 flex-1">
        <p className="flex min-w-0 items-center gap-2">
          <span className="truncate text-sm font-medium text-t-primary">{title}</span>
          {alone && state !== 'connected' && <ConnectorDot state={state} className="hidden row-wide:flex" />}
          {connector.builtIn && <BuiltIn />}
        </p>
        <ConnectorLine connector={title === address ? { ...connector, address: null } : connector} reach={reach} className="text-xs max-md:line-clamp-1" />
      </div>
      <div className="hidden min-w-0 max-w-[50%] flex-wrap items-center justify-end gap-1.5 row-wide:flex">
        <ReachChips connector={connector} accounts={list.accounts} projects={list.projects} />
      </div>
      {/* After the button that signs in again, so the column stays straight. */}
      {access && <AccessMark access={access} className="order-1 hidden w-32 row-wide:flex" />}
    </OpenRow>
  );
}
