/**
 * Plan usage details, behind the chip on the chat's top line.
 *
 * The chips answer one question, how much of the plan has been used, because
 * that decides whether to start another agent in the next minute. Everything
 * else a reader eventually wants (the limits of one model, credits, and what
 * the spending is going ON) lives here, one click away, rather than crowding a
 * line that also has to carry the agent, the folder and the cards (bw-malh).
 *
 * The figure is the ACCOUNT'S, so no screen here reads it: the server keeps it
 * fresh on a beat of its own and pushes it to every open page, which is what
 * makes a chat sitting silent show the same number as the one being worked in
 * (live.ts `usePlanUsage`, bw-dmoe).
 */
'use client';

import { useEffect, useRef, useState } from 'react';

import { ExternalLink, RotateCcw, X } from 'lucide-react';

import { AlertDialog, AlertDialogCancel, AlertDialogContent, AlertDialogDescription, AlertDialogFooter, AlertDialogHeader, AlertDialogTitle } from '@/components/ui/alert-dialog';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Overlay, overlayPanel } from '@/components/ui/overlay';
import { Panel } from '@/components/ui/panel';
import { Progress } from '@/components/ui/progress';
import { Tooltip } from '@/components/ui/tooltip';
import { request } from '@/lib/api';
import { cn } from '@/lib/utils';
import { usePlanUsage } from '@/workbench/live';
import { CHIP_GAP } from '@/workbench/model-mode-chips';
import {
  balanceReads,
  balanceSeverity,
  chipReads,
  chipWindows,
  clearsReads,
  clockReads,
  expiryReads,
  creditsRead,
  inSentence,
  percentReads,
  type Driving,
  type PlanUsage,
  type PlanReset,
  type PlanResets,
  type PlanWindow,
  type ResetOutcome,
  type Severity,
  untilReads,
  windowReads,
} from '@/workbench/plan-usage';
import { newId, type Provider } from '@/workbench/protocol';
import { ProviderCannot } from '@/workbench/provider-cannot';
import { useProvider } from '@/workbench/providers';

/* ------------------------------------------------------------------ *
 * Drawing it.
 * ------------------------------------------------------------------ */

/** One colour per state of trouble, taken from the theme rather than spelled here. */
const BAR = {
  normal: 'default',
  warning: 'warning',
  critical: 'danger',
} as const satisfies Record<Severity, 'default' | 'warning' | 'danger'>;

export function severityVariant(severity: Severity): 'secondary' | 'warning' | 'destructive' {
  return severity === 'critical' ? 'destructive' : severity === 'warning' ? 'warning' : 'secondary';
}

function Window({ window: w, now }: { window: PlanWindow; now: Date }) {
  const clock = clockReads(w.resetsAt);
  const until = untilReads(w.resetsAt, now);
  return (
    <div data-testid="usage-window" data-window={w.key} data-percent={w.percent ?? ''} data-severity={w.severity}>
      <div className="flex items-baseline gap-2 text-sm">
        <span className="text-foreground">{w.label}</span>
        <span className="ml-auto font-mono text-foreground">{percentReads(w.percent)}</span>
      </div>
      {/* The bar is what a percentage is FOR: three windows read side by side
          are compared by eye, not by arithmetic. */}
      <Progress
        size="sm"
        tone={BAR[w.severity]}
        value={Math.min(100, Math.max(0, w.percent ?? 0))}
        aria-label={`${w.label} used`}
        className="mt-1"
      />
      <p className="mt-1 text-[11px] text-muted-foreground">
        {clock ? `Resets ${clock}${until ? ` · in ${until}` : ''}` : 'No reset time given'}
      </p>
    </div>
  );
}

function Names({ title, rows }: { title: string; rows: { name: string; pct: number }[] }) {
  if (rows.length === 0) return null;
  return (
    <Panel className="min-w-0" inset="md">
      <h4 className="text-xs font-medium text-foreground">{title}</h4>
      <ul className="mt-2 space-y-1.5">
        {rows.map((r) => (
          <Tooltip
            key={r.name}
            side="bottom"
            label={`${readableName(r.name)} appeared in ${r.pct}% of requests during this period.`}
          >
            <li
              tabIndex={0}
              className="flex gap-2 rounded-sm text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring"
              aria-label={`${readableName(r.name)}: ${r.pct}% of requests`}
            >
              <span className="truncate text-foreground">{readableName(r.name)}</span>
              <span className="ml-auto shrink-0 font-mono text-muted-foreground">{r.pct}%</span>
            </li>
          </Tooltip>
        ))}
      </ul>
    </Panel>
  );
}

