/**
 * A workflow's runs (docs/designs/workflows.md): the Run dialog that starts
 * the workflow on items its Items command lists, and the list of runs that
 * follows each one from stage to stage.
 */
'use client';

import { useCallback, useEffect, useState } from 'react';

import Link from 'next/link';

import { ChevronDown, Play, Search, Workflow as WorkflowIcon } from 'lucide-react';

import { ToolButton } from '@/components/shell';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Collapsible, CollapsibleContent, CollapsibleTriggerRow } from '@/components/ui/collapsible';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Spinner } from '@/components/ui/spinner';
import { request, type CleanupDecision } from '@/lib/api';
import { onWorkbench } from '@/workbench/live-wire';
import { runsChangedIn } from '@/workbench/workflow-stage-chip';

import { WorktreeDecision } from './cleanup-conditions';
import { StateDot } from './library-list';
import { AgentFields, type WorkflowAgent } from './workflow-agent';

import type { Workflow } from './workflows-settings';

type Item = Record<string, unknown>;
export interface WorkflowRun {
  id: string;
  workflow: string;
  item: Item;
  stage: string;
  status: 'queued' | 'running' | 'waiting' | 'needs_owner' | 'done' | 'stopped';
  sessionId?: string | null;
  note?: string | null;
  cleanup?: CleanupDecision | null;
}

const API = '/api/workbench/workflow-runs';
const PAUSED = 'Paused: ';
const STATUS: Record<WorkflowRun['status'], { label: string; tone: 'good' | 'quiet' | 'warn' }> = {
  queued: { label: 'Queued', tone: 'quiet' },
  running: { label: 'Running', tone: 'good' },
  waiting: { label: 'Waiting', tone: 'quiet' },
  needs_owner: { label: 'Needs you', tone: 'warn' },
  done: { label: 'Done', tone: 'good' },
  stopped: { label: 'Stopped', tone: 'quiet' },
};

function text(value: unknown): string {
  return typeof value === 'string' || typeof value === 'number' ? String(value) : '';
}
/** What tells items apart, as the server keys them. */
function itemKey(item: Item): string {
  for (const key of ['identifier', 'id', 'key', 'branchName', 'url']) {
    if (text(item[key])) return text(item[key]);
  }
  return JSON.stringify(item);
}

/** The item's group, as its Items command named it; blank for none. */
function itemGroup(item: Item): string {
  return text(item.group).trim();
}

/**
 * Items in the order their command printed them, split by `group`: each group
 * where its first item came, and items without one last. No group at all gives
 * one list without a heading.
 */
export function groupItems(items: Item[]): { name: string; items: Item[] }[] {
  const groups = new Map<string, Item[]>();
  for (const item of items) {
    const name = itemGroup(item);
    groups.set(name, [...(groups.get(name) ?? []), item]);
  }
  const named = [...groups].filter(([name]) => name).map(([name, list]) => ({ name, items: list }));
  const loose = groups.get('') ?? [];
  if (!named.length) return [{ name: '', items: loose }];
  return loose.length ? [...named, { name: 'No group', items: loose }] : named;
}

function ItemRow({ item, picked, onPick }: { item: Item; picked: Set<string>; onPick: (keys: string[], on: boolean) => void }) {
  const key = itemKey(item);
  const id = `run-item-${key.replace(/[^a-zA-Z0-9-]/g, '-')}`;
  return (
    <li className="flex min-w-0 items-center gap-3 rounded-md px-2 py-1.5 hover:bg-surface-hover">
      <Checkbox id={id} checked={picked.has(key)} onCheckedChange={(on) => onPick([key], on === true)} />
      <label htmlFor={id} className="min-w-0 flex-1 cursor-pointer truncate text-sm">
        <span className="font-medium">{key}</span>
        {text(item.title) && <span className="text-t-secondary"> {text(item.title)}</span>}
      </label>
    </li>
  );
}

