'use client';

import { useCallback, useEffect, useState } from 'react';

import { ShieldAlert, ShieldCheck } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Panel } from '@/components/ui/panel';
import { Spinner } from '@/components/ui/spinner';
import type { RootGrantPackages, RootGrantService } from '@/workbench/protocol';
import { onTheComputer, signChallenge } from '@/workbench/root-access/passkey';
import { sendCommand } from '@/workbench/use-session';

/** A grant as the root helper shows it (`atelier sudo status`). */
export interface RootGrant {
  id: string;
  title: string;
  why: string;
  minutes: number;
  scope: 'listed' | 'anything';
  rollback: string;
  state: 'waiting' | 'approved' | 'denied' | 'ended' | 'undone';
  challenge: string;
  packages?: Partial<RootGrantPackages> | null;
  services?: RootGrantService[] | null;
  files?: string[] | null;
  added?: { packages?: Partial<RootGrantPackages> | null; services?: RootGrantService[] | null; files?: string[] | null; challenge: string } | null;
  endsAt?: string | null;
  changes?: Array<{ kind: string; action: string; target: string; undone?: boolean }>;
}

type Listed = Pick<RootGrant, 'packages' | 'services' | 'files'>;

/** One thing a grant lists, as a line the owner can read and untick. */
interface Item {
  key: string;
  verb: string;
  target: string;
}

const PACKAGE_VERBS = [['install', 'Install'], ['reinstall', 'Reinstall'], ['remove', 'Remove']] as const;
const capital = (word: string) => word.charAt(0).toUpperCase() + word.slice(1);

function itemsOf(listed: Listed): Item[] {
  const items: Item[] = [];
  for (const [verb, label] of PACKAGE_VERBS) {
    for (const name of listed.packages?.[verb] ?? []) items.push({ key: `package:${verb}:${name}`, verb: label, target: name });
  }
  for (const service of listed.services ?? []) {
    for (const action of service.actions) items.push({ key: `service:${action}:${service.name}`, verb: `${capital(action)} service`, target: service.name });
  }
  for (const file of listed.files ?? []) {
    items.push({ key: `file:${file}`, verb: file.endsWith('/') ? 'Write files under' : 'Write', target: file });
  }
  return items;
}

/** What is left of a grant's list once the unticked keys are taken out. */
function keeping(listed: Listed, dropped: Set<string>) {
  const packages: RootGrantPackages = { install: [], reinstall: [], remove: [] };
  for (const [verb] of PACKAGE_VERBS) {
    packages[verb] = (listed.packages?.[verb] ?? []).filter((name) => !dropped.has(`package:${verb}:${name}`));
  }
  const services = (listed.services ?? [])
    .map((s) => ({ name: s.name, actions: s.actions.filter((a) => !dropped.has(`service:${a}:${s.name}`)) }))
    .filter((s) => s.actions.length > 0);
  const files = (listed.files ?? []).filter((file) => !dropped.has(`file:${file}`));
  return { packages, services, files };
}

const said = (e: unknown) => (e instanceof Error ? e.message : String(e));

function timeLeft(endsAt: string | null | undefined): string | null {
  if (!endsAt) return null;
  const minutes = Math.ceil((new Date(endsAt).getTime() - Date.now()) / 60_000);
  if (minutes <= 0) return null;
  if (minutes < 60) return `${minutes} min left`;
  const hours = Math.floor(minutes / 60);
  return minutes % 60 === 0 ? `${hours} h left` : `${hours} h ${minutes % 60} min left`;
}

const STATE_CHIP: Record<RootGrant['state'], { label: string; variant: 'warning' | 'success' | 'secondary' | 'destructive' }> = {
  waiting: { label: 'Waiting for you', variant: 'warning' },
  approved: { label: 'Approved', variant: 'success' },
  denied: { label: 'Denied', variant: 'secondary' },
  ended: { label: 'Ended', variant: 'secondary' },
  undone: { label: 'Undone', variant: 'secondary' },
};

function ItemList({ items, editing, dropped, onToggle }: {
  items: Item[];
  editing: boolean;
  dropped: Set<string>;
  onToggle: (key: string) => void;
}) {
  return (
    <ul className="flex flex-col gap-1.5">
      {items.map((item) => (
        <li key={item.key} className="flex min-w-0 items-start gap-2 text-sm">
          {editing && (
            <Checkbox
              aria-label={item.target}
              checked={!dropped.has(item.key)}
              onCheckedChange={() => onToggle(item.key)}
              className="mt-0.5"
            />
          )}
          <span className="shrink-0 text-t-tertiary">{item.verb}</span>
          <code className="min-w-0 break-all font-mono text-[0.8125rem] text-foreground">{item.target}</code>
        </li>
      ))}
    </ul>
  );
}

/**
 * Root access an agent asked for, drawn where it asked. The owner approves it
 * once, with their password on the computer Atelier runs on or with a passkey
 * on another device, narrows it first, or denies it; later revokes it, or
 * undoes what it changed. The root helper holds the grant; this card only
 * reads it and passes the owner's answers on.
 */