/** Turn identifiers such as `general-purpose` into labels meant for people. */
export function readableName(name: string): string {
  return name
    .trim()
    .split(/[-_]+/)
    .filter(Boolean)
    .map((part) => part.toLowerCase() === 'devtools' ? 'DevTools' : part[0]?.toUpperCase() + part.slice(1))
    .join(' ');
}

function Trait({ trait }: { trait: Driving['traits'][number] }) {
  const copy = {
    label: trait.label || readableName(trait.key),
    detail: trait.detail ?? 'Requests with this usage pattern.',
  };
  const explanation = `${copy.detail} ${trait.pct}% of requests matched this pattern. Percentages can overlap.`;
  return (
    <Tooltip label={explanation} side="bottom" align="start">
      <Panel
        tabIndex={0}
        className="outline-none transition-colors hover:border-border focus-visible:ring-2 focus-visible:ring-ring"
        data-testid="usage-trait"
        data-trait={trait.key}
        aria-label={`${copy.label}: ${trait.pct}% of requests. ${copy.detail}`}
      >
        <div className="flex items-baseline gap-2">
          <span className="min-w-0 text-xs font-medium text-foreground">{copy.label}</span>
          <span className="ml-auto shrink-0 font-mono text-sm font-semibold text-foreground">{trait.pct}%</span>
        </div>
        <p className="mt-0.5 text-[11px] text-muted-foreground">of requests</p>
      </Panel>
    </Tooltip>
  );
}

function Spending({ driving }: { driving: Driving }) {
  const span = driving.span === 'day' ? 'Last 24 hours' : 'Last 7 days';
  return (
    <Panel inset="md" data-testid="usage-driving" data-span={driving.span}>
      <div className="flex items-baseline gap-2">
        <h3 className="text-sm font-semibold text-foreground">{span}</h3>
        <span className="ml-auto text-xs text-muted-foreground">
          {driving.requests.toLocaleString()} requests · {driving.sessions.toLocaleString()} sessions
        </span>
      </div>
      {driving.traits.length > 0 && (
        <div className="mt-3">
          <div className="mb-2 flex items-baseline gap-2">
            <h4 className="text-xs font-medium text-foreground">Request patterns</h4>
            <span className="text-[11px] text-muted-foreground">Percentages can overlap</span>
          </div>
          <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-4">
            {driving.traits.map((trait) => <Trait key={trait.key} trait={trait} />)}
          </div>
        </div>
      )}
      {[driving.agents, driving.skills, driving.plugins, driving.servers].some((rows) => rows.length > 0) && (
        <div className="mt-3">
          <div className="mb-2 flex items-baseline gap-2">
            <h4 className="text-xs font-medium text-foreground">Tools used</h4>
            <span className="text-[11px] text-muted-foreground">Share of requests</span>
          </div>
          <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-4">
            <Names title="Agent types" rows={driving.agents} />
            <Names title="Skills" rows={driving.skills} />
            <Names title="Plugins" rows={driving.plugins} />
            <Names title="MCP servers" rows={driving.servers} />
          </div>
        </div>
      )}
    </Panel>
  );
}

/* ------------------------------------------------------------------ *
 * Usage resets.
 * ------------------------------------------------------------------ */

/** What using a reset now would refill, and how much of each window is spent. */
function spentReads(reset: PlanReset, windows: PlanWindow[]): string | null {
  const spent = reset.clears
    .map((key) => windows.find((w) => w.key === key))
    .filter((w): w is PlanWindow => !!w && w.percent !== null)
    .map((w) => `${percentReads(w.percent)} of ${inSentence(w.label)}`);
  return spent.length ? `You have used ${spent.join(' and ')}.` : null;
}