/**
 * The items to pick from. When the Items command gives items a `group`, each
 * group is a collapsible section with a tick that picks all of it; the first
 * group starts open, so the command decides which one that is by its order.
 */
function RunItems({ items, picked, onPick }: {
  items: Item[];
  picked: Set<string>;
  onPick: (update: (now: Set<string>) => Set<string>) => void;
}) {
  const pick = (keys: string[], on: boolean) => onPick((now) => {
    const next = new Set(now);
    for (const key of keys) { if (on) next.add(key); else next.delete(key); }
    return next;
  });
  const groups = groupItems(items);
  if (groups.length === 1 && !groups[0].name) {
    return (
      <ul className="max-h-80 min-w-0 space-y-1 overflow-y-auto">
        {items.map((item) => <ItemRow key={itemKey(item)} item={item} picked={picked} onPick={pick} />)}
      </ul>
    );
  }
  return (
    <div className="max-h-80 min-w-0 space-y-1 overflow-y-auto">
      {groups.map((group, index) => {
        const keys = group.items.map(itemKey);
        const count = keys.filter((key) => picked.has(key)).length;
        const state = count === 0 ? false : count === keys.length ? true : 'indeterminate';
        return (
          <Collapsible key={`${index}:${group.name}`} defaultOpen={index === 0} className="min-w-0">
            <div className="flex min-w-0 items-center gap-3 px-2 py-1.5">
              <Checkbox aria-label={`Select all in ${group.name}`} checked={state} onCheckedChange={() => pick(keys, state !== true)} />
              <CollapsibleTriggerRow className="min-w-0 flex-1">
                <span className="truncate">{group.name}</span>
                <span className="shrink-0 text-xs font-normal text-t-muted">
                  {count ? `${count} of ${keys.length}` : keys.length}
                </span>
              </CollapsibleTriggerRow>
            </div>
            <CollapsibleContent asChild>
              <ul className="min-w-0 space-y-1 pl-4">
                {group.items.map((item) => <ItemRow key={itemKey(item)} item={item} picked={picked} onPick={pick} />)}
              </ul>
            </CollapsibleContent>
          </Collapsible>
        );
      })}
    </div>
  );
}