export function RootGrantCard({ id }: { id: string }) {
  const [grant, setGrant] = useState<RootGrant | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [dropped, setDropped] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);

  const read = useCallback(() => {
    sendCommand<RootGrant>({ type: 'sudo.status', id })
      .then((g) => { setGrant(g); setProblem(null); })
      .catch((e: unknown) => setProblem(said(e)));
  }, [id]);

  const live = grant === null || grant.state === 'waiting' || grant.state === 'approved';
  useEffect(() => {
    read();
    if (!live) return;
    const timer = window.setInterval(read, 5000);
    return () => window.clearInterval(timer);
  }, [read, live]);

  const act = (work: () => Promise<unknown>) => {
    setBusy(true);
    setProblem(null);
    work()
      .then(() => { setEditing(false); setDropped(new Set()); read(); })
      .catch((e: unknown) => setProblem(said(e)))
      .finally(() => setBusy(false));
  };

  if (!grant) {
    return problem
      ? <p role="alert" className="text-sm text-danger">{problem}</p>
      : <p className="flex items-center gap-2 text-sm text-t-tertiary"><Spinner /> Loading…</p>;
  }

  const adding = grant.state === 'approved' && grant.added ? grant.added : null;
  const asking = grant.state === 'waiting' || adding !== null;
  const items = itemsOf(grant);
  const addedItems = adding ? itemsOf(adding) : [];
  const chip = STATE_CHIP[grant.state] ?? STATE_CHIP.ended;
  const left = grant.state === 'approved' ? timeLeft(grant.endsAt) : null;
  const toggle = (key: string) => setDropped((now) => {
    const next = new Set(now);
    if (next.has(key)) next.delete(key); else next.add(key);
    return next;
  });

  const approve = () => act(async () => {
    let challenge = adding ? adding.challenge : grant.challenge;
    if (!adding && dropped.size > 0) {
      const narrowed = await sendCommand<{ challenge: string }>({ type: 'sudo.narrow', id, ...keeping(grant, dropped) });
      challenge = narrowed.challenge;
    }
    if (onTheComputer()) {
      await sendCommand({ type: 'sudo.approve', id, challenge });
    } else {
      await sendCommand({ type: 'sudo.approve', id, assertion: await signChallenge(challenge) });
    }
  });

  const changes = grant.changes ?? [];
  // Once a grant is over, what it changed is what matters, not what it asked for.
  const finished = grant.state === 'ended' || grant.state === 'undone';
  const canUndo = (grant.state === 'ended' || grant.state === 'approved') && changes.some((c) => !c.undone);

  return (
    <div className="flex min-w-0 flex-col gap-3" data-state={grant.state}>
      <div className="flex min-w-0 items-start gap-2">
        {grant.scope === 'anything'
          ? <ShieldAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden="true" />
          : <ShieldCheck className="mt-0.5 size-4 shrink-0 text-t-secondary" aria-hidden="true" />}
        <div className="min-w-0 flex-1">
          <p className="text-sm font-semibold text-foreground">{grant.title}</p>
          <p className="text-sm text-t-secondary">{grant.why}</p>
        </div>
        <Badge variant={chip.variant} appearance="light" size="sm" className="shrink-0">{chip.label}</Badge>
      </div>

      <p className="text-xs text-t-tertiary">
        Root access for {grant.minutes} min{left ? ` · ${left}` : ''}
      </p>

      {grant.scope === 'anything' ? (
        <Panel tone="attention" className="text-sm">
          <p className="font-medium text-foreground">Any command as root</p>
          <p className="text-t-secondary">
            {grant.rollback === 'none'
              ? 'No rollback on this system'
              : `A ${grant.rollback} snapshot is taken when you approve`}
          </p>
        </Panel>
      ) : (
        items.length > 0 && !(finished && changes.length > 0) && <ItemList items={items} editing={editing && grant.state === 'waiting'} dropped={dropped} onToggle={toggle} />
      )}

      {adding && (
        <div className="flex flex-col gap-1.5 border-t border-b-default pt-3">
          <p className="text-sm font-medium text-foreground">Wants {addedItems.length} more</p>
          <ItemList items={addedItems} editing={false} dropped={dropped} onToggle={toggle} />
        </div>
      )}

      {changes.length > 0 && grant.state !== 'waiting' && (
        <div className="flex flex-col gap-1.5 border-t border-b-default pt-3">
          <p className="text-sm font-medium text-foreground">{grant.state === 'undone' ? 'Undone' : 'Changed'}</p>
          <ul className="flex flex-col gap-1">
            {changes.map((change, index) => (
              <li key={index} className="flex min-w-0 gap-2 text-sm">
                <span className="shrink-0 text-t-tertiary">{capital(change.action)}</span>
                <code className="min-w-0 break-all font-mono text-[0.8125rem] text-foreground">{change.target}</code>
              </li>
            ))}
          </ul>
        </div>
      )}

      {problem && <p role="alert" className="text-sm text-danger">{problem}</p>}

      <div className="flex flex-wrap items-center gap-2">
        {asking && (
          <Button variant="success" size="sm" disabled={busy} onClick={approve}>
            {busy && <Spinner />} Approve
          </Button>
        )}
        {grant.state === 'waiting' && grant.scope === 'listed' && (
          <Button variant="outline" size="sm" disabled={busy} aria-pressed={editing} onClick={() => setEditing((on) => !on)}>
            {editing ? 'Done' : 'Edit'}
          </Button>
        )}
        {grant.state === 'waiting' && (
          <Button variant="outline" size="sm" disabled={busy} onClick={() => act(() => sendCommand({ type: 'sudo.deny', id }))}>
            Deny
          </Button>
        )}
        {grant.state === 'approved' && (
          <Button variant="outline" size="sm" disabled={busy} onClick={() => act(() => sendCommand({ type: 'sudo.revoke', id }))}>
            Revoke
          </Button>
        )}
        {canUndo && grant.state === 'ended' && (
          <Button variant="outline" size="sm" disabled={busy} onClick={() => act(() => sendCommand({ type: 'sudo.undo', id }))}>
            Undo all
          </Button>
        )}
      </div>
    </div>
  );
}