function ResetRow({
  reset,
  windows,
  now,
  busy,
  onAsk,
}: {
  reset: PlanReset;
  windows: PlanWindow[];
  now: Date;
  busy: boolean;
  onAsk: () => void;
}) {
  const expires = expiryReads(reset.expiresAt);
  const until = untilReads(reset.expiresAt, now);
  const granted = expiryReads(reset.grantedAt);
  const resets = clearsReads(reset.clears, windows);
  return (
    <Panel
      asChild
      tone="frame"
      inset="md"
      data-testid="usage-reset"
      data-reset={reset.id}
      data-usable={reset.usable}
    >
      <li>
        <div className="flex items-start gap-3">
          <div className="min-w-0 flex-1">
            <p className="text-sm font-medium text-foreground">{reset.title}</p>
            {reset.detail && <p className="mt-0.5 text-xs text-muted-foreground">{reset.detail}</p>}
            <p className="mt-1 text-[11px] text-muted-foreground" data-testid="usage-reset-expiry">
              {expires ? `Expires ${expires}${until ? ` · in ${until}` : ''}` : 'Does not expire'}
              {granted ? ` · Granted ${granted}` : ''}
              {reset.left !== null && reset.left > 1 ? ` · ${reset.left} uses left` : ''}
            </p>
            <p className="mt-0.5 text-[11px] text-muted-foreground">Resets your {resets}</p>
          </div>
          <Button
            size="xs"
            variant="outline"
            className="shrink-0"
            data-testid="usage-reset-use"
            disabled={!reset.usable || busy}
            onClick={onAsk}
          >
            <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
            Use reset
          </Button>
        </div>
      </li>
    </Panel>
  );
}

/**
 * The question asked before a reset is used, as a modal over the usage panel.
 *
 * Nested inside the panel's own dialog, so Escape and a click outside close
 * only this one and leave the panel open. While the request is out it cannot
 * be dismissed, so the answer always has somewhere to land.
 */
function ConfirmReset({
  reset,
  windows,
  busy,
  onCancel,
  onConfirm,
}: {
  reset: PlanReset | null;
  windows: PlanWindow[];
  busy: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const spent = reset ? spentReads(reset, windows) : null;
  const confirm = useRef<HTMLButtonElement>(null);
  return (
    <AlertDialog
      open={reset !== null}
      onOpenChange={(open) => {
        if (!open && !busy) onCancel();
      }}
    >
      <AlertDialogContent
        shape="sheet"
        className="sm:max-w-md"
        data-testid="usage-reset-confirmation"
        // The yes is where the user lands, as it was: they pressed a reset on
        // purpose, and the window only makes sure they meant it.
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          confirm.current?.focus();
        }}
      >
        {reset && (
          <>
            <AlertDialogHeader>
              <AlertDialogTitle>Use this reset now?</AlertDialogTitle>
              <AlertDialogDescription>
                {reset.title} resets your {clearsReads(reset.clears, windows)} straight away. This cannot be undone.
                {spent ? ` ${spent}` : ''}
              </AlertDialogDescription>
            </AlertDialogHeader>
            <AlertDialogFooter className="gap-2">
              <AlertDialogCancel data-testid="usage-reset-cancel" disabled={busy}>
                Keep it
              </AlertDialogCancel>
              {/* A plain button: the window stays up, saying so, until the
                  reset has been spent. */}
              <Button ref={confirm} variant="primary" data-testid="usage-reset-confirm" disabled={busy} onClick={onConfirm}>
                {busy ? 'Using reset…' : 'Yes, use reset'}
              </Button>
            </AlertDialogFooter>
          </>
        )}
      </AlertDialogContent>
    </AlertDialog>
  );
}

const SAID_TONE: Record<ResetOutcome['outcome'], 'success' | 'info' | 'danger'> = {
  reset: 'success',
  nothing_to_reset: 'info',
  no_reset: 'info',
  already_used: 'info',
  cooldown: 'info',
  unavailable: 'danger',
  unconfirmed: 'danger',
};

/**
 * The account's usage resets, each with when it expires, and a way to use one.
 *
 * Using one is the only thing in this panel that cannot be taken back, so the
 * button only asks. The reset is used only after a second, explicit yes.
 */
