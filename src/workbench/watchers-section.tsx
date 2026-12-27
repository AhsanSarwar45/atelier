'use client';

/**
 * The chat's watchers in its details (docs/designs/watchers-and-topics.md):
 * guards that check the chat's stops, and the Scribe that keeps its ledger.
 * Each run is one model call on the account, model and effort shown, and
 * each card says what the watcher's week cost and how often its notes were
 * acted on, with Pause or Resume, Run now, Stop, Account and model, Settings
 * (when it runs, where its notes go and its limits) and Delete.
 */

import { forwardRef, useCallback, useEffect, useState, type ComponentProps } from 'react';

import Link from 'next/link';
import { useSearchParams } from 'next/navigation';

import { AlertTriangle, BarChart3, Clock, Cpu, Eye, Gauge, NotebookPen, Pause, Play, Plus, RotateCw, Settings2, SlidersHorizontal, Square, Trash2, UserRound, Zap } from 'lucide-react';

import {
  settingsDraftOf,
  settingsOfDraft,
  WatcherSettingsFields,
  type SettingsDraft,
  type WatcherDelivery,
  type WatcherKind,
  type WatcherLimits,
  type WatcherSettings,
  type WatcherTriggers,
} from '@/components/settings/watcher-settings-fields';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Tooltip } from '@/components/ui/tooltip';
import { request } from '@/lib/api';
import { cn } from '@/lib/utils';
import { AgentCard, CardAction, CardActions, CardStat, GroupedCardList } from '@/workbench/agent-card';
import { ChoiceSubmenu, PickedMark, accountOptions, modelAndEffortOptions, useAccounts, useOffered } from '@/workbench/agent-choice';
import { chatState, type ChatState } from '@/workbench/chat-state';
import { forHowLong } from '@/workbench/elapsed';
import { ModelIcon } from '@/workbench/model-icon';
import { SYSTEM_PROFILE, type Provider, type ProfileChoice } from '@/workbench/protocol';
import { ProviderIcon } from '@/workbench/provider-icon';
import { useModelName, useProviderList, useProviders, type ProviderInfo } from '@/workbench/providers';
import { useNow } from '@/workbench/subagent-panel';
import { WatcherHistory } from '@/workbench/watcher-history';

export type WatcherRow = {
  id: string;
  name: string;
  status: 'idle' | 'checking' | 'warned' | 'error';
  lastRun: string | null;
  warnings: number;
  paused: boolean;
  /** How many times it has run on this chat, and how many entries those runs recorded. */
  runs?: number;
  entries?: number;
  /** The account, model and effort its chat runs on: the watched chat's own unless changed. */
  provider?: string | null;
  profile?: string | null;
  model?: string | null;
  effort?: string | null;
  /** The run in flight, while it is checking. */
  current?: { chat: string; chatName?: string | null; trigger: string; since: string } | null;
  /** Its last seven days: runs, dollars, how many calls had no stated cost, notes raised, and notes acted on. */
  stats?: { runs: number; cost: number; unknownCost?: number; notes: number; acted: number } | null;
  /** Under one note in five acted on this week. */
  rarelyUseful?: boolean;
  /** Why the app paused it, such as three failed runs in a row. */
  pausedReason?: string | null;
  /** Why its account could not run its last run, such as an expired sign-in. */
  unavailable?: string | null;
  /** Its settings, each completed from its kind's defaults by the server. */
  kind?: WatcherKind;
  triggers?: WatcherTriggers;
  delivery?: WatcherDelivery;
  limits?: WatcherLimits;
  judge?: boolean;
  askWhy?: boolean;
};

/** "12 runs · $0.84 · 10 notes · 10% acted": a watcher's week. */
export function weekLine(stats: NonNullable<WatcherRow['stats']>): string {
  const stated = `$${stats.cost.toFixed(2)}`;
  const cost = !stats.unknownCost ? stated : stats.cost > 0 ? `at least ${stated}` : 'cost unknown';
  const parts = [`${stats.runs} ${stats.runs === 1 ? 'run' : 'runs'}`, cost];
  if (stats.notes > 0) {
    parts.push(`${stats.notes} ${stats.notes === 1 ? 'note' : 'notes'}`);
    parts.push(`${Math.round((stats.acted / stats.notes) * 100)}% acted`);
  }
  return parts.join(' · ');
}

