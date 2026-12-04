'use client';

import { useCallback, useEffect, useState } from 'react';

import { ShieldAlert, ShieldCheck } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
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
  /** Each a program and its arguments, run exactly as listed. */
  commands?: string[][] | null;
  added?: { packages?: Partial<RootGrantPackages> | null; services?: RootGrantService[] | null; files?: string[] | null; commands?: string[][] | null; challenge: string } | null;
  endsAt?: string | null;
  changes?: Array<{ kind: string; action: string; target: string; undone?: boolean }>;
  /**
   * An approval under way: the system's password window is open, or the
   * snapshot a grant for any command takes first is being made. The grant
   * stays `waiting` until it is done.
   */
  approval?: { step: 'password' | 'snapshot'; startedAt?: string | null } | null;
  /** Why the last approval did not go through. */
  problem?: string | null;
}

type Listed = Pick<RootGrant, 'packages' | 'services' | 'files' | 'commands'>;

/** One thing a grant lists, as a line the user can read and untick. */
interface Item {
  key: string;
  verb: string;
  target: string;
}

const PACKAGE_VERBS = [['install', 'Install'], ['reinstall', 'Reinstall'], ['remove', 'Remove']] as const;
const capital = (word: string) => word.charAt(0).toUpperCase() + word.slice(1);

