/**
 * Import: the servers the accounts have of their own, made into connectors.
 * One row stands for every copy of a server. Nothing changes before Import.
 */
'use client';

import { useEffect, useRef, useState } from 'react';

import { Check, Download, Import, LogIn } from 'lucide-react';

import { AccountChip, ConnectorIcon, ConnectorLine } from '@/components/settings/connectors/parts';
import { accountKey } from '@/components/settings/connectors/reach';
import { TickRow } from '@/components/settings/connectors/reach-editor';
import { useSignInAgain } from '@/components/settings/connectors/sign-in-again';
import { changeConnectors } from '@/components/settings/connectors/use-connectors';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { toast } from '@/hooks/use-toast';
import { connectorName, type ConnectorList, type ImportRow } from '@/workbench/connectors';
import { sendCommand } from '@/workbench/use-session';

const REFUSED = 'Couldn’t import the connectors. Try again.';

export function readImportRows(): Promise<ImportRow[]> {
  return sendCommand<{ rows: ImportRow[] }>({ type: 'connectors.import.list' }).then(({ rows }) => rows);
}

export function importServers(keys: string[]): Promise<ConnectorList | null> {
  return changeConnectors({ type: 'connectors.import', keys }, REFUSED);
}

export function ImportSheet({ open, list, onClose }: { open: boolean; list: ConnectorList; onClose: () => void }) {
  /** The imported ones that have to be signed in to. */
  const [toSignIn, setToSignIn] = useState<string[] | null>(null);
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent shape="sheet" className="content-start" onCloseAutoFocus={() => setToSignIn(null)} data-testid="connector-import">
        <DialogHeader className="pr-6">
          <DialogTitle className="flex items-center gap-2 py-1">
            <Download className="size-5 text-t-tertiary" aria-hidden="true" />
            {toSignIn ? 'Sign in' : 'Import connectors'}
          </DialogTitle>
          <DialogDescription className="sr-only">{toSignIn ? 'Sign in to the imported connectors' : 'Import the servers of your accounts'}</DialogDescription>
        </DialogHeader>
        {toSignIn ? <SignIns ids={toSignIn} list={list} onClose={onClose} /> : <Rows list={list} onImported={(ids) => (ids.length > 0 ? setToSignIn(ids) : onClose())} onClose={onClose} />}
      </DialogContent>
    </Dialog>
  );
}

/** `onImported` is given the ones that have to be signed in to. */
function Rows({ list, onImported, onClose }: { list: ConnectorList; onImported: (toSignIn: string[]) => void; onClose: () => void }) {
  const [rows, setRows] = useState<ImportRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [without, setWithout] = useState<string[]>([]);
  const [importing, setImporting] = useState(false);
  /** An answer that comes after the sheet was closed says nothing to a later opening of it. */
  const drawn = useRef(false);
  useEffect(() => {
    drawn.current = true;
    return () => {
      drawn.current = false;
    };
  }, []);

  useEffect(() => {
    let live = true;
    setError(null);
    readImportRows()
      .then((found) => live && setRows(found))
      .catch((e: Error) => live && setError(e.message));
    return () => {
      live = false;
    };
  }, [attempt]);

  const keys = (rows ?? []).map((row) => row.key).filter((key) => !without.includes(key));

  const send = async () => {
    const before = new Set(list.connectors.map((c) => c.id));
    setImporting(true);
    const after = await importServers(keys);
    setImporting(false);
    if (!after) return;
    toast({ title: keys.length === 1 ? 'Connector imported' : `${keys.length} connectors imported` });
    if (drawn.current) onImported(after.connectors.filter((c) => !before.has(c.id) && c.state === 'signedOut').map((c) => c.id));
  };

  if (error !== null) return <ReadFailed what="Couldn’t load the servers." why={error} onRetry={() => setAttempt((n) => n + 1)} />;
  if (!rows) return <Spinner label="Loading…" className="mx-auto my-8" />;
  if (rows.length === 0) return <EmptyState icon={<Import />} title="Nothing to import" className="py-8" />;
  return (
    <>
      <ul className="min-w-0 divide-y divide-border/40 rounded-md border border-border/60">
        {rows.map((row) => (
          <li key={row.key}>
            <TickRow
              checked={!without.includes(row.key)}
              onChange={(on) => setWithout((was) => (on ? was.filter((key) => key !== row.key) : [...was, row.key]))}
              className="min-h-14 px-3 py-2.5"
              testId={`connector-import-${row.key}`}
            >
              <ConnectorIcon icon={row.icon} />
              <span className="min-w-0 flex-1 space-y-1.5">
                <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                  <span className="min-w-0 truncate font-medium text-t-primary">{row.name}</span>
                  {row.needsSignIn && (
                    <Badge variant="outline" size="sm">
                      <LogIn aria-hidden="true" /> Sign-in needed
                    </Badge>
                  )}
                </span>
                <span className="flex flex-wrap gap-1.5">
                  {row.copies
                    .filter((copy, i) => row.copies.findIndex((other) => accountKey(other) === accountKey(copy)) === i)
                    .map((copy) => (
                      <AccountChip key={accountKey(copy)} account={copy} />
                    ))}
                </span>
              </span>
            </TickRow>
          </li>
        ))}
      </ul>
      <DialogFooter>
        <Button variant="outline" onClick={onClose}>
          Cancel
        </Button>
        <Button disabled={keys.length === 0} loading={importing} onClick={() => void send()} data-testid="connector-import-submit">
          {!importing && <Download />} Import {keys.length || ''}
        </Button>
      </DialogFooter>
    </>
  );
}

/** A server keeps its sign-in with the provider, so Atelier needs one of its own. */
function SignIns({ ids, list, onClose }: { ids: string[]; list: ConnectorList; onClose: () => void }) {
  const { signIn, dialog } = useSignInAgain(list.services);
  const connectors = list.connectors.filter((c) => ids.includes(c.id));
  const left = connectors.some((c) => c.state === 'signedOut');
  return (
    <>
      <ul className="min-w-0 divide-y divide-border/40 rounded-md border border-border/60" data-testid="connector-import-sign-ins">
        {connectors.map((connector) => (
          <li key={connector.id} className="flex min-h-14 items-center gap-3 px-3 py-2.5 text-sm">
            <ConnectorIcon icon={connector.icon} />
            <span className="min-w-0 flex-1">
              <span className="block truncate font-medium text-t-primary">{connectorName(connector)}</span>
              {connector.state !== 'signedOut' && <ConnectorLine connector={connector} className="text-xs" />}
            </span>
            {connector.state === 'signedOut' ? (
              <Button variant="outline" size="sm" aria-label={`Sign in to ${connectorName(connector)}`} onClick={() => signIn(connector)}>
                <LogIn /> Sign in
              </Button>
            ) : (
              connector.state === 'connected' && (
                <span className="flex shrink-0 items-center gap-1 text-xs text-t-tertiary">
                  <Check className="size-3.5 text-success" aria-hidden="true" /> Connected
                </span>
              )
            )}
          </li>
        ))}
      </ul>
      <DialogFooter>
        <Button variant={left ? 'outline' : 'primary'} onClick={onClose}>
          {left ? 'Later' : 'Done'}
        </Button>
      </DialogFooter>
      {dialog}
    </>
  );
}