export function Resets({
  resets,
  windows,
  provider,
  profile,
  now,
}: {
  resets: PlanResets;
  windows: PlanWindow[];
  provider: Provider;
  profile?: string | null;
  now: Date;
}) {
  const [confirming, setConfirming] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<ResetOutcome | null>(null);
  // One id per attempt the user confirmed, kept when the answer was
  // unconfirmed, so trying again cannot use a second reset for the same yes.
  const attempt = useRef<{ reset: string; id: string } | null>(null);

  async function use(reset: PlanReset) {
    if (attempt.current?.reset !== reset.id) attempt.current = { reset: reset.id, id: newId() };
    setBusy(true);
    setSaid(null);
    try {
      const res = await request('/api/workbench/usage/reset', {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ provider, profile: profile ?? null, id: reset.id, attempt: attempt.current.id }),
        deadlineMs: 45_000,
      });
      const outcome = res.ok
        ? ((await res.json()) as ResetOutcome)
        : { outcome: 'unavailable' as const, message: "Couldn't reset your limits. Your reset wasn't used." };
      setSaid(outcome);
      if (outcome.outcome !== 'unconfirmed') attempt.current = null;
    } catch {
      setSaid({
        outcome: 'unconfirmed',
        message: 'Could not confirm the reset. Check your usage in a moment before trying again.',
      });
    } finally {
      setBusy(false);
      setConfirming(null);
    }
  }

  const unlisted = resets.available - resets.items.reduce((sum, r) => sum + (r.left ?? 1), 0);
  return (
    <Panel inset="md" data-testid="usage-resets" data-available={resets.available}>
      <div className="flex items-baseline gap-2">
        <h3 className="text-sm font-semibold text-foreground">Usage resets</h3>
        <span className="ml-auto text-xs text-muted-foreground" data-testid="usage-resets-count">
          {resets.available === 0 ? 'None available' : `${resets.available} available`}
        </span>
      </div>
      {resets.blocked && <p className="mt-1 text-xs text-muted-foreground">{resets.blocked}</p>}
      {resets.items.length > 0 && (
        <ul className="mt-2 space-y-2">
          {resets.items.map((reset) => (
            <ResetRow
              key={reset.id}
              reset={reset}
              windows={windows}
              now={now}
              busy={busy}
              onAsk={() => {
                setSaid(null);
                setConfirming(reset.id);
              }}
            />
          ))}
        </ul>
      )}
      <ConfirmReset
        reset={resets.items.find((r) => r.id === confirming) ?? null}
        windows={windows}
        busy={busy}
        onCancel={() => setConfirming(null)}
        onConfirm={() => {
          const reset = resets.items.find((r) => r.id === confirming);
          if (reset) void use(reset);
        }}
      />
      {unlisted > 0 && (
        <p className="mt-2 text-[11px] text-muted-foreground">
          {unlisted} more {unlisted === 1 ? 'reset is' : 'resets are'} not listed by the provider.
        </p>
      )}
      {said && (
        <Panel
          tone={SAID_TONE[said.outcome]}
          inset="sm"
          className="mt-2 text-xs text-foreground"
          role="status"
          data-testid="usage-reset-outcome"
          data-outcome={said.outcome}
        >
          {said.message}
        </Panel>
      )}
    </Panel>
  );
}

export function UsageView({ provider, profile, onClose }: { provider: Provider; profile?: string | null; onClose: () => void }) {
  const usage = usePlanUsage(provider, profile);
  const can = useProvider(provider)?.can;
  const hasUsage = can?.usage === true;
  // Opening the view asks once, also for an account that is otherwise left
  // alone because it had nothing to show. What is driving the usage can cost a
  // read of every transcript of the last seven days, so the chip's beats go
  // without it and only this view asks for it. The answer comes back on the
  // stream (bw-xeeqg.17).
  useEffect(() => {
    if (!hasUsage) return;
    const params = new URLSearchParams({ provider, breakdown: 'true' });
    if (profile) params.set('profile', profile);
    request(`/api/workbench/usage?${params}`).catch(() => {});
  }, [hasUsage, provider, profile]);
  const now = new Date();
  const { windows, balances } = usage;
  const hasPlan = !hasUsage || typeof can?.usageLimits !== 'string';
  const title = hasPlan && !balances.length ? 'Plan usage' : 'Usage';

  return (
    <Overlay testId="usage-view" label={title} onClose={onClose}>
      {/* Capped and scrolled inside, as the token panel is: an uncapped box
          runs off the bottom of the window the moment the account has enough
          models to list (bw-3ug7.14). */}
      <div
        className={cn(overlayPanel, 'max-w-3xl')}
        data-available={usage.available}
      >
        <div className="flex items-center gap-2 border-b border-border/60 p-4">
          <h2 className="text-base font-semibold text-foreground">{title}</h2>
          {usage.plan && (
            <Badge variant="secondary" appearance="light" size="sm" data-testid="usage-plan">
              {usage.plan}
            </Badge>
          )}
          <Button
            size="xs"
            mode="icon"
            variant="ghost"
            className="ml-auto"
            data-testid="usage-close"
            aria-label="Close"
            onClick={onClose}
          >
            <X aria-hidden="true" />
          </Button>
        </div>

        <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4" data-testid="usage-scroll">
        {windows.length > 0 && (
          <Panel inset="md" className="space-y-3">
            {windows.map((w) => (
              <Window key={w.key} window={w} now={now} />
            ))}
          </Panel>
        )}

        {balances.length > 0 && (
          <Panel inset="md" className="flex items-center gap-3 text-sm" data-testid="usage-balance">
            <h3 className="font-semibold text-foreground">Balance</h3>
            <span className="ml-auto flex flex-wrap justify-end gap-x-4 font-mono">
              {balances.map((balance) => (
                <span key={balance.currency} className={balanceSeverity(balance) === 'critical' ? 'text-danger' : 'text-foreground'}>
                  {balanceReads(balance)}
                </span>
              ))}
            </span>
            {usage.topUp && (
              <Button asChild variant="outline" size="sm">
                <a href={usage.topUp} target="_blank" rel="noreferrer">
                  <ExternalLink aria-hidden="true" />
                  Top up
                </a>
              </Button>
            )}
          </Panel>
        )}

        {windows.length === 0 && balances.length === 0 && (
          <Panel inset="md" className="text-sm text-muted-foreground">
            {typeof can?.usage === 'string' ? can.usage : hasPlan ? 'Plan usage unavailable' : 'Balance unavailable'}
          </Panel>
        )}

        {usage.credits && (
          <Panel inset="md" className="text-sm" data-testid="usage-credits" data-enabled={usage.credits.enabled}>
            <h3 className="text-sm font-semibold text-foreground">{usage.credits.remaining === null ? 'Overage' : 'Credits'}</h3>
            <p className="mt-1 text-xs text-muted-foreground">
              {creditsRead(usage.credits)}
            </p>
          </Panel>
        )}

        {usage.resets && (
          <Resets resets={usage.resets} windows={windows} provider={provider} profile={profile} now={now} />
        )}

        {usage.driving.map((d) => (
          <Spending key={d.span} driving={d} />
        ))}

        {can?.usage === true && (
          <>
            <ProviderCannot provider={provider} ability="usageReset" />
            <ProviderCannot provider={provider} ability="usageBreakdown" />
          </>
        )}

        </div>
      </div>
    </Overlay>
  );
}

