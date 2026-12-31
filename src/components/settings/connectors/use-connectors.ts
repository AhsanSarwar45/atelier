/**
 * The connectors, as every screen that shows them reads them. The list is
 * read once for all of them, and again when the server says it changed, or the
 * window gets the focus: the program of a sign-in says nothing. A change is
 * drawn at once and taken back, with a message, if it is refused.
 */
'use client';

import { useCallback, useEffect, useSyncExternalStore } from 'react';

import { changeConnector } from '@/components/settings/connectors/reach';
import { toast } from '@/hooks/use-toast';
import { connectorName, type Connector, type ConnectorCommand, type ConnectorList } from '@/workbench/connectors';
import { changes, onChange } from '@/workbench/synced';
import { sendCommand } from '@/workbench/use-session';

/** What a change makes of the list, until the server's own answer is there. */
type Patch = (list: ConnectorList) => ConnectorList;

interface Shown {
  /** Null until it is read. */
  list: ConnectorList | null;
  /** Why it could not be read. Null while there is a list to show. */
  error: string | null;
}

const NOTHING: Shown = { list: null, error: null };

let read: ConnectorList | null = null;
let shown: Shown = NOTHING;
let changing: Patch[] = [];
let reading: Promise<void> | null = null;
/** The list changed while it was being read. */
let missed = false;
/** Counts the lists the server has answered with, so a read that began before a change does not undo it. */
let answers = 0;
const listeners = new Set<() => void>();
/** The last change of each connector. The next one waits for it, so they arrive in order. */
const last = new Map<string, Promise<unknown>>();

function show(error: string | null = null) {
  shown = { list: read && changing.reduce((list, patch) => patch(list), read), error };
  listeners.forEach((heard) => heard());
}

function take(list: ConnectorList) {
  answers += 1;
  read = list;
}

export function reloadConnectors(): Promise<void> {
  reading ??= (async () => {
    const before = answers;
    try {
      const list = await sendCommand<ConnectorList>({ type: 'connectors.list' });
      if (answers === before) take(list);
      show();
    } catch (error) {
      show(read ? null : (error as Error).message);
    } finally {
      reading = null;
      if (missed) changedElsewhere();
    }
  })();
  return reading;
}

function changedElsewhere() {
  missed = reading !== null;
  if (!missed) void reloadConnectors();
}

/** Send a change that answers with the list. `failed` says what could not be done. Resolves to the list, or to null when it was refused. */
export async function changeConnectors(command: ConnectorCommand, failed: string, patch: Patch = (list) => list): Promise<ConnectorList | null> {
  const key = 'id' in command ? command.id : '';
  changing = [...changing, patch];
  show();
  const sent = (last.get(key) ?? Promise.resolve()).then(() => sendCommand<ConnectorList>(command));
  const settled = sent.catch(() => undefined);
  last.set(key, settled);
  try {
    const list = await sent;
    take(list);
    return list;
  } catch (error) {
    toast({ title: failed, description: (error as Error).message, variant: 'destructive' });
    return null;
  } finally {
    changing = changing.filter((other) => other !== patch);
    if (last.get(key) === settled) last.delete(key);
    show();
  }
}

export function signOut(connector: Connector): Promise<ConnectorList | null> {
  return changeConnectors({ type: 'connectors.sign-out', id: connector.id }, `Couldn’t sign out of ${connectorName(connector)}. Try again.`, (list) =>
    changeConnector(list, connector.id, (c) => ({ ...c, state: 'signedOut', problem: 'Signed out' })),
  );
}

function again() {
  if (!document.hidden) void reloadConnectors();
}

let stopHearing: (() => void) | null = null;

function subscribe(heard: () => void) {
  if (listeners.size === 0) {
    stopHearing = onChange(changes.connectors, changedElsewhere);
    window.addEventListener('focus', again);
    document.addEventListener('visibilitychange', again);
  }
  listeners.add(heard);
  return () => {
    listeners.delete(heard);
    if (listeners.size > 0) return;
    stopHearing?.();
    window.removeEventListener('focus', again);
    document.removeEventListener('visibilitychange', again);
  };
}

export function useConnectors(): Shown & { reload: () => void } {
  const now = useSyncExternalStore(subscribe, () => shown, () => NOTHING);
  const reload = useCallback(() => void reloadConnectors(), []);
  useEffect(reload, [reload]);
  return { ...now, reload };
}
