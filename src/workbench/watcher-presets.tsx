'use client';

/**
 * The watcher presets editor, opened from the Add watcher menu. Lists every
 * preset a chat in this project is offered; a built-in shows its prompt and
 * triggers and can be changed, which saves a copy for this project or every
 * project. A changed built-in resets to its default; a preset of the owner's
 * own is duplicated or deleted. A watcher keeps the copy it was added with,
 * so a change reaches only watchers added afterwards.
 */

import { useCallback, useEffect, useMemo, useState } from 'react';

import { Copy, Plus, RotateCcw, Trash2 } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { Input } from '@/components/ui/input';
import { RadioGroup, RadioGroupItem } from '@/components/ui/radio-group';
import { Switch } from '@/components/ui/switch';
import { Textarea } from '@/components/ui/textarea';
import { request } from '@/lib/api';
import { cn } from '@/lib/utils';

type Place = 'project' | 'install';

export type WatcherPreset = {
  id: string;
  name: string;
  prompt: string;
  scope: 'tree' | 'chat';
  triggers: { events: string[]; intervalSeconds: number; toolCalls: number };
  builtIn: boolean;
  savedIn: Place | null;
  /** What deleting this saved preset brings back, if anything. */
  replaces: WatcherPreset | null;
};

export const EVENTS: { id: string; label: string }[] = [
  { id: 'turn-end', label: 'A turn ends' },
  { id: 'compaction', label: 'The chat compacts' },
  { id: 'worker-report', label: 'A worker reports' },
];

type Draft = {
  /** The preset's id, or null for one not saved yet. */
  id: string | null;
  name: string;
  prompt: string;
  events: string[];
  minutes: string;
  toolCalls: string;
  tree: boolean;
  place: Place;
};

function draftOf(preset: WatcherPreset): Draft {
  const { intervalSeconds, toolCalls } = preset.triggers;
  return {
    id: preset.id,
    name: preset.name,
    prompt: preset.prompt,
    events: [...preset.triggers.events],
    minutes: intervalSeconds > 0 ? String(Math.round(intervalSeconds / 60)) : '',
    toolCalls: toolCalls > 0 ? String(toolCalls) : '',
    tree: preset.scope !== 'chat',
    place: preset.savedIn ?? 'project',
  };
}

const BLANK: Draft = { id: null, name: '', prompt: '', events: ['turn-end'], minutes: '', toolCalls: '', tree: true, place: 'project' };

/** A free id made from `name`: "API guard" is api-guard, or api-guard-2 when that is taken. */
export function idFor(name: string, taken: string[]): string {
  const base = name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 36) || 'watcher';
  if (!taken.includes(base)) return base;
  let n = 2;
  while (taken.includes(`${base}-${n}`)) n += 1;
  return `${base}-${n}`;
}

/** What the list says about where a preset comes from. */
export function sourceLabel(preset: WatcherPreset): string {
  if (preset.savedIn === null) return 'Built in';
  if (preset.replaces?.builtIn) return 'Edited';
  return preset.savedIn === 'install' ? 'All projects' : 'This project';
}

async function post<T>(body: Record<string, unknown>): Promise<{ data?: T; error?: string }> {
  try {
    const res = await request('/api/workbench/watchers', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
    });
    const json = (await res.json().catch(() => ({}))) as T & { error?: string };
    if (!res.ok) return { error: json.error ?? `The app answered ${res.status}` };
    return { data: json };
  } catch (error) {
    return { error: error instanceof Error ? error.message : String(error) };
  }
}

function whole(text: string): number | null {
  if (text.trim() === '') return 0;
  const value = Number(text);
  return Number.isInteger(value) && value >= 0 ? value : null;
}