const commandKey = (command: string[]) => `command:${JSON.stringify(command)}`;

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
  for (const command of listed.commands ?? []) {
    items.push({ key: commandKey(command), verb: 'Run', target: command.join(' ') });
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
  const commands = (listed.commands ?? []).filter((command) => !dropped.has(commandKey(command)));
  return { packages, services, files, commands };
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
  waiting: { label: 'Needs input', variant: 'warning' },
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
 * A grant as the root helper has it now, read every 5 seconds while it can
 * still change (waiting or approved), and every second while an approval is
 * under way, so the card moves on as soon as it is done.
 */
export function useRootGrant(id: string) {
  const [grant, setGrant] = useState<RootGrant | null>(null);
  const [problem, setProblem] = useState<string | null>(null);

  const read = useCallback(() => {
    sendCommand<RootGrant>({ type: 'sudo.status', id })
      .then((g) => { setGrant(g); setProblem(null); })
      .catch((e: unknown) => setProblem(said(e)));
  }, [id]);

  const live = grant === null || isLive(grant);
  const approving = !!grant?.approval;
  useEffect(() => {
    read();
    if (!live) return;
    const timer = window.setInterval(read, approving ? 1000 : 5000);
    return () => window.clearInterval(timer);
  }, [read, live, approving]);

  return { grant, problem, read };
}

/** Whether a grant can still change: waiting for the user, or approved and running. */
export const isLive = (grant: RootGrant) => grant.state === 'waiting' || grant.state === 'approved';

/** Whether a grant needs the user's answer: new, or approved with added items. */
export const isAsking = (grant: RootGrant) => grant.state === 'waiting' || (grant.state === 'approved' && !!grant.added);

/** The state badge a grant wears. */
export function GrantBadge({ grant }: { grant: RootGrant }) {
  const chip = grant.state === 'waiting' && grant.approval
    ? { label: 'Approving', variant: 'warning' as const }
    : STATE_CHIP[grant.state] ?? STATE_CHIP.ended;
  return <Badge variant={chip.variant} appearance="light" size="sm" className="shrink-0">{chip.label}</Badge>;
}

/** How long an approved grant has left, or null. */
export const grantTimeLeft = (grant: RootGrant) => (grant.state === 'approved' ? timeLeft(grant.endsAt) : null);

/** The shield a grant wears: a warning for any command, a plain one for a list. */
export function GrantIcon({ grant }: { grant: RootGrant }) {
  return grant.scope === 'anything'
    ? <ShieldAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden="true" />
    : <ShieldCheck className="mt-0.5 size-4 shrink-0 text-t-secondary" aria-hidden="true" />;
}

/**
 * Root access an agent asked for: what it covers, what it changed, and the
 * user's answers. They approve it once, with their password on the computer
 * Atelier runs on or with a passkey on another device, narrow it first, or
 * deny it; later revoke it, or undo what it changed. The root helper holds
 * the grant; this only reads it and passes the user's answers on.
 *
 * `titled` draws the title, reason and state at the top; the bar leaves them
 * out because its own row shows them.
 */
export function RootGrantDetails({ id, grant, read, titled = true }: {
  id: string;
  grant: RootGrant;
  read: () => void;
  titled?: boolean;
}) {
  const [problem, setProblem] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [dropped, setDropped] = useState<Set<string>>(new Set());
  const [busy, setBusy] = useState(false);

  const act = (work: () => Promise<unknown>) => {
    setBusy(true);
    setProblem(null);
    work()
      .then(() => { setEditing(false); setDropped(new Set()); read(); })
      .catch((e: unknown) => setProblem(said(e)))
      .finally(() => setBusy(false));
  };

  const adding = grant.state === 'approved' && grant.added ? grant.added : null;
  // Kept on the grant, not here, so the bar, the transcript line and a reload
  // all show the same approval, and none can start a second one.
  const approving = grant.state === 'waiting' ? grant.approval ?? null : null;
  const shownProblem = problem ?? (approving ? null : grant.problem ?? null);
  const asking = isAsking(grant);
  const items = itemsOf(grant);
  const addedItems = adding ? itemsOf(adding) : [];
  const left = grantTimeLeft(grant);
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
      {titled && (
        <div className="flex min-w-0 items-start gap-2">
          <GrantIcon grant={grant} />
          <div className="min-w-0 flex-1">
            <p className="text-sm font-semibold text-foreground">{grant.title}</p>
            <p className="text-sm text-t-secondary">{grant.why}</p>
          </div>
          <GrantBadge grant={grant} />
        </div>
      )}
      {!titled && <p className="text-sm text-t-secondary">{grant.why}</p>}

      <p className="text-xs text-t-tertiary">
        Root access for {grant.minutes} min{left ? ` · ${left}` : ''}
      </p>

      {grant.scope === 'anything' ? (
        <div className="flex min-w-0 items-start gap-2 text-sm">
          <ShieldAlert className="mt-0.5 size-4 shrink-0 text-warning" aria-hidden="true" />
          <div className="min-w-0">
            <p className="font-medium text-foreground">Any command as root</p>
            <p className="text-t-secondary">
              {grant.rollback === 'none'
                ? 'No rollback on this system'
                : `A ${grant.rollback} snapshot is taken when you approve`}
            </p>
          </div>
        </div>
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
          <ul className="flex max-h-[min(16rem,40vh)] flex-col gap-1 overflow-y-auto">
            {changes.map((change, index) => (
              <li key={index} className="flex min-w-0 gap-2 text-sm">
                <span className="shrink-0 text-t-tertiary">{capital(change.action)}</span>
                <code className="min-w-0 break-all font-mono text-[0.8125rem] text-foreground">{change.target}</code>
              </li>
            ))}
          </ul>
        </div>
      )}

      {approving && (
        <p role="status" className="flex items-center gap-2 text-sm text-t-secondary">
          <Spinner />
          {approving.step === 'password'
            ? 'Waiting for your password in the system window'
            : `Taking a ${grant.rollback} snapshot. This can take several minutes.`}
        </p>
      )}

      {shownProblem && <p role="alert" className="text-sm text-danger">{shownProblem}</p>}

      <div className="flex flex-wrap items-center gap-2">
        {asking && (
          <Button variant="success" size="sm" disabled={busy || !!approving} onClick={approve}>
            {(busy || approving) && <Spinner />} Approve
          </Button>
        )}
        {grant.state === 'waiting' && grant.scope === 'listed' && (
          <Button variant="outline" size="sm" disabled={busy || !!approving} aria-pressed={editing} onClick={() => setEditing((on) => !on)}>
            {editing ? 'Done' : 'Edit'}
          </Button>
        )}
        {grant.state === 'waiting' && (
          // While the password window is open, its own Cancel is the way out.
          <Button variant="outline" size="sm" disabled={busy || approving?.step === 'password'} onClick={() => act(() => sendCommand({ type: 'sudo.deny', id }))}>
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

/** Root access an agent asked for, drawn as a card of its own. */
export function RootGrantCard({ id }: { id: string }) {
  const { grant, problem, read } = useRootGrant(id);
  if (!grant) {
    return problem
      ? <p role="alert" className="text-sm text-danger">{problem}</p>
      : <p className="flex items-center gap-2 text-sm text-t-tertiary"><Spinner /> Loading…</p>;
  }
  return <RootGrantDetails id={id} grant={grant} read={read} />;
}