/** "just now", "5 min ago", "3 h ago", "2 d ago". */
export function since(at: string, now = Date.now()): string {
  const seconds = Math.max(0, Math.round((now - Date.parse(at)) / 1000));
  if (!Number.isFinite(seconds)) return '';
  if (seconds < 60) return 'just now';
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ago`;
  if (seconds < 86400) return `${Math.floor(seconds / 3600)} h ago`;
  return `${Math.floor(seconds / 86400)} d ago`;
}

/** Where a watcher stands, in the chip every agent card wears. */
function watcherState(row: WatcherRow): ChatState {
  if (row.paused) return chatState({ state: 'stopped', label: 'Paused' });
  if (row.status === 'checking') {
    const since = row.current?.since ? Date.parse(row.current.since) : null;
    const what = row.current?.chatName || row.current?.chat;
    return chatState({ state: 'running_tool', label: what ? `Checking ${what}` : 'Checking', since });
  }
  if (row.status === 'error') return chatState({ state: 'errored', label: 'Error' });
  if (row.status === 'warned') return chatState({ state: 'idle', label: 'Warned' });
  return chatState({ state: 'idle', label: 'Idle' });
}

/** What changing a watcher's account and model saves. */
export type RunsOn = { provider: Provider; profileId: string | null; model: string | null; effort: string | null };

type Choices = { accounts: Partial<Record<Provider, ProfileChoice[]>>; providers: ProviderInfo[] };

/** The account's own name, when the provider has more than one. */
function accountName(row: WatcherRow, accounts: Choices['accounts']): string | null {
  const listed = row.provider ? accounts[row.provider as Provider] ?? [] : [];
  const profile = row.profile ?? SYSTEM_PROFILE;
  const found = listed.find((one) => one.id === profile);
  if (found) return listed.length > 1 ? found.name : null;
  return row.profile && row.profile !== SYSTEM_PROFILE ? row.profile : null;
}

/**
 * The account, model and effort a watcher's runs use, from the same rows
 * the Workers picker uses. A change applies from its next run.
 */
function RunsOnMenu({
  row,
  provider,
  sessionId,
  choices,
  onConfigure,
}: {
  row: WatcherRow;
  provider: Provider;
  sessionId: string;
  choices: Choices;
  onConfigure: (id: string, runsOn: RunsOn) => void;
}) {
  const [open, setOpen] = useState(false);
  const current: RunsOn = {
    provider,
    profileId: row.profile ?? null,
    model: row.model ?? null,
    effort: row.effort ?? null,
  };
  const picked = `${current.provider}:${current.profileId ?? SYSTEM_PROFILE}`;
  const options = accountOptions(choices.accounts, choices.providers);
  if (!options.some((o) => o.value === picked)) {
    options.push({ value: picked, label: current.profileId ?? current.provider, provider: current.provider, profileId: current.profileId ?? SYSTEM_PROFILE });
  }
  const save = (change: Partial<RunsOn>) => onConfigure(row.id, { ...current, ...change });
  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <Tooltip label="Account and model">
        <DropdownMenuTrigger asChild>
          <Button size="icon" variant="ghost" className="size-6 text-muted-foreground" aria-label="Account and model">
            <SlidersHorizontal className="h-3.5 w-3.5" aria-hidden="true" />
          </Button>
        </DropdownMenuTrigger>
      </Tooltip>
      <DropdownMenuContent align="start" className="w-64">
        <DropdownMenuLabel className="text-xs text-muted-foreground">Account</DropdownMenuLabel>
        {options.map((option) => (
          <DropdownMenuItem
            key={option.value}
            role="menuitemradio"
            aria-checked={option.value === picked}
            onSelect={() =>
              save({
                provider: option.provider,
                profileId: option.profileId,
                // A model belongs to its provider: another provider starts on its default.
                ...(option.provider === current.provider ? {} : { model: null, effort: null }),
              })
            }
            className="gap-2"
          >
            <PickedMark picked={option.value === picked} testid="watcher-runs-on-account" />
            <ProviderIcon provider={option.provider} className="size-3.5" />
            <span className={cn('min-w-0 truncate', option.value === picked && 'font-semibold')}>{option.label}</span>
          </DropdownMenuItem>
        ))}
        <DropdownMenuSeparator />
        {open && <ModelRows sessionId={sessionId} current={current} save={save} />}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Model and Effort, from what the watcher's account offers; read while the menu is open. */
function ModelRows({ sessionId, current, save }: { sessionId: string; current: RunsOn; save: (change: Partial<RunsOn>) => void }) {
  const offered = useOffered(sessionId, current.provider, current.profileId);
  const { makers } = useProviderList();
  const { models, efforts } = modelAndEffortOptions(makers, offered, current.model, current.effort);
  return (
    <>
      <ChoiceSubmenu
        icon={<ModelIcon provider={current.provider} model={current.model} />}
        label="Watcher model"
        name="Model"
        testid="watcher-runs-on-model-picker"
        current={current.model ?? 'default'}
        options={models}
        onPick={(value) => save({ model: value === 'default' ? null : value })}
      />
      <ChoiceSubmenu
        icon={<Gauge />}
        label="Watcher effort"
        name="Effort"
        testid="watcher-runs-on-effort-picker"
        current={current.effort ?? 'default'}
        options={efforts}
        onPick={(value) => save({ effort: value === 'default' ? null : value })}
      />
    </>
  );
}

interface WatcherActions {
  onPause: (id: string) => void;
  onResume: (id: string) => void;
  onRun: (id: string) => void;
  onStop: (id: string) => void;
  onDelete: (id: string) => void;
  onConfigure: (id: string, runsOn: RunsOn) => void;
  /** Saves this watcher's settings; resolves to an error to show, if any. */
  onSettings?: (id: string, settings: WatcherSettings) => Promise<string | null | undefined | void>;
  /** Opens this watcher's history. */
  onOpen?: (id: string) => void;
}

/** This watcher's own settings: the fields a preset has, saved for this watcher only. */
function SettingsDialog({
  row,
  open,
  onOpenChange,
  onSettings,
}: {
  row: WatcherRow;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onSettings: NonNullable<WatcherActions['onSettings']>;
}) {
  const kind: WatcherKind = row.kind ?? 'guard';
  const given = { triggers: row.triggers, delivery: row.delivery, limits: row.limits, judge: row.judge, askWhy: row.askWhy };
  const [draft, setDraft] = useState<SettingsDraft>(() => settingsDraftOf(kind, given));
  const [touched, setTouched] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  // The watcher as last read: a change made elsewhere (the command line, another window) shows until a field is edited.
  const latest = JSON.stringify(settingsDraftOf(kind, given));
  useEffect(() => {
    if (!open) {
      setTouched(false);
      setError(null);
      return;
    }
    if (!touched) setDraft(JSON.parse(latest) as SettingsDraft);
  }, [open, touched, latest]);
  const save = async () => {
    const read = settingsOfDraft(draft);
    if ('error' in read) return setError(read.error);
    setSaving(true);
    const failed = await onSettings(row.id, read.settings);
    setSaving(false);
    if (failed) return setError(failed);
    onOpenChange(false);
  };
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle>{row.name} settings</DialogTitle>
          <DialogDescription>For this watcher on this chat only. Its preset stays as it is.</DialogDescription>
        </DialogHeader>
        <WatcherSettingsFields
          kind={kind}
          draft={draft}
          idPrefix={`watcher-${row.id}`}
          onChange={(change) => {
            setTouched(true);
            setDraft((was) => ({ ...was, ...change }));
          }}
        />
        {error && (
          <p role="alert" className="text-xs text-destructive">
            {error}
          </p>
        )}
        <DialogFooter>
          <Button variant="outline" size="sm" onClick={() => onOpenChange(false)}>
            Cancel
          </Button>
          <Button size="sm" disabled={saving} onClick={() => void save()}>
            Save
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

function WatcherCard({
  row,
  now,
  sessionId,
  choices,
  onPause,
  onResume,
  onRun,
  onStop,
  onDelete,
  onConfigure,
  onSettings,
  onOpen,
}: WatcherActions & { row: WatcherRow; now: number; sessionId: string; choices: Choices }) {
  const [deleting, setDeleting] = useState(false);
  const [editing, setEditing] = useState(false);
  const model = useModelName()(row.model);
  const account = accountName(row, choices.accounts);
  const checking = row.status === 'checking';
  const started = row.current?.since ? Date.parse(row.current.since) : null;
  return (
    <>
      <AgentCard
        key={row.id}
        kind="watcher"
        kindLabel="watcher"
        icon={<Eye className="h-3.5 w-3.5" aria-hidden="true" />}
        name={row.name}
        onOpen={onOpen ? () => onOpen(row.id) : undefined}
        openLabel={`Open ${row.name} history`}
        openTestId="watcher-open-history"
        quiet={row.paused}
        state={watcherState(row)}
        badge={
          row.rarelyUseful ? (
            <Tooltip label="Under one note in five was acted on this week">
              <span data-slot="watcher-rarely-useful" className="shrink-0 rounded-sm bg-warning/15 px-1 text-[10px] font-medium text-warning">
                Rarely useful
              </span>
            </Tooltip>
          ) : undefined
        }
        after={
          row.paused && row.pausedReason ? (
            <span data-slot="watcher-paused-reason" className="block min-w-0 truncate text-[11px] text-muted-foreground">
              {row.pausedReason}
            </span>
          ) : !row.paused && row.unavailable ? (
            <span data-slot="watcher-unavailable-reason" className="block min-w-0 truncate text-[11px] text-muted-foreground" title={row.unavailable}>
              {row.unavailable}
            </span>
          ) : undefined
        }
        stats={
          <>
            {model && (
              <CardStat icon={Cpu} slot="agent-card-model" tip={row.model ?? undefined} shrink>
                {model}
              </CardStat>
            )}
            {row.effort && (
              <CardStat icon={Gauge} slot="agent-card-effort" tip="Effort">
                {row.effort}
              </CardStat>
            )}
            {account && (
              <CardStat icon={UserRound} slot="agent-card-account" tip="Account" shrink>
                {account}
              </CardStat>
            )}
            {checking && started !== null ? (
              <CardStat icon={Clock} slot="agent-card-for" tip="Checking for">
                {forHowLong(Math.max(0, (now - started) / 1000))}
              </CardStat>
            ) : (
              <CardStat icon={Clock} slot="watcher-last-run" tip="Last run">
                {row.lastRun ? since(row.lastRun, now) : 'Not run yet'}
              </CardStat>
            )}
            {row.stats ? (
              <CardStat icon={BarChart3} slot="watcher-stats" tip="This week">
                {weekLine(row.stats)}
              </CardStat>
            ) : (
              (row.runs ?? 0) > 0 && (
                <CardStat icon={RotateCw} slot="watcher-runs" tip="Runs">
                  {row.runs}
                </CardStat>
              )
            )}
            {(row.entries ?? 0) > 0 && (
              <CardStat icon={NotebookPen} slot="watcher-entries" tip="Entries recorded">
                {row.entries}
              </CardStat>
            )}
            {row.warnings > 0 && (
              <CardStat icon={AlertTriangle} slot="watcher-warnings" tip="Warnings">
                <span className="text-warning">{row.warnings}</span>
              </CardStat>
            )}
          </>
        }
        actions={
          <CardActions>
            {row.paused ? (
              <CardAction label="Resume" icon={Play} onClick={() => onResume(row.id)} />
            ) : (
              <CardAction label="Pause" icon={Pause} onClick={() => onPause(row.id)} />
            )}
            <CardAction label="Run now" icon={Zap} disabled={checking} onClick={() => onRun(row.id)} />
            {checking && <CardAction label="Stop" icon={Square} onClick={() => onStop(row.id)} />}
            {row.provider && <RunsOnMenu row={row} provider={row.provider} sessionId={sessionId} choices={choices} onConfigure={onConfigure} />}
            {onSettings && <CardAction label="Settings" icon={Settings2} onClick={() => setEditing(true)} />}
            <span className="ml-auto" />
            <CardAction label="Delete watcher" icon={Trash2} onClick={() => setDeleting(true)} />
          </CardActions>
        }
      />
      {onSettings && <SettingsDialog row={row} open={editing} onOpenChange={setEditing} onSettings={onSettings} />}
      <AlertDialog open={deleting} onOpenChange={setDeleting}>
        <AlertDialogContent>
          <AlertDialogTitle>Delete {row.name}?</AlertDialogTitle>
          <AlertDialogDescription>The watcher and what it has checked will be deleted.</AlertDialogDescription>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={() => onDelete(row.id)}>Delete</AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}

export function WatchersList({
  watchers,
  sessionId = '',
  accounts = {},
  providers = [],
  onAdd,
  loading = false,
  failed = false,
  onRetry,
  ...actions
}: WatcherActions & {
  watchers: WatcherRow[];
  /** True until the first read arrives, so an empty list is not shown as "No watchers". */
  loading?: boolean;
  /** True when the first read failed, so there is nothing to show. */
  failed?: boolean;
  onRetry?: () => void;
  /** The watched chat, asked which models a watcher's account offers. */
  sessionId?: string;
  accounts?: Choices['accounts'];
  providers?: ProviderInfo[];
  onAdd?: () => void;
}) {
  const now = useNow(watchers.some((row) => row.status === 'checking'));
  if (loading) {
    return (
      <p role="status" className="text-xs text-muted-foreground">
        Loading…
      </p>
    );
  }
  if (failed) {
    return (
      <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <span role="alert">{"Couldn't load watchers"}</span>
        {onRetry && (
          <Button variant="outline" size="xs" onClick={onRetry}>
            Retry
          </Button>
        )}
      </div>
    );
  }
  if (watchers.length === 0) {
    return (
      <div className="flex flex-wrap items-center gap-2 text-xs text-muted-foreground">
        <span>No watchers</span>
        <AddWatcherButton onClick={() => onAdd?.()} />
      </div>
    );
  }
  const choices = { accounts, providers };
  return (
    <GroupedCardList
      testId="watchers-list"
      live={watchers.filter((row) => !row.paused)}
      finished={watchers.filter((row) => row.paused)}
      finishedWord="paused"
      keyOf={(row) => row.id}
      draw={(row) => <WatcherCard key={row.id} row={row} now={now} sessionId={sessionId} choices={choices} {...actions} />}
    />
  );
}

// Forwards its ref: the presets menu hangs off it.
const AddWatcherButton = forwardRef<HTMLButtonElement, ComponentProps<typeof Button>>(function AddWatcherButton(props, ref) {
  return (
    <Button ref={ref} variant="outline" size="xs" className="self-start" {...props}>
      <Plus className="h-3.5 w-3.5" aria-hidden="true" />
      Add watcher
    </Button>
  );
});

async function ask<T>(body: Record<string, unknown>): Promise<T | null> {
  try {
    const res = await request('/api/workbench/watchers', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (!res.ok) return null;
    return (await res.json()) as T;
  } catch {
    return null;
  }
}

/** Asks, and resolves to the server's error, or null when it was done. */
async function askOrError(body: Record<string, unknown>): Promise<string | null> {
  try {
    const res = await request('/api/workbench/watchers', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (res.ok) return null;
    const answer = (await res.json().catch(() => null)) as { error?: string } | null;
    return answer?.error ?? "Couldn't save the settings";
  } catch {
    return "Couldn't save the settings";
  }
}

/** The watchers of chat `sessionId`, read every five seconds while shown, and faster while one checks. */
export function WatchersSection({ sessionId }: { sessionId: string }) {
  const [watchers, setWatchers] = useState<WatcherRow[]>([]);
  // Whether the first read has arrived, so the list does not claim "No watchers" while it loads.
  const [read, setRead] = useState<'loading' | 'failed' | 'ready'>('loading');
  const [presets, setPresets] = useState<{ id: string; name: string }[]>([]);
  const [menu, setMenu] = useState(false);
  // The watcher whose history is open, by id.
  const [history, setHistory] = useState<string | null>(null);
  const shown = watchers.find((row) => row.id === history);
  const accounts = useAccounts();
  const providers = useProviders();
  const params = useSearchParams();
  // The presets live in the project's settings, opened over this page.
  const presetsHref = (() => {
    const next = new URLSearchParams(params?.toString() ?? '');
    next.set('settings', 'watchers');
    next.delete('pitem');
    return `/project?${next.toString()}`;
  })();

  const load = useCallback(async () => {
    const answer = await ask<{ watchers: WatcherRow[] }>({ action: 'list', session: sessionId });
    if (answer) {
      setWatchers(answer.watchers ?? []);
    }
    // A failed refresh keeps what was read; only a failed first read is shown.
    setRead((was) => (answer ? 'ready' : was === 'ready' ? 'ready' : 'failed'));
  }, [sessionId]);

  useEffect(() => {
    setWatchers([]);
    setRead('loading');
  }, [sessionId]);

  // Faster while one checks, so its chat and its result show as they come.
  const busy = watchers.some((row) => row.status === 'checking');
  useEffect(() => {
    if (!sessionId) return;
    void load();
    const timer = setInterval(() => void load(), busy ? 1500 : 5000);
    return () => clearInterval(timer);
  }, [sessionId, load, busy]);

  const act = useCallback(
    async (action: string, watcher: string) => {
      await ask({ action, session: sessionId, watcher });
      await load();
    },
    [sessionId, load],
  );

  const openMenu = useCallback(async () => {
    const answer = await ask<{ presets: { id: string; name: string }[] }>({ action: 'presets', session: sessionId });
    setPresets(answer?.presets ?? []);
    setMenu(true);
  }, [sessionId]);

  const add = useCallback(
    async (preset: string) => {
      setMenu(false);
      await ask({ action: 'add', session: sessionId, preset });
      await load();
    },
    [sessionId, load],
  );

  const offered = presets.filter((preset) => !watchers.some((row) => row.id === preset.id));

  return (
    <div className="flex flex-col gap-1.5">
      <WatchersList
        watchers={watchers}
        loading={read === 'loading'}
        failed={read === 'failed'}
        onRetry={() => {
          setRead('loading');
          void load();
        }}
        onPause={(id) => void act('pause', id)}
        onResume={(id) => void act('resume', id)}
        onRun={(id) => void act('run', id)}
        onStop={(id) => void act('stop', id)}
        onDelete={(id) => void act('remove', id)}
        onConfigure={(id, runsOn) => void ask({ action: 'configure', session: sessionId, watcher: id, runsOn }).then(load)}
        onOpen={setHistory}
        onSettings={async (id, settings) => {
          const answer = await askOrError({ action: 'settings', session: sessionId, watcher: id, settings });
          await load();
          return answer;
        }}
        sessionId={sessionId}
        accounts={accounts}
        providers={providers}
        onAdd={() => void openMenu()}
      />
      <DropdownMenu open={menu} onOpenChange={(next) => (next ? void openMenu() : setMenu(false))}>
        {watchers.length > 0 ? (
          <DropdownMenuTrigger asChild>
            <AddWatcherButton />
          </DropdownMenuTrigger>
        ) : (
          // The empty list draws its own button; the menu hangs off this anchor.
          <DropdownMenuTrigger asChild>
            <span aria-hidden className="h-0 w-0" />
          </DropdownMenuTrigger>
        )}
        <DropdownMenuContent align="start">
          {offered.length === 0 && <DropdownMenuItem disabled>All presets added</DropdownMenuItem>}
          {offered.map((preset) => (
            <DropdownMenuItem key={preset.id} onSelect={() => void add(preset.id)}>
              {preset.name}
            </DropdownMenuItem>
          ))}
          <DropdownMenuSeparator />
          <DropdownMenuItem asChild>
            <Link href={presetsHref}>
              <Settings2 aria-hidden="true" />
              Edit presets…
            </Link>
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
      {shown && (
        <WatcherHistory
          sessionId={sessionId}
          watcher={{ id: shown.id, name: shown.name }}
          open
          onOpenChange={(open) => !open && setHistory(null)}
        />
      )}
    </div>
  );
}