export function WatcherPresetsDialog({
  sessionId,
  open,
  onOpenChange,
}: {
  sessionId: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const [presets, setPresets] = useState<WatcherPreset[]>([]);
  const [picked, setPicked] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft>(BLANK);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(
    async (select?: string | null) => {
      const answer = await post<{ presets: WatcherPreset[] }>({ action: 'presets', session: sessionId });
      if (answer.error) return setError(answer.error);
      const all = answer.data?.presets ?? [];
      setPresets(all);
      const next = all.find((p) => p.id === select) ?? all[0];
      setPicked(next?.id ?? null);
      setDraft(next ? draftOf(next) : BLANK);
    },
    [sessionId],
  );

  useEffect(() => {
    if (!open) return;
    setError(null);
    void load();
  }, [open, load]);

  const current = presets.find((p) => p.id === picked) ?? null;
  const changed = useMemo(() => {
    if (!current) return true;
    return JSON.stringify(draftOf(current)) !== JSON.stringify(draft);
  }, [current, draft]);

  const pick = (preset: WatcherPreset) => {
    setError(null);
    setPicked(preset.id);
    setDraft(draftOf(preset));
  };

  const startNew = (from?: Draft) => {
    setError(null);
    setPicked(null);
    setDraft(from ? { ...from, id: null, name: `${from.name} copy`, place: 'project' } : BLANK);
  };

  const save = async () => {
    const minutes = whole(draft.minutes);
    const toolCalls = whole(draft.toolCalls);
    if (!draft.name.trim()) return setError('Enter a name.');
    if (!draft.prompt.trim()) return setError('Enter a prompt.');
    if (minutes === null) return setError('Minutes must be a whole number.');
    if (toolCalls === null) return setError('Tool calls must be a whole number.');
    const id = draft.id ?? idFor(draft.name, presets.map((p) => p.id));
    const preset = {
      id,
      name: draft.name.trim(),
      prompt: draft.prompt.trim(),
      scope: draft.tree ? 'tree' : 'chat',
      output: 'notice',
      triggers: { events: draft.events, intervalSeconds: minutes * 60, toolCalls },
    };
    setBusy(true);
    const saved = await post({ action: 'preset.save', session: sessionId, scope: draft.place, preset });
    // Moved to the other place: the copy it had there would still win.
    if (!saved.error && current?.savedIn && current.savedIn !== draft.place && current.id === id) {
      await post({ action: 'preset.delete', session: sessionId, scope: current.savedIn, id });
    }
    setBusy(false);
    if (saved.error) return setError(saved.error);
    setError(null);
    await load(id);
  };

  const remove = async () => {
    if (!current?.savedIn) return;
    setBusy(true);
    const answer = await post({ action: 'preset.delete', session: sessionId, scope: current.savedIn, id: current.id });
    setBusy(false);
    if (answer.error) return setError(answer.error);
    setError(null);
    await load(current.replaces ? current.id : null);
  };

  const toggleEvent = (event: string, on: boolean) =>
    setDraft((was) => ({ ...was, events: on ? EVENTS.map((e) => e.id).filter((e) => e === event || was.events.includes(e)) : was.events.filter((e) => e !== event) }));

  const resetLabel = current?.replaces ? (current.replaces.builtIn ? 'Reset to default' : 'Use the all-projects version') : null;

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent shape="sheet" className="sm:max-w-3xl" data-testid="watcher-presets-dialog">
        <DialogHeader>
          <DialogTitle>Watcher presets</DialogTitle>
          <DialogDescription>Changes apply to watchers you add after saving.</DialogDescription>
        </DialogHeader>
        <div className="grid min-w-0 gap-4 sm:grid-cols-[12rem_minmax(0,1fr)]">
          <div className="flex min-w-0 flex-col gap-1">
            <Button variant="outline" size="sm" className="justify-start" onClick={() => startNew()}>
              <Plus aria-hidden="true" />
              New preset
            </Button>
            <ul className="flex flex-col gap-0.5 max-sm:max-h-40 max-sm:overflow-y-auto" aria-label="Presets">
              {presets.map((preset) => (
                <li key={preset.id}>
                  <button
                    type="button"
                    onClick={() => pick(preset)}
                    aria-current={preset.id === picked ? 'true' : undefined}
                    className={cn(
                      'flex w-full min-w-0 items-center justify-between gap-2 rounded-md px-2 py-1.5 text-left text-sm hover:bg-muted/60',
                      preset.id === picked && 'bg-muted',
                    )}
                  >
                    <span className="min-w-0 truncate">{preset.name}</span>
                    <span className="shrink-0 text-xs text-muted-foreground">{sourceLabel(preset)}</span>
                  </button>
                </li>
              ))}
              {picked === null && (
                <li className="rounded-md bg-muted px-2 py-1.5 text-sm text-muted-foreground">{draft.name.trim() || 'New preset'}</li>
              )}
            </ul>
          </div>
          <form
            className="flex min-w-0 flex-col gap-3"
            onSubmit={(event) => {
              event.preventDefault();
              void save();
            }}
          >
            <label className="flex flex-col gap-1 text-sm">
              <span className="font-medium">Name</span>
              <Input value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} aria-label="Name" />
            </label>
            <label className="flex flex-col gap-1 text-sm">
              <span className="font-medium">Prompt</span>
              <Textarea
                value={draft.prompt}
                onChange={(e) => setDraft({ ...draft, prompt: e.target.value })}
                aria-label="Prompt"
                rows={8}
                className="font-mono text-xs"
              />
            </label>
            <fieldset className="flex flex-col gap-2 text-sm">
              <legend className="mb-1 font-medium">Runs when</legend>
              <div className="flex flex-wrap gap-x-4 gap-y-2">
                {EVENTS.map((event) => (
                  <label key={event.id} className="flex items-center gap-2">
                    <Checkbox checked={draft.events.includes(event.id)} onCheckedChange={(on) => toggleEvent(event.id, on === true)} aria-label={event.label} />
                    {event.label}
                  </label>
                ))}
              </div>
              <div className="flex flex-wrap gap-4">
                <label className="flex items-center gap-2">
                  Every
                  <Input
                    inputMode="numeric"
                    value={draft.minutes}
                    onChange={(e) => setDraft({ ...draft, minutes: e.target.value })}
                    aria-label="Every N minutes"
                    placeholder="Off"
                    className="w-16"
                    containerClassName="w-16"
                  />
                  minutes
                </label>
                <label className="flex items-center gap-2">
                  After
                  <Input
                    inputMode="numeric"
                    value={draft.toolCalls}
                    onChange={(e) => setDraft({ ...draft, toolCalls: e.target.value })}
                    aria-label="After N tool calls"
                    placeholder="Off"
                    className="w-16"
                    containerClassName="w-16"
                  />
                  tool calls
                </label>
              </div>
            </fieldset>
            <label className="flex items-center gap-2 text-sm">
              <Switch checked={draft.tree} onCheckedChange={(on) => setDraft({ ...draft, tree: on })} aria-label="Watch its workers too" />
              Watch its workers too
            </label>
            <fieldset className="flex flex-col gap-1 text-sm">
              <legend className="mb-1 font-medium">Save for</legend>
              <RadioGroup
                value={draft.place}
                onValueChange={(value) => setDraft({ ...draft, place: value as Place })}
                className="flex flex-wrap gap-4"
              >
                {(['project', 'install'] as const).map((place) => (
                  <label key={place} className="flex items-center gap-2">
                    <RadioGroupItem value={place} aria-label={place === 'project' ? 'This project' : 'All projects'} />
                    {place === 'project' ? 'This project' : 'All projects'}
                  </label>
                ))}
              </RadioGroup>
            </fieldset>
            {error && (
              <p role="alert" className="text-sm text-destructive">
                {error}
              </p>
            )}
            <div className="flex flex-wrap items-center gap-2 pt-1">
              {current && (
                <Button type="button" variant="ghost" size="sm" onClick={() => startNew(draft)}>
                  <Copy aria-hidden="true" />
                  Duplicate
                </Button>
              )}
              {current?.savedIn && resetLabel && (
                <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={() => void remove()}>
                  <RotateCcw aria-hidden="true" />
                  {resetLabel}
                </Button>
              )}
              {current?.savedIn && !resetLabel && (
                <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={() => void remove()} className="text-destructive">
                  <Trash2 aria-hidden="true" />
                  Delete
                </Button>
              )}
              <Button type="submit" size="sm" className="ml-auto" disabled={busy || !changed}>
                Save
              </Button>
            </div>
          </form>
        </div>
      </DialogContent>
    </Dialog>
  );
}