/**
 * The figures themselves, so the top line holds one component and not six.
 *
 * One chip for each window the provider names for the line, rather than one
 * string, because each carries its OWN colour: a calm session beside a week at
 * 96% is exactly the case a single colour hides (bw-malh.5).
 *
 * Each is a real Button inside the badge, which is the pattern the report
 * chip already uses: a Badge renders a <span>, and a click handler on a span is
 * reachable by mouse and by nothing else: no tab stop, no Enter, and nothing
 * for a screen reader to announce or press. This chip is the only way into the
 * usage view in the whole app, so mouse-only would be the only way in
 * (bw-malh.7). The label it announces is the whole sentence, because "wk 22%"
 * read aloud is not a sentence.
 *
 * An account that is paid in advance has its balance there.
 *
 * Draws nothing at all when there is no plan behind the account: a chip
 * reading "—%" beside the cost would be a limit the user does not have.
 */
export function PlanChip({ usage, onOpen }: { usage: PlanUsage; onOpen: () => void }) {
  if (!usage.available) return null;
  const now = new Date();
  const chips = [
    ...chipWindows(usage.windows).map((w) => ({
      key: w.key,
      reads: chipReads(w),
      says: `${w.label}: ${windowReads(w, now)}`,
      percent: w.percent,
      severity: w.severity,
    })),
    ...usage.balances.map((balance) => ({
      key: `balance-${balance.currency}`,
      reads: balanceReads(balance),
      says: `Balance: ${balanceReads(balance)}`,
      percent: null,
      severity: balanceSeverity(balance),
    })),
  ];
  if (chips.length === 0) return null;
  const title = [...chips.map((chip) => chip.says), usage.windows.length ? 'View plan usage' : 'View usage'].join('\n');
  return (
    <span className={cn('flex items-center', CHIP_GAP)} data-testid="plan-chips">
      {chips.map((chip) => (
        <Tooltip key={chip.key} label={title}>
          <Badge variant={severityVariant(chip.severity)} appearance="light" size="sm">
            <Button
              type="button"
              variant="foreground"
              size="inherit"
              data-testid="plan-chip"
              data-window={chip.key}
              data-percent={chip.percent ?? ''}
              data-severity={chip.severity}
              aria-label={chip.says}
              onClick={onOpen}
            >
              {chip.reads}
            </Button>
          </Badge>
        </Tooltip>
      ))}
    </span>
  );
}