async function act(body: Record<string, unknown>): Promise<Record<string, unknown>> {
  const response = await request(API, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  const answer = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error(text(answer.error) || `Request failed (${response.status})`);
  return answer;
}

/** The runs of one workflow, read again when the server says one of the project's runs changed. */
export function useWorkflowRuns(projectPath: string, workflow: string) {
  const [runs, setRuns] = useState<WorkflowRun[]>([]);
  const load = useCallback(async () => {
    const response = await request(`${API}?${new URLSearchParams({ projectPath })}`);
    if (!response.ok) return;
    const answer = (await response.json()) as { runs: WorkflowRun[] };
    setRuns(answer.runs.filter((run) => run.workflow === workflow));
  }, [projectPath, workflow]);
  useEffect(() => {
    void load();
    let missed = false;
    return onWorkbench({
      frame: (data) => {
        if (missed || runsChangedIn(data, projectPath)) {
          missed = false;
          void load();
        }
      },
      dropped: () => { missed = true; },
    });
  }, [load, projectPath]);
  return { runs, reload: load };
}

export function RunDialog({ open, onOpenChange, workflow, projectId, projectPath, onStarted }: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  workflow: Workflow;
  projectId: string;
  projectPath: string;
  onStarted: () => void;
}) {
  const [items, setItems] = useState<Item[] | null>(null);
  const [picked, setPicked] = useState<Set<string>>(() => new Set());
  const [error, setError] = useState('');
  const [starting, setStarting] = useState(false);
  const [agent, setAgent] = useState<WorkflowAgent | undefined>(workflow.agent);

  useEffect(() => {
    if (!open) return;
    let live = true;
    setItems(null);
    setPicked(new Set());
    setError('');
    act({ action: 'items', projectPath, workflow: workflow.id })
      .then((answer) => { if (live) setItems((answer.items as Item[]) ?? []); })
      .catch((e: Error) => { if (live) { setItems([]); setError(e.message); } });
    return () => { live = false; };
  }, [open, projectPath, workflow.id]);
  // Each time the dialog opens it starts from the workflow's own agent.
  const savedAgent = JSON.stringify(workflow.agent ?? null);
  useEffect(() => {
    if (open) setAgent(JSON.parse(savedAgent) ?? undefined);
  }, [open, savedAgent]);

  async function start() {
    setStarting(true);
    setError('');
    try {
      const chosen = (items ?? []).filter((item) => picked.has(itemKey(item)));
      await act({ action: 'start', projectId, projectPath, workflow: workflow.id, items: chosen, agent });
      onStarted();
      onOpenChange(false);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setStarting(false);
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-lg">
        <DialogHeader>
          <DialogTitle>Run {workflow.name}</DialogTitle>
          <DialogDescription>Each item gets its own worktree and chat.</DialogDescription>
        </DialogHeader>
        {items === null ? (
          <div className="flex justify-center py-6"><Spinner /></div>
        ) : items.length === 0 && !error ? (
          <p className="py-4 text-sm text-t-muted">No items to run.</p>
        ) : (
          <RunItems items={items} picked={picked} onPick={setPicked} />
        )}
        <div className="min-w-0 border-t border-border pt-2">
          <AgentFields agent={agent} onChange={setAgent} projectId={projectId} projectPath={projectPath} idPrefix="run" />
        </div>
        {error && <Panel tone="danger" role="alert" className="break-words text-sm text-danger">{error}</Panel>}
        <DialogFooter className="gap-2">
          <Button variant="outline" onClick={() => onOpenChange(false)}>Cancel</Button>
          <Button disabled={starting || picked.size === 0 || !agent || !!error && !items?.length} onClick={() => void start()}>
            <Play className="size-3.5" />
            Start
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/** How many runs the box shows until it is expanded. */
const COLLAPSED = 5;
type StatusFilter = 'all' | 'active' | 'needs_owner' | 'done' | 'stopped';
const STATUS_FILTERS: { value: StatusFilter; label: string }[] = [
  { value: 'all', label: 'All statuses' },
  { value: 'active', label: 'Active' },
  { value: 'needs_owner', label: 'Needs you' },
  { value: 'done', label: 'Done' },
  { value: 'stopped', label: 'Stopped' },
];
const ACTIVE: WorkflowRun['status'][] = ['queued', 'running', 'waiting'];
const ALL_STAGES = '*';

function statusMatches(run: WorkflowRun, filter: StatusFilter): boolean {
  if (filter === 'all') return true;
  if (filter === 'active') return ACTIVE.includes(run.status);
  return run.status === filter;
}

/**
 * A workflow's runs, newest first as the server sends them. The box shows the
 * newest few until it is expanded; the search and the Status and Stage filters
 * narrow the list before that limit.
 */
export function RunsList({ runs, workflow, projectId, onChanged }: {
  runs: WorkflowRun[];
  workflow: Workflow;
  projectId: string;
  onChanged: () => void;
}) {
  const [error, setError] = useState('');
  const [query, setQuery] = useState('');
  const [status, setStatus] = useState<StatusFilter>('all');
  const [stageFilter, setStageFilter] = useState(ALL_STAGES);
  const [expanded, setExpanded] = useState(false);
  async function run(action: 'continue' | 'stop', id: string) {
    setError('');
    try {
      await act({ action, run: id });
      onChanged();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }
  if (runs.length === 0) return null;
  const needle = query.trim().toLowerCase();
  const matching = runs.filter((r) => statusMatches(r, status)
    && (stageFilter === ALL_STAGES || r.stage === stageFilter)
    && (!needle || `${itemKey(r.item)} ${text(r.item.title)}`.toLowerCase().includes(needle)));
  const visible = expanded ? matching : matching.slice(0, COLLAPSED);
  // A run can sit in a stage the workflow no longer has; it still gets a choice.
  const stages = [
    ...workflow.stages.map((s) => ({ id: s.id, name: s.name || s.id })),
    ...[...new Set(runs.map((r) => r.stage))].filter((id) => !workflow.stages.some((s) => s.id === id)).map((id) => ({ id, name: id })),
  ];
  return (
    <section className="mt-8 min-w-0" data-testid="workflow-runs">
      <h2 className="mb-2 flex items-baseline gap-2 text-sm font-semibold text-t-secondary">
        Runs
        <span className="text-xs font-normal text-t-muted">{runs.length}</span>
      </h2>
      {error && <Panel tone="danger" role="alert" className="mb-2 text-sm text-danger">{error}</Panel>}
      <div className="min-w-0 rounded-lg border border-border">
        <div className="flex min-w-0 flex-wrap items-center gap-2 border-b border-border p-2">
          <Input
            containerClassName="min-w-40 flex-1"
            size="sm"
            start={<Search className="size-3.5 text-t-muted" />}
            aria-label="Search runs"
            placeholder="Search runs"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          <Select value={status} onValueChange={(v) => setStatus(v as StatusFilter)}>
            <SelectTrigger aria-label="Status" className="h-8 w-auto min-w-32 flex-1 sm:flex-none">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {STATUS_FILTERS.map((f) => <SelectItem key={f.value} value={f.value}>{f.label}</SelectItem>)}
            </SelectContent>
          </Select>
          <Select value={stageFilter} onValueChange={setStageFilter}>
            <SelectTrigger aria-label="Stage" className="h-8 w-auto min-w-32 flex-1 sm:flex-none">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value={ALL_STAGES}>All stages</SelectItem>
              {stages.map((s) => <SelectItem key={s.id} value={s.id}>{s.name}</SelectItem>)}
            </SelectContent>
          </Select>
        </div>
        {matching.length === 0 ? (
          <p className="px-3 py-4 text-center text-sm text-t-muted">No runs match</p>
        ) : (
          <ul className="divide-y divide-border">
            {visible.map((r) => {
              // A run waiting on a stopped account is still running, but it reads as paused.
              const paused = r.status === 'running' && r.note?.startsWith(PAUSED) ? r.note.slice(PAUSED.length) : null;
              const label = paused !== null ? { label: 'Paused', tone: 'warn' as const } : STATUS[r.status] ?? STATUS.running;
              const note = paused !== null ? paused.charAt(0).toUpperCase() + paused.slice(1) : r.note;
              const stage = workflow.stages.find((s) => s.id === r.stage)?.name ?? r.stage;
              return (
                <li key={r.id} data-testid="workflow-run" className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2.5">
                  <div className="min-w-0 flex-1">
                    <div className="truncate text-sm">
                      <span className="font-medium">{itemKey(r.item)}</span>
                      {text(r.item.title) && <span className="text-t-secondary"> {text(r.item.title)}</span>}
                    </div>
                    <div className="flex min-w-0 items-center gap-1.5 text-xs text-t-muted">
                      <StateDot tone={label.tone} />
                      <span>{label.label}</span>
                      <span aria-hidden="true">·</span>
                      <span className="truncate">{stage}</span>
                    </div>
                    {note && <p className="mt-0.5 break-words text-xs text-t-muted">{note}</p>}
                    {r.cleanup && <WorktreeDecision decision={r.cleanup} />}
                  </div>
                  <div className="flex shrink-0 items-center gap-1">
                    {r.status === 'needs_owner' && (
                      <Button size="sm" variant="outline" onClick={() => void run('continue', r.id)}>Continue</Button>
                    )}
                    {(r.status === 'queued' || r.status === 'running' || r.status === 'waiting' || r.status === 'needs_owner') && (
                      <Button size="sm" variant="ghost" onClick={() => void run('stop', r.id)}>Stop</Button>
                    )}
                    {r.sessionId && (
                      <Button size="sm" variant="ghost" asChild>
                        <Link href={`/project?id=${encodeURIComponent(projectId)}&tab=chat&chat=${encodeURIComponent(r.sessionId)}`}>Open chat</Link>
                      </Button>
                    )}
                  </div>
                </li>
              );
            })}
          </ul>
        )}
        {matching.length > COLLAPSED && (
          <button
            type="button"
            aria-expanded={expanded}
            onClick={() => setExpanded((on) => !on)}
            className="group/more flex w-full items-center justify-center gap-1.5 border-t border-border px-3 py-2 text-xs font-medium text-t-secondary transition-colors hover:bg-surface-hover hover:text-t-primary focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
          >
            {expanded ? 'Show fewer' : `Show all ${matching.length} runs`}
            <ChevronDown aria-hidden="true" className={`size-3.5 transition-transform ${expanded ? 'rotate-180' : ''}`} />
          </button>
        )}
      </div>
    </section>
  );
}

/** The project's workflows as menu items, each opening its Run dialog. The
 *  chat toolbar shows them under its own button, or, on a phone, under the
 *  More tools menu. Call `load` when the menu opens, so a workflow saved in
 *  settings shows; render `dialog` outside the menu. */
export function useWorkflowMenu(projectId: string, projectPath: string) {
  const [workflows, setWorkflows] = useState<Workflow[] | null>(null);
  const [error, setError] = useState('');
  const [chosen, setChosen] = useState<Workflow | null>(null);
  const [running, setRunning] = useState(false);
  const load = useCallback(async () => {
    setError('');
    try {
      const response = await request(`/api/settings/workflows?${new URLSearchParams({ path: projectPath })}`);
      if (!response.ok) throw new Error(`Couldn’t load workflows (${response.status})`);
      setWorkflows(((await response.json()) as { workflows: Workflow[] }).workflows);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }, [projectPath]);
  const items = error ? (
    <p className="px-2 py-1.5 text-sm text-danger">{error}</p>
  ) : workflows === null ? (
    <div className="flex justify-center py-2"><Spinner /></div>
  ) : workflows.length === 0 ? (
    <DropdownMenuItem asChild>
      <Link href={`/project?id=${encodeURIComponent(projectId)}&settings=workflows`}>No workflows yet. Add one in settings</Link>
    </DropdownMenuItem>
  ) : (
    workflows.map((w) => (
      <DropdownMenuItem key={w.id} onSelect={() => { setChosen(w); setRunning(true); }}>
        <Play className="size-3.5" />
        <span className="truncate">{w.name}</span>
      </DropdownMenuItem>
    ))
  );
  const dialog = chosen && (
    <RunDialog open={running} onOpenChange={setRunning} workflow={chosen} projectId={projectId} projectPath={projectPath} onStarted={() => {}} />
  );
  return { load, items, dialog };
}

/** The chat toolbar's way to start a workflow on a wide screen. */
export function WorkflowsToolButton({ projectId, projectPath }: { projectId: string; projectPath: string }) {
  const { load, items, dialog } = useWorkflowMenu(projectId, projectPath);
  return (
    <>
      <DropdownMenu onOpenChange={(open) => { if (open) void load(); }}>
        <DropdownMenuTrigger asChild>
          <ToolButton icon={<WorkflowIcon />} label="Run a workflow" className="h-10 w-10 sm:h-8 sm:w-8" data-testid="run-workflow" />
        </DropdownMenuTrigger>
        <DropdownMenuContent align="start" className="w-64">
          <DropdownMenuLabel>Run a workflow</DropdownMenuLabel>
          {items}
        </DropdownMenuContent>
      </DropdownMenu>
      {dialog}
    </>
  );
}
