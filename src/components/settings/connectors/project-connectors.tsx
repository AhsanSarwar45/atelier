/**
 * A project's Connectors page: which of the shared connectors its chats have,
 * for the whole project or account by account, and the servers its repository
 * brings.
 */
'use client';

import { Fragment, useState } from 'react';

import { ChevronRight, Plug, Plus, Settings2 } from 'lucide-react';

import { useAddConnector } from '@/components/settings/connectors/add-sheet';
import { ConnectorSheet } from '@/components/settings/connectors/connector-sheet';
import { AccountChip, AccountName, AllAccountsChip, RowSwitch, SwitchRow, useAccountName } from '@/components/settings/connectors/parts';
import { accountKey, counted, isIn, projectsOf, reachesProject, setProject } from '@/components/settings/connectors/reach';
import { RepositoryServers } from '@/components/settings/connectors/repository-servers';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { changeConnectors, useConnectors } from '@/components/settings/connectors/use-connectors';
import { PageActions } from '@/components/settings/page-actions';
import { SettingsGroup } from '@/components/settings/section';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { connectorName, type Connector, type ConnectorAccount, type ConnectorList } from '@/workbench/connectors';

export function ProjectConnectors({
  projectId,
  projectName,
  folder,
  item,
  onItem,
  connector,
  onConnector,
}: {
  projectId: string;
  projectName: string;
  folder: string;
  /** The server of the repository whose page is open. */
  item?: string | null;
  onItem?: (item: string | null) => void;
  /** The connector whose sheet is open. */
  connector: string | null;
  onConnector: (id: string | null) => void;
}) {
  const { list, error, reload } = useConnectors();
  const { add, sheet } = useAddConnector(list, { from: 'project', projectId }, onConnector);
  const { signIn, dialog } = useSignInAgain(list?.services ?? []);
  const [expanded, setExpanded] = useState<string | null>(null);

  const change = (c: Connector, on: boolean, account?: ConnectorAccount) =>
    void changeConnectors(
      { type: 'connectors.set-project', id: c.id, projectId, on, ...(account && { provider: account.provider, profileId: account.profileId }) },
      'Couldn’t change the connector. Try again.',
      (l) => setProject(l, c.id, projectId, on, account),
    );

  const addButton = (
    <Button disabled={!list} onClick={() => add()} data-testid="connector-add-button">
      <Plus /> Add connector
    </Button>
  );

  return (
    <div data-testid="project-connectors">
      {list?.connectors.length !== 0 && <PageActions>{addButton}</PageActions>}
      {!list ? (
        error !== null ? (
          <ReadFailed what="Couldn’t load the connectors." why={error} onRetry={reload} className="mb-8" />
        ) : (
          <Spinner label="Loading…" className="mx-auto my-12" />
        )
      ) : list.connectors.length === 0 ? (
        <EmptyState icon={<Plug />} title="Services and tools your agents can use">
          {addButton}
        </EmptyState>
      ) : (
        <SettingsGroup>
          {list.connectors.map((c) => {
            const having = list.accounts.filter((account) => isIn(projectsOf(c.accounts, account), projectId));
            const everyAccount = having.length === list.accounts.length;
            return (
              <Fragment key={c.id}>
                <SwitchRow
                  connector={c}
                  place={projectName}
                  on={reachesProject(c, projectId, list.accounts)}
                  onSwitch={(on) => change(c, on)}
                  chips={having.length > 0 && (everyAccount ? <AllAccountsChip /> : having.map((account) => <AccountChip key={accountKey(account)} account={account} />))}
                  reach={having.length > 0 && !everyAccount ? counted(having.length, 'account') : null}
                  onSignIn={() => signIn(c)}
                  expanded={expanded === c.id}
                  onOpen={() => setExpanded((was) => (was === c.id ? null : c.id))}
                />
                {expanded === c.id && <EachAccount connector={c} projectId={projectId} projectName={projectName} list={list} onChange={(account, on) => change(c, on, account)} onOpen={() => onConnector(c.id)} />}
              </Fragment>
            );
          })}
        </SettingsGroup>
      )}
      <RepositoryServers projectId={projectId} place={projectName} folder={folder} item={item} onItem={onItem} />
      <ConnectorSheet id={connector} onClose={() => onConnector(null)} />
      {sheet}
      {dialog}
    </div>
  );
}

function EachAccount({
  connector,
  projectId,
  projectName,
  list,
  onChange,
  onOpen,
}: {
  connector: Connector;
  projectId: string;
  projectName: string;
  list: ConnectorList;
  onChange: (account: ConnectorAccount, on: boolean) => void;
  onOpen: () => void;
}) {
  const nameOf = useAccountName();
  const name = connectorName(connector);
  return (
    <div className="divide-y divide-border/40 bg-surface-inset/40" role="group" aria-label={`Accounts with ${name}`} data-testid={`connector-accounts-${connector.id}`}>
      {list.accounts.map((account) => (
        // The switches stand under the row's own, so there is room for its chevron.
        <div key={accountKey(account)} className="flex min-h-12 items-center gap-3 py-0.5 pl-14 pr-10">
          <AccountName account={account} className="flex-1 text-sm text-t-secondary" />
          <RowSwitch
            label={`${name} in ${projectName} on ${nameOf(account)}`}
            checked={isIn(projectsOf(connector.accounts, account), projectId)}
            onChange={(on) => onChange(account, on)}
            testId={`connector-switch-${connector.id}-${accountKey(account)}`}
          />
        </div>
      ))}
      <button
        type="button"
        onClick={onOpen}
        className="flex min-h-12 w-full items-center gap-2 pl-14 pr-3 text-left text-sm text-t-tertiary outline-none transition-colors hover:bg-accent/40 hover:text-t-primary focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
        data-testid={`connector-settings-${connector.id}`}
      >
        <Settings2 className="size-4 shrink-0" aria-hidden="true" />
        <span className="flex-1">Connector settings</span>
        <ChevronRight className="size-4 shrink-0 text-t-muted" aria-hidden="true" />
      </button>
    </div>
  );
}
