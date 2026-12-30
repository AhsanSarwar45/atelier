/**
 * The connectors of one account: the shared ones, each with a switch for the
 * account. A row opens the sheet it is changed in for every account.
 */
'use client';

import { useRef } from 'react';

import { Plus } from 'lucide-react';

import { useAddConnector } from '@/components/settings/connectors/add-sheet';
import { ConnectorSheet } from '@/components/settings/connectors/connector-sheet';
import { ProjectsChip, SwitchRow, useAccountName } from '@/components/settings/connectors/parts';
import { ALL_PROJECTS, EVERY_PROJECT, accountKey, projectsOf, projectsSummary, sameAccount, setAccount } from '@/components/settings/connectors/reach';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { changeConnectors, useConnectors } from '@/components/settings/connectors/use-connectors';
import { SettingsGroup } from '@/components/settings/section';
import { Button } from '@/components/ui/button';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import type { Connector, ConnectorAccount, ConnectorProjects } from '@/workbench/connectors';

export function AccountConnectors({ account, connector, onConnector }: { account: ConnectorAccount; connector: string | null; onConnector: (id: string | null) => void }) {
  const { list, error, reload } = useConnectors();
  const { add, sheet } = useAddConnector(list, { from: 'account', account }, onConnector);
  const { signIn, dialog } = useSignInAgain(list?.services ?? []);
  // A connector that is switched on again gets the projects it had.
  const before = useRef(new Map<string, ConnectorProjects>());
  const place = useAccountName()(list?.accounts.find((a) => sameAccount(a, account)) ?? { ...account, name: null });

  if (!list) {
    return error !== null ? <ReadFailed what="Couldn’t load the connectors." why={error} onRetry={reload} className="mb-8" /> : <Spinner label="Loading…" className="mx-auto my-8" />;
  }

  const change = (c: Connector, on: boolean) => {
    const key = `${c.id} ${accountKey(account)}`;
    const its = projectsOf(c.accounts, account);
    if (its) before.current.set(key, its);
    const projects = on ? before.current.get(key) ?? ALL_PROJECTS : null;
    void changeConnectors({ type: 'connectors.set-account', id: c.id, ...account, projects }, 'Couldn’t change the connector. Try again.', (l) => setAccount(l, c.id, account, projects));
  };

  return (
    <SettingsGroup
      actions={
        <Button variant="outline" size="sm" className="max-md:min-h-11" onClick={() => add()} data-testid="connector-add-button">
          <Plus /> Add connector
        </Button>
      }
      data-testid="account-connectors"
    >
      {list.connectors.length === 0 && <p className="p-3 text-sm text-t-tertiary">No connectors</p>}
      {list.connectors.map((c) => {
        const its = projectsOf(c.accounts, account);
        const projects = its && projectsSummary(its, list.projects);
        return (
          <SwitchRow
            key={c.id}
            connector={c}
            place={place}
            on={its !== null}
            onSwitch={(on) => change(c, on)}
            chips={projects && <ProjectsChip>{projects}</ProjectsChip>}
            reach={projects === EVERY_PROJECT ? null : projects}
            onSignIn={() => signIn(c)}
            onOpen={() => onConnector(c.id)}
          />
        );
      })}
      <ConnectorSheet id={connector} onClose={() => onConnector(null)} />
      {sheet}
      {dialog}
    </SettingsGroup>
  );
}
